use crate::backend::Backend;
use gpui_kit::base::{Disableable, StyledExt};
use gpui_kit::component::{ActiveTheme, Sizable, button::Button};
use gpui_kit::{
    Context, IntoElement, ParentElement, Render, Role, ScrollHandle, Styled, Window, div, point,
    prelude::*, px,
};
use serde_json::{Value, json};
use std::collections::HashSet;

pub(crate) struct JobsPage {
    backend: Backend,
    jobs: Vec<Value>,
    cancelling: HashSet<String>,
    error: Option<String>,
    focused: Option<String>,
    scroll: ScrollHandle,
}

impl JobsPage {
    pub(crate) fn new(backend: Backend) -> Self {
        Self {
            backend,
            jobs: Vec::new(),
            cancelling: HashSet::new(),
            error: None,
            focused: None,
            scroll: ScrollHandle::new(),
        }
    }

    pub(crate) fn set_jobs(&mut self, jobs: Vec<Value>, cx: &mut Context<Self>) {
        if self.jobs != jobs {
            self.cancelling.retain(|id| {
                jobs.iter()
                    .any(|job| job["id"].as_str() == Some(id.as_str()) && active(job))
            });
            self.jobs = jobs;
            cx.notify();
        }
    }

    pub(crate) fn show_job(&mut self, id: String, cx: &mut Context<Self>) {
        self.focused = Some(id);
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn cancel(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self
            .jobs
            .iter()
            .any(|job| job["id"].as_str() == Some(&id) && can_cancel(job))
            || !self.cancelling.insert(id.clone())
        {
            return;
        }
        self.error = None;
        cx.notify();
        let backend = self.backend.clone();
        let cancel_id = id.clone();
        let task = cx.background_spawn(async move {
            backend.request(json!({"type":"cancelJob","id":cancel_id}))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |page, _, cx| {
                if let Err(error) = result {
                    page.cancelling.remove(&id);
                    page.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

pub(crate) fn active(job: &Value) -> bool {
    matches!(
        job["state"].as_str(),
        Some("queued" | "running" | "pending")
    )
}

fn status(state: &str) -> &str {
    match state {
        "queued" | "pending" => "等待中",
        "running" => "进行中",
        "completed" | "succeeded" | "success" | "done" => "已完成",
        "failed" => "失败",
        "cancelled" | "canceled" => "已取消",
        "partial" => "部分完成",
        "skipped" => "已跳过",
        other => other,
    }
}

fn profile_launch(job: &Value) -> bool {
    job["label"].as_str() == Some("打开 Chrome 账号")
}

fn can_cancel(job: &Value) -> bool {
    active(job)
        && (!profile_launch(job)
            || job["items"].as_array().is_some_and(|items| {
                items
                    .iter()
                    .any(|item| matches!(item["state"].as_str(), Some("queued" | "pending")))
            }))
}

pub(crate) fn job_status(job: &Value) -> &str {
    let state = job["state"].as_str().unwrap_or_default();
    if !profile_launch(job) || active(job) {
        return status(state);
    }
    if state == "done" {
        return "请求已发送";
    }
    if job["items"].as_array().is_some_and(|items| {
        items
            .iter()
            .any(|item| item["state"].as_str() == Some("done"))
    }) {
        return "部分请求已发送";
    }
    status(state)
}

fn item_status<'a>(job: &Value, item: &'a Value) -> &'a str {
    let state = item["state"].as_str().unwrap_or_default();
    match (profile_launch(job), state) {
        (true, "done") => "请求已发送",
        (true, "cancelled") => "待执行项已取消",
        _ => status(state),
    }
}

fn bytes(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1} GiB", bytes as f64 / (1_u64 << 30) as f64)
    } else if bytes >= 1 << 20 {
        format!("{:.1} MiB", bytes as f64 / (1_u64 << 20) as f64)
    } else {
        format!("{bytes} B")
    }
}

fn progress(item: &Value) -> Option<String> {
    let progress = &item["progress"];
    let phase = match progress["phase"].as_str()? {
        "scanning" => "扫描资料",
        "writing" => "写入 ZIP",
        "verifying" => "校验 ZIP",
        "checkingSource" => "复核源目录",
        other => other,
    };
    let done = progress["bytes"].as_u64().unwrap_or_default();
    Some(match progress["totalBytes"].as_u64() {
        Some(total) => format!("{phase} · {} / {}", bytes(done), bytes(total)),
        None => format!("{phase} · {}", bytes(done)),
    })
}

impl Render for JobsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let foreground = cx.theme().foreground;
        let highlighted = cx.theme().list_active;
        let danger = cx.theme().danger;
        let focused_job = self
            .focused
            .as_deref()
            .and_then(|id| self.jobs.iter().find(|job| job["id"].as_str() == Some(id)));
        let waiting_for_detail = self.focused.is_some() && focused_job.is_none();
        let job_count = self.jobs.len();
        let active_count = self.jobs.iter().filter(|job| active(job)).count();
        div()
            .id("jobs-page")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p_6()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .id("jobs-title")
                            .role(Role::Heading)
                            .aria_label("任务中心")
                            .text_size(px(24.))
                            .font_bold()
                            .child("任务中心"),
                    )
                    .when(job_count > 0, |title| {
                        title.child(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .child(format!("{active_count} 项进行中 · 最近 {job_count} 项")),
                        )
                    }),
            )
            .when(job_count == 0 || waiting_for_detail, |page| {
                page.child(
                    div()
                        .border_1()
                        .border_color(border)
                        .rounded_md()
                        .p_4()
                        .text_color(muted)
                        .child(if waiting_for_detail {
                            "任务详情暂不可用。"
                        } else {
                            "暂无任务"
                        }),
                )
            })
            .when_some(self.error.clone(), |page, error| {
                page.child(div().text_color(danger).child(error))
            })
            .children(
                focused_job
                    .into_iter()
                    .chain(self.jobs.iter().filter(|job| {
                        self.focused
                            .as_ref()
                            .is_none_or(|id| job["id"].as_str() != Some(id))
                    }))
                    .map(|job| {
                        let id = job["id"].as_str().unwrap_or_default().to_owned();
                        let focused = self.focused.as_deref() == Some(&id);
                        let cancelling = self.cancelling.contains(&id);
                        let title = job["label"].as_str().unwrap_or("任务").to_owned();
                        let done = job["completed"].as_u64().unwrap_or_default();
                        let total = job["total"].as_u64().unwrap_or_default();
                        let state = job_status(job).to_owned();
                        let description = format!("{title}，{state}，已处理 {done}/{total}");
                        let details_id = id.clone();
                        div()
                            .border_1()
                            .border_color(border)
                            .rounded_md()
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_3()
                                    .child(div().flex_1().min_w_0().font_bold().child(title))
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(muted)
                                            .child(format!("已处理 {done}/{total}")),
                                    )
                                    .child(
                                        div()
                                            .id(format!("job-state-{id}"))
                                            .role(Role::Status)
                                            .aria_label(description)
                                            .text_sm()
                                            .text_color(
                                                if job["state"].as_str() == Some("failed") {
                                                    danger
                                                } else {
                                                    foreground
                                                },
                                            )
                                            .child(state),
                                    )
                                    .when(can_cancel(job), |header| {
                                        header.child(
                                            Button::new(format!("cancel-job-{id}"))
                                                .small()
                                                .label(if cancelling {
                                                    "正在取消"
                                                } else if profile_launch(job) {
                                                    "取消待执行项"
                                                } else {
                                                    "取消任务"
                                                })
                                                .disabled(cancelling)
                                                .tooltip(if profile_launch(job) {
                                                    "已发出的打开请求会继续执行"
                                                } else {
                                                    "向任务提交取消请求"
                                                })
                                                .on_click(cx.listener(
                                                    move |page, _, window, cx| {
                                                        page.cancel(id.clone(), window, cx)
                                                    },
                                                )),
                                        )
                                    })
                                    .child(
                                        Button::new(format!("details-job-{details_id}"))
                                            .small()
                                            .label(if focused {
                                                "收起明细"
                                            } else {
                                                "查看明细"
                                            })
                                            .aria_expanded(focused)
                                            .on_click(cx.listener(move |page, _, _, cx| {
                                                if focused {
                                                    page.focused = None;
                                                    cx.notify();
                                                } else {
                                                    page.show_job(details_id.clone(), cx);
                                                }
                                            })),
                                    ),
                            )
                            .when(focused, |card| {
                                card.bg(highlighted).children(
                                    job["items"].as_array().into_iter().flatten().map(|item| {
                                        let name =
                                            item["name"].as_str().unwrap_or_default().to_owned();
                                        let state = item_status(job, item).to_owned();
                                        div()
                                            .flex()
                                            .flex_col()
                                            .text_size(px(13.))
                                            .gap_1()
                                            .border_t_1()
                                            .border_color(border)
                                            .pt_2()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_3()
                                                    .child(div().flex_1().min_w_0().child(name))
                                                    .child(
                                                        div()
                                                            .text_color(
                                                                if item["state"].as_str()
                                                                    == Some("failed")
                                                                {
                                                                    danger
                                                                } else {
                                                                    muted
                                                                },
                                                            )
                                                            .child(state),
                                                    ),
                                            )
                                            .when_some(progress(item), |row, text| {
                                                row.child(div().text_color(muted).child(text))
                                            })
                                            .when_some(
                                                item["message"]
                                                    .as_str()
                                                    .filter(|_| {
                                                        !(profile_launch(job)
                                                            && item["state"].as_str()
                                                                == Some("done"))
                                                    })
                                                    .map(str::to_owned),
                                                |row, text| {
                                                    row.child(div().text_color(muted).child(text))
                                                },
                                            )
                                    }),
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
    fn profile_launch_results_report_requests_and_keep_partial_failures_visible() {
        let job = json!({
            "label": "打开 Chrome 账号", "state": "failed",
            "items": [{"state":"done"}, {"state":"failed"}, {"state":"cancelled"}]
        });
        assert_eq!(job_status(&job), "部分请求已发送");
        assert_eq!(item_status(&job, &job["items"][0]), "请求已发送");
        assert_eq!(item_status(&job, &job["items"][1]), "失败");
        assert_eq!(item_status(&job, &job["items"][2]), "待执行项已取消");
        assert_eq!(
            job_status(&json!({
                "label": "打开 Chrome 账号", "state": "done", "items": [{"state":"done"}]
            })),
            "请求已发送"
        );
    }

    #[test]
    fn only_waiting_profile_requests_can_be_cancelled() {
        let mut job = json!({
            "label": "打开 Chrome 账号", "state": "running",
            "items": [{"state":"running"}, {"state":"queued"}]
        });
        assert!(can_cancel(&job));
        job["items"][1]["state"] = json!("running");
        assert!(!can_cancel(&job));
        job["label"] = json!("导出备份");
        assert!(can_cancel(&job));
    }
}
