use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    cmp::{Ordering, Reverse},
    collections::{BTreeSet, HashMap, HashSet},
};

pub(crate) const UNGROUPED: &str = "未分组";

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
    pub data_dir: String,
    pub environment_status: EnvironmentStatus,
    pub archived: bool,
    pub available: bool,
    pub last_opened: Option<i64>,
    pub sort_order: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum EnvironmentStatus {
    Running,
    Background,
    Starting,
    Closing,
    Blocked,
    Failed,
    Stopped,
    #[default]
    Unknown,
}

impl EnvironmentStatus {
    pub const ALL: [Self; 8] = [
        Self::Running,
        Self::Background,
        Self::Starting,
        Self::Closing,
        Self::Blocked,
        Self::Failed,
        Self::Stopped,
        Self::Unknown,
    ];

    fn from_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|status| status.key() == key)
            .unwrap_or_default()
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Background => "background",
            Self::Starting => "starting",
            Self::Closing => "closing",
            Self::Blocked => "blocked",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
            Self::Unknown => "unknown",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "运行中",
            Self::Background => "后台运行",
            Self::Starting => "启动中",
            Self::Closing => "关闭中",
            Self::Blocked => "关闭受阻",
            Self::Failed => "操作失败",
            Self::Stopped => "已停止",
            Self::Unknown => "未知",
        }
    }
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

pub(crate) struct AccountSearch(Vec<String>);

impl AccountSearch {
    pub fn new(query: &str) -> Self {
        Self(
            fold_text(query)
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
        )
    }

    pub fn matches(&self, row: &Account) -> bool {
        if self.0.is_empty() {
            return true;
        }
        let searchable = [
            &row.name,
            &row.email,
            &row.profile,
            &row.group,
            &row.environment,
        ]
        .map(|field| fold_text(field));
        self.0.iter().all(|term| {
            if term.bytes().all(|byte| byte.is_ascii_digit()) {
                searchable.iter().any(|field| {
                    field
                        .split(|ch: char| !ch.is_ascii_digit())
                        .any(|number| number == term)
                })
            } else {
                searchable.iter().any(|field| field.contains(term))
            }
        })
    }
}

pub(crate) fn fold_text(text: &str) -> String {
    text.trim()
        .chars()
        .map(|ch| match ch {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(u32::from(ch) - 0xfee0).unwrap(),
            '\u{3000}' => ' ',
            _ => ch,
        })
        .flat_map(char::to_lowercase)
        .collect()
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

pub(crate) fn root_key(root: &str) -> String {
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
        let mut statuses = HashMap::new();
        let running_roots: HashSet<_> = state["runningRoots"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(root_key)
            .collect();
        for (source, value) in sources.into_iter().flat_map(|source| {
            state[source]
                .as_array()
                .into_iter()
                .flatten()
                .map(move |value| (source, value))
        }) {
            let Some(root) = value["userDataDir"].as_str() else {
                continue;
            };
            let key = root_key(root);
            if let Some(status) = value["status"].as_str() {
                let mut status = EnvironmentStatus::from_key(status);
                if source == "backupTargets"
                    && status == EnvironmentStatus::Running
                    && value["windowCount"].as_u64() == Some(0)
                {
                    status = EnvironmentStatus::Background;
                }
                statuses.entry(key.clone()).or_insert(status);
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
                    root.trim_end_matches(['/', '\\'])
                        .rsplit(['/', '\\'])
                        .next()
                        .filter(|name| !name.is_empty())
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
                    data_dir: root.into(),
                    environment_status: statuses.get(&key).copied().unwrap_or_else(|| {
                        if running_roots.contains(&key) {
                            EnvironmentStatus::Running
                        } else {
                            EnvironmentStatus::Unknown
                        }
                    }),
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

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SortField {
    Name,
    Email,
    Group,
    Domain,
    Profile,
    Environment,
    Status,
    Recent,
    Manual,
}

impl SortField {
    pub const ALL: [Self; 9] = [
        Self::Name,
        Self::Email,
        Self::Group,
        Self::Domain,
        Self::Profile,
        Self::Environment,
        Self::Status,
        Self::Recent,
        Self::Manual,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Email => "email",
            Self::Group => "group",
            Self::Domain => "domain",
            Self::Profile => "profile",
            Self::Environment => "environment",
            Self::Status => "status",
            Self::Recent => "recent",
            Self::Manual => "manual",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "账号名称",
            Self::Email => "邮箱地址",
            Self::Group => "账号分组",
            Self::Domain => "邮箱域名",
            Self::Profile => "Chrome Profile",
            Self::Environment => "所属环境",
            Self::Status => "环境状态",
            Self::Recent => "最近打开",
            Self::Manual => "手动顺序",
        }
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum SortValue {
    Text(NaturalText),
    Number(i64),
    Status(EnvironmentStatus),
}

#[derive(PartialEq, Eq)]
pub(crate) struct NaturalText(String);

impl NaturalText {
    pub fn new(text: &str) -> Self {
        Self(fold_text(text))
    }
}

impl Ord for NaturalText {
    fn cmp(&self, other: &Self) -> Ordering {
        let mut left = self.0.as_bytes();
        let mut right = other.0.as_bytes();
        while let (Some(&a), Some(&b)) = (left.first(), right.first()) {
            if a.is_ascii_digit() && b.is_ascii_digit() {
                let (a, rest_left) = digit_run(left);
                let (b, rest_right) = digit_run(right);
                // Compare the magnitude without converting arbitrarily long numbers to integers.
                let significant = |digits: &[u8]| digits.iter().take_while(|&&b| b == b'0').count();
                let a_significant = &a[significant(a)..];
                let b_significant = &b[significant(b)..];
                let order = a_significant
                    .len()
                    .cmp(&b_significant.len())
                    .then_with(|| a_significant.cmp(b_significant))
                    .then_with(|| a.len().cmp(&b.len()));
                if order != Ordering::Equal {
                    return order;
                }
                left = rest_left;
                right = rest_right;
            } else {
                let order = a.cmp(&b);
                if order != Ordering::Equal {
                    return order;
                }
                left = &left[1..];
                right = &right[1..];
            }
        }
        left.len().cmp(&right.len())
    }
}

impl PartialOrd for NaturalText {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn digit_run(text: &[u8]) -> (&[u8], &[u8]) {
    let end = text
        .iter()
        .position(|byte| !byte.is_ascii_digit())
        .unwrap_or(text.len());
    text.split_at(end)
}

pub(crate) fn sort_account_indices_by(
    accounts: &Accounts,
    indices: &mut [usize],
    rules: &[(SortField, bool)],
) {
    let manual = rules
        .first()
        .is_some_and(|(field, _)| *field == SortField::Manual);
    indices.sort_by_cached_key(|&index| {
        let row = &accounts.rows[index];
        let keys = rules
            .iter()
            .map(|&(field, descending)| {
                let value = sort_value(row, field);
                let missing = value.is_none();
                let directional = if descending && field != SortField::Manual {
                    (None, value.map(Reverse))
                } else {
                    (value, None)
                };
                (missing, directional)
            })
            .collect::<Vec<_>>();
        // Manual sorting must agree with the store when setting or swapping filtered slots.
        let name = if manual {
            (Some(row.name.to_lowercase()), None)
        } else {
            (None, Some(NaturalText::new(&row.name)))
        };
        (keys, name, row.id.as_str())
    });
}

fn sort_value(row: &Account, field: SortField) -> Option<SortValue> {
    let text_key = |text: &str| {
        let folded = fold_text(text);
        (!folded.is_empty()).then_some(SortValue::Text(NaturalText(folded)))
    };
    match field {
        SortField::Name => text_key(&row.name),
        SortField::Email => text_key(&row.email),
        SortField::Group => row.group_id.as_ref().and_then(|_| text_key(&row.group)),
        SortField::Domain => text_key(&row.domain),
        SortField::Profile => text_key(&row.profile),
        SortField::Environment => text_key(&row.environment),
        SortField::Status => (row.environment_status != EnvironmentStatus::Unknown)
            .then_some(SortValue::Status(row.environment_status)),
        SortField::Recent => row.last_opened.map(SortValue::Number),
        // The store uses MAX for accounts without a manual order when it assigns slots.
        SortField::Manual => Some(SortValue::Number(row.sort_order.unwrap_or(i64::MAX))),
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
    use crate::account_view::{AccountView, FilterField, FilterOp, FilterRule};

    #[test]
    fn search_matches_all_terms_across_fields_with_common_full_width_input() {
        let row = Account {
            name: "Ada Lee".into(),
            email: "ada@Example.org".into(),
            profile: "Profile 12".into(),
            group: "运营组".into(),
            environment: "本地业务".into(),
            ..Account::default()
        };
        let query = "  ＥＸＡＭＰＬＥ．ＯＲＧ　１２\t运营 本地业务 ADA ";
        assert!(AccountSearch::new(query).matches(&row));
        assert!(!AccountSearch::new(&format!("{query}不存在")).matches(&row));
    }

    #[test]
    fn search_does_not_match_the_environment_directory_path() {
        let row = Account {
            name: "项目 10".into(),
            profile: "Profile 10".into(),
            environment: "常用环境".into(),
            data_dir: r"C:\Chrome 2\User Data".into(),
            ..Account::default()
        };
        assert!(!AccountSearch::new("项目　２　常用环境").matches(&row));
    }

    #[test]
    fn isolated_numeric_search_terms_match_complete_digit_runs() {
        let mut row = Account {
            name: "项目20".into(),
            email: "u102@example.org".into(),
            profile: "Profile 102".into(),
            ..Account::default()
        };
        let filter = AccountSearch::new("项目 ２");
        assert!(!filter.matches(&row));
        row.name = "项目2".into();
        assert!(filter.matches(&row));
        assert!(AccountSearch::new("U102＠ＥＸＡＭＰＬＥ．ＯＲＧ").matches(&row));
    }

    #[test]
    fn discovery_cannot_mask_a_registered_environment_transition() {
        let state = serde_json::json!({
            "groups": [],
            "environments": [{"userDataDir": r"C:\Chrome", "status": "closing"}],
            "backupTargets": [
                {"userDataDir": r"\\?\C:\Chrome\", "status": "running", "windowCount": 1},
                {"userDataDir": r"D:\Chrome", "status": "running", "windowCount": 0}
            ],
            "accounts": [
                {"id":"one", "userDataDir": "c:/chrome"},
                {"id":"two", "userDataDir": "d:/chrome"},
                {"id":"three", "userDataDir": "e:/chrome"}
            ]
        });
        let accounts = Accounts::from_state(&state).unwrap();
        let statuses: Vec<_> = accounts
            .rows
            .iter()
            .map(|row| row.environment_status.key())
            .collect();
        assert_eq!(statuses, ["closing", "background", "unknown"]);
        let view = AccountView {
            filters: vec![FilterRule {
                field: FilterField::Status,
                op: FilterOp::Equals,
                value: "closing".into(),
            }],
            ..AccountView::default()
        };
        assert_eq!(view.project(&accounts, "", 0, 0).visible_indices, [0]);
    }

    #[test]
    fn profile_sort_is_natural_and_missing_values_are_last_in_both_directions() {
        let accounts = Accounts {
            rows: ["Profile 10", "Profile 2", "", "Ｐｒｏｆｉｌｅ ３"]
                .into_iter()
                .enumerate()
                .map(|(id, profile)| Account {
                    id: id.to_string(),
                    profile: profile.into(),
                    ..Account::default()
                })
                .collect(),
            ..Accounts::default()
        };
        let mut indices = [0, 1, 2, 3];
        sort_account_indices_by(&accounts, &mut indices, &[(SortField::Profile, false)]);
        assert_eq!(indices, [1, 3, 0, 2]);
        sort_account_indices_by(&accounts, &mut indices, &[(SortField::Profile, true)]);
        assert_eq!(indices, [0, 3, 1, 2]);
    }

    #[test]
    fn manual_sort_keeps_the_same_fallback_order_as_storage() {
        let accounts = Accounts {
            rows: [
                ("Profile 2", None),
                ("Profile 11", None),
                ("Later", Some(1)),
                ("First", Some(0)),
            ]
            .into_iter()
            .enumerate()
            .map(|(id, (name, sort_order))| Account {
                id: id.to_string(),
                name: name.into(),
                sort_order,
                ..Account::default()
            })
            .collect(),
            ..Accounts::default()
        };
        let mut indices = [0, 1, 2, 3];
        sort_account_indices_by(&accounts, &mut indices, &[(SortField::Manual, true)]);
        assert_eq!(indices, [3, 2, 1, 0]);
    }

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
        let view = AccountView {
            filters: vec![
                FilterRule {
                    field: FilterField::Domain,
                    op: FilterOp::Equals,
                    value: "example.test".into(),
                },
                FilterRule {
                    field: FilterField::Group,
                    op: FilterOp::Equals,
                    value: "a".into(),
                },
            ],
            ..AccountView::default()
        };
        assert_eq!(view.project(&accounts, "", 0, 0).visible_indices, [0]);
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
