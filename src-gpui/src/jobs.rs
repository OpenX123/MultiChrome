use crate::backend::Backend;
use gpui_kit::base::{Disableable, StyledExt};
use gpui_kit::component::{ActiveTheme, Sizable, button::Button};
use gpui_kit::{Context, IntoElement, ParentElement, Render, Styled, Window, div, prelude::*, px};
use serde_json::{Value, json};
use std::collections::HashSet;

pub(crate) struct JobsPage {
    backend: Backend,
    jobs: Vec<Value>,
    cancelling: HashSet<String>,
    error: Option<String>,
}

impl JobsPage {
    pub(crate) fn new(backend: Backend) -> Self {
        Self {
            backend,
            jobs: Vec::new(),
            cancelling: HashSet::new(),
            error: None,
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

    fn cancel(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.cancelling.insert(id.clone()) {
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
        div()
            .id("jobs-page")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .p_6()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_size(px(24.)).font_bold().child("任务队列"))
            .when(self.jobs.is_empty(), |page| {
                page.child(div().text_color(muted).child("暂无任务"))
            })
            .when_some(self.error.clone(), |page, error| {
                page.child(div().text_color(cx.theme().danger).child(error))
            })
            .children(self.jobs.iter().enumerate().map(|(index, job)| {
                let id = job["id"].as_str().unwrap_or_default().to_owned();
                let cancelling = self.cancelling.contains(&id);
                let title = job["label"].as_str().unwrap_or("任务").to_owned();
                let done = job["completed"].as_u64().unwrap_or_default();
                let total = job["total"].as_u64().unwrap_or_default();
                let state = status(job["state"].as_str().unwrap_or_default()).to_owned();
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
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .child(div().font_bold().child(title))
                            .child(
                                div()
                                    .text_color(muted)
                                    .child(format!("{state} · {done}/{total}")),
                            )
                            .when(active(job), |header| {
                                header.child(
                                    Button::new(("cancel-job", index))
                                        .small()
                                        .label(if cancelling {
                                            "正在取消"
                                        } else {
                                            "取消任务"
                                        })
                                        .disabled(cancelling)
                                        .on_click(cx.listener(move |page, _, window, cx| {
                                            page.cancel(id.clone(), window, cx)
                                        })),
                                )
                            }),
                    )
                    .children(job["items"].as_array().into_iter().flatten().map(|item| {
                        let name = item["name"].as_str().unwrap_or_default().to_owned();
                        let state = status(item["state"].as_str().unwrap_or_default()).to_owned();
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
                                    .gap_2()
                                    .child(name)
                                    .child(div().text_color(muted).child(state)),
                            )
                            .when_some(progress(item), |row, text| {
                                row.child(div().text_color(muted).child(text))
                            })
                            .when_some(item["message"].as_str().map(str::to_owned), |row, text| {
                                row.child(div().text_color(muted).child(text))
                            })
                    }))
            }))
    }
}
