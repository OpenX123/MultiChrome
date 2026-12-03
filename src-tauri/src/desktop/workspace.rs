use super::{Core, Reply, chosen, confirmed, data_root, ensure_bound, job_targets};
use crate::{
    platform,
    store::{self, Snapshot},
};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};

impl Core {
    #[cfg(any(feature = "desktop", feature = "native-ui"))]
    pub(super) fn start_refresh(self: &Arc<Self>, restore_on_start: bool) {
        let core = Arc::clone(self);
        std::thread::spawn(move || {
            let _ = core.scan();
            let restore = restore_on_start
                .then(|| core.store.lock().unwrap().config().ok())
                .flatten()
                .and_then(|config| {
                    config
                        .settings
                        .restore_on_start
                        .then(|| config.snapshots.first().map(|snapshot| snapshot.id.clone()))
                        .flatten()
                });
            if let Some(id) = restore {
                let _guard = core.gate.lock().unwrap();
                if !core.busy() {
                    let _ = core.restore_snapshot(&id);
                }
            }
            let mut checkpoint = Instant::now();
            loop {
                std::thread::sleep(Duration::from_secs(3));
                let _ = core.scan();
                if checkpoint.elapsed() >= Duration::from_secs(30) {
                    if let Ok(_guard) = core.gate.try_lock() {
                        if !core.busy() {
                            let _ = core.capture("自动工作区", "auto", false);
                            checkpoint = Instant::now();
                        }
                    }
                }
            }
        });
    }

    pub(super) fn capture(&self, name: &str, kind: &str, fresh: bool) -> Result<Snapshot, String> {
        let config = self.store.lock().unwrap().config()?;
        let scan = if fresh {
            self.scan()?
        } else {
            self.live.read().unwrap().clone()?
        };
        let mut layouts = BTreeMap::new();
        let mut pages = BTreeMap::new();
        for environment in config
            .environments
            .iter()
            .filter(|environment| !environment.binding_required)
        {
            if let Some(instance) = confirmed(&scan, data_root(environment))? {
                let mut windows = instance.windows.clone();
                for window in &mut windows {
                    window.handle.clear();
                }
                layouts.insert(environment.id.clone(), json!(windows));
                if kind != "auto"
                    && let Ok(targets) = platform::page_targets(instance)
                {
                    pages.insert(environment.id.clone(), targets);
                }
            }
        }
        if layouts.is_empty() && kind == "auto" {
            return Err("没有可保存的运行环境".into());
        }
        let time = store::now();
        let snapshot = Snapshot {
            id: uuid::Uuid::new_v4().to_string(),
            name: if name.trim().is_empty() {
                "工作区快照".into()
            } else {
                name.trim().into()
            },
            created_at: time,
            kind: kind.to_owned(),
            layouts,
            pages,
        };
        if !snapshot.layouts.is_empty() || kind == "manual" {
            self.store.lock().unwrap().put_snapshot(&snapshot)?;
        }
        Ok(snapshot)
    }

    pub(super) fn restore_snapshot(self: &Arc<Self>, id: &str) -> Reply {
        let config = self.store.lock().unwrap().config()?;
        let snapshot = config
            .snapshots
            .iter()
            .find(|snapshot| snapshot.id == id)
            .cloned()
            .ok_or("该工作区快照不存在")?;
        if snapshot.layouts.is_empty() {
            return Err("快照中没有运行环境".into());
        }
        let ids: Vec<String> = snapshot.layouts.keys().cloned().collect();
        let targets: Vec<_> = ids
            .iter()
            .map(|id| {
                let text = config
                    .environments
                    .iter()
                    .find(|item| item.id == *id)
                    .map_or("待重新登记的环境", |item| item.name.as_str());
                (id.clone(), text.to_owned())
            })
            .collect();
        self.start_job("恢复工作区", targets, move |core, job| {
            job.run_items(config.settings.concurrency, |index| {
                let id = &ids[index];
                let env = config
                    .environments
                    .iter()
                    .find(|env| env.id == *id)
                    .ok_or("快照引用的环境已移除")?;
                let path = data_root(env);
                let mut instance = core.launch(env, true)?;
                let windows: Vec<platform::Window> =
                    serde_json::from_value(snapshot.layouts[id].clone())
                        .map_err(|_| "快照中的窗口布局无法读取")?;
                let deadline = Instant::now() + Duration::from_secs(9);
                while instance.windows.len() < windows.len() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(450));
                    let scan = core.scan()?;
                    instance = confirmed(&scan, path)?
                        .cloned()
                        .ok_or("恢复时浏览器已退出")?;
                }
                if !windows.is_empty() {
                    platform::restore_windows(&instance, &windows)?;
                }
                if let Some(expected) = snapshot.pages.get(id) {
                    let current = platform::page_targets(&instance)
                        .map_err(|_| "Chrome 已启动，暂无法核验原页面")?;
                    let current: BTreeSet<_> = current.into_iter().collect();
                    let missing = expected
                        .iter()
                        .filter(|target| !current.contains(*target))
                        .count();
                    if missing > 0 {
                        return Err(format!("已关联浏览器，仍有 {missing} 个页面待恢复"));
                    }
                    return Ok("已关联浏览器并核验可识别页面".into());
                }
                Ok("已关联浏览器，网页恢复由 Chrome 处理".into())
            });
        })
    }

    pub(super) fn arrange(
        self: &Arc<Self>,
        ids: Vec<String>,
        rows: u32,
        columns: u32,
        monitor: Option<String>,
    ) -> Reply {
        if !(1..=12).contains(&rows) || !(1..=12).contains(&columns) {
            return Err("行列数须介于 1 和 12 之间".into());
        }
        let config = self.store.lock().unwrap().config()?;
        let targets = chosen(&config.environments, &ids)?;
        self.start_job("排列窗口", job_targets(&targets), move |core, job| {
            let plan = core.scan().and_then(|scan| {
                let mut found = Vec::new();
                let states = targets
                    .iter()
                    .map(|env| {
                        ensure_bound(env)?;
                        Ok(match confirmed(&scan, data_root(env))? {
                            Some(instance) if !instance.windows.is_empty() => {
                                found.push(instance.clone());
                                Some(instance.windows.len())
                            }
                            _ => None,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                if found.is_empty() {
                    return Err("选中的环境没有可排列窗口".into());
                }
                job.check_cancelled()?;
                platform::arrange(&found, rows, columns, monitor.as_deref())?;
                Ok(states)
            });
            for index in 0..targets.len() {
                match &plan {
                    Ok(counts) => {
                        if let Some(count) = counts[index] {
                            job.update(index, "done", Some(format!("已排列 {count} 个窗口")));
                        } else {
                            job.update(index, "failed", Some("环境没有可排列的窗口".into()));
                        }
                    }
                    Err(error) => {
                        let state = if error == "操作已取消" {
                            "cancelled"
                        } else {
                            "failed"
                        };
                        job.update(index, state, Some(error.clone()));
                    }
                }
            }
        })
    }
}
