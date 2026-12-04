use crate::Options;
use crate::model::{Account, Accounts};
use gpui_kit::base::StyledExt;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
    table::{Column, ColumnSort, DataTable, TableDelegate, TableState},
};
use gpui_kit::{
    App, Context, Entity, Focusable, IntoElement, KeyDownEvent, ParentElement, Render, Role,
    SharedString, Styled, Window, div, prelude::*, px, rgb,
};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const UNGROUPED: &str = "未分组";

#[derive(Clone, PartialEq)]
enum Scope {
    All,
    Ungrouped,
    Archived,
    Group(String),
}

impl Scope {
    fn label(&self) -> &str {
        match self {
            Self::All => "全部账号",
            Self::Ungrouped => UNGROUPED,
            Self::Archived => "已归档",
            Self::Group(group) => group,
        }
    }

    fn includes(&self, row: &Account) -> bool {
        if self == &Self::Archived {
            return row.archived;
        }
        !row.archived
            && match self {
                Self::Ungrouped => row.group == UNGROUPED,
                Self::Group(group) => row.group == *group,
                _ => true,
            }
    }
}

type Selection = HashSet<usize>;

struct AccountTable {
    data: Option<Arc<Accounts>>,
    indices: Vec<usize>,
    columns: [Column; 7],
    sort: (usize, ColumnSort),
    selection: Entity<Selection>,
}

impl AccountTable {
    fn new(selection: Entity<Selection>) -> Self {
        Self {
            data: None,
            indices: Vec::new(),
            columns: [
                Column::new("selection", "").width(42.).resizable(false),
                Column::new("name", "账号").width(155.).ascending(),
                Column::new("email", "邮箱").width(222.).sortable(),
                Column::new("group", "分组").width(120.).sortable(),
                Column::new("profile", "Chrome 资料").width(138.).sortable(),
                Column::new("environment", "环境").width(116.).sortable(),
                Column::new("status", "状态").width(90.).sortable(),
            ],
            sort: (1, ColumnSort::Ascending),
            selection,
        }
    }

    fn visible_account(&self, row: usize) -> Option<(usize, &Account)> {
        let index = *self.indices.get(row)?;
        Some((index, self.data.as_ref()?.rows.get(index)?))
    }

    fn filter(&mut self, scope: &Scope, query: &str) {
        let query = query.trim().to_lowercase();
        self.indices.clear();
        if let Some(data) = self.data.as_ref() {
            self.indices
                .extend(data.rows.iter().enumerate().filter_map(|(index, row)| {
                    let matches = query.is_empty()
                        || [&row.name, &row.email, &row.profile, &row.group]
                            .iter()
                            .any(|text| text.to_lowercase().contains(&query));
                    (scope.includes(row) && matches).then_some(index)
                }));
        }
        self.sort_visible();
    }

    fn sort_visible(&mut self) {
        let Some(data) = self.data.as_ref() else {
            return;
        };
        let (column, sort) = match self.sort {
            (_, ColumnSort::Default) => (1, ColumnSort::Ascending),
            sorting => sorting,
        };
        self.indices.sort_by(|left, right| {
            let left = &data.rows[*left];
            let right = &data.rows[*right];
            let order = Self::cell(left, column).cmp(Self::cell(right, column));
            let order = if sort == ColumnSort::Descending {
                order.reverse()
            } else {
                order
            };
            order.then_with(|| left.id.cmp(&right.id))
        });
    }

    fn cell(row: &Account, column: usize) -> &str {
        match column {
            1 => &row.name,
            2 => &row.email,
            3 => &row.group,
            4 => &row.profile,
            5 => &row.environment,
            6 if row.archived => "已归档",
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
        self.sort = (column, sort);
        self.sort_visible();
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
                            selection.extend(delegate.indices.iter().copied());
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
            let table = cx.entity().downgrade();
            return Checkbox::new(("account-selection", account_index))
                .accessibility_label(format!("选择 {}", account.name))
                .checked(selection.read(cx).contains(&account_index))
                .on_click(move |checked, _, cx| {
                    selection.update(cx, |selection, cx| {
                        if *checked {
                            selection.insert(account_index);
                        } else {
                            selection.remove(&account_index);
                        }
                        cx.notify();
                    });
                    let _ = table.update(cx, |_, cx| cx.notify());
                })
                .into_any_element();
        }
        let text = Self::cell(account, column);
        div()
            .truncate()
            .when(column == 1, |cell| cell.font_semibold())
            .when(
                column == 6 && account.running && !account.archived,
                |cell| cell.text_color(rgb(0x13764e)),
            )
            .child(SharedString::from(
                if text.is_empty() { "—" } else { text }.to_owned(),
            ))
            .into_any_element()
    }

    fn cell_label(&self, row: usize, column: usize, _: &App) -> Option<SharedString> {
        let (_, account) = self.visible_account(row)?;
        (column != 0).then(|| Self::cell(account, column).to_owned().into())
    }
}

pub struct AccountHome {
    input: Entity<InputState>,
    table: Entity<TableState<AccountTable>>,
    selection: Entity<Selection>,
    scope: Scope,
    scopes: Vec<(Scope, usize)>,
    status: Option<String>,
    loading: bool,
    opening: bool,
    ready_file: Option<PathBuf>,
    metrics_file: Option<PathBuf>,
    query_file: Option<PathBuf>,
}

impl AccountHome {
    pub(crate) fn new(
        options: Options,
        started: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索账号、邮箱、资料或分组"));
        input.read(cx).focus_handle(cx).focus(window, cx);
        let selection = cx.new(|_| Selection::new());
        let table = cx.new(|cx| {
            TableState::new(AccountTable::new(selection.clone()), window, cx)
                .col_selectable(false)
                .col_movable(false)
        });
        cx.observe(&selection, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&input, window, |home, input, event, window, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let started = Instant::now();
            let query = input.read(cx).value();
            home.update_filter(&query, cx);
            if let Some(file) = home.metrics_file.clone() {
                let visible = home.table.read(cx).delegate().indices.len();
                after_draw(window, move || {
                    let millis = started.elapsed().as_secs_f64() * 1_000.;
                    if let Ok(mut output) = OpenOptions::new().create(true).append(true).open(file)
                    {
                        let _ = writeln!(output, "search={millis:.3} visible={visible}");
                    }
                });
            }
        })
        .detach();
        let load = cx.background_spawn(async move { Accounts::load(options.fixture) });
        cx.spawn_in(window, async move |home, cx| {
            let result = load.await;
            let _ = home.update_in(cx, |home, window, cx| {
                home.loading = false;
                match result {
                    Ok(data) => {
                        home.scopes = Self::scopes(&data.rows);
                        home.table.update(cx, |table, _| {
                            table.delegate_mut().data = Some(Arc::new(data));
                        });
                        let query = home.input.read(cx).value();
                        home.update_filter(&query, cx);
                        if let Some(file) = home.ready_file.take() {
                            after_draw(window, move || {
                                let millis = started.elapsed().as_secs_f64() * 1_000.;
                                let _ = fs::write(file, format!("{millis:.3}\n"));
                            });
                        }
                        if let Some(file) = home.query_file.take() {
                            home.await_benchmark_query(file, window, cx);
                        }
                    }
                    Err(error) => home.status = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        Self {
            input,
            table,
            selection,
            scope: Scope::All,
            scopes: vec![(Scope::All, 0), (Scope::Ungrouped, 0), (Scope::Archived, 0)],
            status: None,
            loading: true,
            opening: false,
            ready_file: options.ready_file,
            metrics_file: options.metrics_file,
            query_file: options.query_file,
        }
    }

    fn scopes(rows: &[Account]) -> Vec<(Scope, usize)> {
        let mut groups = BTreeMap::new();
        let mut archived = 0;
        let mut ungrouped = 0;
        for row in rows {
            if row.archived {
                archived += 1;
            } else if row.group == UNGROUPED {
                ungrouped += 1;
            } else {
                *groups.entry(row.group.clone()).or_insert(0) += 1;
            }
        }
        let mut scopes = vec![
            (Scope::All, rows.len() - archived),
            (Scope::Ungrouped, ungrouped),
        ];
        scopes.extend(
            groups
                .into_iter()
                .map(|(group, count)| (Scope::Group(group), count)),
        );
        scopes.push((Scope::Archived, archived));
        scopes
    }

    fn await_benchmark_query(&self, file: PathBuf, window: &Window, cx: &mut Context<Self>) {
        let executor = cx.background_executor().clone();
        let read_query = cx.background_spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(30);
            while Instant::now() < deadline {
                if let Ok(query) = fs::read_to_string(&file) {
                    let query = query.trim_start_matches('\u{feff}').trim();
                    if !query.is_empty() {
                        return Some(query.to_owned());
                    }
                }
                executor.timer(Duration::from_millis(25)).await;
            }
            None
        });
        cx.spawn_in(window, async move |home, cx| {
            if let Some(query) = read_query.await {
                let _ = home.update_in(cx, |home, window, cx| {
                    home.input
                        .update(cx, |input, cx| input.replace_all(query, window, cx));
                });
            }
        })
        .detach();
    }

    fn update_filter(&mut self, query: &str, cx: &mut Context<Self>) {
        self.selection.update(cx, |selection, cx| {
            selection.clear();
            cx.notify();
        });
        self.table.update(cx, |table, cx| {
            table.delegate_mut().filter(&self.scope, query);
            table.clear_selection(cx);
            if !table.delegate().indices.is_empty() {
                table.scroll_to_row(0, cx);
            }
            cx.notify();
        });
        cx.notify();
    }

    fn open_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let delegate = self.table.read(cx).delegate();
        let Some(data) = delegate.data.clone() else {
            return;
        };
        let selection = self.selection.read(cx);
        let ids: Vec<String> = delegate
            .indices
            .iter()
            .filter(|&&index| selection.contains(&index) && !data.rows[index].archived)
            .map(|&index| data.rows[index].id.clone())
            .collect();
        if ids.is_empty() || self.opening {
            return;
        }
        self.opening = true;
        self.status = Some("正在打开所选账号…".into());
        cx.notify();
        let open = cx.background_spawn(async move { data.open(&ids) });
        cx.spawn_in(window, async move |home, cx| {
            let result = open.await;
            let _ = home.update_in(cx, |home, _, cx| {
                home.opening = false;
                home.status = Some(result.unwrap_or_else(|error| format!("打开失败：{error}")));
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for AccountHome {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.table.read(cx).delegate().indices.len();
        let selected = self.selection.read(cx).len();
        let fixture = self
            .table
            .read(cx)
            .delegate()
            .data
            .as_ref()
            .is_some_and(|data| data.is_fixture);
        let accent = if cx.theme().is_dark() {
            rgb(0x91a4ff)
        } else {
            rgb(0x425ac7)
        };
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let foreground = cx.theme().foreground;
        let sidebar = cx.theme().sidebar;
        let background = cx.theme().background;

        div()
            .id("account-home")
            .size_full()
            .flex()
            .bg(background)
            .text_color(foreground)
            .text_size(px(14.))
            .on_key_down(cx.listener(|home, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.control && event.keystroke.key == "k" {
                    home.input.read(cx).focus_handle(cx).focus(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .w(px(192.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .bg(sidebar)
                    .border_r_1()
                    .border_color(border)
                    .child(
                        div()
                            .mx_4()
                            .mt_5()
                            .mb_5()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .rounded_md()
                                    .size(px(27.))
                                    .bg(accent)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(rgb(0xffffff))
                                    .font_semibold()
                                    .child("M"),
                            )
                            .child(div().font_semibold().child("MultiChrome")),
                    )
                    .child(
                        div()
                            .id("account-scopes")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px_3()
                            .children(self.scopes.iter().enumerate().map(
                                |(index, (scope, count))| {
                                    let active = self.scope == *scope;
                                    let scope = scope.clone();
                                    div()
                                        .id(("account-scope", index))
                                        .role(Role::Button)
                                        .aria_label(scope.label().to_owned())
                                        .mb_1()
                                        .h(px(34.))
                                        .px_2()
                                        .rounded_md()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .cursor_pointer()
                                        .when(active, |item| {
                                            item.bg(accent.opacity(0.12))
                                                .text_color(accent)
                                                .font_semibold()
                                        })
                                        .hover(|item| item.bg(accent.opacity(0.08)))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .child(scope.label().to_owned()),
                                        )
                                        .child(
                                            div()
                                                .text_color(muted)
                                                .text_size(px(12.))
                                                .child(count.to_string()),
                                        )
                                        .on_click(cx.listener(move |home, _, _, cx| {
                                            if home.scope != scope {
                                                home.scope = scope.clone();
                                                let query = home.input.read(cx).value();
                                                home.update_filter(&query, cx);
                                            }
                                        }))
                                },
                            )),
                    )
                    .child(
                        div()
                            .p_4()
                            .text_size(px(12.))
                            .text_color(muted)
                            .child("GPUI 原型"),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .p_5()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .justify_between()
                            .gap_4()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(26.))
                                            .font_semibold()
                                            .child(self.scope.label().to_owned()),
                                    )
                                    .child(div().text_color(muted).text_size(px(13.)).child(
                                        if self.loading {
                                            "正在读取账号…".to_string()
                                        } else if fixture {
                                            format!("{visible} 个账号 · 测试数据")
                                        } else {
                                            format!("{visible} 个账号")
                                        },
                                    )),
                            )
                            .child(
                                div().w(px(335.)).max_w_full().child(
                                    Input::new(&self.input)
                                        .accessibility_id("account-search")
                                        .aria_label("搜索账号")
                                        .prefix(Icon::new(IconName::Search).small()),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .border_1()
                            .border_color(border)
                            .child(
                                div()
                                    .flex()
                                    .min_w_0()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_none()
                                            .font_semibold()
                                            .child(format!("已选择 {selected} 项")),
                                    )
                                    .when_some(self.status.clone(), |bar, text| {
                                        bar.child(
                                            div()
                                                .id("account-action-status")
                                                .role(Role::Status)
                                                .aria_label(text.clone())
                                                .truncate()
                                                .text_color(muted)
                                                .child(text),
                                        )
                                    }),
                            )
                            .child(
                                Button::new("open-selected")
                                    .primary()
                                    .small()
                                    .label("打开所选账号")
                                    .disabled(
                                        selected == 0
                                            || self.opening
                                            || self.scope == Scope::Archived,
                                    )
                                    .on_click(cx.listener(|home, _, window, cx| {
                                        home.open_selection(window, cx)
                                    })),
                            ),
                    )
                    .child(
                        div().flex_1().min_h_0().min_w_0().child(
                            DataTable::new(&self.table)
                                .with_size(px(39.))
                                .header_row_height(px(38.))
                                .bordered(true),
                        ),
                    ),
            )
    }
}

fn after_draw(window: &Window, callback: impl FnOnce() + 'static) {
    // Run on the following frame so both layout and presentation of the
    // rows changed by the current event have already been requested.
    window.on_next_frame(|window, _| window.on_next_frame(|_, _| callback()));
}
