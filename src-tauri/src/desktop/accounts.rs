use super::{
    Core, Instance, Reply, browser_roots, installed_browser, platform, profiles,
    request::AccountAction,
};
use crate::store::{self, AccountRecord, Config};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AccountView {
    #[serde(flatten)]
    record: AccountRecord,
    name: String,
    email: Option<String>,
    available: bool,
    #[serde(skip)]
    exe: Option<PathBuf>,
}

fn new_record(root: &Path, directory: &str) -> AccountRecord {
    AccountRecord {
        id: store::account_id(root, directory),
        user_data_dir: root.to_string_lossy().into_owned(),
        profile_directory: directory.to_owned(),
        group_id: None,
        archived: false,
        last_opened_at: None,
        sort_order: None,
    }
}

fn select_accounts(accounts: &[AccountView], ids: &[String]) -> Result<Vec<usize>, String> {
    let mut seen = HashSet::new();
    if ids.is_empty() {
        return Err("请先选择账号".into());
    }
    ids.iter()
        .filter(|id| seen.insert(id.as_str()))
        .map(|id| {
            accounts
                .iter()
                .position(|item| item.record.id == *id)
                .ok_or_else(|| "有账号已不在列表中，请刷新后重试".into())
        })
        .collect()
}

impl Core {
    pub(super) fn accounts(&self, config: &Config, live: &[Instance]) -> Vec<AccountView> {
        let mut accounts: BTreeMap<_, _> = config
            .accounts
            .iter()
            .cloned()
            .map(|record| {
                (
                    record.id.clone(),
                    AccountView {
                        name: record.profile_directory.clone(),
                        record,
                        email: None,
                        available: false,
                        exe: None,
                    },
                )
            })
            .collect();
        for (exe, root) in browser_roots(live, &config.environments, installed_browser()) {
            let available = exe.is_file();
            for profile in self.profile_metadata(&root) {
                let Some(directory) = profile["directory"].as_str() else {
                    continue;
                };
                if !root.join(directory).is_dir() {
                    continue;
                }
                let record = new_record(&root, directory);
                let account = accounts
                    .entry(record.id.clone())
                    .or_insert_with(|| AccountView {
                        name: directory.to_owned(),
                        record,
                        email: None,
                        available: false,
                        exe: None,
                    });
                account.name = profile["name"].as_str().unwrap_or(directory).to_owned();
                account.email = profile["email"].as_str().map(str::to_owned);
                account.record.user_data_dir = root.to_string_lossy().into_owned();
                account.record.profile_directory = directory.to_owned();
                account.available = available;
                account.exe = available.then(|| exe.clone());
            }
        }
        accounts.into_values().collect()
    }

    fn account_inventory(&self) -> Result<(Config, Vec<AccountView>), String> {
        let config = self.store.lock().unwrap().config()?;
        let live = self.live.read().unwrap().clone();
        let accounts = self.accounts(&config, live.as_deref().unwrap_or_default());
        Ok((config, accounts))
    }

    fn request_profile_window(&self, exe: &Path, record: &AccountRecord) -> Result<(), String> {
        let root = platform::resolve_root(Path::new(&record.user_data_dir))?;
        let existing = profiles(&root);
        let directory = existing
            .iter()
            .filter_map(|profile| profile["directory"].as_str())
            .find(|directory| store::account_id(&root, directory) == record.id)
            .ok_or("该个人资料已不存在，请重新扫描")?;
        platform::launch(exe, &root, Some(directory), false, false)
    }

    pub(super) fn open_scanned_profile(&self, exe: &Path, root: &Path, directory: &str) -> Reply {
        let root = platform::resolve_root(root)?;
        let mut record = new_record(&root, directory);
        if let Some(saved) = self
            .store
            .lock()
            .unwrap()
            .account_records()?
            .into_iter()
            .find(|item| item.id == record.id)
        {
            record = saved;
            record.user_data_dir = root.to_string_lossy().into_owned();
            record.profile_directory = directory.to_owned();
        }
        if record.archived {
            return Err("该账号已归档，请先在已归档列表中恢复".into());
        }
        self.request_profile_window(exe, &record)?;
        record.last_opened_at = Some(store::now());
        self.store.lock().unwrap().put_accounts(&[record])?;
        Ok(json!({"message":"已请求在 Chrome 中打开个人资料"}))
    }

    pub(super) fn operate_accounts(
        self: &Arc<Self>,
        ids: Vec<String>,
        action: AccountAction,
        group_id: Option<String>,
    ) -> Reply {
        let (config, accounts) = self.account_inventory()?;
        let selected = select_accounts(&accounts, &ids)?;
        if matches!(action, AccountAction::Open) {
            let targets: Vec<_> = selected
                .iter()
                .map(|index| {
                    let account = &accounts[*index];
                    if account.record.archived {
                        return Err("选中项包含已归档账号，请先恢复".to_owned());
                    }
                    let executable = account.exe.clone().ok_or("选中项包含资料不可用的账号")?;
                    Ok((account.record.clone(), executable))
                })
                .collect::<Result<_, String>>()?;
            let labels = selected
                .iter()
                .map(|index| {
                    (
                        accounts[*index].record.id.clone(),
                        accounts[*index].name.clone(),
                    )
                })
                .collect();
            return self.start_job("打开 Chrome 账号", labels, move |core, job| {
                job.run_items(config.settings.concurrency, |index| {
                    let (record, exe) = &targets[index];
                    core.request_profile_window(exe, record)?;
                    let mut record = record.clone();
                    record.last_opened_at = Some(store::now());
                    // Allow Chrome to process a launch before assigning another slot.
                    std::thread::sleep(Duration::from_millis(750));
                    core.store.lock().unwrap().put_accounts(&[record])?;
                    Ok("已向 Chrome 发送打开请求".into())
                });
            });
        }
        let changes: Vec<_> = selected
            .into_iter()
            .map(|index| {
                let mut account = accounts[index].record.clone();
                match action {
                    AccountAction::Archive => account.archived = true,
                    AccountAction::Restore => account.archived = false,
                    AccountAction::Move => account.group_id = group_id.clone(),
                    AccountAction::Open => unreachable!(),
                }
                account
            })
            .collect();
        self.store.lock().unwrap().put_accounts(&changes)?;
        Ok(Value::Null)
    }

    pub(super) fn reorder_accounts(&self, ids: Vec<String>) -> Reply {
        let (_, mut accounts) = self.account_inventory()?;
        let selected = select_accounts(&accounts, &ids)?;
        let selected: Vec<_> = selected
            .iter()
            .map(|index| accounts[*index].record.clone())
            .collect();
        let subset: HashSet<_> = selected.iter().map(|item| item.id.clone()).collect();
        accounts.sort_by(|left, right| {
            left.record
                .sort_order
                .unwrap_or(i64::MAX)
                .cmp(&right.record.sort_order.unwrap_or(i64::MAX))
                .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
                .then_with(|| left.record.id.cmp(&right.record.id))
        });
        let mut order = selected.into_iter();
        let changes: Vec<_> = accounts
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                let mut record = item.record;
                if subset.contains(&record.id) {
                    record = order.next().expect("每个选中账号只占一个排序位置");
                }
                record.sort_order = Some(index as i64);
                record
            })
            .collect();
        self.store.lock().unwrap().put_accounts(&changes)?;
        Ok(Value::Null)
    }
}
