use crate::account_model::{
    Account, AccountSearch, Accounts, EnvironmentStatus, NaturalText, SortField, UNGROUPED,
    fold_text, root_key, sort_account_indices_by,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

const NO_GROUP: &str = "__ungrouped";

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum GroupBy {
    Group,
    Environment,
    Status,
    Domain,
}

impl GroupBy {
    pub const ALL: [Self; 4] = [Self::Group, Self::Environment, Self::Status, Self::Domain];

    pub fn key(self) -> &'static str {
        match self {
            Self::Group => "group",
            Self::Environment => "environment",
            Self::Status => "status",
            Self::Domain => "domain",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Group => "账号分组",
            Self::Environment => "所属环境",
            Self::Status => "环境状态",
            Self::Domain => "邮箱域名",
        }
    }

    fn identity(self, row: &Account) -> (String, String, bool) {
        match self {
            Self::Group => match &row.group_id {
                Some(id) => (id.clone(), row.group.clone(), false),
                None => (String::new(), UNGROUPED.into(), true),
            },
            Self::Environment => {
                let root = root_key(&row.data_dir);
                let missing = root.is_empty();
                let label = if missing {
                    "无所属环境".into()
                } else {
                    row.environment.clone()
                };
                (root, label, missing)
            }
            Self::Status => (
                row.environment_status.key().into(),
                row.environment_status.label().into(),
                row.environment_status == EnvironmentStatus::Unknown,
            ),
            Self::Domain if row.domain.is_empty() => (String::new(), "无邮箱域名".into(), true),
            Self::Domain => (row.domain.clone(), row.domain.clone(), false),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum FilterMode {
    #[default]
    All,
    Any,
}

impl FilterMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "满足所有条件",
            Self::Any => "满足任一条件",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum FilterField {
    Name,
    Email,
    Profile,
    Group,
    Environment,
    Status,
    Domain,
    Archive,
    Recent,
}

impl FilterField {
    pub const ALL: [Self; 9] = [
        Self::Name,
        Self::Email,
        Self::Profile,
        Self::Group,
        Self::Environment,
        Self::Status,
        Self::Domain,
        Self::Archive,
        Self::Recent,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Email => "email",
            Self::Profile => "profile",
            Self::Group => "group",
            Self::Environment => "environment",
            Self::Status => "status",
            Self::Domain => "domain",
            Self::Archive => "archive",
            Self::Recent => "recent",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "账号名称",
            Self::Email => "邮箱地址",
            Self::Profile => "Chrome Profile",
            Self::Group => "账号分组",
            Self::Environment => "所属环境",
            Self::Status => "环境状态",
            Self::Domain => "邮箱域名",
            Self::Archive => "归档状态",
            Self::Recent => "最近打开",
        }
    }

    pub fn operators(self) -> &'static [FilterOp] {
        use FilterOp::{Contains, Equals, IsEmpty, IsNotEmpty, NotEquals};
        match self {
            Self::Name | Self::Email | Self::Profile => {
                &[Contains, Equals, NotEquals, IsEmpty, IsNotEmpty]
            }
            Self::Group | Self::Environment | Self::Domain | Self::Recent => {
                &[Equals, NotEquals, IsEmpty, IsNotEmpty]
            }
            Self::Status | Self::Archive => &[Equals, NotEquals],
        }
    }

    /// Returns stored values paired with their display labels. Text fields use a free input.
    pub fn value_options(self, data: &Accounts) -> Option<Vec<(String, String)>> {
        let make = |(key, label): (&str, &str)| (key.to_owned(), label.to_owned());
        let mut options = match self {
            Self::Name | Self::Email | Self::Profile => return None,
            Self::Group => data
                .groups
                .iter()
                .map(|group| (group.id.clone(), group.name.clone()))
                .chain(std::iter::once(make((NO_GROUP, UNGROUPED))))
                .collect::<Vec<_>>(),
            Self::Environment => {
                let mut seen = BTreeSet::new();
                data.rows
                    .iter()
                    .filter_map(|row| {
                        let root = root_key(&row.data_dir);
                        if root.is_empty() || !seen.insert(root.clone()) {
                            return None;
                        }
                        Some((root, row.environment.clone()))
                    })
                    .collect()
            }
            Self::Status => {
                return Some(
                    EnvironmentStatus::ALL
                        .into_iter()
                        .map(|status| make((status.key(), status.label())))
                        .collect(),
                );
            }
            Self::Domain => data
                .domains()
                .into_iter()
                .map(|domain| make((domain, domain)))
                .collect(),
            Self::Archive => {
                return Some(
                    [("active", "未归档"), ("archived", "已归档")]
                        .into_iter()
                        .map(make)
                        .collect(),
                );
            }
            Self::Recent => {
                return Some(
                    [
                        ("today", "今天"),
                        ("week", "最近 7 天"),
                        ("month", "最近 30 天"),
                        ("never", "从未打开"),
                    ]
                    .into_iter()
                    .map(make)
                    .collect(),
                );
            }
        };
        options.sort_by_cached_key(|(key, label)| {
            (key == NO_GROUP, NaturalText::new(label), key.clone())
        });
        if self == Self::Environment {
            let mut counts = HashMap::new();
            for (_, label) in &options {
                *counts.entry(label.clone()).or_insert(0usize) += 1;
            }
            for (key, label) in &mut options {
                if counts.get(label).copied().unwrap_or(0) > 1 {
                    *label = format!("{label} · {key}");
                }
            }
        }
        Some(options)
    }

    fn comparable_value(self, row: &Account) -> String {
        match self {
            Self::Name => fold_text(&row.name),
            Self::Email => fold_text(&row.email),
            Self::Profile => fold_text(&row.profile),
            Self::Group => row.group_id.as_deref().unwrap_or(NO_GROUP).into(),
            Self::Environment => root_key(&row.data_dir),
            Self::Status => row.environment_status.key().into(),
            Self::Domain => fold_text(&row.domain),
            Self::Archive => if row.archived { "archived" } else { "active" }.into(),
            Self::Recent => unreachable!("time rules have a separate comparison"),
        }
    }

    fn comparable_rule(self, value: &str) -> String {
        match self {
            Self::Group => value.trim().into(),
            Self::Environment => root_key(value),
            _ => fold_text(value),
        }
    }

    fn empty(self, row: &Account) -> bool {
        match self {
            Self::Name => row.name.trim().is_empty(),
            Self::Email => row.email.trim().is_empty(),
            Self::Profile => row.profile.trim().is_empty(),
            Self::Group => row.group_id.is_none(),
            Self::Environment => row.data_dir.trim().is_empty(),
            Self::Domain => row.domain.is_empty(),
            Self::Recent => row.last_opened.is_none(),
            Self::Status | Self::Archive => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum FilterOp {
    Contains,
    Equals,
    NotEquals,
    IsEmpty,
    IsNotEmpty,
}

impl FilterOp {
    pub fn key(self) -> &'static str {
        match self {
            Self::Contains => "contains",
            Self::Equals => "equals",
            Self::NotEquals => "notEquals",
            Self::IsEmpty => "isEmpty",
            Self::IsNotEmpty => "isNotEmpty",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Contains => "包含",
            Self::Equals => "等于",
            Self::NotEquals => "不等于",
            Self::IsEmpty => "为空",
            Self::IsNotEmpty => "不为空",
        }
    }

    pub fn requires_value(self) -> bool {
        !matches!(self, Self::IsEmpty | Self::IsNotEmpty)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct FilterRule {
    pub field: FilterField,
    pub op: FilterOp,
    pub value: String,
}

impl Default for FilterRule {
    fn default() -> Self {
        Self {
            field: FilterField::Name,
            op: FilterOp::Contains,
            value: String::new(),
        }
    }
}

impl FilterRule {
    pub fn is_active(&self) -> bool {
        self.field.operators().contains(&self.op)
            && (!self.op.requires_value() || !self.value.trim().is_empty())
    }
}

struct PreparedRule {
    field: FilterField,
    op: FilterOp,
    value: String,
}

impl PreparedRule {
    fn new(rule: &FilterRule) -> Self {
        Self {
            field: rule.field,
            op: rule.op,
            value: rule.field.comparable_rule(&rule.value),
        }
    }

    fn matches(&self, row: &Account, now: i64, today: i64) -> bool {
        match self.op {
            FilterOp::IsEmpty => self.field.empty(row),
            FilterOp::IsNotEmpty => !self.field.empty(row),
            FilterOp::Contains => self.field.comparable_value(row).contains(&self.value),
            FilterOp::Equals | FilterOp::NotEquals => {
                let equal = if self.field == FilterField::Recent {
                    match self.value.as_str() {
                        "today" => row.last_opened.is_some_and(|opened| opened >= today),
                        "week" => row
                            .last_opened
                            .is_some_and(|opened| opened >= now.saturating_sub(7 * 86400)),
                        "month" => row
                            .last_opened
                            .is_some_and(|opened| opened >= now.saturating_sub(30 * 86400)),
                        "never" => row.last_opened.is_none(),
                        _ => false,
                    }
                } else {
                    self.field.comparable_value(row) == self.value
                };
                equal == (self.op == FilterOp::Equals)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct SortRule {
    pub field: SortField,
    pub descending: bool,
}

impl Default for SortRule {
    fn default() -> Self {
        Self {
            field: SortField::Name,
            descending: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct AccountView {
    pub group_by: Option<GroupBy>,
    pub filter_mode: FilterMode,
    pub filters: Vec<FilterRule>,
    pub sorts: Vec<SortRule>,
    pub collapsed: BTreeSet<String>,
}

impl Default for AccountView {
    fn default() -> Self {
        Self {
            group_by: None,
            filter_mode: FilterMode::All,
            filters: Vec::new(),
            sorts: vec![SortRule::default()],
            collapsed: BTreeSet::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GroupHeader {
    pub key: String,
    pub label: String,
    pub count: usize,
    pub collapsed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ViewRow {
    Account(usize),
    Group(GroupHeader),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ViewProjection {
    pub rows: Vec<ViewRow>,
    pub visible_indices: Vec<usize>,
    pub matched_count: usize,
}

impl AccountView {
    pub fn from_legacy_sort(preference: &str) -> Self {
        let (key, direction) = preference.split_once(':').unwrap_or((
            preference,
            if preference == "recent" {
                "desc"
            } else {
                "asc"
            },
        ));
        let field = SortField::ALL
            .into_iter()
            .find(|field| field.key() == key)
            .unwrap_or(SortField::Name);
        Self {
            sorts: vec![SortRule {
                field,
                descending: field != SortField::Manual && direction == "desc",
            }],
            ..Self::default()
        }
    }

    pub fn is_manual(&self) -> bool {
        self.sorts
            .first()
            .is_some_and(|rule| rule.field == SortField::Manual)
    }

    pub fn project(&self, data: &Accounts, query: &str, now: i64, today: i64) -> ViewProjection {
        let search = AccountSearch::new(query);
        let rules = self
            .filters
            .iter()
            .filter(|rule| rule.is_active())
            .map(PreparedRule::new)
            .collect::<Vec<_>>();
        let include_archived = rules.iter().any(|rule| rule.field == FilterField::Archive);
        let mut matches = data
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                if (row.archived && !include_archived) || !search.matches(row) {
                    return None;
                }
                let accepts = rules.is_empty()
                    || match self.filter_mode {
                        FilterMode::All => rules.iter().all(|rule| rule.matches(row, now, today)),
                        FilterMode::Any => rules.iter().any(|rule| rule.matches(row, now, today)),
                    };
                accepts.then_some(index)
            })
            .collect::<Vec<_>>();
        let matched_count = matches.len();

        let mut sorting = self
            .sorts
            .iter()
            .filter(|rule| rule.field != SortField::Manual)
            .map(|rule| (rule.field, rule.descending))
            .collect::<Vec<_>>();
        if self.is_manual() {
            sorting.clear();
            sorting.push((SortField::Manual, false));
        } else if sorting.is_empty() {
            sorting.push((SortField::Name, false));
        }
        sort_account_indices_by(data, &mut matches, &sorting);

        let Some(field) = self.group_by else {
            return ViewProjection {
                rows: matches.iter().copied().map(ViewRow::Account).collect(),
                visible_indices: matches,
                matched_count,
            };
        };

        struct Section {
            label: String,
            missing: bool,
            indices: Vec<usize>,
        }
        let mut sections = HashMap::<String, Section>::new();
        for index in matches {
            let (identity, label, missing) = field.identity(&data.rows[index]);
            let key = format!("{}:{identity}", field.key());
            sections
                .entry(key)
                .or_insert_with(|| Section {
                    label,
                    missing,
                    indices: Vec::new(),
                })
                .indices
                .push(index);
        }
        let mut sections = sections.into_iter().collect::<Vec<_>>();
        sections.sort_by_cached_key(|(key, section)| {
            (
                section.missing,
                NaturalText::new(&section.label),
                key.clone(),
            )
        });
        let mut view = ViewProjection {
            matched_count,
            ..ViewProjection::default()
        };
        for (key, section) in sections {
            let collapsed = self.collapsed.contains(&key);
            view.rows.push(ViewRow::Group(GroupHeader {
                key,
                label: section.label,
                count: section.indices.len(),
                collapsed,
            }));
            if !collapsed {
                view.visible_indices.extend(section.indices.iter().copied());
                view.rows
                    .extend(section.indices.into_iter().map(ViewRow::Account));
            }
        }
        view
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(id: &str, name: &str, group_id: &str, domain: &str) -> Account {
        Account {
            id: id.into(),
            name: name.into(),
            group_id: (!group_id.is_empty()).then(|| group_id.into()),
            group: if group_id.is_empty() {
                UNGROUPED
            } else {
                "工作"
            }
            .into(),
            domain: domain.into(),
            ..Account::default()
        }
    }

    fn rule(field: FilterField, op: FilterOp, value: &str) -> FilterRule {
        FilterRule {
            field,
            op,
            value: value.into(),
        }
    }

    #[test]
    fn grouping_uses_distinct_identity_and_excludes_collapsed_accounts_from_selection() {
        let accounts = Accounts {
            rows: vec![
                account("a", "项目10", "one", "example.org"),
                account("b", "项目2", "one", "example.org"),
                account("c", "项目3", "two", "example.org"),
                account("d", "项目1", "", ""),
            ],
            ..Accounts::default()
        };
        let mut view = AccountView {
            group_by: Some(GroupBy::Group),
            ..AccountView::default()
        };
        let found = view.project(&accounts, "项目", 0, 0);
        let ViewRow::Group(first) = &found.rows[0] else {
            panic!("expected a group")
        };
        assert_eq!((first.label.as_str(), first.count), ("工作", 2));
        let ViewRow::Group(second) = &found.rows[3] else {
            panic!("expected a group")
        };
        assert_eq!(second.label, first.label);
        assert_ne!(second.key, first.key);
        assert_eq!(found.visible_indices, vec![1, 0, 2, 3]);
        view.collapsed.insert(first.key.clone());
        let filtered = view.project(&accounts, "项目", 0, 0);
        assert_eq!(filtered.matched_count, 4);
        assert_eq!(filtered.visible_indices, vec![2, 3]);
        assert!(
            matches!(&filtered.rows[0], ViewRow::Group(group) if group.collapsed && group.count == 2)
        );
        assert_eq!(accounts.rows[0].group_id.as_deref(), Some("one"));
    }

    #[test]
    fn filter_mode_combines_complete_rules_and_keeps_global_search_independent() {
        let mut archived = account("archived", "项目归档", "one", "skip.example.org");
        archived.archived = true;
        let accounts = Accounts {
            rows: vec![
                account("a", "项目2", "one", "example.org"),
                account("b", "项目3", "", "skip.example.org"),
                account("c", "未命中", "one", "example.org"),
                archived,
            ],
            ..Accounts::default()
        };
        let mut view = AccountView {
            filters: vec![
                rule(
                    FilterField::Domain,
                    FilterOp::Equals,
                    "ＥＸＡＭＰＬＥ．ＯＲＧ",
                ),
                rule(FilterField::Group, FilterOp::IsEmpty, ""),
                rule(FilterField::Email, FilterOp::Contains, ""),
            ],
            ..AccountView::default()
        };
        assert!(
            view.project(&accounts, "项目", 0, 0)
                .visible_indices
                .is_empty()
        );
        view.filter_mode = FilterMode::Any;
        assert_eq!(
            view.project(&accounts, "项目", 0, 0).visible_indices,
            vec![0, 1]
        );
        view.filters = vec![rule(FilterField::Archive, FilterOp::Equals, "archived")];
        assert_eq!(
            view.project(&accounts, "项目", 0, 0).visible_indices,
            vec![3]
        );
    }

    #[test]
    fn sorting_uses_ordered_rules_and_keeps_empty_values_last_when_descending() {
        let accounts = Accounts {
            rows: vec![
                account("a", "项目10", "one", "example.org"),
                account("b", "项目2", "one", "example.org"),
                account("c", "项目1", "one", "zz.example.org"),
                account("d", "项目100", "one", ""),
            ],
            ..Accounts::default()
        };
        let view = AccountView {
            sorts: vec![
                SortRule {
                    field: SortField::Domain,
                    descending: true,
                },
                SortRule {
                    field: SortField::Name,
                    descending: false,
                },
            ],
            ..AccountView::default()
        };
        assert_eq!(
            view.project(&accounts, "", 0, 0).visible_indices,
            vec![2, 1, 0, 3]
        );
    }

    #[test]
    fn legacy_sort_migrates_and_view_settings_round_trip() {
        let mut view = AccountView::from_legacy_sort("recent");
        assert_eq!(
            view.sorts[0],
            SortRule {
                field: SortField::Recent,
                descending: true
            }
        );
        assert!(AccountView::from_legacy_sort("manual").is_manual());
        assert_eq!(
            AccountView::from_legacy_sort("name:desc").sorts[0],
            SortRule {
                field: SortField::Name,
                descending: true
            }
        );
        view.group_by = Some(GroupBy::Status);
        view.filters
            .push(rule(FilterField::Archive, FilterOp::NotEquals, "archived"));
        view.collapsed.insert("status:stopped".into());
        let stored = serde_json::to_value(&view).unwrap();
        assert_eq!(serde_json::from_value::<AccountView>(stored).unwrap(), view);
        assert_eq!(
            serde_json::from_value::<AccountView>(serde_json::json!({})).unwrap(),
            AccountView::default()
        );
    }
}
