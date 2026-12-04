use crate::{
    account_model::{Account, Accounts, Group, UNGROUPED, reordered_ids},
    account_view::{AccountView, FilterField, FilterMode, FilterOp, FilterRule, ViewRow},
    backend::Backend,
    settings_page::CompactView,
    view_controls::{ViewControls, ViewControlsEvent},
};
use chrono::{Local, TimeZone};
use gpui_kit::base::StyledExt;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, IndexPath, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
    select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState},
    table::{Column, DataTable, TableDelegate, TableState},
};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, EventEmitter, Focusable, IntoElement, KeyDownEvent,
    ParentElement, Render, Role, SharedString, Stateful, Styled, WeakEntity, Window, div,
    prelude::*, px,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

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
        .searchable(true)
    })
}

fn group_counts(data: &Accounts, include_archived: bool) -> HashMap<Option<&str>, usize> {
    let mut counts = HashMap::new();
    for row in data
        .rows
        .iter()
        .filter(|row| include_archived || !row.archived)
    {
        *counts.entry(row.group_id.as_deref()).or_insert(0) += 1;
    }
    counts
}

fn account_columns(name_width: f32, expanded: bool) -> Vec<Column> {
    let mut columns = vec![
        Column::new("selection", "").width(38.).resizable(false),
        Column::new("account", "账号 / 邮箱")
            .width(name_width)
            .resizable(false),
        Column::new("group", "分组").width(104.).resizable(false),
        Column::new("status", "环境状态")
            .width(106.)
            .resizable(false),
    ];
    if expanded {
        columns.push(
            Column::new("environment", "所属环境")
                .width(120.)
                .resizable(false),
        );
        columns.push(
            Column::new("recent", "最近打开")
                .width(140.)
                .resizable(false),
        );
    }
    columns.push(Column::new("action", "操作").width(80.).resizable(false));
    columns
}

struct AccountTable {
    data: Arc<Accounts>,
    rows: Vec<ViewRow>,
    indices: Vec<usize>,
    matched_count: usize,
    columns: Vec<Column>,
    name_width: f32,
    expanded: bool,
    selection: Entity<Selection>,
    home: WeakEntity<AccountHome>,
}

impl AccountTable {
    fn new(selection: Entity<Selection>, home: WeakEntity<AccountHome>) -> Self {
        Self {
            data: Arc::new(Accounts::default()),
            rows: Vec::new(),
            indices: Vec::new(),
            matched_count: 0,
            columns: account_columns(220., false),
            name_width: 220.,
            expanded: false,
            selection,
            home,
        }
    }

    fn visible_account(&self, row: usize) -> Option<(usize, &Account)> {
        let ViewRow::Account(index) = *self.rows.get(row)? else {
            return None;
        };
        Some((index, self.data.rows.get(index)?))
    }

    fn filter(&mut self, view: &AccountView, query: &str) {
        let now = Local::now();
        let today = now
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .and_then(|time| Local.from_local_datetime(&time).earliest())
            .map_or(now.timestamp() - 86400, |time| time.timestamp());
        let projection = view.project(&self.data, query, now.timestamp(), today);
        self.indices = projection.visible_indices;
        self.rows = projection.rows;
        self.matched_count = projection.matched_count;
    }

    fn reorder_scope(&self, id: &str) -> Vec<usize> {
        self.rows
            .split(|row| matches!(row, ViewRow::Group(_)))
            .find(|rows| {
                rows.iter()
                    .any(|row| matches!(row, ViewRow::Account(i) if self.data.rows[*i].id == id))
            })
            .into_iter()
            .flatten()
            .filter_map(|row| match row {
                ViewRow::Account(i) => Some(*i),
                _ => None,
            })
            .collect()
    }

    fn display(row: &Account, column: usize) -> String {
        if column == 5 {
            return row
                .last_opened
                .and_then(|time| Local.timestamp_opt(time, 0).single())
                .map(|time| time.format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_else(|| "—".into());
        }
        match column {
            1 => &row.name,
            2 => &row.group,
            3 => row.environment_status.label(),
            4 => &row.environment,
            _ => "",
        }
        .into()
    }
}

impl TableDelegate for AccountTable {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, index: usize, _: &App) -> Column {
        self.columns[index].clone()
    }

    fn render_tr(
        &mut self,
        row: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        if let Some(ViewRow::Group(group)) = self.rows.get(row) {
            let background = cx.theme().tokens.table_head.opacity(0.65);
            return div()
                .id(format!("account-group-{}", group.key))
                .bg(background);
        }
        div().id(("account-table-row", row))
    }

    fn render_th(
        &mut self,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        if column != 0 {
            return div()
                .text_size(px(13.))
                .text_color(cx.theme().muted_foreground)
                .child(self.columns[column].name.clone())
                .into_any_element();
        }
        let selected = self.selection.read(cx).len();
        let row_count = self.indices.len();
        let table = cx.entity().downgrade();
        Checkbox::new("select-visible")
            .accessibility_label("选择当前结果")
            .disabled(row_count == 0)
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
        if let Some(ViewRow::Group(group)) = self.rows.get(row) {
            if column != 1 {
                return div().into_any_element();
            }
            let home = self.home.clone();
            let key = group.key.clone();
            let action = if group.collapsed { "展开" } else { "折叠" };
            let label = format!("{action}{}，{} 个账号", group.label, group.count);
            let chevron = if group.collapsed {
                IconName::ChevronRight
            } else {
                IconName::ChevronDown
            };
            let theme = cx.theme();
            return Button::new("account-view-group-toggle")
                .ghost()
                .small()
                .w_full()
                .h(px(26.))
                .px(px(6.))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Icon::new(chevron)
                                .size(px(14.))
                                .flex_shrink_0()
                                .text_color(theme.muted_foreground),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .font_semibold()
                                .child(group.label.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .rounded_full()
                                .bg(theme.muted)
                                .px(px(6.))
                                .text_size(px(12.))
                                .text_color(theme.muted_foreground)
                                .child(group.count.to_string()),
                        ),
                )
                .aria_expanded(!group.collapsed)
                .accessibility_label(label.clone())
                .tooltip(label)
                .on_click(move |_, _, cx| {
                    let _ = home.update(cx, |home, cx| {
                        let mut view = home.view.clone();
                        if !view.collapsed.remove(&key) {
                            view.collapsed.insert(key.clone());
                        }
                        home.set_view(view, false, cx);
                    });
                })
                .into_any_element();
        }
        let Some((account_index, account)) = self.visible_account(row) else {
            return div().into_any_element();
        };
        let account_label = || {
            format!(
                "{} · {} · {}",
                account.name, account.environment, account.profile
            )
        };
        if column == 0 {
            let selection = self.selection.clone();
            let id = account.id.clone();
            let table = cx.entity().downgrade();
            return Checkbox::new(("account-selection", account_index))
                .accessibility_label(format!("选择 {}", account_label()))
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
        if column == 1 {
            let home = self.home.clone();
            let id = account.id.clone();
            let compact = cx.try_global::<CompactView>().is_some_and(|mode| mode.0);
            let subtitle = if account.email.is_empty() || account.email == account.name {
                account.profile.clone()
            } else {
                account.email.clone()
            };
            return div()
                .min_w_0()
                .flex()
                .flex_col()
                .justify_center()
                .items_start()
                .child(
                    Button::new(("account-details", account_index))
                        .ghost()
                        .xsmall()
                        .child(
                            div()
                                .text_size(px(13.))
                                .truncate()
                                .child(account.name.clone()),
                        )
                        .accessibility_label(format!("查看 {} 的详情", account_label()))
                        .tooltip(account_label())
                        .justify_start()
                        .max_w_full()
                        .on_click(move |_, _, cx| {
                            let _ = home.update(cx, |home, cx| {
                                home.form = Some(Form::Details(id.clone()));
                                home.error = None;
                                cx.notify();
                            });
                        }),
                )
                .when(!compact, |cell| {
                    cell.child(
                        div()
                            .pl_1()
                            .max_w_full()
                            .text_size(px(12.))
                            .truncate()
                            .text_color(cx.theme().muted_foreground)
                            .child(subtitle),
                    )
                })
                .into_any_element();
        }
        if column + 1 == self.columns.len() {
            let home = self.home.clone();
            let id = account.id.clone();
            let busy = home.upgrade().is_some_and(|home| home.read(cx).busy);
            let action = if account.archived { "restore" } else { "open" };
            return Button::new(("account-action", account_index))
                .small()
                .label(if account.archived {
                    "恢复"
                } else if account.available {
                    "打开"
                } else {
                    "不可用"
                })
                .disabled(busy || (!account.archived && !account.available))
                .accessibility_label(format!(
                    "{} {}",
                    if account.archived { "恢复" } else { "打开" },
                    account_label()
                ))
                .on_click(move |_, window, cx| {
                    let _ = home.update(cx, |home, cx| {
                        home.operate(action, vec![id.clone()], None, window, cx)
                    });
                })
                .into_any_element();
        }
        div()
            .text_size(px(13.))
            .truncate()
            .child(Self::display(account, column))
            .into_any_element()
    }

    fn cell_label(&self, row: usize, column: usize, _: &App) -> Option<SharedString> {
        let (_, account) = self.visible_account(row)?;
        (column != 0 && column + 1 != self.columns.len())
            .then(|| Self::display(account, column).into())
    }
}

enum Form {
    Groups,
    Details(String),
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
    group_name: Entity<InputState>,
    group_query: Entity<InputState>,
    table: Entity<TableState<AccountTable>>,
    selection: Entity<Selection>,
    view: AccountView,
    controls: Entity<ViewControls>,
    move_group: Entity<Choices>,
    choices_dirty: bool,
    form: Option<Form>,
    status: Option<String>,
    tracked_job: Option<String>,
    job_feedback: Option<String>,
    error: Option<String>,
    scan_error: Option<String>,
    loading: bool,
    busy: bool,
}

pub(crate) enum AccountHomeEvent {
    ShowJob(String),
}

impl EventEmitter<AccountHomeEvent> for AccountHome {}

impl AccountHome {
    pub(crate) fn new(backend: Backend, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索账号、邮箱、Profile 或环境"));
        let group_name = cx.new(|cx| InputState::new(window, cx).placeholder("例如 项目协作"));
        let group_query = cx.new(|cx| InputState::new(window, cx).placeholder("查找分组名称"));
        cx.subscribe(&group_query, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let selection = cx.new(|_| Selection::new());
        let parent = cx.entity().downgrade();
        let (view, view_error) = match backend.account_view() {
            Ok(Some(value)) => match serde_json::from_value::<AccountView>(value) {
                Ok(view) => (view, None),
                Err(_) => (
                    AccountView::from_legacy_sort(&backend.account_sort_mode()),
                    Some("无法读取已保存的账号视图".into()),
                ),
            },
            Ok(None) => (
                AccountView::from_legacy_sort(&backend.account_sort_mode()),
                None,
            ),
            Err(error) => (
                AccountView::from_legacy_sort(&backend.account_sort_mode()),
                Some(error),
            ),
        };
        let controls = cx.new(|_| ViewControls::new(view.clone()));
        cx.subscribe(
            &controls,
            |home, _, ViewControlsEvent::Changed(view), cx| {
                home.apply_view_change(view.clone(), true, cx);
            },
        )
        .detach();
        let table = cx.new(|cx| {
            let delegate = AccountTable::new(selection.clone(), parent);
            TableState::new(delegate, window, cx)
                .row_selectable(false)
                .cell_selectable(false)
                .col_selectable(false)
                .col_movable(false)
        });
        let move_group = choices(vec![choice("", UNGROUPED)], window, cx);
        cx.subscribe_in(
            &move_group,
            window,
            |_, _, _: &SelectEvent<SearchableVec<Choice>>, _, cx| cx.notify(),
        )
        .detach();
        cx.subscribe_in(&search, window, |home, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                home.apply_filters(true, cx);
            }
        })
        .detach();
        cx.observe(&selection, |_, _, cx| cx.notify()).detach();

        let mut home = Self {
            backend,
            search,
            group_name,
            group_query,
            table,
            selection,
            view,
            controls,
            move_group,
            choices_dirty: true,
            form: None,
            status: None,
            tracked_job: None,
            job_feedback: None,
            error: view_error,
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
        let job_feedback = self.tracked_job.as_ref().and_then(|id| {
            state["jobs"]
                .as_array()?
                .iter()
                .find(|job| job["id"] == id.as_str())
                .map(|job| {
                    format!(
                        "打开 Chrome · {} · {}/{}",
                        crate::jobs::job_status(job),
                        job["completed"].as_u64().unwrap_or(0),
                        job["total"].as_u64().unwrap_or(0)
                    )
                })
        });
        let job_changed = job_feedback != self.job_feedback;
        self.job_feedback = job_feedback;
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
        let notify = self.loading || scan_error != self.scan_error || job_changed;
        self.loading = false;
        self.scan_error = scan_error;
        if reload {
            self.choices_dirty |= previous.groups != data.groups;
            let data = Arc::new(data);
            self.table
                .update(cx, |table, _| table.delegate_mut().data = data.clone());
            self.controls
                .update(cx, |controls, cx| controls.set_accounts(data, cx));
            self.apply_filters(false, cx);
        } else if notify {
            cx.notify();
        }
    }

    fn apply_filters(&mut self, reset: bool, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().to_string();
        self.table.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.filter(&self.view, &query);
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

    fn apply_view_change(&mut self, view: AccountView, reset: bool, cx: &mut Context<Self>) {
        self.view = view;
        let mut saved = self.view.clone();
        saved.filters.retain(FilterRule::is_active);
        self.error = serde_json::to_value(&saved)
            .map_err(|error| error.to_string())
            .and_then(|value| self.backend.save_account_view(&value))
            .err();
        self.apply_filters(reset, cx);
    }

    fn set_view(&mut self, view: AccountView, reset: bool, cx: &mut Context<Self>) {
        self.controls
            .update(cx, |controls, cx| controls.set_view(view.clone(), cx));
        self.apply_view_change(view, reset, cx);
    }

    fn update_choices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.choices_dirty {
            return;
        }
        self.choices_dirty = false;
        let data = self.table.read(cx).delegate().data.clone();
        let mut targets = vec![choice("", UNGROUPED)];
        targets.extend(
            data.groups
                .iter()
                .map(|group| choice(&group.id, group.name.clone())),
        );
        self.move_group.update(cx, |state, cx| {
            state.set_items(SearchableVec::new(targets), window, cx)
        });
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
        self.tracked_job = None;
        self.job_feedback = None;
        let backend = self.backend.clone();
        let scan = request["type"] == "scan";
        let groups = request["type"] == "saveGroup" || request["type"] == "removeGroup";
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
                        } else if groups {
                            home.form = Some(Form::Groups);
                        } else if !keep_form {
                            home.form = None;
                        }
                        if !keep_selection {
                            home.selection.update(cx, |selection, cx| {
                                selection.clear();
                                cx.notify();
                            });
                        }
                        if launches {
                            home.tracked_job = result["jobId"].as_str().map(str::to_owned);
                            home.job_feedback = None;
                        }
                        home.status = Some(
                            result["message"]
                                .as_str()
                                .map(str::to_owned)
                                .unwrap_or_else(|| {
                                    if launches && result["jobId"].is_string() {
                                        "打开任务已提交".into()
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
        self.group_name.read(cx).focus_handle(cx).focus(window, cx);
        self.error = None;
        cx.notify();
    }

    fn reorder(&mut self, direction: isize, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected(cx, |_| true);
        let [id] = selected.as_slice() else { return };
        let table = self.table.read(cx).delegate();
        if let Some(ids) = reordered_ids(&table.data, &table.reorder_scope(id), id, direction) {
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
            .label(
                if matches!(
                    self.form,
                    Some(Form::Groups | Form::Scan { .. } | Form::Details(_))
                ) {
                    "关闭"
                } else {
                    "返回"
                },
            )
            .disabled(self.busy)
            .on_click(cx.listener(|home, _, _, cx| {
                home.form = if matches!(home.form, Some(Form::Group { .. } | Form::Delete(_))) {
                    Some(Form::Groups)
                } else {
                    None
                };
                home.error = None;
                cx.notify();
            }));
        match self.form.as_ref() {
            Some(Form::Groups) => {
                let data = self.table.read(cx).delegate().data.clone();
                let counts = group_counts(&data, true);
                let needle = self.group_query.read(cx).value().trim().to_lowercase();
                let mut groups: Vec<_> = data
                    .groups
                    .iter()
                    .filter(|group| group.name.to_lowercase().contains(&needle))
                    .collect();
                groups.sort_by_cached_key(|group| group.name.to_lowercase());
                form = form
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().font_semibold().child("分组管理"))
                            .child(close),
                    )
                    .child(
                        Button::new("create-account-group")
                            .primary()
                            .small()
                            .label("新建分组")
                            .on_click(
                                cx.listener(|home, _, window, cx| {
                                    home.edit_group(None, window, cx)
                                }),
                            ),
                    )
                    .child(
                        div().h(px(34.)).flex_none().child(
                            Input::new(&self.group_query)
                                .small()
                                .aria_label("查找分组名称"),
                        ),
                    )
                    .when(needle.is_empty(), |form| {
                        form.child(div().text_sm().child(format!(
                            "未分组 · {} 个账号",
                            counts.get(&None).copied().unwrap_or(0)
                        )))
                    })
                    .when(groups.is_empty() && !needle.is_empty(), |form| {
                        form.child("没有匹配的分组")
                    })
                    .children(groups.into_iter().map(|group| {
                        let view = group.id.clone();
                        let rename = group.clone();
                        let remove = group.clone();
                        let count = counts.get(&Some(group.id.as_str())).copied().unwrap_or(0);
                        div()
                            .py_2()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .font_medium()
                                    .child(format!("{} · {count} 个账号", group.name)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "view-group-{}",
                                            group.id
                                        )))
                                        .small()
                                        .label("筛选该组")
                                        .on_click(
                                            cx.listener(move |home, _, _, cx| {
                                                let mut config = home.view.clone();
                                                config.filter_mode = FilterMode::All;
                                                config.filters = vec![FilterRule {
                                                    field: FilterField::Group,
                                                    op: FilterOp::Equals,
                                                    value: view.clone(),
                                                }];
                                                home.form = None;
                                                home.set_view(config, true, cx);
                                            }),
                                        ),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "edit-group-{}",
                                            group.id
                                        )))
                                        .small()
                                        .label("编辑")
                                        .on_click(
                                            cx.listener(move |home, _, window, cx| {
                                                home.edit_group(Some(rename.clone()), window, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "delete-group-{}",
                                            group.id
                                        )))
                                        .small()
                                        .label("删除")
                                        .on_click(
                                            cx.listener(move |home, _, _, cx| {
                                                home.form = Some(Form::Delete(remove.clone()));
                                                cx.notify();
                                            }),
                                        ),
                                    ),
                            )
                    }));
            }
            Some(Form::Details(id)) => {
                form = form.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().font_semibold().child("账号详情"))
                        .child(close),
                );
                if let Some(account) = self
                    .table
                    .read(cx)
                    .delegate()
                    .data
                    .rows
                    .iter()
                    .find(|row| row.id == *id)
                {
                    let recent = account
                        .last_opened
                        .and_then(|time| Local.timestamp_opt(time, 0).single())
                        .map(|time| time.format("%Y-%m-%d %H:%M").to_string())
                        .unwrap_or_else(|| "从未打开".into());
                    let fields = [
                        ("账号", account.name.clone()),
                        ("邮箱", account.email.clone()),
                        ("分组", account.group.clone()),
                        ("Chrome Profile", account.profile.clone()),
                        ("环境", account.environment.clone()),
                        ("环境状态", account.environment_status.label().into()),
                        ("数据目录", account.data_dir.clone()),
                        ("最近打开", recent),
                    ];
                    for (label, value) in fields {
                        let copy = value.clone();
                        form = form.child(
                            div()
                                .py_1()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(label),
                                        )
                                        .when(
                                            (label == "邮箱" || label == "数据目录")
                                                && !value.is_empty(),
                                            |line| {
                                                line.child(
                                                    Button::new(SharedString::from(format!(
                                                        "copy-account-field-{label}"
                                                    )))
                                                    .ghost()
                                                    .xsmall()
                                                    .label("复制")
                                                    .on_click(move |_, _, cx| {
                                                        cx.write_to_clipboard(
                                                            gpui_kit::ClipboardItem::new_string(
                                                                copy.clone(),
                                                            ),
                                                        )
                                                    }),
                                                )
                                            },
                                        ),
                                )
                                .child(div().text_sm().child(if value.is_empty() {
                                    "—".into()
                                } else {
                                    value
                                })),
                        );
                    }
                } else {
                    form = form.child("当前账号已不在列表中");
                }
            }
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
                                if name == UNGROUPED || home.table.read(cx).delegate().data.groups.iter().any(|group| {
                                    Some(&group.id) != id.as_ref() && group.name.trim().to_lowercase() == name.to_lowercase()
                                }) {
                                    home.error = Some("该分组名称已存在，请使用其他名称".into());
                                    cx.notify();
                                    return;
                                }
                                home.request(json!({"type":"saveGroup","group":{"id": id.as_deref().unwrap_or(""),"name":name,"color":shade}}), "分组已保存", window, cx);
                            })),
                    ));
            }
            Some(Form::Delete(group)) => {
                let id = group.id.clone();
                let count = group_counts(&self.table.read(cx).delegate().data, true)
                    .get(&Some(group.id.as_str()))
                    .copied()
                    .unwrap_or(0);
                form = form
                    .child(format!(
                        "删除「{}」后，其中 {count} 个账号及关联环境将移到未分组。",
                        group.name,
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
                    .child(
                        Select::new(&self.move_group)
                            .accessibility_label("目标分组")
                            .placeholder("请选择目标分组"),
                    )
                    .child(
                        div().flex().gap_2().child(close).child(
                            Button::new("account-confirm-move")
                                .primary()
                                .small()
                                .label("移动")
                                .disabled(
                                    self.busy
                                        || self.move_group.read(cx).selected_value().is_none(),
                                )
                                .on_click(cx.listener(move |home, _, window, cx| {
                                    let Some(group) =
                                        home.move_group.read(cx).selected_value().cloned()
                                    else {
                                        home.error = Some("请选择目标分组".into());
                                        cx.notify();
                                        return;
                                    };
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
        let width = f32::from(window.viewport_size().width);
        let rail = crate::shell::sidebar_width(width);
        let expanded = width >= 1140.;
        let extra_width = if expanded { 260. } else { 0. };
        let name_width = (width - rail - 32. - 38. - 104. - 106. - 80. - 16. - extra_width)
            .max(170.)
            .floor();
        if self.table.read(cx).delegate().name_width != name_width
            || self.table.read(cx).delegate().expanded != expanded
        {
            self.table.update(cx, |table, cx| {
                let delegate = table.delegate_mut();
                delegate.columns = account_columns(name_width, expanded);
                delegate.name_width = name_width;
                delegate.expanded = expanded;
                table.refresh(cx);
            });
        }
        let table = self.table.read(cx).delegate();
        let visible = table.indices.len();
        let matched = table.matched_count;
        let total = table.data.rows.len();
        let has_rows = !table.rows.is_empty();
        let manually = self.view.is_manual();
        let selection = self.selection.read(cx);
        let selected = selection.len();
        let manual_scope = if manually && selected == 1 {
            table.reorder_scope(selection.iter().next().unwrap())
        } else {
            Vec::new()
        };
        let manual_position = manual_scope
            .iter()
            .position(|index| selection.contains(&table.data.rows[*index].id));
        let manual_count = manual_scope.len();
        let active = self.selected(cx, |row| !row.archived);
        let openable = self.selected(cx, |row| !row.archived && row.available);
        let archived = self.selected(cx, |row| row.archived);
        let compact = cx.try_global::<CompactView>().is_some_and(|mode| mode.0);
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let surface = cx.theme().background;
        let highlighted = cx.theme().secondary;
        let filtered = self.view.filters.iter().any(FilterRule::is_active)
            || !self.search.read(cx).value().trim().is_empty();

        div()
            .id("account-home")
            .relative()
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .on_key_down(cx.listener(|home, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && home.form.is_some() && !home.busy {
                    home.form = None;
                    home.error = None;
                    cx.notify();
                    cx.stop_propagation();
                } else if event.keystroke.modifiers.control
                    && event.keystroke.key == "k"
                    && home.form.is_none()
                {
                    home.search.read(cx).focus_handle(cx).focus(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(div().text_size(px(23.)).font_semibold().child("账号管理"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("account-manage-groups")
                                    .small()
                                    .label("分组管理")
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|home, _, window, cx| {
                                        home.form = Some(Form::Groups);
                                        home.error = None;
                                        home.group_query
                                            .read(cx)
                                            .focus_handle(cx)
                                            .focus(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("account-scan")
                                    .small()
                                    .primary()
                                    .label("扫描 Chrome")
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|home, _, window, cx| {
                                        home.request(
                                            json!({"type":"scan"}),
                                            "扫描已完成",
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("account-view-toolbar")
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.controls.clone())
                    .child(div().flex_1())
                    .child(
                        div().min_w(px(155.)).max_w(px(320.)).flex_1().child(
                            Input::new(&self.search)
                                .small()
                                .cleanable(true)
                                .accessibility_id("account-search")
                                .aria_label("搜索账号")
                                .prefix(Icon::new(IconName::Search).small()),
                        ),
                    )
                    .child(
                        Button::new("account-density")
                            .ghost()
                            .small()
                            .label(if compact {
                                "标准行高"
                            } else {
                                "紧凑行高"
                            })
                            .disabled(self.busy)
                            .on_click(
                                cx.listener(|home, _, window, cx| home.toggle_compact(window, cx)),
                            ),
                    ),
            )
            .when(selected > 0, |page| {
                page.child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .rounded_md()
                        .bg(highlighted)
                        .px_2()
                        .py_1()
                        .child(
                            div()
                                .text_sm()
                                .font_medium()
                                .child(format!("已选 {selected} 项")),
                        )
                        .when(!openable.is_empty(), |bar| {
                            bar.child(
                                Button::new("account-open-selected")
                                    .primary()
                                    .small()
                                    .label(if openable.len() == selected {
                                        "批量打开".into()
                                    } else {
                                        format!("打开 {} 个可用账号", openable.len())
                                    })
                                    .disabled(self.busy)
                                    .on_click(cx.listener(move |home, _, window, cx| {
                                        home.operate("open", openable.clone(), None, window, cx);
                                    })),
                            )
                        })
                        .when(!active.is_empty(), |bar| {
                            bar.child(
                                Button::new("account-move-selected")
                                    .small()
                                    .label("移动分组")
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|home, _, window, cx| {
                                        let ids = home.selected(cx, |row| !row.archived);
                                        home.move_group.update(cx, |state, cx| {
                                            state.set_selected_index(None, window, cx)
                                        });
                                        home.form = Some(Form::Move(ids));
                                        home.error = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("account-archive-selected")
                                    .small()
                                    .label("归档")
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|home, _, window, cx| {
                                        let ids = home.selected(cx, |row| !row.archived);
                                        home.operate("archive", ids, None, window, cx);
                                    })),
                            )
                        })
                        .when(!archived.is_empty(), |bar| {
                            bar.child(
                                Button::new("account-restore-selected")
                                    .small()
                                    .label("恢复归档")
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|home, _, window, cx| {
                                        let ids = home.selected(cx, |row| row.archived);
                                        home.operate("restore", ids, None, window, cx);
                                    })),
                            )
                        })
                        .when(manually && selected == 1, |bar| {
                            bar.children([(-1, "上移"), (1, "下移")].into_iter().enumerate().map(
                                |(index, (direction, text))| {
                                    Button::new(("account-reorder", index))
                                        .small()
                                        .label(text)
                                        .disabled(
                                            self.busy
                                                || manual_position
                                                    .and_then(|position| {
                                                        position.checked_add_signed(direction)
                                                    })
                                                    .is_none_or(|position| {
                                                        position >= manual_count
                                                    }),
                                        )
                                        .on_click(cx.listener(move |home, _, window, cx| {
                                            home.reorder(direction, window, cx)
                                        }))
                                },
                            ))
                        })
                        .child(
                            Button::new("account-clear-selection")
                                .ghost()
                                .small()
                                .label("取消选择")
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
                            .flex_none()
                            .id("account-action-error")
                            .role(Role::Status)
                            .aria_label(error.clone())
                            .text_sm()
                            .text_color(danger)
                            .child(error),
                    )
                },
            )
            .when_some(
                self.job_feedback.clone().or_else(|| self.status.clone()),
                |page, status| {
                    page.child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("account-action-status")
                                    .role(Role::Status)
                                    .aria_label(status.clone())
                                    .text_sm()
                                    .text_color(muted)
                                    .child(status),
                            )
                            .when_some(self.tracked_job.clone(), |line, id| {
                                line.child(
                                    Button::new("account-view-job")
                                        .ghost()
                                        .small()
                                        .label("查看任务")
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.emit(AccountHomeEvent::ShowJob(id.clone()))
                                        })),
                                )
                            }),
                    )
                },
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .when(has_rows, |area| {
                        area.child(
                            DataTable::new(&self.table)
                                .with_size(px(if compact {
                                    34.
                                } else if self.view.group_by.is_some() {
                                    48.
                                } else {
                                    53.
                                }))
                                .header_row_height(px(36.))
                                .bordered(true),
                        )
                    })
                    .when(!has_rows, |area| {
                        area.child(
                            div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .border_1()
                                .border_color(border)
                                .rounded_md()
                                .text_color(muted)
                                .text_sm()
                                .child(if self.loading {
                                    "正在读取账号…"
                                } else if filtered {
                                    "没有匹配的账号，可调整或清除筛选。"
                                } else {
                                    "暂无账号。点击「扫描 Chrome」查找本机资料。"
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .justify_between()
                    .text_color(muted)
                    .text_sm()
                    .child(if visible == matched {
                        format!("显示 {visible} 个账号 · 共 {total} 个（含归档）")
                    } else {
                        format!("显示 {visible} 个账号 · {matched} 个符合条件")
                    })
                    .child(if self.busy {
                        "正在处理…"
                    } else {
                        "Ctrl + K 搜索"
                    }),
            )
            .when(self.form.is_some(), |page| {
                page.child(
                    div()
                        .id("account-sheet-overlay")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .bg(gpui_kit::black().opacity(0.35))
                        .flex()
                        .justify_end()
                        .child(
                            div()
                                .id("account-sheet")
                                .w(px(348.))
                                .max_w_full()
                                .h_full()
                                .min_h_0()
                                .overflow_y_scroll()
                                .bg(surface)
                                .border_l_1()
                                .border_color(border)
                                .p_3()
                                .when_some(self.error.clone(), |panel, error| {
                                    panel.child(
                                        div().text_color(danger).text_sm().pb_2().child(error),
                                    )
                                })
                                .child(self.render_form(cx)),
                        ),
                )
            })
    }
}
