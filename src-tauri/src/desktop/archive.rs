use super::{
    Core, Reply, browser_roots, chosen, data_root, ensure_bound, installed_browser,
    request::Destination, short_path,
};
use crate::{
    backup::{self, BackupMode, ExportProgress, Manifest, Source},
    platform,
    store::{AccountRecord, Config, Environment, account_id},
};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf, Prefix},
    sync::Arc,
    time::{Duration, Instant},
};

fn local_path(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(),
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

fn backup_environment_candidates(
    live: &[platform::Instance],
    configured: &[Environment],
    installed: Option<(PathBuf, PathBuf)>,
) -> Vec<Environment> {
    browser_roots(live, configured, installed)
        .into_iter()
        .filter_map(|(exe, root)| {
            if let Some(saved) = configured
                .iter()
                .find(|env| platform::same_path(data_root(env), &root))
            {
                return (!saved.binding_required).then(|| saved.clone());
            }
            Some(Environment {
                id: format!("backup-root-{}", account_id(&root, "data-root")),
                name: if root
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("User Data"))
                {
                    "Chrome 数据目录".into()
                } else {
                    short_path(&root)
                },
                chrome_exe_path: exe.to_string_lossy().into_owned(),
                user_data_dir: root.to_string_lossy().into_owned(),
                ..Environment::default()
            })
        })
        .collect()
}

fn with_backup_environments(mut config: Config, targets: &[Environment]) -> Config {
    for target in targets {
        if !config.environments.iter().any(|env| env.id == target.id) {
            config.environments.push(target.clone());
        }
    }
    config.exportable()
}

fn check_import_config(manifest: &Manifest) -> Result<Config, String> {
    let config: Config =
        serde_json::from_value(manifest.config.clone()).map_err(|_| "备份中的管理配置格式无效")?;
    config.settings.validate()?;
    let mut ids = HashSet::new();
    let mut roots = Vec::<&Path>::new();
    for env in &config.environments {
        let root = data_root(env);
        if env.id.is_empty()
            || env.name.trim().is_empty()
            || !local_path(root)
            || !local_path(Path::new(&env.chrome_exe_path))
            || env
                .launch_profile_dir
                .as_deref()
                .is_some_and(|name| !super::is_profile_name(name))
            || !ids.insert(&env.id)
            || roots.iter().any(|other| platform::same_path(other, root))
        {
            return Err("管理配置包含重复环境或无效的本地路径".into());
        }
        roots.push(root);
    }
    let groups: HashSet<_> = config.groups.iter().map(|group| &group.id).collect();
    if groups.len() != config.groups.len()
        || config
            .environments
            .iter()
            .any(|env| env.group_id.as_ref().is_some_and(|id| !groups.contains(id)))
        || manifest
            .environments
            .iter()
            .any(|env| !ids.contains(&env.id))
    {
        return Err("备份中的分组或环境引用无效".into());
    }
    let mut accounts = HashSet::new();
    for account in &config.accounts {
        account.validate()?;
        let root = normalized_root(Path::new(&account.user_data_dir));
        if account
            .group_id
            .as_ref()
            .is_some_and(|id| !groups.contains(id))
            || !accounts.insert(account_id(&root, &account.profile_directory))
        {
            return Err("备份包含重复账号或无效的账号分组引用".into());
        }
    }
    Ok(config)
}

fn size_tree(root: &Path, mode: BackupMode) -> Result<u64, String> {
    let mut size = 0u64;
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            let meta = entry.metadata().map_err(|error| error.to_string())?;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(format!("发现链接或重解析点：{}", path.display()));
            }
            let relative = path.strip_prefix(root).map_err(|error| error.to_string())?;
            if backup::skip_source_entry(mode, relative, meta.is_dir()) {
                continue;
            }
            if meta.is_dir() {
                dirs.push(path);
            } else {
                size = size.saturating_add(meta.len());
            }
        }
    }
    Ok(size)
}

fn available_space(path: &Path) -> Option<u64> {
    let directory = if path.is_dir() { path } else { path.parent()? };
    let wide: Vec<u16> = directory.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

pub(super) fn backup_destination_space(path: &Path) -> serde_json::Value {
    json!({ "availableBytes": local_path(path).then(|| available_space(path)).flatten() })
}

fn intersects(a: &Path, b: &Path) -> bool {
    a.ancestors().any(|parent| platform::same_path(parent, b))
        || b.ancestors().any(|parent| platform::same_path(parent, a))
}

fn check_destination(
    path: &Path,
    config: &Config,
    live: &[platform::Instance],
) -> Result<PathBuf, String> {
    let parent = platform::resolve_root(path.parent().ok_or("找不到恢复目录的上级目录")?)?;
    let target = parent.join(path.file_name().ok_or("找不到恢复目录名")?);
    let registered_paths = config
        .environments
        .iter()
        .filter_map(|env| platform::resolve_root(data_root(env)).ok());
    let running_paths = live.iter().filter_map(|instance| instance.root.clone());
    if target.exists()
        || registered_paths
            .chain(running_paths)
            .any(|root| intersects(&target, &root))
    {
        return Err(format!(
            "恢复目录与已有 Chrome 数据重叠：{}",
            path.display()
        ));
    }
    Ok(target)
}

fn confirm_bindings(config: &mut Config, previous: &Config, restored: &HashMap<String, PathBuf>) {
    let installed = platform::locate_chrome();
    for env in &mut config.environments {
        let original = previous
            .environments
            .iter()
            .find(|item| item.id == env.id && !item.binding_required);
        let installed_matches = installed
            .as_deref()
            .is_some_and(|exe| platform::same_path(exe, Path::new(&env.chrome_exe_path)));
        let executable_known = installed_matches
            || original.is_some_and(|old| {
                platform::same_path(
                    Path::new(&old.chrome_exe_path),
                    Path::new(&env.chrome_exe_path),
                )
            });
        let root_known =
            original.is_some_and(|old| platform::same_path(data_root(old), data_root(env)));
        if let Some(path) = restored.get(&env.id) {
            env.user_data_dir = path.to_string_lossy().into_owned();
        } else if let Ok(path) = platform::resolve_root(data_root(env)) {
            env.user_data_dir = path.to_string_lossy().into_owned();
        }
        env.binding_required = !executable_known
            || !(root_known || restored.contains_key(&env.id))
            || !data_root(env).is_dir();
    }
}

fn normalized_root(root: &Path) -> PathBuf {
    // Imported metadata may refer to a remote share. Resolve existing local paths only.
    if local_path(root)
        && let Ok(root) = platform::resolve_root(root)
    {
        return root;
    }
    root.to_owned()
}

fn account_at_root(account: &AccountRecord, root: &Path) -> AccountRecord {
    let mut account = account.clone();
    account.id = account_id(root, &account.profile_directory);
    account.user_data_dir = root.to_string_lossy().into_owned();
    account
}

fn account_has_root(account: &AccountRecord, root: &Path) -> bool {
    account.id == account_id(root, &account.profile_directory)
}

fn restore_accounts(
    result: &mut Config,
    previous: &Config,
    source: &Config,
    restored: &HashMap<String, PathBuf>,
    import_config: bool,
) {
    let normalize = |account: &AccountRecord| {
        account_at_root(account, &normalized_root(Path::new(&account.user_data_dir)))
    };
    let source_accounts: Vec<_> = source.accounts.iter().map(normalize).collect();
    let previous_accounts: Vec<_> = previous.accounts.iter().map(normalize).collect();
    let mappings: Vec<_> = source
        .environments
        .iter()
        .filter_map(|env| {
            restored
                .get(&env.id)
                .map(|target| (env, normalized_root(data_root(env)), target))
        })
        .collect();
    if import_config {
        let archived_ids: HashSet<_> = previous_accounts
            .iter()
            .filter(|account| account.archived)
            .map(|account| account.id.as_str())
            .collect();
        result.accounts = source_accounts
            .iter()
            .filter(|account| {
                mappings
                    .iter()
                    .all(|(_, original, _)| !account_has_root(account, original))
            })
            .cloned()
            .map(|mut account| {
                account.archived |= archived_ids.contains(account.id.as_str());
                account
            })
            .collect();
    }
    let groups: HashSet<_> = result
        .groups
        .iter()
        .map(|group| group.id.as_str())
        .collect();
    let valid_group = |group: &str| groups.contains(group);
    for (environment, original, target) in mappings {
        let previous_root = previous
            .environments
            .iter()
            .find(|env| env.id == environment.id)
            .map(|env| normalized_root(data_root(env)));
        let relevant_roots = [
            Some(original.as_path()),
            previous_root.as_deref(),
            Some(target.as_path()),
        ];
        let mut local = BTreeMap::<String, AccountRecord>::new();
        for root in relevant_roots.into_iter().flatten() {
            for account in previous_accounts
                .iter()
                .filter(|account| account_has_root(account, root))
            {
                let mut account = account_at_root(account, target);
                account.group_id = account.group_id.filter(|group| valid_group(group));
                local
                    .entry(account.id.clone())
                    .and_modify(|known| {
                        known.archived |= account.archived;
                        if account.group_id.is_some() {
                            known.group_id = account.group_id.clone();
                        }
                    })
                    .or_insert(account);
            }
        }
        let mut relocated = Vec::new();
        for account in source_accounts
            .iter()
            .filter(|account| account_has_root(account, &original))
        {
            let mut account = account_at_root(account, target);
            if let Some(known) = local.remove(&account.id) {
                account.archived |= known.archived;
                if !import_config && known.group_id.is_some() {
                    account.group_id = known.group_id;
                }
            }
            account.group_id = account.group_id.filter(|group| valid_group(group));
            relocated.push(account);
        }
        relocated.extend(local.into_values().filter(|account| account.archived));
        for mut account in relocated {
            if let Some(existing) = result
                .accounts
                .iter_mut()
                .find(|existing| existing.id == account.id)
            {
                account.archived |= existing.archived;
                *existing = account;
            } else {
                result.accounts.push(account);
            }
        }
    }
}

fn restore_config(
    previous: &Config,
    source: &Config,
    restored: &HashMap<String, PathBuf>,
    import_config: bool,
) -> Config {
    let mut result = if import_config {
        let mut config = source.clone();
        config.settings.restore_on_start = false;
        config
    } else {
        let mut config = previous.clone();
        for env in source
            .environments
            .iter()
            .filter(|env| restored.contains_key(&env.id))
        {
            if config.environments.iter().all(|item| item.id != env.id) {
                let mut item = env.clone();
                item.group_id = None;
                config.environments.push(item);
            }
        }
        config
    };
    confirm_bindings(&mut result, previous, restored);
    restore_accounts(&mut result, previous, source, restored, import_config);
    result
}

impl Core {
    pub(super) fn backup_targets(
        &self,
        config: &Config,
        live: Option<&[platform::Instance]>,
    ) -> Vec<serde_json::Value> {
        let instances = live.unwrap_or_default();
        backup_environment_candidates(instances, &config.environments, installed_browser())
            .into_iter()
            .map(|target| {
                let root = data_root(&target);
                let matching: Vec<_> = instances
                    .iter()
                    .filter(|instance| {
                        instance
                            .root
                            .as_deref()
                            .is_some_and(|path| platform::same_path(path, root))
                    })
                    .collect();
                let status = if !matching.is_empty() {
                    "running"
                } else if live.is_none() || instances.iter().any(|instance| instance.root.is_none())
                {
                    "unknown"
                } else {
                    "stopped"
                };
                let window_count: usize =
                    matching.iter().map(|instance| instance.windows.len()).sum();
                let registered = config.environments.iter().any(|env| env.id == target.id);
                json!({
                    "id": target.id, "name": target.name,
                    "chromeExePath": target.chrome_exe_path, "userDataDir": target.user_data_dir,
                    "profileCount": self.profile_metadata(root).len(),
                    "windowCount": window_count, "status": status, "registered": registered,
                })
            })
            .collect()
    }

    pub(super) fn estimate_backup(
        &self,
        ids: &[String],
        path: Option<&Path>,
        mode: BackupMode,
    ) -> Reply {
        let config = self.store.lock().unwrap().config()?;
        let scan = self.scan()?;
        let targets = chosen(
            &backup_environment_candidates(&scan, &config.environments, installed_browser()),
            ids,
        )?;
        let mut running = Vec::new();
        let mut bytes = 0u64;
        for env in &targets {
            ensure_bound(env)?;
            let root = platform::resolve_root(data_root(env))?;
            bytes = bytes.saturating_add(size_tree(&root, mode)?);
            if platform::directory_in_use(&root, &scan)? {
                running.push(env.id.clone());
            }
        }
        Ok(
            json!({"bytes":bytes, "availableBytes":path.and_then(available_space), "runningIds":running}),
        )
    }

    pub(super) fn inspect_backup(&self, path: &Path, password: Option<&str>) -> Reply {
        let archive = backup::inspect(path, password)?;
        let config = check_import_config(&archive)?;
        let local = self.store.lock().unwrap().config()?;
        let path_status = |env: &Environment| {
            let root = data_root(env);
            if local.environments.iter().any(|current| {
                current.id != env.id && platform::same_path(data_root(current), root)
            }) {
                "本机同目录已被其他环境登记"
            } else if !root.is_dir() || !Path::new(&env.chrome_exe_path).is_file() {
                "需要重新绑定"
            } else {
                "原目录可用"
            }
        };
        let names: HashMap<_, _> = config
            .environments
            .iter()
            .map(|env| (&env.id, env))
            .collect();
        let environments: Vec<_> = archive.environments.iter().map(|item| {
            let env = names[&item.id];
            json!({"id":item.id, "name":env.name, "bytes":item.total_bytes, "fileCount":item.files.len(),
                "userDataDir":env.user_data_dir, "chromeExePath":env.chrome_exe_path,
                "pathStatus":path_status(env)})
        }).collect();
        let configuration: Vec<_> = config.environments.iter().map(|env| json!({
            "id":env.id, "name":env.name, "userDataDir":env.user_data_dir, "pathStatus":path_status(env),
        })).collect();
        Ok(
            json!({"kind":archive.kind, "createdAt":archive.created_at, "version":archive.version,
            "encrypted":archive.encrypted, "environments":environments, "configCount":config.environments.len(),
            "groupCount":config.groups.len(), "configuration":configuration, "groups": config.groups}),
        )
    }

    pub(super) fn export_backup(
        self: &Arc<Self>,
        path: PathBuf,
        password: Option<String>,
        ids: Option<Vec<String>>,
        mode: BackupMode,
        close_running: bool,
        reopen: bool,
    ) -> Reply {
        let config = self.store.lock().unwrap().config()?;
        let targets = match ids {
            Some(ids) => {
                let live = self.live.read().unwrap();
                let candidates = backup_environment_candidates(
                    live.as_deref().unwrap_or_default(),
                    &config.environments,
                    installed_browser(),
                );
                chosen(&candidates, &ids)?
            }
            None => Vec::new(),
        };
        if !targets.is_empty() && password.as_deref().is_none_or(str::is_empty) {
            return Err("Chrome 数据备份需要设置密码".into());
        }
        if !local_path(&path)
            || path.exists()
            || path
                .extension()
                .is_none_or(|ext| !ext.eq_ignore_ascii_case("zip"))
        {
            return Err("请选择尚未存在的本地 ZIP 文件作为导出目标".into());
        }
        let mut sources = Vec::new();
        for env in &targets {
            ensure_bound(env)?;
            let root = platform::resolve_root(data_root(env))?;
            let parent = path.parent().ok_or("找不到备份文件的父目录")?;
            let destination_parent = platform::resolve_root(parent)?;
            if destination_parent
                .ancestors()
                .any(|ancestor| platform::same_path(ancestor, &root))
            {
                return Err("备份 ZIP 必须存到 Chrome 数据目录之外".into());
            }
            sources.push(Source {
                id: env.id.clone(),
                root: data_root(env).to_owned(),
            });
        }
        let label = match (sources.is_empty(), mode) {
            (true, _) => "导出管理配置 ZIP",
            (false, BackupMode::Full) => "备份完整 Chrome 数据",
            (false, BackupMode::Compact) => "备份精简 Chrome 数据",
        };
        self.start_job(
            label,
            vec![("archive".into(), label.into())],
            move |core, job| {
                job.run_items(1, |index| {
                    let mut closed = Vec::<Environment>::new();
                    let result = (|| {
                        let scan = if sources.is_empty() {
                            Vec::new()
                        } else {
                            core.scan()?
                        };
                        let mut running = Vec::new();
                        for env in &targets {
                            if platform::directory_in_use(data_root(env), &scan)? {
                                running.push(env);
                            }
                        }
                        if !running.is_empty() {
                            if !close_running {
                                return Err(
                                    "有选中的 Chrome 正在运行。请先退出或确认允许正常关闭".into()
                                );
                            }
                            core.capture("备份前工作区", "beforeBackup", true)?;
                        }
                        for env in running {
                            job.check_cancelled()?;
                            job.update(index, "running", Some(format!("正在关闭 {}", env.name)));
                            core.close(env, false)?;
                            closed.push(env.clone());
                        }
                        let config = with_backup_environments(
                            core.store.lock().unwrap().config()?,
                            &targets,
                        );
                        let config =
                            serde_json::to_value(config).map_err(|error| error.to_string())?;
                        let check_live = || {
                            job.check_cancelled()?;
                            if !sources.is_empty() {
                                let live = core.scan()?;
                                for source in &sources {
                                    if platform::directory_in_use(&source.root, &live)? {
                                        return Err(
                                            "备份时检测到目标 Chrome 重新打开，已停止归档".into()
                                        );
                                    }
                                }
                            }
                            Ok(())
                        };
                        let mut next_scan = Instant::now();
                        let mut guard = || {
                            job.check_cancelled()?;
                            if Instant::now() >= next_scan {
                                check_live()?;
                                next_scan = Instant::now() + Duration::from_millis(450);
                            }
                            Ok(())
                        };
                        let mut before_publish = check_live;
                        let mut display = Instant::now();
                        let mut last_phase = None;
                        let mut progress = |progress: ExportProgress| {
                            if last_phase != Some(progress.phase)
                                || display.elapsed() >= Duration::from_millis(250)
                            {
                                job.update_progress(index, progress);
                                last_phase = Some(progress.phase);
                                display = Instant::now();
                            }
                        };
                        backup::export_with_mode_and_progress(
                            &path,
                            password.as_deref(),
                            &config,
                            &sources,
                            mode,
                            &mut guard,
                            &mut progress,
                            &mut before_publish,
                        )?;
                        let size = fs::metadata(&path)
                            .ok()
                            .map(|meta| format!("（{} 字节）", meta.len()))
                            .unwrap_or_default();
                        Ok::<_, String>(format!("已保存 {}{size}", path.display()))
                    })();
                    let failures: Vec<_> = if reopen {
                        closed
                            .iter()
                            .filter_map(|env| {
                                core.launch(env, true).err().map(|_| env.name.clone())
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    match result {
                        Ok(message) if !failures.is_empty() => Ok(format!(
                            "{message}。这些环境未能重新打开：{}",
                            failures.join("、")
                        )),
                        other => other,
                    }
                });
            },
        )
    }

    pub(super) fn restore_backup(
        self: &Arc<Self>,
        path: PathBuf,
        password: Option<String>,
        import_config: bool,
        destinations: Vec<Destination>,
    ) -> Reply {
        if !import_config && destinations.is_empty() {
            return Err("请选择要恢复的管理配置或 Chrome 数据".into());
        }
        let mut ids = HashSet::new();
        for entry in &destinations {
            if !local_path(&entry.path) || entry.path.exists() || !ids.insert(&entry.id) {
                return Err("请为每个选中的环境指定尚未存在的新本地目录".into());
            }
        }
        let previous = self.store.lock().unwrap().config()?;
        self.start_job("从 ZIP 恢复", vec![("restore".into(), "ZIP 恢复".into())], move |core, job| {
            job.run_items(1, |index| {
                let mut planned = HashMap::<String, PathBuf>::new();
                if !destinations.is_empty() {
                    let live = core.scan()?;
                    for entry in &destinations {
                        let normalized = check_destination(&entry.path, &previous, &live)?;
                        if planned.values().any(|existing| intersects(&normalized, existing)) {
                            return Err("多个恢复目标指向相同或上下级目录".into());
                        }
                        planned.insert(entry.id.clone(), normalized);
                    }
                }
                job.update(index, "running", Some("正在验证备份和密码".into()));
                let mut guard = || job.check_cancelled();
                let mut zip = backup::open_verified(&path, password.as_deref(), &mut guard)?;
                let source_config = check_import_config(zip.manifest())?;
                let available: HashMap<_, _> = zip.manifest().environments.iter().map(|env| (env.id.clone(), env.total_bytes)).collect();
                if destinations.iter().any(|entry| !available.contains_key(&entry.id)) {
                    return Err("所选环境的数据没有包含在该备份中".into());
                }
                let provisional = restore_config(&previous, &source_config, &planned, import_config);
                core.store.lock().unwrap().validate_import(&provisional)
                    .map_err(|error| format!("配置冲突，尚未写入恢复目录：{error}"))?;
                let mut restored = HashMap::new();
                for entry in &destinations {
                    job.check_cancelled()?;
                    let root = &entry.path;
                    if available_space(root).is_some_and(|free| free < available[&entry.id]) {
                        return Err(format!("目标磁盘可用空间不足：{}", root.display()));
                    }
                    core.store.lock().unwrap().set_pending_restore(Some(&json!({
                        "environmentId":entry.id, "path":root, "restored":restored,
                    })))?;
                    let name = source_config.environments.iter().find(|env| env.id == entry.id)
                        .map_or(entry.id.as_str(), |env| env.name.as_str());
                    job.update(index, "running", Some(format!("正在还原 {name}")));
                    let mut guard = || job.check_cancelled();
                    let mut display = Instant::now();
                    let mut progress = |bytes| {
                        if display.elapsed() >= Duration::from_millis(350) {
                            job.update(index, "running", Some(format!("正在还原 {name}，已处理 {} MiB", bytes / 1_048_576u64)));
                            display = Instant::now();
                        }
                    };
                    let mut staging = |temporary: &Path| core.store.lock().unwrap().set_pending_restore(Some(&json!({
                        "environmentId":entry.id, "path":root, "stagingPath":temporary, "restored":restored,
                    })));
                    let mut before_publish = || {
                        job.check_cancelled()?;
                        check_destination(root, &previous, &core.scan()?)?;
                        Ok(())
                    };
                    if let Err(error) = zip.restore(
                        password.as_deref(), &entry.id, root, &mut guard, &mut progress, &mut staging, &mut before_publish)
                    {
                        if restored.is_empty() { core.store.lock().unwrap().set_pending_restore(None)?; }
                        return Err(format!("恢复 {name} 失败：{error}"));
                    }
                    restored.insert(entry.id.clone(), platform::resolve_root(root)?);
                    core.store.lock().unwrap().set_pending_restore(Some(&json!({"restored":restored})))?;
                }
                let config = restore_config(&previous, &source_config, &restored, import_config);
                let mut store = core.store.lock().unwrap();
                if let Err(error) = store.commit_config(&config, !destinations.is_empty()) {
                    return Err(format!("配置导入失败，已还原的新目录可手动重新绑定：{error}"));
                }
                Ok(format!("恢复完成，已写入 {} 个 Chrome 数据目录", restored.len()))
            });
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{AccountRecord, Group, Store, account_id};

    #[test]
    fn full_backup_of_unregistered_default_root_has_profile_payload_and_manifest_binding() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("User Data");
        fs::create_dir_all(root.join("Default")).unwrap();
        fs::write(
            root.join("Local State"),
            br#"{"profile":{"info_cache":{"Default":{"name":"Fixture"}}}}"#,
        )
        .unwrap();
        fs::write(root.join("Default").join("Preferences"), b"browser fixture").unwrap();
        let exe = temp.path().join("chrome.exe");
        fs::write(&exe, b"fixture").unwrap();
        let candidates = backup_environment_candidates(&[], &[], Some((exe, root.clone())));
        assert_eq!(candidates.len(), 1);
        let target = candidates[0].clone();
        let config = with_backup_environments(Config::default(), &candidates);
        let zip = temp.path().join("full.zip");
        backup::export(
            &zip,
            Some("fixture-passphrase"),
            &serde_json::to_value(config).unwrap(),
            &[Source {
                id: target.id.clone(),
                root,
            }],
            &mut || Ok(()),
        )
        .unwrap();
        let manifest = backup::inspect(&zip, Some("fixture-passphrase")).unwrap();
        assert_eq!(manifest.kind, backup::BackupKind::Full);
        assert!(
            manifest.environments[0]
                .files
                .iter()
                .any(|file| file.path == "Default/Preferences")
        );
        assert!(
            manifest.environments[0]
                .files
                .iter()
                .any(|file| file.path == "Local State")
        );
        let recovered = check_import_config(&manifest).unwrap();
        assert_eq!(recovered.environments[0].id, target.id);
        let destination = temp.path().join("Restored User Data");
        backup::restore(
            &zip,
            Some("fixture-passphrase"),
            &target.id,
            &destination,
            &mut || Ok(()),
        )
        .unwrap();
        assert_eq!(
            fs::read(destination.join("Default").join("Preferences")).unwrap(),
            b"browser fixture"
        );
    }

    fn account(root: &str, profile: &str, group: Option<&str>, archived: bool) -> AccountRecord {
        AccountRecord {
            id: account_id(Path::new(root), profile),
            user_data_dir: root.into(),
            profile_directory: profile.into(),
            group_id: group.map(str::to_owned),
            archived,
            last_opened_at: Some(1_800_000_000_000),
            sort_order: Some(4),
        }
    }

    fn environment(id: &str, root: &str) -> Environment {
        Environment {
            id: id.into(),
            name: id.into(),
            user_data_dir: root.into(),
            chrome_exe_path: r"C:\ChromeDeskFixture\chrome.exe".into(),
            ..Environment::default()
        }
    }

    fn group(id: &str) -> Group {
        Group {
            id: id.into(),
            name: id.into(),
            color: "#2255ff".into(),
        }
    }

    #[test]
    fn restore_rebinds_account_ids_and_keeps_old_local_archive_markers() {
        let original = r"C:\ChromeDeskFixture\original";
        let source_root = r"D:\ChromeDeskFixture\backup";
        let restored = r"C:\ChromeDeskFixture\restored";
        let previous = Config {
            environments: vec![environment("selected", original)],
            accounts: vec![
                account(original, "Default", None, true),
                account(original, "Profile 2", None, true),
            ],
            ..Config::default()
        };
        let source = Config {
            environments: vec![environment("selected", source_root)],
            accounts: vec![account(source_root, "Default", None, false)],
            ..Config::default()
        };
        let mapped = HashMap::from([("selected".into(), PathBuf::from(restored))]);
        let mut store = Store::at(":memory:").unwrap();
        store.commit_config(&previous, false).unwrap();
        let plan = restore_config(&previous, &source, &mapped, true);
        store.commit_config(&plan, false).unwrap();

        let config = store.config().unwrap();
        assert_eq!(config.environments[0].user_data_dir, restored);
        for root in [original, restored] {
            for profile in ["Default", "Profile 2"] {
                let expected = account_id(Path::new(root), profile);
                let account = config
                    .accounts
                    .iter()
                    .find(|record| record.id == expected)
                    .unwrap();
                assert_eq!(account.user_data_dir, root);
                assert!(account.archived);
            }
        }
    }

    #[test]
    fn data_only_restore_merges_selected_accounts_with_local_groups() {
        let previous_root = r"C:\ChromeDeskFixture\original";
        let source_root = r"D:\ChromeDeskFixture\selected";
        let unselected = r"D:\ChromeDeskFixture\unselected";
        let independent = r"C:\ChromeDeskFixture\independent";
        let target = r"C:\ChromeDeskFixture\restored";
        let previous = Config {
            environments: vec![environment("selected", previous_root)],
            groups: vec![group("local"), group("shared")],
            accounts: vec![
                account(previous_root, "Default", Some("local"), false),
                account(independent, "Default", Some("shared"), true),
            ],
            ..Config::default()
        };
        let source = Config {
            environments: vec![
                environment("selected", source_root),
                environment("other", unselected),
            ],
            groups: vec![group("archive"), group("shared")],
            accounts: vec![
                account(source_root, "Default", Some("archive"), true),
                account(source_root, "Profile 2", Some("archive"), false),
                account(source_root, "Profile 3", Some("shared"), false),
                account(unselected, "Default", Some("shared"), false),
            ],
            ..Config::default()
        };
        let mapped = HashMap::from([("selected".into(), PathBuf::from(target))]);
        let plan = restore_config(&previous, &source, &mapped, false);
        let lookup = |root: &str, profile: &str| {
            let key = account_id(Path::new(root), profile);
            plan.accounts.iter().find(|record| record.id == key)
        };
        let default = lookup(target, "Default").unwrap();
        assert!(default.archived);
        assert_eq!(default.group_id.as_deref(), Some("local"));
        assert_eq!(default.last_opened_at, Some(1_800_000_000_000));
        assert_eq!(default.sort_order, Some(4));
        assert_eq!(lookup(target, "Profile 2").unwrap().group_id, None);
        assert_eq!(
            lookup(target, "Profile 3").unwrap().group_id.as_deref(),
            Some("shared")
        );
        assert!(lookup(unselected, "Default").is_none());
        assert!(lookup(independent, "Default").unwrap().archived);
    }

    #[test]
    fn configuration_restore_normalizes_an_existing_independent_account_root() {
        let fixture = tempfile::tempdir().unwrap();
        let child = fixture.path().join("child");
        fs::create_dir(&child).unwrap();
        let alias = child.join("..");
        let source = Config {
            accounts: vec![account(&alias.to_string_lossy(), "Default", None, true)],
            ..Config::default()
        };
        let plan = restore_config(&Config::default(), &source, &HashMap::new(), true);
        let account = &plan.accounts[0];
        let root = platform::resolve_root(fixture.path()).unwrap();
        assert_eq!(Path::new(&account.user_data_dir), root);
        assert_eq!(account.id, account_id(&root, "Default"));
        assert!(account.archived);
    }
}
