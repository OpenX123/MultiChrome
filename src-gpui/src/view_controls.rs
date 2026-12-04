use crate::{
    account_model::{Accounts, SortField},
    account_view::{AccountView, FilterField, FilterMode, FilterRule, GroupBy, SortRule},
};
use gpui_kit::base::StyledExt;
use gpui_kit::component::{
    ActiveTheme, Disableable, IndexPath, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    popover::Popover,
    radio::{Radio, RadioGroup},
    select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState},
};
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, EventEmitter, IntoElement, ParentElement, Render,
    SharedString, Styled, WeakEntity, Window, div, prelude::*, px,
};
use std::sync::Arc;

#[derive(Clone)]
struct OptionItem(String, SharedString);

impl SelectItem for OptionItem {
    type Value = String;

    fn title(&self) -> SharedString {
        self.1.clone()
    }

    fn value(&self) -> &String {
        &self.0
    }
}

type Menu = SelectState<SearchableVec<OptionItem>>;

fn menu(
    items: impl IntoIterator<Item = (String, String)>,
    selected: &str,
    window: &mut Window,
    cx: &mut App,
) -> Entity<Menu> {
    let items: Vec<_> = items
        .into_iter()
        .map(|(key, title)| OptionItem(key, title.into()))
        .collect();
    let initial = items
        .iter()
        .position(|item| item.0 == selected)
        .map(IndexPath::new);
    cx.new(|cx| SelectState::new(SearchableVec::new(items), initial, window, cx).searchable(true))
}

fn select(state: &Entity<Menu>, label: impl Into<SharedString>) -> impl IntoElement {
    Select::new(state).small().accessibility_label(label)
}

fn action(
    owner: &WeakEntity<ViewControls>,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    apply: impl Fn(&mut ViewControls, &mut Context<ViewControls>) + 'static,
) -> Button {
    let owner = owner.clone();
    Button::new(id)
        .small()
        .label(label)
        .on_click(move |_, _, cx| {
            let _ = owner.update(cx, |controls, cx| apply(controls, cx));
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Group,
    Filter,
    Sort,
}

impl Panel {
    fn key(self) -> &'static str {
        match self {
            Self::Group => "account-view-group",
            Self::Filter => "account-view-filter",
            Self::Sort => "account-view-sort",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Group => "分组",
            Self::Filter => "筛选",
            Self::Sort => "排序",
        }
    }
}

enum ValueEditor {
    Text(Entity<InputState>),
    Choice(Entity<Menu>),
}

struct FilterEditor {
    field: Entity<Menu>,
    op: Entity<Menu>,
    value: Option<ValueEditor>,
}

struct SortEditor {
    field: Entity<Menu>,
}

pub(crate) enum ViewControlsEvent {
    Changed(AccountView),
}

pub(crate) struct ViewControls {
    view: AccountView,
    accounts: Arc<Accounts>,
    panel: Option<Panel>,
    filter_editors: Vec<FilterEditor>,
    sort_editors: Vec<SortEditor>,
    revision: usize,
    rendered_editors: Option<(Panel, usize)>,
}

impl EventEmitter<ViewControlsEvent> for ViewControls {}

fn next_sort_field(rules: &[SortRule]) -> Option<SortField> {
    if rules.iter().any(|rule| rule.field == SortField::Manual) {
        return None;
    }
    SortField::ALL
        .into_iter()
        .find(|field| *field != SortField::Manual && rules.iter().all(|rule| rule.field != *field))
}

impl ViewControls {
    pub(crate) fn new(view: AccountView) -> Self {
        Self {
            view,
            accounts: Arc::new(Accounts::default()),
            panel: None,
            filter_editors: Vec::new(),
            sort_editors: Vec::new(),
            revision: 0,
            rendered_editors: None,
        }
    }

    pub(crate) fn set_view(&mut self, view: AccountView, cx: &mut Context<Self>) {
        if self.view != view {
            if self.view.filters != view.filters || self.view.sorts != view.sorts {
                self.revision += 1;
            }
            self.view = view;
            cx.notify();
        }
    }

    pub(crate) fn set_accounts(&mut self, accounts: Arc<Accounts>, cx: &mut Context<Self>) {
        if Arc::ptr_eq(&self.accounts, &accounts) {
            return;
        }
        let options_changed = !self.filter_editors.is_empty()
            && self.view.filters.iter().any(|rule| {
                rule.op.requires_value()
                    && rule.field.value_options(&self.accounts)
                        != rule.field.value_options(&accounts)
            });
        self.accounts = accounts;
        if options_changed {
            self.revision += 1;
            cx.notify();
        }
    }

    fn changed(&mut self, recreate_editors: bool, cx: &mut Context<Self>) {
        if recreate_editors {
            self.revision += 1;
        }
        cx.emit(ViewControlsEvent::Changed(self.view.clone()));
        cx.notify();
    }

    fn choose(
        &self,
        items: impl IntoIterator<Item = (String, String)>,
        selected: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        apply: impl Fn(&mut Self, &str, &mut Context<Self>) + 'static,
    ) -> Entity<Menu> {
        let state = menu(items, selected, window, cx);
        let revision = self.revision;
        cx.subscribe_in(
            &state,
            window,
            move |owner, _, event: &SelectEvent<SearchableVec<OptionItem>>, _, cx| {
                if let SelectEvent::Confirm(Some(value)) = event
                    && owner.revision == revision
                {
                    apply(owner, value, cx);
                }
            },
        )
        .detach();
        state
    }

    fn filter_editor(
        &self,
        index: usize,
        rule: &FilterRule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FilterEditor {
        let field = self.choose(
            FilterField::ALL
                .into_iter()
                .map(|field| (field.key().into(), field.label().into())),
            rule.field.key(),
            window,
            cx,
            move |state, value, cx| {
                let Some(field) = FilterField::ALL
                    .into_iter()
                    .find(|field| field.key() == value)
                else {
                    return;
                };
                let rule = &mut state.view.filters[index];
                if rule.field != field {
                    *rule = FilterRule {
                        field,
                        op: field.operators()[0],
                        value: String::new(),
                    };
                    state.changed(true, cx);
                }
            },
        );
        let op = self.choose(
            rule.field
                .operators()
                .iter()
                .copied()
                .map(|op| (op.key().into(), op.label().into())),
            rule.op.key(),
            window,
            cx,
            move |state, value, cx| {
                let rule = &mut state.view.filters[index];
                let Some(op) = rule
                    .field
                    .operators()
                    .iter()
                    .copied()
                    .find(|op| op.key() == value)
                else {
                    return;
                };
                if rule.op != op {
                    let recreate = rule.op.requires_value() != op.requires_value();
                    rule.op = op;
                    if !op.requires_value() {
                        rule.value.clear();
                    }
                    state.changed(recreate, cx);
                }
            },
        );
        let value = if !rule.op.requires_value() {
            None
        } else if let Some(items) = rule.field.value_options(&self.accounts) {
            Some(ValueEditor::Choice(self.choose(
                items,
                &rule.value,
                window,
                cx,
                move |state, value, cx| {
                    let rule = &mut state.view.filters[index];
                    if rule.value != value {
                        rule.value = value.to_owned();
                        state.changed(false, cx);
                    }
                },
            )))
        } else {
            let revision = self.revision;
            let value = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(rule.value.clone())
                    .placeholder("输入内容")
            });
            cx.subscribe(&value, move |state, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && state.revision == revision {
                    let value = input.read(cx).value().to_string();
                    if state.view.filters[index].value != value {
                        state.view.filters[index].value = value;
                        state.changed(false, cx);
                    }
                }
            })
            .detach();
            Some(ValueEditor::Text(value))
        };
        FilterEditor { field, op, value }
    }

    fn sort_editor(
        &self,
        index: usize,
        rule: &SortRule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SortEditor {
        let field = self.choose(
            SortField::ALL
                .into_iter()
                .filter(|field| {
                    *field != SortField::Manual
                        && self
                            .view
                            .sorts
                            .iter()
                            .enumerate()
                            .all(|(i, rule)| i == index || rule.field != *field)
                })
                .map(|field| (field.key().into(), field.label().into())),
            rule.field.key(),
            window,
            cx,
            move |state, value, cx| {
                let Some(field) = SortField::ALL
                    .into_iter()
                    .find(|field| field.key() == value)
                else {
                    return;
                };
                let rule = &mut state.view.sorts[index];
                if rule.field != field {
                    rule.field = field;
                    state.changed(true, cx);
                }
            },
        );
        SortEditor { field }
    }

    fn prepare_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.panel else {
            return;
        };
        if self.rendered_editors == Some((panel, self.revision)) {
            return;
        }
        self.rendered_editors = Some((panel, self.revision));
        match panel {
            Panel::Group => {}
            Panel::Filter => {
                self.filter_editors = self
                    .view
                    .filters
                    .iter()
                    .enumerate()
                    .map(|(index, rule)| self.filter_editor(index, rule, window, cx))
                    .collect();
            }
            Panel::Sort => {
                self.sort_editors = if self.view.is_manual() {
                    Vec::new()
                } else {
                    self.view
                        .sorts
                        .iter()
                        .enumerate()
                        .map(|(index, rule)| self.sort_editor(index, rule, window, cx))
                        .collect()
                };
            }
        }
    }

    fn group_panel(&self, owner: &WeakEntity<Self>, cx: &App) -> impl IntoElement {
        let options = [None].into_iter().chain(GroupBy::ALL.map(Some));
        let selected = options
            .clone()
            .position(|group| group == self.view.group_by);
        let owner = owner.clone();
        RadioGroup::vertical("account-group-by")
            .selected_index(selected)
            .children(options.clone().enumerate().map(|(index, group)| {
                Radio::new(index)
                    .label(group.map_or("不分组", GroupBy::label))
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .when(selected == Some(index), |radio| {
                        radio.bg(cx.theme().secondary)
                    })
            }))
            .on_change(move |index, _, cx| {
                if let Some(group) = options.clone().nth(*index) {
                    let _ = owner.update(cx, |state, cx| {
                        if state.view.group_by != group {
                            state.view.group_by = group;
                            state.view.collapsed.clear();
                            state.changed(false, cx);
                        }
                    });
                }
            })
    }

    fn filter_panel(&self, owner: &WeakEntity<Self>, cx: &App) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("满足"),
                    )
                    .children(
                        [FilterMode::All, FilterMode::Any]
                            .into_iter()
                            .enumerate()
                            .map(|(index, mode)| {
                                action(
                                    owner,
                                    ("account-filter-mode", index),
                                    mode.label(),
                                    move |state, cx| {
                                        if state.view.filter_mode != mode {
                                            state.view.filter_mode = mode;
                                            state.changed(false, cx);
                                        }
                                    },
                                )
                                .when(self.view.filter_mode == mode, |button| button.primary())
                            }),
                    ),
            )
            .when(self.filter_editors.is_empty(), |panel| {
                panel.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("暂无筛选条件"),
                )
            })
            .child(
                div()
                    .id("account-filter-rules")
                    .max_h(px(250.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(
                        self.filter_editors
                            .iter()
                            .enumerate()
                            .map(|(index, editor)| {
                                let number = index + 1;
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .pr_1()
                                    .child(div().w(px(102.)).h(px(24.)).flex_none().child(select(
                                        &editor.field,
                                        format!("条件 {number} 的字段"),
                                    )))
                                    .child(div().w(px(92.)).h(px(24.)).flex_none().child(select(
                                        &editor.op,
                                        format!("条件 {number} 的运算符"),
                                    )))
                                    .child(div().flex_1().min_w_0().h(px(24.)).children(
                                        editor.value.iter().map(|value| {
                                            let label = format!("条件 {number} 的值");
                                            match value {
                                                ValueEditor::Choice(state) => Select::new(state)
                                                    .small()
                                                    .placeholder("请选择")
                                                    .accessibility_label(label)
                                                    .into_any_element(),
                                                ValueEditor::Text(state) => Input::new(state)
                                                    .small()
                                                    .aria_label(label)
                                                    .into_any_element(),
                                            }
                                        }),
                                    ))
                                    .child(
                                        action(
                                            owner,
                                            ("account-filter-remove", index),
                                            "删除",
                                            move |state, cx| {
                                                if index < state.view.filters.len() {
                                                    state.view.filters.remove(index);
                                                    state.changed(true, cx);
                                                }
                                            },
                                        )
                                        .ghost()
                                        .accessibility_label(format!("删除条件 {number}")),
                                    )
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(action(
                        owner,
                        "account-filter-add",
                        "添加条件",
                        |state, cx| {
                            state.view.filters.push(FilterRule::default());
                            state.changed(true, cx);
                        },
                    ))
                    .child(
                        action(
                            owner,
                            "account-filter-clear",
                            "清空筛选",
                            |state, cx| {
                                state.view.filters.clear();
                                state.changed(true, cx);
                            },
                        )
                        .ghost()
                        .disabled(self.view.filters.is_empty()),
                    ),
            )
    }

    fn sort_panel(&self, owner: &WeakEntity<Self>, cx: &App) -> impl IntoElement {
        let manual = self.view.is_manual();
        let count = self.view.sorts.len();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children([false, true].into_iter().map(|manual_mode| {
                        action(
                            owner,
                            ("account-sort-mode", usize::from(manual_mode)),
                            if manual_mode {
                                "手动排序"
                            } else {
                                "按字段排序"
                            },
                            move |state, cx| {
                                if state.view.is_manual() != manual_mode {
                                    state.view.sorts = vec![if manual_mode {
                                        SortRule {
                                            field: SortField::Manual,
                                            descending: false,
                                        }
                                    } else {
                                        SortRule::default()
                                    }];
                                    state.changed(true, cx);
                                }
                            },
                        )
                        .when(manual == manual_mode, |button| button.primary())
                    })),
            )
            .when(manual, |panel| {
                panel.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("选择一个账号后，可使用上移或下移调整顺序。"),
                )
            })
            .when(!manual, |panel| {
                panel
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(if self.view.group_by.is_some() {
                                "按优先级逐条比较，在各组内排序。"
                            } else {
                                "从上到下依次比较各排序条件。"
                            }),
                    )
                    .child(
                        div()
                            .id("account-sort-rules")
                            .max_h(px(250.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .children(self.sort_editors.iter().enumerate().map(
                                |(index, editor)| {
                                    let number = index + 1;
                                    let descending = self.view.sorts[index].descending;
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .pr_1()
                                        .child(
                                            div()
                                                .w(px(20.))
                                                .text_sm()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(number.to_string()),
                                        )
                                        .child(div().flex_1().min_w_0().h(px(24.)).child(select(
                                            &editor.field,
                                            format!("排序条件 {number} 的字段"),
                                        )))
                                        .child(
                                            action(
                                                owner,
                                                ("account-sort-direction", index),
                                                if descending { "降序" } else { "升序" },
                                                move |state, cx| {
                                                    if let Some(rule) =
                                                        state.view.sorts.get_mut(index)
                                                    {
                                                        rule.descending = !rule.descending;
                                                        state.changed(false, cx);
                                                    }
                                                },
                                            )
                                            .w(px(52.))
                                            .accessibility_label(format!(
                                                "排序条件 {number} 的方向"
                                            )),
                                        )
                                        .children(
                                            [(-1, "上移"), (1, "下移")]
                                                .into_iter()
                                                .enumerate()
                                                .map(|(offset, (delta, name))| {
                                                    let target = index
                                                        .checked_add_signed(delta)
                                                        .filter(|&target| target < count);
                                                    action(
                                                        owner,
                                                        (
                                                            "account-sort-position",
                                                            index * 2 + offset,
                                                        ),
                                                        name,
                                                        move |state, cx| {
                                                            if let Some(target) = target
                                                                && target < state.view.sorts.len()
                                                                && index < state.view.sorts.len()
                                                            {
                                                                state
                                                                    .view
                                                                    .sorts
                                                                    .swap(index, target);
                                                                state.changed(true, cx);
                                                            }
                                                        },
                                                    )
                                                    .ghost()
                                                    .disabled(target.is_none())
                                                    .accessibility_label(format!(
                                                        "{name}排序条件 {number}"
                                                    ))
                                                }),
                                        )
                                        .child(
                                            action(
                                                owner,
                                                ("account-sort-remove", index),
                                                "删除",
                                                move |state, cx| {
                                                    if index < state.view.sorts.len() {
                                                        state.view.sorts.remove(index);
                                                        state.changed(true, cx);
                                                    }
                                                },
                                            )
                                            .ghost()
                                            .accessibility_label(format!("删除排序条件 {number}")),
                                        )
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                action(owner, "account-sort-add", "添加排序", |state, cx| {
                                    if let Some(field) = next_sort_field(&state.view.sorts) {
                                        state.view.sorts.push(SortRule {
                                            field,
                                            descending: false,
                                        });
                                        state.changed(true, cx);
                                    }
                                })
                                .disabled(next_sort_field(&self.view.sorts).is_none()),
                            )
                            .child(
                                action(owner, "account-sort-clear", "清空排序", |state, cx| {
                                    state.view.sorts.clear();
                                    state.changed(true, cx);
                                })
                                .ghost()
                                .disabled(self.view.sorts.is_empty()),
                            ),
                    )
            })
    }

    fn panel_body(&self, panel: Panel, owner: &WeakEntity<Self>, cx: &App) -> AnyElement {
        let body = match panel {
            Panel::Group => self.group_panel(owner, cx).into_any_element(),
            Panel::Filter => self.filter_panel(owner, cx).into_any_element(),
            Panel::Sort => self.sort_panel(owner, cx).into_any_element(),
        };
        div()
            .w(px(if panel == Panel::Group { 245. } else { 430. }))
            .max_w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child(if panel == Panel::Group {
                                "分组依据"
                            } else {
                                panel.label()
                            }),
                    )
                    .child(
                        action(owner, "account-view-close", "关闭", |state, cx| {
                            state.panel = None;
                            cx.notify();
                        })
                        .ghost(),
                    ),
            )
            .child(body)
            .into_any_element()
    }
}

impl Render for ViewControls {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prepare_editors(window, cx);
        let owner = cx.entity().downgrade();
        div().flex().items_center().gap_1().children(
            [Panel::Group, Panel::Filter, Panel::Sort]
                .into_iter()
                .map(|panel| {
                    let count = match panel {
                        Panel::Group => usize::from(self.view.group_by.is_some()),
                        Panel::Filter => self
                            .view
                            .filters
                            .iter()
                            .filter(|rule| rule.is_active())
                            .count(),
                        Panel::Sort => self.view.sorts.len(),
                    };
                    let label = if panel == Panel::Sort && self.view.is_manual() {
                        "排序 · 手动".to_owned()
                    } else if panel == Panel::Group {
                        self.view.group_by.map_or_else(
                            || panel.label().to_owned(),
                            |group| format!("分组 · {}", group.label()),
                        )
                    } else if count > 0 {
                        format!("{} · {count}", panel.label())
                    } else {
                        panel.label().to_owned()
                    };
                    let on_change = owner.clone();
                    let content = owner.clone();
                    Popover::new(panel.key())
                        .open(self.panel == Some(panel))
                        .on_open_change(move |open, _, cx| {
                            let _ = on_change.update(cx, |state, cx| {
                                if *open {
                                    state.panel = Some(panel);
                                } else if state.panel == Some(panel) {
                                    state.panel = None;
                                }
                                cx.notify();
                            });
                        })
                        .trigger(
                            Button::new(panel.label())
                                .small()
                                .label(label)
                                .when(count > 0, |button| button.secondary()),
                        )
                        .content(move |_, _, cx| {
                            content.upgrade().map_or_else(
                                || div().into_any_element(),
                                |entity| entity.read(cx).panel_body(panel, &content, cx),
                            )
                        })
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adding_a_sort_ignores_used_fields_and_manual_mode() {
        let used = [SortRule {
            field: SortField::Name,
            descending: false,
        }];
        assert_eq!(next_sort_field(&used), Some(SortField::Email));
        let manual = [SortRule {
            field: SortField::Manual,
            descending: false,
        }];
        assert_eq!(next_sort_field(&manual), None);
    }
}
