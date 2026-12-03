use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::Path,
};

pub(crate) const UNGROUPED: &str = "未分组";
pub(crate) const NO_DOMAIN: &str = "__missing";

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Account {
    pub id: String,
    pub name: String,
    pub email: String,
    pub domain: String,
    pub group_id: Option<String>,
    pub group: String,
    pub profile: String,
    pub environment: String,
    pub running: bool,
    pub archived: bool,
    pub available: bool,
    pub last_opened: Option<i64>,
    pub sort_order: Option<i64>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Group {
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Accounts {
    pub rows: Vec<Account>,
    pub groups: Vec<Group>,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) enum Scope {
    #[default]
    All,
    Ungrouped,
    Archived,
    Group(String),
}

#[derive(Clone, Default)]
pub(crate) struct Filters {
    pub query: String,
    pub name: String,
    pub email: String,
    pub domain: String,
    pub group: String,
    pub archive: String,
    pub history: String,
}

impl Filters {
    pub fn matches(&self, scope: &Scope, row: &Account, now: i64, today: i64) -> bool {
        let archive = if *scope == Scope::Archived {
            "archived"
        } else {
            &self.archive
        };
        if archive != "both" && row.archived != (archive == "archived") {
            return false;
        }
        let group_matches = match scope {
            Scope::Ungrouped => row.group_id.is_none(),
            Scope::Group(id) => row.group_id.as_deref() == Some(id),
            _ if self.group == "__ungrouped" => row.group_id.is_none(),
            _ if !self.group.is_empty() => row.group_id.as_deref() == Some(&self.group),
            _ => true,
        };
        let domain_matches = match self.domain.as_str() {
            "" => true,
            NO_DOMAIN => row.domain.is_empty(),
            wanted => row.domain == wanted,
        };
        let history_matches = match self.history.as_str() {
            "never" => row.last_opened.is_none(),
            "today" => row.last_opened.is_some_and(|opened| opened >= today),
            "week" => row
                .last_opened
                .is_some_and(|opened| opened >= now - 7 * 86400),
            "month" => row
                .last_opened
                .is_some_and(|opened| opened >= now - 30 * 86400),
            _ => true,
        };
        let contains =
            |text: &str, query: &str| query.is_empty() || text.to_lowercase().contains(query);
        group_matches
            && domain_matches
            && history_matches
            && contains(&row.name, &self.name)
            && contains(&row.email, &self.email)
            && (self.query.is_empty()
                || [&row.name, &row.email, &row.profile, &row.group]
                    .iter()
                    .any(|text| contains(text, &self.query)))
    }
}

fn email_domain(email: &str) -> String {
    match email.trim().split_once('@') {
        Some((local, domain))
            if !local.is_empty() && !domain.is_empty() && !domain.contains('@') =>
        {
            domain.to_lowercase()
        }
        _ => String::new(),
    }
}

fn root_key(root: &str) -> String {
    let key = root
        .trim_end_matches(['/', '\\'])
        .replace('/', "\\")
        .to_lowercase();
    if let Some(unc) = key.strip_prefix(r"\\?\unc\") {
        return format!(r"\\{unc}");
    }
    key.strip_prefix(r"\\?\").unwrap_or(&key).to_owned()
}

impl Accounts {
    pub fn from_state(state: &Value) -> Result<Self, String> {
        let groups = state["groups"]
            .as_array()
            .ok_or("分组清单格式无效")?
            .iter()
            .map(|item| {
                Ok(Group {
                    id: item["id"].as_str().ok_or("分组缺少标识")?.into(),
                    name: item["name"].as_str().ok_or("分组缺少名称")?.into(),
                    color: item["color"].as_str().unwrap_or("#2563eb").into(),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let group_names: HashMap<_, _> = groups
            .iter()
            .map(|group| (group.id.as_str(), group.name.as_str()))
            .collect();
        let sources = ["environments", "backupTargets"];
        let mut environment_names = HashMap::new();
        let mut running = HashSet::new();
        for value in sources
            .iter()
            .flat_map(|key| state[*key].as_array().into_iter().flatten())
        {
            let Some(root) = value["userDataDir"].as_str() else {
                continue;
            };
            let key = root_key(root);
            if matches!(
                value["status"].as_str(),
                Some("running" | "background" | "starting" | "closing" | "blocked")
            ) {
                running.insert(key.clone());
            }
            if let Some(name) = value["name"].as_str() {
                environment_names.entry(key).or_insert(name);
            }
        }
        let rows = state["accounts"]
            .as_array()
            .ok_or("账号清单格式无效")?
            .iter()
            .map(|account| {
                let id = account["id"].as_str().ok_or("账号缺少标识")?;
                let root = account["userDataDir"].as_str().unwrap_or_default();
                let key = root_key(root);
                let profile = account["profileDirectory"].as_str().unwrap_or_default();
                let email = account["email"].as_str().unwrap_or_default();
                let group_id = account["groupId"].as_str();
                let group = group_id
                    .and_then(|id| group_names.get(id).copied())
                    .unwrap_or(UNGROUPED);
                let environment = environment_names.get(&key).copied().unwrap_or_else(|| {
                    Path::new(root)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("Chrome")
                });
                Ok(Account {
                    id: id.into(),
                    name: account["name"].as_str().unwrap_or(profile).into(),
                    email: email.into(),
                    domain: email_domain(email),
                    group_id: group_id.map(str::to_owned),
                    group: group.into(),
                    profile: profile.into(),
                    environment: environment.into(),
                    running: running.contains(&key),
                    archived: account["archived"].as_bool().unwrap_or(false),
                    available: account["available"].as_bool().unwrap_or(false),
                    last_opened: account["lastOpenedAt"]
                        .as_i64()
                        .map(|seconds| {
                            if seconds >= 100_000_000_000 {
                                seconds / 1000
                            } else {
                                seconds
                            }
                        })
                        .filter(|seconds| *seconds > 0),
                    sort_order: account["sortOrder"].as_i64(),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Self { rows, groups })
    }

    pub fn domains(&self) -> BTreeSet<&str> {
        self.rows
            .iter()
            .filter_map(|row| (!row.domain.is_empty()).then_some(row.domain.as_str()))
            .collect()
    }
}

pub(crate) fn reordered_ids(
    accounts: &Accounts,
    indices: &[usize],
    id: &str,
    direction: isize,
) -> Option<Vec<String>> {
    let source = indices
        .iter()
        .position(|&index| accounts.rows[index].id == id)?;
    let target = source.checked_add_signed(direction)?;
    if target >= indices.len() {
        return None;
    }
    let mut ids = indices
        .iter()
        .map(|&index| accounts.rows[index].id.clone())
        .collect::<Vec<_>>();
    ids.swap(source, target);
    Some(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_use_group_ids_and_exact_email_domains() {
        let state = serde_json::json!({
            "groups": [{"id":"a","name":"工作","color":"#2563eb"}, {"id":"b","name":"工作","color":"#2563eb"}],
            "environments": [],
            "accounts": [
                {"id":"one","name":"One","groupId":"a","email":"one@Example.test","profileDirectory":"Default","available":true},
                {"id":"two","name":"Two","groupId":"b","email":"two@example.test","profileDirectory":"Profile 1"},
                {"id":"three","name":"Three","groupId":"a","email":"three@other.example.test","profileDirectory":"Profile 2"},
                {"id":"four","name":"Four","groupId":"a","email":"four@example.test","archived":true,"profileDirectory":"Profile 3"}
            ]
        });
        let accounts = Accounts::from_state(&state).unwrap();
        let filters = Filters {
            domain: "example.test".into(),
            ..Filters::default()
        };
        let scope = Scope::Group("a".into());
        let found = accounts
            .rows
            .iter()
            .filter(|row| filters.matches(&scope, row, 0, 0))
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(found, ["one"]);
        assert!(accounts.rows[0].available);
    }

    #[test]
    fn reordering_moves_only_the_requested_item_in_the_visible_sequence() {
        let three = Account {
            id: "three".into(),
            ..Account::default()
        };
        let one = Account {
            id: "one".into(),
            ..Account::default()
        };
        let two = Account {
            id: "two".into(),
            ..Account::default()
        };
        let accounts = Accounts {
            rows: vec![three, one, two],
            ..Accounts::default()
        };
        assert_eq!(
            reordered_ids(&accounts, &[1, 2, 0], "two", -1),
            Some(vec!["two".into(), "one".into(), "three".into()])
        );
        assert_eq!(reordered_ids(&accounts, &[1, 2, 0], "one", -1), None);
        assert_eq!(reordered_ids(&accounts, &[1, 2, 0], "missing", 1), None);
    }
}
