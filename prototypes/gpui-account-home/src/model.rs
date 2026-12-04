use multichrome::AccountPreview;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

#[derive(Clone)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub email: String,
    pub group: String,
    pub profile: String,
    pub environment: String,
    pub running: bool,
    pub archived: bool,
}

const UNGROUPED: &str = "未分组";

#[derive(Clone)]
pub struct Accounts {
    pub rows: Vec<Account>,
    pub is_fixture: bool,
    backend: Option<AccountPreview>,
}

fn root_key(root: &str) -> String {
    root.trim_end_matches(['/', '\\'])
        .replace('/', "\\")
        .to_lowercase()
}

fn fixture(count: usize) -> Vec<Account> {
    const GROUPS: [&str; 4] = [UNGROUPED, "工作", "个人", "测试"];
    (1..=count)
        .map(|index| Account {
            id: format!("fixture-{index:04}"),
            name: format!("账号 {index:04}"),
            email: format!("account{index:04}@example.test"),
            group: GROUPS[index % GROUPS.len()].into(),
            profile: format!("Profile {index}"),
            environment: format!("环境 {:02}", (index - 1) % 12 + 1),
            running: index % 3 == 0,
            archived: index % 17 == 0,
        })
        .collect()
}

impl Accounts {
    pub fn load(count: Option<usize>) -> Result<Self, String> {
        if let Some(count) = count {
            return Ok(Self {
                rows: fixture(count),
                is_fixture: true,
                backend: None,
            });
        }

        let backend = AccountPreview::load()?;
        let state = backend.state()?;
        let groups: HashMap<_, _> = state["groups"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|group| Some((group["id"].as_str()?, group["name"].as_str()?)))
            .collect();
        let environments: HashMap<_, _> = state["environments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|env| {
                Some((
                    root_key(env["userDataDir"].as_str()?),
                    env["name"].as_str()?,
                ))
            })
            .collect();
        let running: HashSet<_> = state["runningRoots"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|root| root.as_str().map(root_key))
            .collect();
        let rows = state["accounts"]
            .as_array()
            .ok_or("账号清单格式无效")?
            .iter()
            .map(|account| {
                let id = account["id"].as_str().ok_or("账号缺少标识")?;
                let root = account["userDataDir"].as_str().unwrap_or_default();
                let key = root_key(root);
                let profile = account["profileDirectory"].as_str().unwrap_or_default();
                let name = account["name"].as_str().unwrap_or(profile);
                let group = account["groupId"]
                    .as_str()
                    .and_then(|id| groups.get(id).copied())
                    .unwrap_or(UNGROUPED);
                let environment = environments.get(&key).copied().unwrap_or_else(|| {
                    Path::new(root)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("Chrome")
                });
                Ok(Account {
                    id: id.into(),
                    name: name.into(),
                    email: account["email"].as_str().unwrap_or_default().into(),
                    group: group.into(),
                    profile: profile.into(),
                    environment: environment.into(),
                    running: running.contains(&key),
                    archived: account["archived"].as_bool().unwrap_or(false),
                })
            })
            .collect::<Result<_, String>>()?;

        Ok(Self {
            rows,
            is_fixture: false,
            backend: Some(backend),
        })
    }

    pub fn open(&self, ids: &[String]) -> Result<String, String> {
        let distinct: HashSet<_> = ids.iter().collect();
        if distinct.is_empty() {
            return Err("请先选择账号".into());
        }
        if let Some(backend) = &self.backend {
            backend.open(ids)?;
            return Ok(format!("已提交 {} 个账号的打开请求", distinct.len()));
        }
        for id in &distinct {
            let account = self
                .rows
                .iter()
                .find(|row| &row.id == *id)
                .ok_or("选中账号不存在")?;
            if account.archived {
                return Err("选中项包含已归档账号".into());
            }
        }
        Ok(format!("已模拟打开 {} 个账号", distinct.len()))
    }
}
