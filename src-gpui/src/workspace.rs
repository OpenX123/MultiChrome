use crate::{backend::Backend, environment::format_timestamp};
use gpui_kit::accesskit::Role;
use gpui_kit::base::Disableable;
use gpui_kit::component::{
    ActiveTheme, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::{
    Context, Entity, IntoElement, ParentElement, Render, Styled, Window, div, prelude::*, px,
};
use serde_json::{Value, json};

pub(crate) struct WorkspacePage {
    backend: Backend,
    state: Value,
    name: Entity<InputState>,
    restore_confirmation: Option<(String, String)>,
    selected_job: Option<String>,
    notice: Option<(bool, String)>,
    busy: bool,
}

enum Action {
    Refresh,
    Save,
    Restore,
    Cancel,
}

impl WorkspacePage {
    pub(crate) fn new(backend: Backend, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("例如 周一工作区"));
        cx.subscribe_in(&name, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            backend,
            state: Value::Null,
            name,
            restore_confirmation: None,
            selected_job: None,
            notice: None,
            busy: false,
        }
    }

    pub(crate) fn update_state(&mut self, state: Value, cx: &mut Context<Self>) {
        if self.state != state {
            self.state = state;
            cx.notify();
        }
    }

    pub(crate) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request(json!({ "type": "state" }), Action::Refresh, window, cx);
    }

    fn request(
        &mut self,
        request: Value,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        let refresh = matches!(action, Action::Refresh);
        if !refresh {
            self.notice = None;
        }
        cx.notify();
        let backend = self.backend.clone();
        let task = cx.background_spawn(async move {
            let result = backend.request(request);
            let state = if result.is_ok() && !refresh {
                backend.request(json!({ "type": "state" })).ok()
            } else {
                None
            };
            (result, state)
        });
        cx.spawn_in(window, async move |page, cx| {
            let (result, state) = task.await;
            let _ = page.update_in(cx, |page, window, cx| {
                page.busy = false;
                if let Some(state) = state {
                    page.update_state(state, cx);
                }
                match result {
                    Ok(value) => match action {
                        Action::Refresh => page.update_state(value, cx),
                        Action::Save => {
                            page.name
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            page.notice = Some((false, "已保存当前工作区".into()));
                        }
                        Action::Restore => {
                            page.selected_job = value["jobId"].as_str().map(str::to_owned);
                            page.restore_confirmation = None;
                            page.notice = Some((false, "已提交工作区恢复任务".into()));
                        }
                        Action::Cancel => {
                            page.notice = Some((false, "已请求取消待执行的恢复项目".into()))
                        }
                    },
                    Err(error) => page.notice = Some((true, error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn current_restore_job(&self) -> Option<&Value> {
        let jobs = self.state["jobs"].as_array()?;
        if let Some(id) = self.selected_job.as_deref()
            && let Some(job) = jobs.iter().find(|job| job["id"].as_str() == Some(id))
        {
            return Some(job);
        }
        jobs.iter()
            .find(|job| job["label"].as_str() == Some("恢复工作区"))
    }

    fn job_state_label(state: &str) -> &str {
        match state {
            "pending" | "queued" => "等待执行",
            "running" => "恢复中",
            "completed" | "success" | "succeeded" | "done" => "已完成",
            "failed" => "失败",
            "cancelled" | "canceled" => "已取消",
            "partial" => "部分完成",
            "skipped" => "已跳过",
            _ => state,
        }
    }
}

impl Render for WorkspacePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready_to_save = !self.name.read(cx).value().trim().is_empty();
        let snapshots = self.state["snapshots"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let mut content = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_color(muted)
                    .child("保存当前运行环境与窗口位置，便于继续上次工作。"),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Input::new(&self.name)
                            .aria_label("快照名称")
                            .w_full()
                            .max_w(px(340.)),
                    )
                    .child(
                        Button::new("save-workspace")
                            .label("保存当前工作区")
                            .primary()
                            .small()
                            .disabled(self.busy || !ready_to_save)
                            .on_click(cx.listener(|page, _, window, cx| {
                                let name = page.name.read(cx).value().trim().to_owned();
                                if !name.is_empty() {
                                    page.request(
                                        json!({ "type": "saveSnapshot", "name": name }),
                                        Action::Save,
                                        window,
                                        cx,
                                    );
                                }
                            })),
                    ),
            );
        if let Some((id, name)) = &self.restore_confirmation {
            let id = id.clone();
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(border)
                    .p_3()
                    .child(div().font_semibold().child("确认恢复工作区"))
                    .child(format!(
                        "将重新打开「{name}」快照中的 Chrome 环境，并恢复能够匹配的窗口。"
                    ))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("confirm-restore-workspace")
                                    .label("确认恢复")
                                    .primary()
                                    .small()
                                    .disabled(self.busy)
                                    .on_click(cx.listener(move |page, _, window, cx| {
                                        page.request(
                                            json!({ "type": "restoreSnapshot", "id": id }),
                                            Action::Restore,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("cancel-restore-confirmation")
                                    .label("取消")
                                    .small()
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|page, _, _, cx| {
                                        page.restore_confirmation = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }
        if snapshots.is_empty() {
            content = content.child(
                div()
                    .rounded_lg()
                    .border_1()
                    .border_color(border)
                    .p_4()
                    .text_color(muted)
                    .child("还没有工作区快照。打开 Chrome 环境后，可以在这里保存布局。"),
            );
        }
        for (index, snapshot) in snapshots.iter().enumerate() {
            let id = snapshot["id"].as_str().unwrap_or_default().to_owned();
            let name = snapshot["name"].as_str().unwrap_or("工作区快照").to_owned();
            let choice = name.clone();
            let count = snapshot["environmentCount"].as_u64().unwrap_or_default();
            let kind = match snapshot["kind"].as_str() {
                Some("auto") => "自动保存",
                Some("beforeClose") => "关闭前保存",
                _ => "手动保存",
            };
            content = content.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(border)
                    .p_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .id(("workspace-snapshot-name", index))
                                    .role(Role::Heading)
                                    .aria_label(name.clone())
                                    .font_semibold()
                                    .truncate()
                                    .child(name),
                            )
                            .child(div().text_sm().text_color(muted).child(format!(
                                "{kind} · {} · {count} 个环境",
                                format_timestamp(&snapshot["createdAt"])
                            ))),
                    )
                    .child(
                        Button::new(("restore-workspace", index))
                            .label("恢复")
                            .small()
                            .disabled(self.busy || count == 0)
                            .on_click(cx.listener(move |page, _, _, cx| {
                                page.restore_confirmation = Some((id.clone(), choice.clone()));
                                page.notice = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        if let Some(job) = self.current_restore_job() {
            let selected = job["id"].as_str().unwrap_or_default().to_owned();
            let state = job["state"].as_str().unwrap_or_default();
            let progress = format!(
                "{} / {} 项 · {}",
                job["completed"].as_u64().unwrap_or_default(),
                job["total"].as_u64().unwrap_or_default(),
                Self::job_state_label(state)
            );
            let mut outcome = div()
                .flex()
                .flex_col()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(border)
                .p_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .font_semibold()
                                .child(format!("恢复结果 · {progress}")),
                        )
                        .when(matches!(state, "running" | "pending" | "queued"), |row| {
                            row.child(
                                Button::new("cancel-workspace-restore-job")
                                    .label("取消待执行项目")
                                    .small()
                                    .disabled(self.busy)
                                    .on_click(cx.listener(move |page, _, window, cx| {
                                        page.request(
                                            json!({ "type": "cancelJob", "id": selected }),
                                            Action::Cancel,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                        }),
                );
            if let Some(items) = job["items"].as_array() {
                for item in items {
                    let name = item["name"].as_str().unwrap_or("环境");
                    let state = Self::job_state_label(item["state"].as_str().unwrap_or_default());
                    let message = item["message"].as_str().unwrap_or_default();
                    outcome = outcome.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .border_t_1()
                            .border_color(border)
                            .pt_2()
                            .child(format!("{name} · {state}"))
                            .when(!message.is_empty(), |line| {
                                line.child(
                                    div().text_sm().text_color(muted).child(message.to_owned()),
                                )
                            }),
                    );
                }
            }
            content = content.child(outcome);
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .p_5()
            .gap_3()
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().text_xl().font_semibold().child("工作区"))
                    .child(
                        Button::new("refresh-workspace")
                            .label("刷新快照")
                            .small()
                            .disabled(self.busy)
                            .on_click(cx.listener(|page, _, window, cx| page.refresh(window, cx))),
                    ),
            )
            .children(self.notice.as_ref().map(|(error, message)| {
                div()
                    .id("workspace-notice")
                    .role(if *error { Role::Alert } else { Role::Status })
                    .aria_label(message.clone())
                    .rounded_md()
                    .bg(cx.theme().secondary)
                    .p_2()
                    .text_color(if *error {
                        cx.theme().danger
                    } else {
                        cx.theme().foreground
                    })
                    .child(message.clone())
            }))
            .child(
                div()
                    .id("workspace-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pr_1()
                    .child(content),
            )
    }
}
