use crate::{
    account_model::{
        Account, Accounts, Filters, Group, NO_DOMAIN, Scope, UNGROUPED, reordered_ids,
    },
    backend::Backend,
    settings_page::CompactView,
};
use chrono::{Local, TimeZone};
use gpui_kit::base::StyledExt;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, IndexPath, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
    select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState},
    table::{Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableState},
};
use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, IntoElement, KeyDownEvent, ParentElement, Render,
    Role, SharedString, Styled, WeakEntity, Window, div, prelude::*, px, rgb,
};
use serde_json::{Value, json};
use std::{cmp::Ordering, collections::HashSet, sync::Arc};

#[derive(Clone)]
struct Choice(String, SharedString);

impl SelectItem for Choice {
    type Value = String;
    fn title(&self) -> SharedString {
        self.1.clone()
    }
    fn value(&self) -> &String {
        &self.0
    }
}

fn choice(value: impl Into<String>, label: impl Into<SharedString>) -> Choice {
    Choice(value.into(), label.into())
}

type Choices = SelectState<SearchableVec<Choice>>;
type Selection = HashSet<String>;

fn choices(items: Vec<Choice>, window: &mut Window, cx: &mut App) -> Entity<Choices> {
    cx.new(|cx| {
        SelectState::new(
            SearchableVec::new(items),
            Some(IndexPath::new(0)),
            window,
            cx,
        )
    })
}

fn chosen(select: &Entity<Choices>, cx: &App) -> String {
    select
        .read(cx)
        .selected_value()
        .cloned()
        .unwrap_or_default()
}

#[derive(Copy, Clone)]
enum SortMode {
    Column(usize),
    Domain,
    Recent,
    Manual,
}

impl SortMode {
    fn from_preference(value: &str) -> Self {
        match value {
            "domain" => Self::Domain,
            "recent" => Self::Recent,
            "manual" => Self::Manual,
            _ => Self::Column(1),
        }
    }
}

struct AccountTable {
    data: Arc<Accounts>,
    indices: Vec<usize>,
    columns: [Column; 8],
    sort: SortMode,
    descending: bool,
    selection: Entity<Selection>,
    home: WeakEntity<AccountHome>,
}

impl AccountTable {
    fn new(selection: Entity<Selection>, home: WeakEntity<AccountHome>) -> Self {
        Self {
            data: Arc::new(Accounts::default()),
            indices: Vec::new(),
            columns: [
                Column::new("selection", "").width(42.).resizable(false),
                Column::new("name", "账号").width(155.).ascending(),
                Column::new("email", "邮箱").width(222.).sortable(),
                Column::new("group", "分组").width(120.).sortable(),
                Column::new("profile", "Chrome 资料").width(138.).sortable(),
                Column::new("environment", "环境").width(116.).sortable(),
                Column::new("status", "状态").width(90.).sortable(),
                Column::new("last-opened", "最近打开")
                    .width(145.)
                    .sortable(),
            ],
            sort: SortMode::Column(1),
            descending: false,
            selection,
            home,
        }
    }

    fn visible_account(&self, row: usize) -> Option<(usize, &Account)> {
        let index = *self.indices.get(row)?;
        Some((index, self.data.rows.get(index)?))
    }

    fn filter(&mut self, scope: &Scope, filters: &Filters) {
        let now = Local::now();
        let today = now
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .and_then(|time| Local.from_local_datetime(&time).earliest())
            .map_or(now.timestamp() - 86400, |time| time.timestamp());
        self.indices.clear();
        self.indices
            .extend(self.data.rows.iter().enumerate().filter_map(|(i, row)| {
                filters
                    .matches(scope, row, now.timestamp(), today)
                    .then_some(i)
            }));
        self.sort_visible();
    }

    fn sort_visible(&mut self) {
        let data = &self.data;
        let sort = self.sort;
        let descending = self.descending;
        self.indices.sort_by(|&left, &right| {
            let a = &data.rows[left];
            let b = &data.rows[right];
            let order = match sort {
                SortMode::Domain => {
                    let missing = a.domain.is_empty().cmp(&b.domain.is_empty());
                    if missing != Ordering::Equal {
                        return missing;
                    }
                    a.domain.cmp(&b.domain)
                }
                SortMode::Recent | SortMode::Column(7) => {
                    let missing = a.last_opened.is_none().cmp(&b.last_opened.is_none());
                    if missing != Ordering::Equal {
                        return missing;
                    }
                    a.last_opened.cmp(&b.last_opened)
                }
                SortMode::Manual => a
                    .sort_order
                    .unwrap_or(i64::MAX)
                    .cmp(&b.sort_order.unwrap_or(i64::MAX)),
                SortMode::Column(column) => Self::cell(a, column)
                    .to_lowercase()
                    .cmp(&Self::cell(b, column).to_lowercase()),
            };
            let order = if descending && !matches!(sort, SortMode::Manual) {
                order.reverse()
            } else {
                order
            };
            order
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
    }

    fn display(row: &Account, column: usize) -> String {
        if column == 7 {
            return row
                .last_opened
                .and_then(|timestamp| Local.timestamp_opt(timestamp, 0).single())
                .map(|time| time.format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_else(|| "—".into());
        }
        let text = Self::cell(row, column);
        if text.is_empty() {
            "—".into()
        } else {
            text.to_owned()
        }
    }

    fn cell(row: &Account, column: usize) -> &str {
        match column {
            1 => &row.name,
            2 => &row.email,
            3 => &row.group,
            4 => &row.profile,
            5 => &row.environment,
            6 if row.archived => "已归档",
            6 if !row.available => "资料不可用",
            6 if row.running => "运行中",
            6 => "未运行",
            _ => "",
        }
    }
}

impl TableDelegate for AccountTable {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.indices.len()
    }

    fn column(&self, index: usize, _: &App) -> Column {
        self.columns[index].clone()
    }

    fn perform_sort(
        &mut self,
        column: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.sort = SortMode::Column(if sort == ColumnSort::Default {
            1
        } else {
            column
        });
        self.descending = sort == ColumnSort::Descending;
        self.sort_visible();
        let _ = self.home.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    fn render_th(
        &mut self,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        if column != 0 {
            return div()
                .child(self.columns[column].name.clone())
                .into_any_element();
        }
        let selected = self.selection.read(cx).len();
        let row_count = self.indices.len();
        let table = cx.entity().downgrade();
        Checkbox::new("select-visible")
            .accessibility_label("选择当前结果")
            .checked(row_count > 0 && selected == row_count)
            .indeterminate(selected > 0 && selected < row_count)
            .on_click(move |checked, _, cx| {
                let _ = table.update(cx, |table, cx| {
                    let delegate = table.delegate();
                    delegate.selection.update(cx, |selection, cx| {
                        selection.clear();
                        if *checked {
                            selection.extend(
                                delegate
                                    .indices
                                    .iter()
                                    .map(|&index| delegate.data.rows[index].id.clone()),
                            );
                        }
                        cx.notify();
                    });
                    cx.notify();
                });
            })
            .into_any_element()
    }

    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let Some((account_index, account)) = self.visible_account(row) else {
            return div().into_any_element();
        };
        if column == 0 {
            let selection = self.selection.clone();
            let id = account.id.clone();
            let table = cx.entity().downgrade();
            return Checkbox::new(("account-selection", account_index))
                .accessibility_label(format!("选择 {}", account.name))
                .checked(selection.read(cx).contains(&id))
                .on_click(move |checked, _, cx| {
                    selection.update(cx, |selection, cx| {
                        if *checked {
                            selection.insert(id.clone());
                        } else {
                            selection.remove(&id);
                        }
                        cx.notify();
                    });
                    let _ = table.update(cx, |_, cx| cx.notify());
                })
                .into_any_element();
        }
        let text = Self::display(account, column);
        div()
            .truncate()
            .when(column == 1, |cell| cell.font_semibold())
            .when(
                column == 6 && account.running && !account.archived,
                |cell| cell.text_color(rgb(0x13764e)),
            )
            .child(text)
            .into_any_element()
    }

    fn cell_label(&self, row: usize, column: usize, _: &App) -> Option<SharedString> {
        let (_, account) = self.visible_account(row)?;
        (column != 0).then(|| Self::display(account, column).into())
    }
}

enum Form {
    Group {
        id: Option<String>,
        color: String,
    },
    Delete(Group),
    Move(Vec<String>),
    Scan {
        candidates: Vec<Value>,
        unknown: u64,
    },
}

pub(crate) struct AccountHome {
    backend: Backend,
    search: Entity<InputState>,
    name: Entity<InputState>,
    email: Entity<InputState>,
    group_name: Entity<InputState>,
    table: Entity<TableState<AccountTable>>,
    selection: Entity<Selection>,
    scope: Scope,
    domain: Entity<Choices>,
    group_filter: Entity<Choices>,
    archive: Entity<Choices>,
    history: Entity<Choices>,
    sort: Entity<Choices>,
    move_group: Entity<Choices>,
    advanced: bool,
    choices_dirty: bool,
    form: Option<Form>,
    status: Option<String>,
    error: Option<String>,
    scan_error: Option<String>,
    loading: bool,
    busy: bool,
}

impl AccountHome {
    pub(crate) fn new(backend: Backend, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索账号、邮箱、资料或分组"));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("账号名称关键词"));
        let email = cx.new(|cx| InputState::new(window, cx).placeholder("完整邮箱关键词"));
        let group_name = cx.new(|cx| InputState::new(window, cx).placeholder("例如 项目协作"));
        let selection = cx.new(|_| Selection::new());
        let parent = cx.entity().downgrade();
        let stored_sort = backend.account_sort_mode();
        let table = cx.new(|cx| {
            let mut delegate = AccountTable::new(selection.clone(), parent);
            delegate.sort = SortMode::from_preference(&stored_sort);
            delegate.descending = stored_sort == "recent";
            TableState::new(delegate, window, cx)
                .col_selectable(false)
                .col_movable(false)
        });
        let domain = choices(vec![choice("", "全部域名")], window, cx);
        let group_filter = choices(vec![choice("", "全部分组")], window, cx);
        let archive = choices(
            vec![
                choice("", "跟随当前视图"),
                choice("active", "未归档"),
                choice("archived", "已归档"),
                choice("both", "全部状态"),
            ],
            window,
            cx,
        );
        let history = choices(
            vec![
                choice("", "全部时间"),
                choice("today", "今天"),
                choice("week", "最近 7 天"),
                choice("month", "最近 30 天"),
                choice("never", "从未打开"),
            ],
            window,
            cx,
        );
        let sort = choices(
            vec![
                choice("name", "账号名称"),
                choice("domain", "邮箱域名"),
                choice("recent", "最近打开"),
                choice("manual", "手动排序"),
            ],
            window,
            cx,
        );
        sort.update(cx, |state, cx| {
            state.set_selected_value(&stored_sort, window, cx)
        });
        let move_group = choices(vec![choice("", UNGROUPED)], window, cx);
        for input in [&search, &name, &email] {
            cx.subscribe_in(input, window, |home, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    home.apply_filters(true, cx);
                }
            })
            .detach();
        }
        for field in [&domain, &archive, &history] {
            cx.subscribe_in(
                field,
                window,
                |home, _, _: &SelectEvent<SearchableVec<Choice>>, _, cx| {
                    home.apply_filters(true, cx)
                },
            )
            .detach();
        }
        cx.subscribe_in(
            &group_filter,
            window,
            |home, _, _: &SelectEvent<SearchableVec<Choice>>, _, cx| {
                if matches!(home.scope, Scope::Group(_) | Scope::Ungrouped) {
                    home.scope = Scope::All;
                }
                home.apply_filters(true, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &sort,
            window,
            |home, _, event: &SelectEvent<SearchableVec<Choice>>, _, cx| {
                let SelectEvent::Confirm(value) = event;
                let value = value.as_deref().unwrap_or("name");
                home.table.update(cx, |table, cx| {
                    let delegate = table.delegate_mut();
                    delegate.sort = SortMode::from_preference(value);
                    delegate.descending = value == "recent";
                    delegate.sort_visible();
                    cx.notify();
                });
                if let Err(error) = home.backend.save_account_sort_mode(value) {
                    home.error = Some(error);
                }
                cx.notify();
            },
        )
        .detach();
        cx.subscribe_in(
            &table,
            window,
            |home, table, event: &TableEvent, window, cx| {
                if let TableEvent::DoubleClickedRow(row) | TableEvent::DoubleClickedCell(row, _) =
                    event
                {
                    let id = table
                        .read(cx)
                        .delegate()
                        .visible_account(*row)
                        .map(|(_, account)| account)
                        .filter(|account| account.available && !account.archived)
                        .map(|account| account.id.clone());
                    if let Some(id) = id {
                        home.operate("open", vec![id], None, window, cx);
                    }
                }
            },
        )
        .detach();
        cx.observe(&selection, |_, _, cx| cx.notify()).detach();

        let mut home = Self {
            backend,
            search,
            name,
            email,
            group_name,
            table,
            selection,
            scope: Scope::All,
            domain,
            group_filter,
            archive,
            history,
            sort,
            move_group,
            advanced: false,
            choices_dirty: true,
            form: None,
            status: None,
            error: None,
            scan_error: None,
            loading: true,
            busy: false,
        };
        home.refresh(window, cx);
        home
    }

    pub(crate) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |home, cx| {
            let result = cx
                .background_spawn(async move { backend.request(json!({"type":"state"})) })
                .await;
            let _ = home.update_in(cx, |home, _, cx| match result {
                Ok(state) => home.update_state(state, cx),
                Err(error) => {
                    home.loading = false;
                    home.scan_error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn update_state(&mut self, state: Value, cx: &mut Context<Self>) {
        let scan_error = state["scanError"].as_str().map(str::to_owned);
        let data = match Accounts::from_state(&state) {
            Ok(data) => data,
            Err(error) => {
                self.loading = false;
                self.scan_error = Some(error);
                cx.notify();
                return;
            }
        };
        let previous = &self.table.read(cx).delegate().data;
        let reload = previous.as_ref() != &data;
        let notify = self.loading || scan_error != self.scan_error;
        self.loading = false;
        self.scan_error = scan_error;
        if reload {
            self.choices_dirty |=
                previous.groups != data.groups || previous.domains() != data.domains();
            if matches!(&self.scope, Scope::Group(id) if !data.groups.iter().any(|group| group.id == *id))
            {
                self.scope = Scope::All;
            }
            self.table
                .update(cx, |table, _| table.delegate_mut().data = Arc::new(data));
            self.apply_filters(false, cx);
        } else if notify {
            cx.notify();
        }
    }

    fn apply_filters(&mut self, reset: bool, cx: &mut Context<Self>) {
        let filters = Filters {
            query: self.search.read(cx).value().trim().to_lowercase(),
            name: self.name.read(cx).value().trim().to_lowercase(),
            email: self.email.read(cx).value().trim().to_lowercase(),
            domain: chosen(&self.domain, cx),
            group: chosen(&self.group_filter, cx),
            archive: chosen(&self.archive, cx),
            history: chosen(&self.history, cx),
        };
        self.table.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.filter(&self.scope, &filters);
            delegate.selection.update(cx, |selection, cx| {
                if reset {
                    selection.clear();
                } else {
                    let valid: HashSet<_> = delegate
                        .indices
                        .iter()
                        .map(|&index| delegate.data.rows[index].id.as_str())
                        .collect();
                    selection.retain(|id| valid.contains(id.as_str()));
                }
                cx.notify();
            });
            if reset {
                table.clear_selection(cx);
                if !table.delegate().indices.is_empty() {
                    table.scroll_to_row(0, cx);
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    fn update_choices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.choices_dirty {
            return;
        }
        self.choices_dirty = false;
        let data = self.table.read(cx).delegate().data.clone();
        let mut domains = vec![choice("", "全部域名"), choice(NO_DOMAIN, "无邮箱域名")];
        domains.extend(
            data.domains()
                .into_iter()
                .map(|domain| choice(domain, domain.to_owned())),
        );
        self.domain.update(cx, |state, cx| {
            state.set_items(SearchableVec::new(domains), window, cx)
        });
        let group_items = || {
            data.groups
                .iter()
                .map(|group| choice(&group.id, group.name.clone()))
                .collect::<Vec<_>>()
        };
        let mut groups = vec![choice("", "全部分组"), choice("__ungrouped", UNGROUPED)];
        groups.extend(group_items());
        self.group_filter.update(cx, |state, cx| {
            state.set_items(SearchableVec::new(groups), window, cx)
        });
        let mut targets = vec![choice("", UNGROUPED)];
        targets.extend(group_items());
        self.move_group.update(cx, |state, cx| {
            state.set_items(SearchableVec::new(targets), window, cx)
        });
        self.apply_filters(false, cx);
    }

    fn request(
        &mut self,
        request: Value,
        message: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        self.status = None;
        let backend = self.backend.clone();
        let scan = request["type"] == "scan";
        let keep_form = request["type"] == "openProfile";
        let keep_selection = request["type"] == "reorderAccounts" || request["action"] == "open";
        let launches = request["action"] == "open";
        cx.notify();
        cx.spawn_in(window, async move |home, cx| {
            let (result, state) = cx
                .background_spawn(async move {
                    let result = backend.request(request);
                    let state = result
                        .as_ref()
                        .ok()
                        .and_then(|_| backend.request(json!({"type":"state"})).ok());
                    (result, state)
                })
                .await;
            let _ = home.update_in(cx, |home, _, cx| {
                home.busy = false;
                match result {
                    Ok(result) => {
                        if scan {
                            home.form = Some(Form::Scan {
                                candidates: result["candidates"]
                                    .as_array()
                                    .cloned()
                                    .unwrap_or_default(),
                                unknown: result["unknown"].as_u64().unwrap_or(0),
                            });
                        } else if !keep_form {
                            home.form = None;
                        }
                        if !keep_selection {
                            home.selection.update(cx, |selection, cx| {
                                selection.clear();
                                cx.notify();
                            });
                        }
                        home.status = Some(
                            result["message"]
                                .as_str()
                                .map(str::to_owned)
                                .unwrap_or_else(|| {
                                    if launches && result["jobId"].is_string() {
                                        "打开任务已提交，请在任务队列查看进度".into()
                                    } else {
                                        message.into()
                                    }
                                }),
                        );
                        if let Some(state) = state {
                            home.update_state(state, cx);
                        }
                    }
                    Err(error) => home.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn operate(
        &mut self,
        action: &'static str,
        ids: Vec<String>,
        group: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        let message = match action {
            "open" => "已发送打开请求",
            "archive" => "已归档选中账号",
            "restore" => "已恢复选中账号",
            _ => "已移动选中账号",
        };
        self.request(
            json!({"type":"operateAccounts","action":action,"ids":ids,"groupId":group}),
            message,
            window,
            cx,
        );
    }

    fn selected(&self, cx: &App, allowed: impl Fn(&Account) -> bool) -> Vec<String> {
        let table = self.table.read(cx).delegate();
        let selected = self.selection.read(cx);
        table
            .indices
            .iter()
            .map(|&index| &table.data.rows[index])
            .filter(|account| allowed(account) && selected.contains(&account.id))
            .map(|account| account.id.clone())
            .collect()
    }

    fn set_scope(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        self.scope = scope;
        for field in [&self.group_filter, &self.archive] {
            field.update(cx, |state, cx| {
                state.set_selected_index(Some(IndexPath::new(0)), window, cx)
            });
        }
        self.apply_filters(true, cx);
    }

    fn edit_group(&mut self, group: Option<Group>, window: &mut Window, cx: &mut Context<Self>) {
        self.group_name.update(cx, |state, cx| {
            state.set_value(
                group.as_ref().map_or("", |group| group.name.as_str()),
                window,
                cx,
            )
        });
        self.form = Some(Form::Group {
            id: group.as_ref().map(|group| group.id.clone()),
            color: group.map_or_else(|| "#2563eb".into(), |group| group.color),
        });
        self.error = None;
        cx.notify();
    }

    fn reorder(&mut self, direction: isize, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected(cx, |_| true);
        let [id] = selected.as_slice() else { return };
        let table = self.table.read(cx).delegate();
        if let Some(ids) = reordered_ids(&table.data, &table.indices, id, direction) {
            self.request(
                json!({"type":"reorderAccounts","ids":ids}),
                "账号顺序已保存",
                window,
                cx,
            );
        }
    }

    fn toggle_compact(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let compact = !cx.try_global::<CompactView>().is_some_and(|mode| mode.0);
        let backend = self.backend.clone();
        self.busy = true;
        cx.notify();
        cx.spawn_in(window, async move |home, cx| {
            let result = cx
                .background_spawn(async move { backend.save_compact_mode(compact) })
                .await;
            let _ = home.update_in(cx, |home, _, cx| {
                home.busy = false;
                match result {
                    Ok(()) => cx.set_global(CompactView(compact)),
                    Err(error) => home.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_form(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut form = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border);
        let close = Button::new("account-close-form")
            .small()
            .label("取消")
            .disabled(self.busy)
            .on_click(cx.listener(|home, _, _, cx| {
                home.form = None;
                home.error = None;
                cx.notify();
            }));
        match self.form.as_ref() {
            Some(Form::Group { id, color }) => {
                let id = id.clone();
                let shade = color.clone();
                form = form.child(div().font_semibold().child(if id.is_some() { "编辑分组" } else { "新建分组" }))
                    .child(Input::new(&self.group_name).aria_label("分组名称"))
                    .child(div().flex().flex_wrap().gap_2().children(
                        [("蓝", "#2563eb"), ("绿", "#16a34a"), ("紫", "#7c3aed"), ("橙", "#ea580c"), ("红", "#dc2626"), ("灰", "#64748b")]
                            .into_iter().enumerate().map(|(index, (label, value))| {
                                Button::new(("group-color", index)).small()
                                    .label(if color == value { format!("✓ {label}") } else { label.to_owned() })
                                    .on_click(cx.listener(move |home, _, _, cx| {
                                        if let Some(Form::Group { color, .. }) = &mut home.form {
                                            *color = value.into();
                                            cx.notify();
                                        }
                                    }))
                            }),
                    ))
                    .child(div().flex().gap_2().child(close).child(
                        Button::new("account-save-group").primary().small().label("保存分组").disabled(self.busy)
                            .on_click(cx.listener(move |home, _, window, cx| {
                                let name = home.group_name.read(cx).value().trim().to_owned();
                                if name.is_empty() || name.chars().count() > 60 {
                                    home.error = Some("请输入 1 至 60 个字符的分组名称".into());
                                    cx.notify();
                                    return;
                                }
                                home.request(json!({"type":"saveGroup","group":{"id": id.as_deref().unwrap_or(""),"name":name,"color":shade}}), "分组已保存", window, cx);
                            })),
                    ));
            }
            Some(Form::Delete(group)) => {
                let id = group.id.clone();
                form = form
                    .child(format!(
                        "删除「{}」后，其中的账号和环境将移到未分组。",
                        group.name
                    ))
                    .child(
                        div().flex().gap_2().child(close).child(
                            Button::new("account-confirm-delete-group")
                                .danger()
                                .small()
                                .label("确认删除")
                                .disabled(self.busy)
                                .on_click(cx.listener(move |home, _, window, cx| {
                                    home.request(
                                        json!({"type":"removeGroup","id":id}),
                                        "分组已删除",
                                        window,
                                        cx,
                                    )
                                })),
                        ),
                    );
            }
            Some(Form::Move(ids)) => {
                let ids = ids.clone();
                form = form
                    .child(format!("移动 {} 个账号", ids.len()))
                    .child(Select::new(&self.move_group).accessibility_label("目标分组"))
                    .child(
                        div().flex().gap_2().child(close).child(
                            Button::new("account-confirm-move")
                                .primary()
                                .small()
                                .label("移动")
                                .disabled(self.busy)
                                .on_click(cx.listener(move |home, _, window, cx| {
                                    let group = chosen(&home.move_group, cx);
                                    home.operate(
                                        "move",
                                        ids.clone(),
                                        (!group.is_empty()).then_some(group),
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                    );
            }
            Some(Form::Scan {
                candidates,
                unknown,
            }) => {
                form = form
                    .child(format!(
                        "扫描到 {} 个 Chrome 数据目录，{} 个运行实例未能识别目录",
                        candidates.len(),
                        unknown
                    ))
                    .child(
                        div()
                            .id("account-scan-candidates")
                            .max_h(px(205.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .children(
                                candidates
                                    .iter()
                                    .enumerate()
                                    .map(|(index, item)| self.render_candidate(index, item, cx)),
                            ),
                    )
                    .child(close);
            }
            None => {}
        }
        form
    }

    fn render_candidate(&self, index: usize, item: &Value, cx: &mut Context<Self>) -> AnyElement {
        let name = item["name"].as_str().unwrap_or("Chrome").to_owned();
        let exe = item["chromeExePath"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let root = item["userDataDir"].as_str().unwrap_or_default().to_owned();
        let registered = item["registered"].as_bool().unwrap_or(false);
        let request = json!({"type":"saveEnvironment","environment":{
            "name":name, "chromeExePath":exe, "userDataDir":root,
            "launchProfileDir": item["launchProfileDir"], "createDirectory":false
        }});
        div().flex().flex_col().gap_1().child(
            div().flex().justify_between().items_center().gap_2()
                .child(div().min_w_0().truncate().child(format!("{name} · {root}")))
                .child(Button::new(("account-register-candidate", index)).small()
                    .label(if registered { "已登记" } else { "登记环境" })
                    .disabled(registered || self.busy || exe.is_empty() || root.is_empty())
                    .on_click(cx.listener(move |home, _, window, cx| {
                        home.request(request.clone(), "环境已登记", window, cx);
                    })))
        ).child(div().flex().flex_wrap().gap_1().children(
            item["profiles"].as_array().into_iter().flatten().enumerate().filter_map(|(profile_index, profile)| {
                let directory = profile["directory"].as_str()?;
                let label = profile["name"].as_str().unwrap_or(directory);
                let request = json!({"type":"openProfile","chromeExePath":exe,"userDataDir":root,"profileDirectory":directory});
                Some(Button::new(("account-open-scanned", index * 100000 + profile_index)).small()
                    .label(format!("打开 {label}")).disabled(self.busy)
                    .on_click(cx.listener(move |home, _, window, cx| home.request(request.clone(), "已打开 Chrome 资料", window, cx))))
            }),
        )).into_any_element()
    }
}

impl Render for AccountHome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_choices(window, cx);
        let table = self.table.read(cx).delegate();
        let data = table.data.clone();
        let visible = table.indices.len();
        let manually = matches!(table.sort, SortMode::Manual);
        let descending = table.descending;
        let selected = self.selection.read(cx).len();
        let active = self.selected(cx, |row| !row.archived);
        let openable = self.selected(cx, |row| !row.archived && row.available);
        let archived = self.selected(cx, |row| row.archived);
        let compact = cx.try_global::<CompactView>().is_some_and(|mode| mode.0);
        let active_count = data.rows.iter().filter(|row| !row.archived).count();
        let group = match &self.scope {
            Scope::Group(id) => data.groups.iter().find(|group| group.id == *id).cloned(),
            _ => None,
        };
        let title = match self.scope {
            Scope::All => "全部账号",
            Scope::Ungrouped => UNGROUPED,
            Scope::Archived => "已归档",
            Scope::Group(_) => group.as_ref().map_or("分组", |group| group.name.as_str()),
        }
        .to_owned();
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let tag = |text: String| div().text_color(muted).text_size(px(12.)).child(text);
        let scope_button =
            |index: usize, label: String, count: usize, scope: Scope, cx: &mut Context<Self>| {
                Button::new(("account-scope", index))
                    .small()
                    .label(format!("{label}  {count}"))
                    .when(self.scope == scope, |button| button.primary())
                    .on_click(cx.listener(move |home, _, window, cx| {
                        home.set_scope(scope.clone(), window, cx)
                    }))
            };

        div()
            .id("account-home")
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .on_key_down(cx.listener(|home, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.control && event.keystroke.key == "k" {
                    home.search.read(cx).focus_handle(cx).focus(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_size(px(24.)).font_semibold().child(title))
                            .child(tag(if self.loading {
                                "正在读取账号…".into()
                            } else {
                                format!("{visible} 个账号")
                            })),
                    )
                    .child(
                        div().w(px(310.)).max_w_full().child(
                            Input::new(&self.search)
                                .accessibility_id("account-search")
                                .aria_label("搜索账号")
                                .prefix(Icon::new(IconName::Search).small()),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(scope_button(
                        0,
                        "全部账号".into(),
                        active_count,
                        Scope::All,
                        cx,
                    ))
                    .child(scope_button(
                        1,
                        UNGROUPED.into(),
                        data.rows
                            .iter()
                            .filter(|row| !row.archived && row.group_id.is_none())
                            .count(),
                        Scope::Ungrouped,
                        cx,
                    ))
                    .child(scope_button(
                        2,
                        "已归档".into(),
                        data.rows.len() - active_count,
                        Scope::Archived,
                        cx,
                    ))
                    .children(data.groups.iter().enumerate().map(|(index, group)| {
                        scope_button(
                            index + 3,
                            group.name.clone(),
                            data.rows
                                .iter()
                                .filter(|row| {
                                    !row.archived && row.group_id.as_ref() == Some(&group.id)
                                })
                                .count(),
                            Scope::Group(group.id.clone()),
                            cx,
                        )
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("account-scan")
                            .small()
                            .label("扫描 Chrome")
                            .disabled(self.busy)
                            .on_click(cx.listener(|home, _, window, cx| {
                                home.request(json!({"type":"scan"}), "扫描已完成", window, cx)
                            })),
                    )
                    .child(
                        Button::new("account-new-group")
                            .small()
                            .label("新建分组")
                            .disabled(self.busy)
                            .on_click(
                                cx.listener(|home, _, window, cx| {
                                    home.edit_group(None, window, cx)
                                }),
                            ),
                    )
                    .when_some(group, |bar, group| {
                        let edit = group.clone();
                        bar.child(
                            Button::new("account-edit-group")
                                .small()
                                .label("编辑当前分组")
                                .disabled(self.busy)
                                .on_click(cx.listener(move |home, _, window, cx| {
                                    home.edit_group(Some(edit.clone()), window, cx)
                                })),
                        )
                        .child(
                            Button::new("account-delete-group")
                                .small()
                                .label("删除当前分组")
                                .disabled(self.busy)
                                .on_click(cx.listener(move |home, _, _, cx| {
                                    home.form = Some(Form::Delete(group.clone()));
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Select::new(&self.domain)
                            .small()
                            .w(px(150.))
                            .accessibility_label("邮箱域名"),
                    )
                    .child(
                        Select::new(&self.sort)
                            .small()
                            .w(px(130.))
                            .accessibility_label("账号排序"),
                    )
                    .child(
                        Button::new("account-sort-direction")
                            .small()
                            .disabled(manually)
                            .label(if descending { "降序" } else { "升序" })
                            .on_click(cx.listener(|home, _, _, cx| {
                                home.table.update(cx, |table, cx| {
                                    let delegate = table.delegate_mut();
                                    delegate.descending = !delegate.descending;
                                    delegate.sort_visible();
                                    cx.notify();
                                });
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("account-advanced")
                            .small()
                            .label(if self.advanced {
                                "收起筛选"
                            } else {
                                "高级筛选"
                            })
                            .on_click(cx.listener(|home, _, _, cx| {
                                home.advanced = !home.advanced;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("account-density")
                            .small()
                            .label(if compact {
                                "标准列表"
                            } else {
                                "紧凑列表"
                            })
                            .disabled(self.busy)
                            .on_click(
                                cx.listener(|home, _, window, cx| home.toggle_compact(window, cx)),
                            ),
                    ),
            )
            .when(self.advanced, |page| {
                page.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .p_2()
                        .border_1()
                        .border_color(border)
                        .rounded_md()
                        .child(
                            Input::new(&self.name)
                                .small()
                                .w(px(148.))
                                .aria_label("账号名称关键词"),
                        )
                        .child(
                            Input::new(&self.email)
                                .small()
                                .w(px(148.))
                                .aria_label("邮箱关键词"),
                        )
                        .child(
                            Select::new(&self.group_filter)
                                .small()
                                .w(px(122.))
                                .accessibility_label("按分组筛选"),
                        )
                        .child(
                            Select::new(&self.archive)
                                .small()
                                .w(px(132.))
                                .accessibility_label("归档状态")
                                .disabled(self.scope == Scope::Archived),
                        )
                        .child(
                            Select::new(&self.history)
                                .small()
                                .w(px(124.))
                                .accessibility_label("最近打开"),
                        )
                        .child(
                            Button::new("account-clear-filters")
                                .small()
                                .label("清除筛选")
                                .on_click(cx.listener(|home, _, window, cx| {
                                    for input in [&home.name, &home.email] {
                                        input.update(cx, |state, cx| {
                                            state.set_value("", window, cx)
                                        });
                                    }
                                    for field in [
                                        &home.domain,
                                        &home.group_filter,
                                        &home.archive,
                                        &home.history,
                                    ] {
                                        field.update(cx, |state, cx| {
                                            state.set_selected_index(
                                                Some(IndexPath::new(0)),
                                                window,
                                                cx,
                                            )
                                        });
                                    }
                                    home.apply_filters(true, cx);
                                })),
                        ),
                )
            })
            .when(self.form.is_some(), |page| page.child(self.render_form(cx)))
            .when(selected > 0 || manually, |page| {
                page.child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .border_1()
                        .border_color(border)
                        .rounded_md()
                        .child(tag(format!("已选择 {selected} 项")))
                        .child(
                            Button::new("account-open-selected")
                                .primary()
                                .small()
                                .label("打开所选账号")
                                .disabled(self.busy || openable.is_empty())
                                .on_click(cx.listener(move |home, _, window, cx| {
                                    home.operate("open", openable.clone(), None, window, cx)
                                })),
                        )
                        .child(
                            Button::new("account-move-selected")
                                .small()
                                .label("移动分组")
                                .disabled(self.busy || active.is_empty())
                                .on_click(cx.listener(|home, _, window, cx| {
                                    let ids = home.selected(cx, |row| !row.archived);
                                    home.move_group.update(cx, |state, cx| {
                                        state.set_selected_index(
                                            Some(IndexPath::new(0)),
                                            window,
                                            cx,
                                        )
                                    });
                                    home.form = Some(Form::Move(ids));
                                    home.error = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("account-archive-selected")
                                .small()
                                .label("归档选中")
                                .disabled(self.busy || active.is_empty())
                                .on_click(cx.listener(move |home, _, window, cx| {
                                    home.operate("archive", active.clone(), None, window, cx)
                                })),
                        )
                        .child(
                            Button::new("account-restore-selected")
                                .small()
                                .label("恢复选中")
                                .disabled(self.busy || archived.is_empty())
                                .on_click(cx.listener(move |home, _, window, cx| {
                                    home.operate("restore", archived.clone(), None, window, cx)
                                })),
                        )
                        .when(manually, |bar| {
                            bar.child(
                                Button::new("account-move-up")
                                    .small()
                                    .label("上移")
                                    .disabled(self.busy || selected != 1)
                                    .on_click(cx.listener(|home, _, window, cx| {
                                        home.reorder(-1, window, cx)
                                    })),
                            )
                            .child(
                                Button::new("account-move-down")
                                    .small()
                                    .label("下移")
                                    .disabled(self.busy || selected != 1)
                                    .on_click(cx.listener(|home, _, window, cx| {
                                        home.reorder(1, window, cx)
                                    })),
                            )
                        })
                        .child(
                            Button::new("account-clear-selection")
                                .small()
                                .label("清除选择")
                                .disabled(selected == 0)
                                .on_click(cx.listener(|home, _, _, cx| {
                                    home.selection.update(cx, |selection, cx| {
                                        selection.clear();
                                        cx.notify();
                                    });
                                    home.table.update(cx, |_, cx| cx.notify());
                                })),
                        ),
                )
            })
            .when_some(
                self.error.clone().or_else(|| self.scan_error.clone()),
                |page, error| {
                    page.child(
                        div()
                            .id("account-action-error")
                            .role(Role::Status)
                            .aria_label(error.clone())
                            .text_color(danger)
                            .child(error),
                    )
                },
            )
            .when_some(self.status.clone(), |page, status| {
                page.child(
                    div()
                        .id("account-action-status")
                        .role(Role::Status)
                        .aria_label(status.clone())
                        .text_color(muted)
                        .child(status),
                )
            })
            .when(self.busy, |page| {
                page.child(tag("正在处理账号操作…".into()))
            })
            .child(
                div().flex_1().min_h_0().min_w_0().child(
                    DataTable::new(&self.table)
                        .with_size(px(if compact { 30. } else { 39. }))
                        .header_row_height(px(38.))
                        .bordered(true),
                ),
            )
    }
}
