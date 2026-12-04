mod accounts;
mod archive;
mod jobs;
mod request;
#[cfg(test)]
mod tests;
mod workspace;

use crate::{
    platform::{self, Instance},
    store::{self, Environment, Store},
};
use jobs::{Job, Jobs};
use request::{Action, EnvironmentInput, Request};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};
#[cfg(feature = "desktop")]
use tauri::{Manager, State};

type Reply = Result<Value, String>;

struct Core {
    store: Mutex<Store>,
    live: RwLock<Result<Vec<Instance>, String>>,
    jobs: Mutex<Jobs>,
    errors: Mutex<HashMap<String, String>>,
    profile_cache: Mutex<HashMap<PathBuf, CachedProfiles>>,
    gate: Mutex<()>,
    working: AtomicBool,
    updating: AtomicBool,
    data_dir: PathBuf,
}

struct CachedProfiles {
    modified: SystemTime,
    len: u64,
    profiles: Vec<Value>,
}

fn from_value<T: serde::Serialize>(value: T) -> Reply {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

fn chosen(environments: &[Environment], ids: &[String]) -> Result<Vec<Environment>, String> {
    let mut seen = HashSet::new();
    let targets: Vec<_> = ids
        .iter()
        .filter(|id| seen.insert(*id))
        .map(|id| {
            environments
                .iter()
                .find(|item| item.id == *id)
                .cloned()
                .ok_or("选中的环境已经不存在")
        })
        .collect::<Result<_, _>>()?;
    if targets.is_empty() {
        return Err("请先选择环境".into());
    }
    Ok(targets)
}

fn confirmed<'a>(instances: &'a [Instance], path: &Path) -> Result<Option<&'a Instance>, String> {
    let mut matches = instances.iter().filter(|instance| {
        instance
            .root
            .as_deref()
            .is_some_and(|root| platform::same_path(root, path))
    });
    let first = matches.next();
    if matches.next().is_some() {
        return Err("同一目录发现多个主进程，无法安全确定归属".into());
    }
    Ok(first)
}

fn data_root(environment: &Environment) -> &Path {
    Path::new(&environment.user_data_dir)
}

fn ensure_bound(environment: &Environment) -> Result<(), String> {
    if environment.binding_required {
        return Err("请先在环境详情中确认本机的 Chrome 与数据目录路径".into());
    }
    Ok(())
}

fn short_path(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Chrome".into())
}

fn optional_trim(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

fn root_has_profile(path: &Path) -> bool {
    path.join("Local State").is_file()
        || path.join("Default").is_dir()
        || fs::read_dir(path).is_ok_and(|entries| {
            entries.flatten().any(|entry| {
                entry.file_name().to_string_lossy().starts_with("Profile ")
                    && entry.path().join("Preferences").is_file()
            })
        })
}

fn profile_email(value: &str) -> Option<&str> {
    let value = value.trim();
    let (local, domain) = value.split_once('@')?;
    if local.is_empty()
        || local
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return None;
    }
    let (prefix, suffix) = domain.rsplit_once('.')?;
    (!prefix.is_empty()
        && !suffix.is_empty()
        && domain.split('.').all(|label| {
            !label.is_empty() && label.chars().all(|ch| ch.is_alphanumeric() || ch == '-')
        }))
    .then_some(value)
}

fn profiles(root: &Path) -> Vec<Value> {
    let path = root.join("Local State");
    let Ok(file) = fs::File::open(path) else {
        return Vec::new();
    };
    if file
        .metadata()
        .map_or(true, |meta| meta.len() > 8 * 1024 * 1024)
    {
        return Vec::new();
    }
    let parsed: Result<Value, _> = serde_json::from_reader(std::io::BufReader::new(file));
    let Ok(data) = parsed else { return Vec::new() };
    data.pointer("/profile/info_cache")
        .and_then(Value::as_object)
        .map(|entries| {
            entries
                .iter()
                .filter(|(directory, value)| {
                    is_profile_name(directory)
                        && !matches!(directory.as_str(), "Guest Profile" | "System Profile")
                        && value.get("is_omitted").and_then(Value::as_bool) != Some(true)
                        && root.join(directory).is_dir()
                })
                .map(|(directory, value)| {
                    let name = value
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(directory);
                    let email = value
                        .get("user_name")
                        .and_then(Value::as_str)
                        .and_then(profile_email)
                        .or_else(|| profile_email(name));
                    json!({"directory": directory, "name": name, "email": email})
                })
                .collect()
        })
        .unwrap_or_default()
}

fn scan_candidates(
    live: &[Instance],
    configured: &[Environment],
    installed: Option<(PathBuf, PathBuf)>,
) -> Vec<Value> {
    browser_roots(live, configured, installed)
        .into_iter().map(|(exe, root)| {
        let registered = configured.iter().find(|env| platform::same_path(data_root(env), &root));
        let window_count: usize = live.iter().filter(|instance| {
            instance.root.as_deref().is_some_and(|path| platform::same_path(path, &root))
        }).map(|instance| instance.windows.len()).sum();
        let name = registered.map(|env| env.name.clone()).unwrap_or_else(|| short_path(&root));
        json!({"name": name, "chromeExePath": exe, "userDataDir": root,
            "launchProfileDir": null, "windowCount": window_count, "registered": registered.is_some(),
            "profiles": profiles(&root)})
    }).collect()
}

fn browser_roots(
    live: &[Instance],
    configured: &[Environment],
    installed: Option<(PathBuf, PathBuf)>,
) -> Vec<(PathBuf, PathBuf)> {
    let mut roots: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (exe, root) in installed
        .into_iter()
        .chain(
            live.iter()
                .filter_map(|instance| Some((instance.exe.clone(), instance.root.clone()?))),
        )
        .chain(
            configured
                .iter()
                .filter(|env| !env.binding_required)
                .map(|env| {
                    (
                        PathBuf::from(&env.chrome_exe_path),
                        data_root(env).to_path_buf(),
                    )
                }),
        )
    {
        if root.is_dir() && !roots.iter().any(|(_, old)| platform::same_path(old, &root)) {
            roots.push((exe, root));
        }
    }
    roots
}

fn installed_browser() -> Option<(PathBuf, PathBuf)> {
    let exe = platform::locate_chrome()?;
    let root = platform::installed_profile_root(&exe)?;
    Some((exe, root))
}

impl Core {
    fn new(store: Store, data_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            store: Mutex::new(store),
            live: RwLock::new(Err("正在扫描本机 Chrome".into())),
            jobs: Mutex::default(),
            errors: Mutex::default(),
            profile_cache: Mutex::default(),
            gate: Mutex::default(),
            working: AtomicBool::new(false),
            updating: AtomicBool::new(false),
            data_dir,
        })
    }

    fn busy(&self) -> bool {
        self.working.load(Ordering::Acquire) || self.updating.load(Ordering::Acquire)
    }

    fn profile_metadata(&self, root: &Path) -> Vec<Value> {
        let Ok(meta) = fs::metadata(root.join("Local State")) else {
            return Vec::new();
        };
        let Ok(modified) = meta.modified() else {
            return profiles(root);
        };
        let mut cache = self.profile_cache.lock().unwrap();
        let entry = cache
            .entry(root.to_owned())
            .or_insert_with(|| CachedProfiles {
                modified,
                len: meta.len(),
                profiles: profiles(root),
            });
        if entry.modified != modified || entry.len != meta.len() {
            let latest = profiles(root);
            if !latest.is_empty() {
                *entry = CachedProfiles {
                    modified,
                    len: meta.len(),
                    profiles: latest,
                };
            }
        }
        entry.profiles.clone()
    }

    fn scan(&self) -> Result<Vec<Instance>, String> {
        let result = platform::scan();
        *self.live.write().unwrap() = result.clone();
        result
    }

    fn state(&self) -> Reply {
        let config = self.store.lock().unwrap().config()?;
        let scan = self.live.read().unwrap().clone();
        let accounts = self.accounts(&config, scan.as_deref().unwrap_or_default());
        let backup_targets = self.backup_targets(&config, scan.as_deref().ok());
        let jobs = self.jobs.lock().unwrap().views();
        let operation = jobs.iter().find(|job| job.state == "running");
        let errors = self.errors.lock().unwrap().clone();
        let environments: Result<Vec<_>, String> = config
            .environments
            .iter()
            .map(|environment| {
                let mut value = from_value(environment)?;
                let root = data_root(environment);
                let current = scan
                    .as_ref()
                    .ok()
                    .map(|instances| confirmed(instances, root))
                    .transpose();
                let windows = match &current {
                    Ok(Some(Some(instance))) => &instance.windows[..],
                    _ => &[],
                };
                let running_status = match &current {
                    Ok(Some(Some(_))) if windows.is_empty() => "background",
                    Ok(Some(Some(_))) => "running",
                    Ok(Some(None))
                        if root.is_dir()
                            && scan.as_ref().is_ok_and(|instances| {
                                instances.iter().all(|i| i.root.is_some())
                            }) =>
                    {
                        "stopped"
                    }
                    _ => "unknown",
                };
                let transitioning = operation.and_then(|job| {
                    job.items
                        .iter()
                        .find(|item| item.id == environment.id && item.state == "running")?;
                    match job.label.as_str() {
                        "启动 Chrome" | "恢复工作区" => Some("starting"),
                        "正常关闭 Chrome" | "强制结束 Chrome" => Some("closing"),
                        _ => None,
                    }
                });
                value["status"] = json!(transitioning.unwrap_or_else(|| {
                    match errors.get(&environment.id) {
                        Some(error)
                            if running_status != "stopped"
                                && (error.starts_with("Chrome 尚未退出")
                                    || error.starts_with("无法确认 Chrome 退出")) =>
                        {
                            "blocked"
                        }
                        Some(_) if running_status == "stopped" => "failed",
                        _ => running_status,
                    }
                }));
                value["windows"] = json!(windows);
                value["profiles"] = json!(self.profile_metadata(root));
                value["lastError"] = json!(errors.get(&environment.id));
                value["needsBinding"] = json!(
                    environment.binding_required
                        || !root.is_dir()
                        || !Path::new(&environment.chrome_exe_path).is_file()
                );
                Ok(value)
            })
            .collect();
        let monitors: Vec<_> = platform::monitors().unwrap_or_default().into_iter().map(|monitor| {
            json!({"id": monitor.id, "name": monitor.label, "bounds": monitor.bounds, "primary": monitor.primary})
        }).collect();
        let snapshots: Vec<_> = config
            .snapshots
            .iter()
            .map(|snapshot| {
                json!({
                    "id": snapshot.id, "name": snapshot.name, "createdAt": snapshot.created_at,
                    "environmentCount": snapshot.layouts.len(), "kind": snapshot.kind,
                })
            })
            .collect();
        Ok(json!({
            "environments": environments?,
            "accounts": accounts,
            "backupTargets": backup_targets,
            "groups": config.groups,
            "settings": config.settings,
            "snapshots": snapshots,
            "monitors": monitors,
            "jobs": jobs,
            "chromePath": platform::locate_chrome(),
            "scanError": scan.err(),
            "pendingRestore": self.store.lock().unwrap().pending_restore()?,
            "logDirectory": self.data_dir,
        }))
    }

    fn save_environment(&self, input: EnvironmentInput) -> Reply {
        let mut env = input.environment;
        env.name = env.name.trim().to_owned();
        if env.name.is_empty() {
            return Err("请填写环境名称".into());
        }
        let exe = platform::validate_exe(Path::new(&env.chrome_exe_path))?;
        let root = Path::new(&env.user_data_dir);
        if !root.is_absolute() {
            return Err("请选择绝对的数据根目录路径".into());
        }
        if !root.exists() && input.create_directory {
            fs::create_dir(root).map_err(|error| format!("创建目录失败：{error}"))?;
        }
        let root = platform::resolve_root(root)?;
        if root.join("Preferences").is_file() {
            return Err("请选择包含 Local State 和子 Profile 的根目录".into());
        }
        let config = self.store.lock().unwrap().config()?;
        let prior = config.environments.iter().find(|old| old.id == env.id);
        let existing_binding = prior
            .is_some_and(|old| !old.binding_required && platform::same_path(data_root(old), &root));
        if !existing_binding
            && !root_has_profile(&root)
            && !(input.create_directory
                && fs::read_dir(&root).is_ok_and(|mut items| items.next().is_none()))
        {
            return Err("目录中未发现 Chrome 资料。新环境请选择空目录并启用创建选项".into());
        }
        if config
            .environments
            .iter()
            .any(|old| old.id != env.id && platform::same_path(data_root(old), &root))
        {
            return Err("该 Chrome 数据目录已登记".into());
        }
        env.chrome_exe_path = exe.to_string_lossy().into_owned();
        env.user_data_dir = root.to_string_lossy().into_owned();
        env.launch_profile_dir = optional_trim(env.launch_profile_dir);
        if let Some(profile) = &env.launch_profile_dir {
            if !is_profile_name(profile) {
                return Err("Profile 必须是当前数据目录内的一个子目录名称".into());
            }
        }
        env.manual_account_label = optional_trim(env.manual_account_label);
        env.last_used_at = prior.and_then(|old| old.last_used_at);
        env.binding_required = false;
        if env.id.is_empty() {
            env.id = uuid::Uuid::new_v4().to_string();
        }
        self.store.lock().unwrap().put_environment(&env)?;
        from_value(env)
    }

    fn start_job(
        self: &Arc<Self>,
        label: &str,
        targets: Vec<(String, String)>,
        action: impl FnOnce(&Arc<Self>, &Job) + Send + 'static,
    ) -> Reply {
        if self.working.swap(true, Ordering::AcqRel) {
            return Err("已有任务运行，请等待完成或取消待执行项目".into());
        }
        let job = Arc::new(Job::new(label, targets));
        let id = job.id.clone();
        self.jobs.lock().unwrap().record(job.clone());
        let core = Arc::clone(self);
        std::thread::spawn(move || {
            action(&core, &job);
            job.finish();
            let view = job.view();
            let _ = core.store.lock().unwrap().log_job(
                &view.label,
                view.state,
                view.completed,
                view.total,
            );
            core.working.store(false, Ordering::Release);
        });
        Ok(json!({"jobId": id}))
    }

    fn launch(&self, environment: &Environment, restoring: bool) -> Result<Instance, String> {
        ensure_bound(environment)?;
        let path = data_root(environment);
        let scan = self.scan()?;
        if let Some(instance) = confirmed(&scan, path)? {
            return Ok(instance.clone());
        }
        if platform::directory_in_use(path, &scan)? {
            return Err("发现相关 Chrome 进程在后台，稍后可重新扫描".into());
        }
        let settings = self.store.lock().unwrap().settings()?;
        platform::launch(
            Path::new(&environment.chrome_exe_path),
            path,
            environment.launch_profile_dir.as_deref(),
            restoring,
            settings.enhanced_management,
        )?;
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let scan = self.scan()?;
            if let Some(instance) = confirmed(&scan, path)? {
                if !restoring || !instance.windows.is_empty() || Instant::now() >= deadline {
                    return Ok(instance.clone());
                }
            }
            if Instant::now() >= deadline {
                return Err("发出了启动请求，但尚未识别到对应的浏览器进程".into());
            }
            std::thread::sleep(Duration::from_millis(450));
        }
    }

    fn close(&self, environment: &Environment, force: bool) -> Result<String, String> {
        ensure_bound(environment)?;
        let path = data_root(environment);
        let scan = self.scan()?;
        let Some(instance) = confirmed(&scan, path)? else {
            return if platform::directory_in_use(path, &scan)? {
                Err("目录仍有相关进程，当前无法确认目标主进程".into())
            } else {
                Ok("环境已停止".into())
            };
        };
        if force {
            platform::force_close(instance)?;
        } else {
            platform::close(instance)?;
        }
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            let status = self
                .scan()
                .and_then(|scan| platform::directory_in_use(path, &scan));
            if matches!(status, Ok(false)) {
                return Ok("已确认 Chrome 退出".into());
            }
            if Instant::now() >= deadline {
                return match status {
                    Err(reason) => Err(format!("无法确认 Chrome 退出：{reason}")),
                    _ => Err("Chrome 尚未退出。请检查确认提示、后台进程或重新打开的窗口".into()),
                };
            }
            std::thread::sleep(Duration::from_millis(450));
        }
    }

    fn operate(
        self: &Arc<Self>,
        action: Action,
        ids: Vec<String>,
        window_handle: Option<String>,
    ) -> Reply {
        let config = self.store.lock().unwrap().config()?;
        let targets = chosen(&config.environments, &ids)?;
        self.start_job(action.label(), job_targets(&targets), move |core, job| {
            if matches!(action, Action::Close | Action::ForceClose)
                && let Err(error) = core.capture("关闭前工作区", "beforeClose", true)
            {
                job.run_items(1, |_| Err(format!("未能保存关闭前状态：{error}")));
                return;
            }
            let concurrency = if action == Action::Start {
                config.settings.concurrency
            } else {
                1
            };
            job.run_items(concurrency, |index| {
                let env = &targets[index];
                let result = core.operate_one(action, env, window_handle.as_deref());
                let mut errors = core.errors.lock().unwrap();
                if let Err(error) = &result {
                    errors.insert(env.id.clone(), error.clone());
                } else {
                    errors.remove(&env.id);
                }
                result
            });
        })
    }

    fn operate_one(
        &self,
        action: Action,
        env: &Environment,
        window: Option<&str>,
    ) -> Result<String, String> {
        ensure_bound(env)?;
        let message = match action {
            Action::Start => {
                let scan = self.scan()?;
                if let Some(instance) = confirmed(&scan, data_root(env))? {
                    if instance.windows.is_empty() {
                        return Ok("该实例已在后台运行".into());
                    }
                    platform::focus(instance)?;
                    "已定位正在运行的实例"
                } else {
                    self.launch(env, false)?;
                    "已启动 Chrome"
                }
            }
            Action::Close => return self.close(env, false),
            Action::ForceClose => return self.close(env, true),
            Action::Focus => {
                let scan = self.scan()?;
                let instance = confirmed(&scan, data_root(env))?.ok_or("未发现该环境正在运行")?;
                if let Some(handle) = window {
                    platform::focus_window(instance, handle)?;
                } else {
                    platform::focus(instance)?;
                }
                "已定位 Chrome 窗口"
            }
        };
        let mut env = env.clone();
        env.last_used_at = Some(store::now());
        self.store.lock().unwrap().put_environment(&env)?;
        Ok(message.into())
    }

    fn request(self: &Arc<Self>, request: Request) -> Reply {
        let request = match request {
            Request::State => return self.state(),
            Request::CancelJob { id } => {
                self.jobs.lock().unwrap().cancel(&id)?;
                return Ok(Value::Null);
            }
            Request::InspectBackup { path, password } => {
                return self.inspect_backup(&path, password.as_deref());
            }
            Request::EstimateBackup { ids, path, mode } => {
                return self.estimate_backup(&ids, path.as_deref(), mode);
            }
            Request::BackupDestinationSpace { path } => {
                return Ok(archive::backup_destination_space(&path));
            }
            other => other,
        };
        let _guard = self.gate.lock().unwrap();
        if self.busy() {
            return Err("已有任务运行，请等待完成或取消待执行项目".into());
        }
        match request {
            Request::Scan => {
                let configured = self.store.lock().unwrap().config()?.environments;
                let instances = self.scan()?;
                let unknown = instances.iter().filter(|inst| inst.root.is_none()).count();
                let candidates = scan_candidates(&instances, &configured, installed_browser());
                Ok(json!({"candidates": candidates, "unknown": unknown}))
            }
            Request::OpenProfile {
                chrome_exe_path,
                user_data_dir,
                profile_directory,
            } => self.open_scanned_profile(&chrome_exe_path, &user_data_dir, &profile_directory),
            Request::OperateAccounts {
                ids,
                action,
                group_id,
            } => self.operate_accounts(ids, action, group_id),
            Request::ReorderAccounts { ids } => self.reorder_accounts(ids),
            Request::SaveEnvironment { environment } => self.save_environment(environment),
            Request::ImportShortcut { path } => {
                let item = platform::import_shortcut(&path)?;
                Ok(
                    json!({"name": short_path(&item.root), "chromeExePath":item.exe,
                    "userDataDir":item.root, "launchProfileDir":item.profile, "windowCount":0}),
                )
            }
            Request::RemoveEnvironments { ids } => {
                self.store.lock().unwrap().remove_environments(&ids)?;
                Ok(Value::Null)
            }
            Request::SaveGroup { mut group } => {
                if group.id.is_empty() {
                    group.id = uuid::Uuid::new_v4().to_string();
                }
                group.name = group.name.trim().to_owned();
                self.store.lock().unwrap().put_group(&group)?;
                from_value(group)
            }
            Request::RemoveGroup { id } => {
                self.store.lock().unwrap().remove_group(&id)?;
                Ok(Value::Null)
            }
            Request::MoveEnvironments { ids, group_id } => {
                self.store
                    .lock()
                    .unwrap()
                    .move_environments(&ids, group_id)?;
                Ok(Value::Null)
            }
            Request::Operate {
                action,
                ids,
                window_handle,
            } => self.operate(action, ids, window_handle),
            Request::Arrange {
                ids,
                rows,
                columns,
                monitor_id,
            } => self.arrange(ids, rows, columns, monitor_id),
            Request::SaveSettings { settings } => {
                self.store.lock().unwrap().put_settings(&settings)?;
                Ok(Value::Null)
            }
            Request::SaveSnapshot { name } => from_value(self.capture(&name, "manual", true)?),
            Request::RestoreSnapshot { id } => self.restore_snapshot(&id),
            Request::ExportBackup {
                path,
                password,
                ids,
                mode,
                close_running,
                reopen,
            } => self.export_backup(path, password, ids, mode, close_running, reopen),
            Request::RestoreBackup {
                path,
                password,
                import_config,
                destinations,
            } => self.restore_backup(path, password, import_config, destinations),
            Request::RollbackConfig => {
                self.store.lock().unwrap().rollback_config()?;
                Ok(Value::Null)
            }
            _ => unreachable!(),
        }
    }
}

fn is_profile_name(name: &str) -> bool {
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(std::path::Component::Normal(_)))
        && components.next().is_none()
        && !name.contains(':')
}

fn job_targets(targets: &[Environment]) -> Vec<(String, String)> {
    targets
        .iter()
        .map(|env| (env.id.clone(), env.name.clone()))
        .collect()
}

#[cfg(feature = "native-ui")]
#[derive(Clone)]
pub struct NativeDesktop(Arc<Core>);

#[cfg(feature = "native-ui")]
impl NativeDesktop {
    pub fn open(data_dir: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&data_dir).map_err(|error| error.to_string())?;
        let store = Store::at(data_dir.join("chromedesk.sqlite3"))?;
        Ok(Self(Core::new(store, data_dir)))
    }

    pub fn start_background(&self, restore_on_start: bool) {
        self.0.start_refresh(restore_on_start);
    }

    pub fn reserve_update(&self) -> Result<PathBuf, String> {
        let _gate = self.0.gate.lock().unwrap();
        if self.0.busy() {
            return Err("已有任务运行，请等待完成后更新".into());
        }
        let backup = self.0.store.lock().unwrap()
            .backup_for_update(&self.0.data_dir.join("update-backups"))
            .map_err(|error| format!("无法备份本地数据库：{error}"))?;
        self.0.updating.store(true, Ordering::Release);
        Ok(backup)
    }

    pub fn release_update(&self) {
        self.0.updating.store(false, Ordering::Release);
    }

    pub fn request(&self, value: Value) -> Result<Value, String> {
        let request: Request = serde_json::from_value(value).map_err(|error| error.to_string())?;
        let is_state = matches!(request, Request::State);
        let mut response = self.0.request(request)?;
        if is_state {
            let live = self.0.live.read().unwrap();
            let roots: Vec<_> = live.as_deref().unwrap_or_default().iter()
                .filter_map(|instance| instance.root.as_deref()).collect();
            response["runningRoots"] = json!(roots);
        }
        Ok(response)
    }

    pub fn compact_mode(&self) -> Result<bool, String> {
        self.0.store.lock().unwrap().compact_mode()
    }

    pub fn save_compact_mode(&self, compact: bool) -> Result<(), String> {
        self.write_preference(|store| store.save_compact_mode(compact))
    }

    pub fn minimize_to_tray(&self) -> Result<bool, String> {
        Ok(self.0.store.lock().unwrap().settings()?.minimize_to_tray)
    }

    pub fn account_sort_mode(&self) -> Result<String, String> {
        self.0.store.lock().unwrap().account_sort_mode()
    }

    pub fn save_account_sort_mode(&self, mode: &str) -> Result<(), String> {
        self.write_preference(|store| store.save_account_sort_mode(mode))
    }

    pub fn account_view(&self) -> Result<Option<Value>, String> {
        self.0.store.lock().unwrap().account_view()
    }

    pub fn save_account_view(&self, view: &Value) -> Result<(), String> {
        self.write_preference(|store| store.save_account_view(view))
    }

    fn write_preference(&self, write: impl FnOnce(&Store) -> Result<(), String>) -> Result<(), String> {
        let _gate = self.0.gate.lock().unwrap();
        if self.0.updating.load(Ordering::Acquire) {
            return Err("MultiChrome 正在更新".into());
        }
        write(&self.0.store.lock().unwrap())
    }
}

#[cfg(feature = "account-preview")]
#[derive(Clone)]
pub struct AccountPreview(Arc<Core>);

#[cfg(feature = "account-preview")]
impl AccountPreview {
    pub fn load() -> Result<Self, String> {
        let data_dir = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("无法定位本地应用数据")?)
            .join("local.chromedesk.desktop");
        let store = Store::account_preview_snapshot(&data_dir.join("chromedesk.sqlite3"))?;
        let core = Core::new(store, data_dir);
        let _ = core.scan();
        Ok(Self(core))
    }

    pub fn state(&self) -> Result<Value, String> {
        let mut state = self.0.request(Request::State)?;
        let live = self.0.live.read().unwrap();
        let roots: Vec<_> = live
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter_map(|instance| instance.root.as_deref())
            .collect();
        state["runningRoots"] = json!(roots);
        Ok(state)
    }

    pub fn open(&self, ids: &[String]) -> Result<(), String> {
        self.0.request(Request::OperateAccounts {
            ids: ids.to_vec(),
            action: request::AccountAction::Open,
            group_id: None,
        })?;
        Ok(())
    }
}

#[cfg(feature = "desktop")]
#[tauri::command]
async fn api(core: State<'_, Arc<Core>>, request: Request) -> Reply {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.request(request))
        .await
        .map_err(|error| format!("后台任务异常：{error}"))?
}

#[cfg(feature = "desktop")]
fn show_main(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[cfg(feature = "desktop")]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            show_main(app)
        }))
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data_dir = app.path().app_local_data_dir()?;
            fs::create_dir_all(&data_dir)?;
            let store =
                Store::at(data_dir.join("chromedesk.sqlite3")).map_err(std::io::Error::other)?;
            let core = Core::new(store, data_dir);
            app.manage(core.clone());

            let show =
                tauri::menu::MenuItem::with_id(app, "show", "打开 MultiChrome", true, None::<&str>)?;
            let exit =
                tauri::menu::MenuItem::with_id(app, "exit", "退出 MultiChrome", true, None::<&str>)?;
            let menu = tauri::menu::Menu::with_items(app, &[&show, &exit])?;
            let mut tray = tauri::tray::TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("MultiChrome")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_main(app),
                    "exit" => app.exit(0),
                    _ => (),
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            core.start_refresh(true);
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let core = window.state::<Arc<Core>>();
                if core
                    .store
                    .lock()
                    .unwrap()
                    .settings()
                    .is_ok_and(|s| s.minimize_to_tray)
                {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![api])
        .run(tauri::generate_context!())
        .expect("MultiChrome 启动失败");
}
