use crate::backend::Backend;
use gpui_kit::component::{
    ActiveTheme, Disableable, Selectable, StyledExt, Theme, ThemeMode,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputState},
};
use gpui_kit::{
    App, AppContext, Context, Entity, Global, InteractiveElement, IntoElement, ParentElement,
    Render, StatefulInteractiveElement, Styled, Window, WindowAppearance, div, px,
};
use multichrome::store::Settings;
use serde_json::{Value, json};

pub(crate) struct CompactView(pub(crate) bool);

impl Global for CompactView {}

pub(crate) struct SettingsPage {
    backend: Backend,
    form: Settings,
    concurrency: Entity<InputState>,
    default_rows: Entity<InputState>,
    default_columns: Entity<InputState>,
    log_directory: Option<String>,
    compact: bool,
    ready: bool,
    busy: bool,
    notice: Option<Result<String, String>>,
}

fn apply_theme(preference: &str, window: &mut Window, cx: &mut App) {
    let appearance = match preference {
        "light" => Some(WindowAppearance::Light),
        "dark" => Some(WindowAppearance::Dark),
        _ => None,
    };
    cx.set_window_appearance(appearance);
    let actual = appearance.unwrap_or_else(|| cx.window_appearance());
    Theme::change(ThemeMode::from(actual), Some(window), cx);
}

impl SettingsPage {
    pub(crate) fn new(backend: Backend, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let form = Settings::default();
        let concurrency =
            cx.new(|cx| InputState::new(window, cx).default_value(form.concurrency.to_string()));
        let default_rows =
            cx.new(|cx| InputState::new(window, cx).default_value(form.default_rows.to_string()));
        let default_columns = cx
            .new(|cx| InputState::new(window, cx).default_value(form.default_columns.to_string()));
        let mut page = Self {
            backend,
            form,
            concurrency,
            default_rows,
            default_columns,
            log_directory: None,
            compact: cx.try_global::<CompactView>().is_some_and(|value| value.0),
            ready: false,
            busy: false,
            notice: None,
        };
        page.refresh(window, cx);
        page
    }

    pub(crate) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run(
            window,
            cx,
            |backend| {
                let state = backend.request(json!({"type":"state"}))?;
                let compact = backend.compact_mode()?;
                Ok((state, compact))
            },
            |page, reply, window, cx| match reply.and_then(|(state, compact)| {
                let settings = serde_json::from_value(state["settings"].clone())
                    .map_err(|error| format!("无法读取设置：{error}"))?;
                let log_directory = state["logDirectory"].as_str().map(str::to_owned);
                Ok((settings, compact, log_directory))
            }) {
                Ok((settings, compact, log_directory)) => {
                    page.form = settings;
                    page.log_directory = log_directory;
                    page.concurrency.update(cx, |input, cx| {
                        input.set_value(page.form.concurrency.to_string(), window, cx)
                    });
                    page.default_rows.update(cx, |input, cx| {
                        input.set_value(page.form.default_rows.to_string(), window, cx)
                    });
                    page.default_columns.update(cx, |input, cx| {
                        input.set_value(page.form.default_columns.to_string(), window, cx)
                    });
                    page.set_compact(compact, cx);
                    page.ready = true;
                    apply_theme(&page.form.theme, window, cx);
                }
                Err(error) => page.notice = Some(Err(error)),
            },
        );
    }

    fn run<T: Send + 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        task: impl FnOnce(Backend) -> Result<T, String> + Send + 'static,
        finish: impl FnOnce(&mut Self, Result<T, String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.notice = None;
        cx.notify();
        let backend = self.backend.clone();
        let task = cx.background_spawn(async move { task(backend) });
        cx.spawn_in(window, async move |page, cx| {
            let reply = task.await;
            let _ = page.update_in(cx, |page, window, cx| {
                page.busy = false;
                finish(page, reply, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn set_compact(&mut self, compact: bool, cx: &mut Context<Self>) {
        self.compact = compact;
        if cx
            .try_global::<CompactView>()
            .is_none_or(|current| current.0 != compact)
        {
            cx.set_global(CompactView(compact));
            cx.refresh_windows();
        }
    }

    fn choose_theme(
        &mut self,
        preference: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run(
            window,
            cx,
            move |backend| {
                let state = backend.request(json!({"type":"state"}))?;
                let mut settings = state["settings"].clone();
                settings["theme"] = Value::String(preference.to_owned());
                backend.request(json!({"type":"saveSettings", "settings":settings}))
            },
            move |page, result, window, cx| {
                if result.is_ok() {
                    page.form.theme = preference.to_owned();
                    apply_theme(preference, window, cx);
                }
                page.notice = Some(result.map(|_| "已保存应用主题。".into()));
            },
        );
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut settings = self.form.clone();
        let numbers = (
            self.concurrency.read(cx).value().trim().parse(),
            self.default_rows.read(cx).value().trim().parse(),
            self.default_columns.read(cx).value().trim().parse(),
        );
        let (Ok(concurrency), Ok(rows), Ok(columns)) = numbers else {
            self.notice = Some(Err("请输入整数形式的并发数与布局行列数。".into()));
            cx.notify();
            return;
        };
        settings.concurrency = concurrency;
        settings.default_rows = rows;
        settings.default_columns = columns;
        if let Err(error) = settings.validate() {
            self.notice = Some(Err(error));
            cx.notify();
            return;
        }
        self.run(
            window,
            cx,
            move |backend| backend.request(json!({"type":"saveSettings", "settings":settings})),
            |page, result, _, _| {
                page.notice = Some(result.map(|_| "已保存启动与窗口设置。".into()));
            },
        );
    }
}

impl Render for SettingsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.busy || !self.ready;
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let error = cx.theme().danger;
        let choices = [("system", "跟随系统"), ("light", "浅色"), ("dark", "深色")];
        div()
            .id("settings-page")
            .size_full()
            .overflow_y_scroll()
            .p_6()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_size(px(24.)).font_semibold().child("设置"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(border)
                    .p_4()
                    .child(div().font_semibold().child("外观"))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .children(choices.into_iter().enumerate().map(
                                |(index, (value, label))| {
                                    Button::new(("theme", index))
                                        .label(label)
                                        .selected(self.form.theme == value)
                                        .disabled(disabled)
                                        .on_click(cx.listener(move |page, _, window, cx| {
                                            page.choose_theme(value, window, cx)
                                        }))
                                },
                            )),
                    )
                    .child(
                        Checkbox::new("settings-compact")
                            .label("使用紧凑列表")
                            .checked(self.compact)
                            .disabled(disabled)
                            .on_click(cx.listener(|page, checked: &bool, window, cx| {
                                let compact = *checked;
                                page.run(
                                    window,
                                    cx,
                                    move |backend| backend.save_compact_mode(compact),
                                    move |page, result, _, cx| {
                                        if result.is_ok() {
                                            page.set_compact(compact, cx);
                                        }
                                        page.notice =
                                            Some(result.map(|_| "已保存列表密度。".into()));
                                    },
                                );
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(border)
                    .p_4()
                    .child(div().font_semibold().child("启动与窗口"))
                    .child(
                        div().flex().gap_3().flex_wrap().children(
                            [
                                ("启动并发数（1 至 8）", &self.concurrency),
                                ("默认布局行数（1 至 12）", &self.default_rows),
                                ("默认布局列数（1 至 12）", &self.default_columns),
                            ]
                            .into_iter()
                            .map(|(label, input)| {
                                div()
                                    .w(px(174.))
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(div().text_sm().text_color(muted).child(label))
                                    .child(Input::new(input).aria_label(label).disabled(disabled))
                            }),
                        ),
                    )
                    .child(
                        Checkbox::new("settings-restore-start")
                            .label("启动 MultiChrome 时恢复上次工作区")
                            .disabled(disabled)
                            .checked(self.form.restore_on_start)
                            .on_click(cx.listener(|page, checked: &bool, _, cx| {
                                page.form.restore_on_start = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("settings-tray")
                            .label("关闭主窗口时最小化到托盘")
                            .disabled(disabled)
                            .checked(self.form.minimize_to_tray)
                            .on_click(cx.listener(|page, checked: &bool, _, cx| {
                                page.form.minimize_to_tray = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("settings-enhanced")
                            .label("为独立数据目录启用增强管理")
                            .disabled(disabled)
                            .checked(self.form.enhanced_management)
                            .on_click(cx.listener(|page, checked: &bool, _, cx| {
                                page.form.enhanced_management = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child("增强管理会为新启动的独立数据目录开启本机调试连接。"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("settings-save")
                                    .label("保存设置")
                                    .primary()
                                    .disabled(disabled)
                                    .on_click(
                                        cx.listener(|page, _, window, cx| page.save(window, cx)),
                                    ),
                            )
                            .child(
                                Button::new("settings-reload")
                                    .label("重新读取")
                                    .disabled(self.busy)
                                    .on_click(
                                        cx.listener(|page, _, window, cx| page.refresh(window, cx)),
                                    ),
                            ),
                    )
                    .children(self.log_directory.as_ref().map(|path| {
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(format!("日志目录  {path}"))
                    })),
            )
            .children(self.notice.as_ref().map(|result| match result {
                Ok(message) => div().text_color(muted).child(message.clone()),
                Err(message) => div().text_color(error).child(message.clone()),
            }))
    }
}
