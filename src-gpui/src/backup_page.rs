use crate::backend::Backend;
use gpui_kit::component::{
    ActiveTheme, Disableable, Selectable, StyledExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
};
use gpui_kit::{
    AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, PathPromptOptions,
    Render, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashSet},
    path::PathBuf,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Compact,
    Full,
    Config,
    Restore,
}

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Self::Compact => "精简备份",
            Self::Full => "完整备份",
            Self::Config => "仅导出管理配置",
            Self::Restore => "从 ZIP 恢复",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Compact => "跳过可重建缓存，保留书签、历史、扩展、会话和站点离线数据。",
            Self::Full => "将所选数据目录及其中的所有 Chrome 资料保存为加密 ZIP。",
            Self::Config => "导出环境绑定、分组、备注、设置、账号元数据和工作区。",
            Self::Restore => "验证备份密码和清单，选择要恢复的内容及新数据目录。",
        }
    }

    fn data_mode(self) -> Option<&'static str> {
        match self {
            Self::Compact => Some("compact"),
            Self::Full => Some("full"),
            Self::Config | Self::Restore => None,
        }
    }

    fn suggested_zip(self) -> &'static str {
        match self {
            Self::Compact => "MultiChrome-compact-chrome-data.zip",
            Self::Full => "MultiChrome-complete-chrome-data.zip",
            Self::Config | Self::Restore => "MultiChrome-settings-only.zip",
        }
    }
}

struct Estimate {
    path: String,
    value: Value,
}

struct RestoreEntry {
    id: String,
    name: String,
    source: String,
    path_status: String,
    bytes: u64,
    selected: bool,
    parent: Entity<InputState>,
    leaf: Entity<InputState>,
}

struct Preview {
    summary: Value,
    entries: Vec<RestoreEntry>,
    import_config: bool,
}

pub(crate) struct BackupPage {
    backend: Backend,
    mode: Mode,
    targets: Vec<Value>,
    selected: BTreeSet<String>,
    initialized: bool,
    pending: Option<Value>,
    export_path: Entity<InputState>,
    export_password: Entity<InputState>,
    verify_password: Entity<InputState>,
    restore_path: Entity<InputState>,
    restore_password: Entity<InputState>,
    close_running: bool,
    reopen: bool,
    estimate: Option<Estimate>,
    preview: Option<Preview>,
    busy: bool,
    confirm_rollback: bool,
    notice: Option<Result<String, String>>,
}

fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn format_size(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = "B";
    for next in ["KiB", "MiB", "GiB", "TiB"] {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    format!("{value:.1} {unit}")
}

fn reserved_device(name: &str) -> bool {
    let name = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if matches!(name.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    let suffix = name
        .strip_prefix("COM")
        .or_else(|| name.strip_prefix("LPT"));
    suffix.is_some_and(|suffix| {
        matches!(
            suffix,
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
        )
    })
}

fn invalid_leaf_char(character: char) -> bool {
    character.is_control() || r#"<>:"/|?*"#.contains(character)
}

fn valid_leaf(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.chars().any(invalid_leaf_char)
        && !reserved_device(name)
}

fn safe_leaf(name: &str, index: usize) -> String {
    let sanitized: String = name
        .chars()
        .take(55)
        .map(|character| {
            if invalid_leaf_char(character) {
                '-'
            } else {
                character
            }
        })
        .collect();
    let name = sanitized.trim().trim_end_matches(['.', ' ']);
    let name = if name.is_empty() || reserved_device(name) {
        "MultiChrome"
    } else {
        name
    };
    format!("{name}-restored-{index}")
}

fn optional_password(input: &Entity<InputState>, cx: &Context<BackupPage>) -> Option<String> {
    let password = input.read(cx).value();
    (!password.is_empty()).then(|| password.to_string())
}

impl BackupPage {
    pub(crate) fn new(backend: Backend, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut page = Self {
            backend,
            mode: Mode::Compact,
            targets: Vec::new(),
            selected: BTreeSet::new(),
            initialized: false,
            pending: None,
            export_path: cx
                .new(|cx| InputState::new(window, cx).placeholder("选择或输入 ZIP 保存位置")),
            export_password: cx.new(|cx| InputState::new(window, cx).masked(true)),
            verify_password: cx.new(|cx| InputState::new(window, cx).masked(true)),
            restore_path: cx
                .new(|cx| InputState::new(window, cx).placeholder("选择或输入 ZIP 备份路径")),
            restore_password: cx.new(|cx| InputState::new(window, cx).masked(true)),
            close_running: false,
            reopen: false,
            estimate: None,
            preview: None,
            busy: false,
            confirm_rollback: false,
            notice: None,
        };
        cx.subscribe(&page.export_path, |page, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                page.estimate = None;
                cx.notify();
            }
        })
        .detach();
        page.refresh(window, cx);
        page
    }

    fn run(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        request: Value,
        finish: impl FnOnce(&mut Self, Result<Value, String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.notice = None;
        cx.notify();
        let backend = self.backend.clone();
        let task = cx.background_spawn(async move { backend.request(request) });
        cx.spawn_in(window, async move |page, cx| {
            let result = task.await;
            let _ = page.update_in(cx, |page, window, cx| {
                page.busy = false;
                finish(page, result, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run(
            window,
            cx,
            json!({"type":"state"}),
            |page, reply, _, _| match reply {
                Ok(state) => {
                    page.targets = state["backupTargets"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    let current: BTreeSet<_> = page
                        .targets
                        .iter()
                        .filter_map(|item| item["id"].as_str().map(str::to_owned))
                        .collect();
                    let previous = page.selected.len();
                    if !page.initialized {
                        page.selected = current;
                        page.initialized = true;
                    } else {
                        page.selected.retain(|id| current.contains(id));
                    }
                    if page.selected.len() != previous {
                        page.clear_estimate();
                    } else {
                        page.estimate = None;
                    }
                    page.pending = state
                        .get("pendingRestore")
                        .filter(|entry| !entry.is_null())
                        .cloned();
                }
                Err(error) => page.notice = Some(Err(error)),
            },
        );
    }

    pub(crate) fn select_environments(
        &mut self,
        ids: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode.data_mode().is_none() {
            self.mode = Mode::Compact;
        }
        self.selected = ids.into_iter().collect();
        self.initialized = true;
        self.clear_estimate();
        self.refresh(window, cx);
        cx.notify();
    }

    fn clear_estimate(&mut self) {
        self.estimate = None;
        self.close_running = false;
        self.reopen = false;
    }

    fn report(&mut self, result: Result<Value, String>, success: &str) {
        self.notice = Some(result.map(|reply| match reply["jobId"].as_str() {
            Some(id) => format!("{success}。可前往任务队列查看进度（{id}）。"),
            None => success.to_owned(),
        }));
    }

    fn choose_zip_to_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.export_path.clone();
        let directory = PathBuf::from(input.read(cx).value().as_str())
            .parent()
            .filter(|path| path.is_absolute() && path.is_dir())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
            .unwrap_or_default();
        let pending = cx.prompt_for_new_path(&directory, Some(self.mode.suggested_zip()));
        cx.spawn_in(window, async move |page, cx| {
            let reply = pending
                .await
                .map_err(|error| error.to_string())
                .and_then(|reply| reply.map_err(|error| error.to_string()));
            let _ = page.update_in(cx, |page, window, cx| {
                match reply {
                    Ok(Some(path)) => {
                        input.update(cx, |input, cx| {
                            input.set_value(path.to_string_lossy().into_owned(), window, cx)
                        });
                        page.estimate = None;
                    }
                    Ok(None) => {}
                    Err(error) => page.notice = Some(Err(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn choose_existing(
        &mut self,
        inputs: Vec<Entity<InputState>>,
        directories: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending = cx.prompt_for_paths(PathPromptOptions {
            files: !directories,
            directories,
            multiple: false,
            prompt: Some(
                if directories {
                    "选择目标上级文件夹"
                } else {
                    "选择 ZIP 备份"
                }
                .into(),
            ),
        });
        cx.spawn_in(window, async move |page, cx| {
            let reply = pending
                .await
                .map_err(|error| error.to_string())
                .and_then(|reply| reply.map_err(|error| error.to_string()));
            let _ = page.update_in(cx, |page, window, cx| {
                match reply {
                    Ok(paths) => {
                        if let Some(path) = paths.and_then(|paths| paths.into_iter().next()) {
                            let path = path.to_string_lossy().into_owned();
                            for input in inputs {
                                input.update(cx, |input, cx| {
                                    input.set_value(path.clone(), window, cx)
                                });
                            }
                        }
                    }
                    Err(error) => page.notice = Some(Err(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn estimate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.export_path.read(cx).value().trim().to_owned();
        let request = match self.mode.data_mode() {
            Some(mode) if !self.selected.is_empty() => {
                json!({"type":"estimateBackup","ids":self.selected,"mode":mode,
                    "path":(!path.is_empty()).then_some(path.clone())})
            }
            _ if !path.is_empty() => json!({"type":"backupDestinationSpace","path":path}),
            _ => return,
        };
        self.run(
            window,
            cx,
            request,
            move |page, result, _, _| match result {
                Ok(value) => page.estimate = Some(Estimate { path, value }),
                Err(error) => page.notice = Some(Err(error)),
            },
        );
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.export_path.read(cx).value().trim().to_owned();
        let password = optional_password(&self.export_password, cx);
        let verify = optional_password(&self.verify_password, cx);
        let data_mode = self.mode.data_mode();
        let error = if path.is_empty() {
            Some("请指定 ZIP 保存位置。")
        } else if password != verify {
            Some("两次输入的密码不同。")
        } else if data_mode.is_some() && (password.is_none() || self.selected.is_empty()) {
            Some("Chrome 数据备份需要选择目录并设置密码。")
        } else if data_mode.is_some() && self.has_running() && !self.close_running {
            Some("请先退出占用所选资料的 Chrome，或明确授权备份前关闭。")
        } else {
            None
        };
        if let Some(error) = error {
            self.notice = Some(Err(error.into()));
            cx.notify();
            return;
        }
        let allow_close = data_mode.is_some() && self.close_running;
        let request = json!({
            "type":"exportBackup", "path":path, "password":password,
            "ids":data_mode.map(|_| &self.selected), "mode":data_mode.unwrap_or("full"),
            "closeRunning":allow_close, "reopen":allow_close && self.reopen,
        });
        self.run(window, cx, request, |page, result, window, cx| {
            if result.is_ok() {
                page.export_password
                    .update(cx, |input, cx| input.set_value("", window, cx));
                page.verify_password
                    .update(cx, |input, cx| input.set_value("", window, cx));
                page.clear_estimate();
            }
            page.report(result, "已提交备份任务");
        });
    }

    fn has_running(&self) -> bool {
        self.targets.iter().any(|item| {
            self.selected.contains(field(item, "id")) && field(item, "status") == "running"
        }) || self
            .estimate
            .as_ref()
            .and_then(|estimate| estimate.value["runningIds"].as_array())
            .is_some_and(|ids| {
                ids.iter()
                    .any(|id| id.as_str().is_some_and(|id| self.selected.contains(id)))
            })
    }

    fn inspect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.restore_path.read(cx).value().trim().to_owned();
        if path.is_empty() {
            self.notice = Some(Err("请选择备份 ZIP 文件。".into()));
            cx.notify();
            return;
        }
        let password = optional_password(&self.restore_password, cx);
        let request = json!({"type":"inspectBackup","path":path,"password":password});
        self.run(
            window,
            cx,
            request,
            |page, result, window, cx| match result {
                Err(error) => page.notice = Some(Err(error)),
                Ok(summary) => {
                    let entries = summary["environments"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .enumerate()
                        .map(|(index, environment)| {
                            let name = field(environment, "name").to_owned();
                            let leaf = safe_leaf(&name, index + 1);
                            RestoreEntry {
                                id: field(environment, "id").to_owned(),
                                name,
                                source: field(environment, "userDataDir").to_owned(),
                                path_status: field(environment, "pathStatus").to_owned(),
                                bytes: environment["bytes"].as_u64().unwrap_or_default(),
                                selected: true,
                                parent: cx.new(|cx| {
                                    InputState::new(window, cx).placeholder("目标上级文件夹")
                                }),
                                leaf: cx.new(|cx| InputState::new(window, cx).default_value(leaf)),
                            }
                        })
                        .collect();
                    page.preview = Some(Preview {
                        summary,
                        entries,
                        import_config: true,
                    });
                }
            },
        );
    }

    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = &self.preview else {
            return;
        };
        let mut seen = HashSet::new();
        let destinations = preview
            .entries
            .iter()
            .filter(|entry| entry.selected)
            .map(|entry| {
                let parent = entry.parent.read(cx).value();
                let leaf = entry.leaf.read(cx).value();
                let parent = PathBuf::from(parent.trim());
                let leaf = leaf.trim();
                if !parent.is_absolute() || !valid_leaf(leaf) {
                    return Err(format!(
                        "请为“{}”指定绝对上级路径和有效的新文件夹名称。",
                        entry.name
                    ));
                }
                let path = parent.join(leaf);
                let key = path.to_string_lossy().replace('/', "\\").to_lowercase();
                if !seen.insert(key) {
                    return Err("每个环境需要不同的目标目录。".into());
                }
                Ok(json!({"id":entry.id, "path":path}))
            })
            .collect::<Result<Vec<_>, String>>();
        let destinations = match destinations {
            Ok(items) if !items.is_empty() || preview.import_config => items,
            Ok(_) => {
                self.notice = Some(Err("请选择要恢复的管理配置或 Chrome 数据。".into()));
                cx.notify();
                return;
            }
            Err(error) => {
                self.notice = Some(Err(error));
                cx.notify();
                return;
            }
        };
        let path = self.restore_path.read(cx).value().trim().to_owned();
        let password = optional_password(&self.restore_password, cx);
        let request = json!({
            "type":"restoreBackup","path":path,"password":password,
            "importConfig":preview.import_config,"destinations":destinations,
        });
        self.run(window, cx, request, |page, result, window, cx| {
            if result.is_ok() {
                page.preview = None;
                page.restore_password
                    .update(cx, |input, cx| input.set_value("", window, cx));
            }
            page.report(result, "已提交恢复任务");
        });
    }

    fn render_export(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.busy;
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let has_data = self.mode.data_mode().is_some();
        let has_running = self.has_running();
        let path = self.export_path.read(cx).value();
        let estimate = self.estimate.as_ref();
        let bytes = estimate.and_then(|estimate| estimate.value["bytes"].as_u64());
        let space = estimate
            .filter(|estimate| estimate.path == path.trim())
            .and_then(|estimate| estimate.value["availableBytes"].as_u64());
        let profiles: u64 = self
            .targets
            .iter()
            .filter(|item| self.selected.contains(field(item, "id")))
            .filter_map(|item| item["profileCount"].as_u64())
            .sum();
        let all = !self.targets.is_empty() && self.selected.len() == self.targets.len();
        div().flex().flex_col().gap_3()
            .when(has_data, |panel| {
                panel.child(div().flex().items_center().justify_between().gap_2()
                    .child(div().font_semibold().child(format!("已选 {} / {} 个目录，{} 个 Profile",
                        self.selected.len(), self.targets.len(), profiles)))
                    .child(Button::new("backup-select-all").label(if all { "取消全选" } else { "全选" })
                        .disabled(disabled || self.targets.is_empty())
                        .on_click(cx.listener(move |page, _, _, cx| {
                            page.selected = if all { BTreeSet::new() } else {
                                page.targets.iter().filter_map(|item| item["id"].as_str().map(str::to_owned)).collect()
                            };
                            page.clear_estimate();
                            cx.notify();
                        }))))
                    .child(div().id("backup-targets").max_h(px(246.)).overflow_y_scroll()
                        .border_1().border_color(border).rounded_md().p_2().flex().flex_col().gap_2()
                        .when(self.targets.is_empty(), |list| list.child(div().text_color(muted)
                            .child("没有可备份的目录。可先在环境管理中添加 Chrome 数据目录。")))
                        .children(self.targets.iter().enumerate().map(|(index, item)| {
                            let id = field(item, "id").to_owned();
                            let status = match field(item, "status") {
                                "running" => "运行中",
                                "stopped" => "未运行",
                                _ => "待核对",
                            };
                            let source = if item["registered"].as_bool().unwrap_or_default() {
                                "已登记"
                            } else {
                                "自动发现"
                            };
                            let checked = self.selected.contains(&id);
                            let name = field(item, "name");
                            div().flex().flex_col().gap_1().p_2()
                                .child(Checkbox::new(("backup-target", index)).checked(checked).disabled(disabled)
                                    .label(format!("{name} · {source} · {status} · {} 个 Profile",
                                        item["profileCount"].as_u64().unwrap_or_default()))
                                    .on_click(cx.listener(move |page, checked: &bool, _, cx| {
                                        if *checked { page.selected.insert(id.clone()); } else { page.selected.remove(&id); }
                                        page.clear_estimate();
                                        cx.notify();
                                    })))
                                .child(div().text_xs().text_color(muted).child(field(item, "userDataDir").to_owned()))
                        })))
            })
            .child(div().flex().gap_2().items_center()
                .child(div().flex_1().min_w_0().child(Input::new(&self.export_path)
                    .aria_label("ZIP 保存位置").disabled(disabled)))
                .child(Button::new("backup-save-path").label("选择保存位置").disabled(disabled)
                    .on_click(cx.listener(|page, _, window, cx| page.choose_zip_to_save(window, cx)))))
            .child(div().flex().gap_2().items_center().flex_wrap()
                .child(Button::new("backup-estimate").label(if has_data { "估算备份与目标空间" } else { "查看磁盘空间" })
                    .disabled(disabled)
                    .on_click(cx.listener(|page, _, window, cx| page.estimate(window, cx))))
                .children(bytes.map(|bytes| div().text_sm().child(format!("压缩前约 {}", format_size(bytes)))))
                .children(space.map(|bytes| div().text_sm().child(format!("目标磁盘可用 {}", format_size(bytes))))))
            .when(has_running, |panel| panel.child(div().text_sm().text_color(muted)
                .child("所选目录有 Chrome 正在使用。备份会重新检查占用，同目录其他账号的窗口也可能关闭。")))
            .when(has_data, |panel| panel
                .child(Checkbox::new("backup-close-running").label("允许备份前正常关闭所选目录中的 Chrome")
                    .disabled(disabled).checked(self.close_running)
                    .on_click(cx.listener(|page, checked: &bool, _, cx| {
                        page.close_running = *checked;
                        if !*checked { page.reopen = false; }
                        cx.notify();
                    })))
                .when(self.close_running, |panel| panel.child(
                    Checkbox::new("backup-reopen").label("备份完成后重新打开本次关闭的 Chrome 环境")
                        .disabled(disabled).checked(self.reopen)
                        .on_click(cx.listener(|page, checked: &bool, _, cx| {
                            page.reopen = *checked; cx.notify();
                        })))))
            .child(div().flex().gap_3().flex_wrap().children([
                (if has_data { "备份密码（必填）" } else { "备份密码（可选）" }, &self.export_password),
                ("确认密码", &self.verify_password),
            ].into_iter().map(|(label, input)| {
                div().flex_1().min_w(px(170.)).flex().flex_col().gap_1()
                    .child(div().text_sm().child(label))
                    .child(Input::new(input).aria_label(label).disabled(disabled))
            })))
            .child(div().child(Button::new("backup-submit").primary().disabled(disabled)
                .label(if has_data { "开始备份" } else { "导出管理配置" })
                .on_click(cx.listener(|page, _, window, cx| page.export(window, cx)))))
    }

    fn render_restore(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.busy;
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        div().flex().flex_col().gap_3()
            .when(self.preview.is_none(), |panel| panel
                .child(div().flex().gap_2()
                    .child(div().flex_1().min_w_0().child(Input::new(&self.restore_path)
                        .aria_label("ZIP 备份路径").disabled(disabled)))
                    .child(Button::new("restore-choose-zip").label("选择 ZIP").disabled(disabled)
                        .on_click(cx.listener(|page, _, window, cx| {
                            page.choose_existing(vec![page.restore_path.clone()], false, window, cx)
                        }))))
                .child(div().text_sm().child("备份密码（按需填写）"))
                .child(Input::new(&self.restore_password).aria_label("备份密码").disabled(disabled))
                .child(div().child(Button::new("restore-inspect").label("验证并预览").primary().disabled(disabled)
                    .on_click(cx.listener(|page, _, window, cx| page.inspect(window, cx))))))
            .children(self.preview.as_ref().map(|preview| {
                let title = match field(&preview.summary, "kind") {
                    "compact" => "精简 Chrome 数据备份",
                    "full" => "完整 Chrome 数据备份",
                    _ => "管理配置备份",
                };
                let encrypted = preview.summary["encrypted"].as_bool().unwrap_or_default();
                let date = preview.summary["createdAt"].as_i64()
                    .and_then(chrono::DateTime::from_timestamp_millis)
                    .map(|date| date.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string());
                div().flex().flex_col().gap_3()
                    .child(div().flex().gap_2().items_center().justify_between()
                        .child(div().font_semibold().child(format!("{title} · 版本 {}{}",
                            preview.summary["version"].as_u64().unwrap_or_default(), if encrypted { " · 已加密" } else { "" })))
                        .child(Button::new("restore-change").label("更换备份").disabled(disabled)
                            .on_click(cx.listener(|page, _, window, cx| {
                                page.preview = None;
                                page.restore_password.update(cx, |input, cx| input.set_value("", window, cx));
                                cx.notify();
                            }))))
                    .child(div().text_sm().text_color(muted).child(format!("{} 个环境 · {} 个分组",
                        preview.summary["configCount"].as_u64().unwrap_or_default(),
                        preview.summary["groupCount"].as_u64().unwrap_or_default())))
                    .children(date.map(|date| div().text_sm().text_color(muted).child(format!("备份时间  {date}"))))
                    .when(!preview.entries.is_empty(), |panel| panel
                        .child(div().child(Button::new("restore-shared-parent").label("为已选环境统一指定上级目录")
                            .disabled(disabled || !preview.entries.iter().any(|entry| entry.selected))
                            .on_click(cx.listener(|page, _, window, cx| {
                                let inputs = page.preview.as_ref().into_iter()
                                    .flat_map(|preview| &preview.entries).filter(|entry| entry.selected)
                                    .map(|entry| entry.parent.clone()).collect();
                                page.choose_existing(inputs, true, window, cx);
                            }))))
                        .child(div().flex().flex_col().gap_2().children(preview.entries.iter().enumerate().map(|(index, entry)| {
                            let parent = entry.parent.clone();
                            div().flex().flex_col().gap_2().p_3().rounded_md().border_1().border_color(border)
                                .child(Checkbox::new(("restore-target", index)).checked(entry.selected)
                                    .label(format!("{} · {}", entry.name, format_size(entry.bytes)))
                                    .disabled(disabled)
                                    .on_click(cx.listener(move |page, checked: &bool, _, cx| {
                                        if let Some(entry) = page.preview.as_mut().and_then(|preview| preview.entries.get_mut(index)) {
                                            entry.selected = *checked;
                                        }
                                        cx.notify();
                                    })))
                                .child(div().text_xs().text_color(muted).child(format!("{} · {}", entry.path_status, entry.source)))
                                .when(entry.selected, |entry_view| entry_view
                                    .child(div().flex().gap_2()
                                        .child(div().flex_1().min_w_0().child(Input::new(&entry.parent)
                                            .aria_label("目标上级文件夹").disabled(disabled)))
                                        .child(Button::new(("restore-parent", index)).label("选择上级目录").disabled(disabled)
                                            .on_click(cx.listener(move |page, _, window, cx| {
                                                page.choose_existing(vec![parent.clone()], true, window, cx)
                                            }))))
                                    .child(div().text_xs().child("新文件夹名称"))
                                    .child(Input::new(&entry.leaf).aria_label("新文件夹名称").disabled(disabled)))
                        }))))
                    .child(div().font_semibold().child("配置明细与路径状态"))
                    .children(preview.summary["configuration"].as_array().into_iter().flatten().map(|item| {
                        div().text_sm().text_color(muted).child(format!("{} · {} · {}",
                            field(item, "name"), field(item, "pathStatus"), field(item, "userDataDir")))
                    }))
                    .children(preview.summary["groups"].as_array().into_iter().flatten().map(|item| {
                        div().text_sm().text_color(muted).child(format!("分组 · {}", field(item, "name")))
                    }))
                    .when(!preview.entries.is_empty(), |panel| panel
                        .child(Checkbox::new("restore-import-config").label("同时导入管理配置并绑定恢复的数据目录")
                            .checked(preview.import_config).disabled(disabled)
                            .on_click(cx.listener(|page, checked: &bool, _, cx| {
                                if let Some(preview) = &mut page.preview { preview.import_config = *checked; }
                                cx.notify();
                            }))))
                    .child(div().text_sm().text_color(muted).child(if preview.entries.is_empty() {
                        "导入后可重新绑定本机路径，也可回退到最近一次导入之前。"
                    } else {
                        "恢复只使用新的目录。更换电脑或重装 Windows 后，部分网站可能需要重新登录。"
                    }))
                    .child(div().child(Button::new("restore-apply").label("确认恢复").primary().disabled(disabled)
                        .on_click(cx.listener(|page, _, window, cx| page.restore(window, cx)))))
            }))
    }
}

impl Render for BackupPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        div()
            .id("backup-page")
            .size_full()
            .overflow_y_scroll()
            .p_6()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_size(px(24.)).font_semibold().child("备份与恢复"))
                    .child(
                        Button::new("backup-refresh")
                            .label("刷新目录")
                            .disabled(self.busy)
                            .on_click(cx.listener(|page, _, window, cx| page.refresh(window, cx))),
                    ),
            )
            .children(self.pending.as_ref().map(|pending| {
                div()
                    .border_1()
                    .border_color(border)
                    .rounded_md()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .font_semibold()
                            .text_color(danger)
                            .child("发现中断的恢复任务"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .child("请验证已写入的资料，再到环境管理中重新绑定目录。"),
                    )
                    .children(
                        ["path", "stagingPath"]
                            .into_iter()
                            .filter_map(|key| pending[key].as_str())
                            .map(|value| div().text_sm().child(value.to_owned())),
                    )
                    .children(
                        pending["restored"]
                            .as_object()
                            .into_iter()
                            .flatten()
                            .filter_map(|(_, path)| path.as_str())
                            .map(|path| div().text_sm().child(path.to_owned())),
                    )
            }))
            .child(
                div().flex().flex_wrap().gap_2().children(
                    [Mode::Compact, Mode::Full, Mode::Config, Mode::Restore]
                        .into_iter()
                        .enumerate()
                        .map(|(index, mode)| {
                            Button::new(("backup-mode", index))
                                .label(mode.label())
                                .selected(self.mode == mode)
                                .disabled(self.busy)
                                .on_click(cx.listener(move |page, _, _, cx| {
                                    if page.mode != mode {
                                        page.mode = mode;
                                        page.clear_estimate();
                                        page.notice = None;
                                        page.confirm_rollback = false;
                                        cx.notify();
                                    }
                                }))
                        }),
                ),
            )
            .child(
                div()
                    .border_1()
                    .border_color(border)
                    .rounded_lg()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().font_semibold().child(self.mode.label()))
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(self.mode.description()),
                    )
                    .when(self.mode == Mode::Restore, |panel| {
                        panel.child(self.render_restore(cx))
                    })
                    .when(self.mode != Mode::Restore, |panel| {
                        panel.child(self.render_export(cx))
                    }),
            )
            .child(
                div()
                    .border_1()
                    .border_color(border)
                    .rounded_lg()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().font_semibold().child("回退导入"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child("将管理配置还原到最近一次导入之前。"),
                    )
                    .when(self.confirm_rollback, |panel| {
                        panel.child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    Button::new("rollback-confirm")
                                        .label("确认回退配置")
                                        .danger()
                                        .disabled(self.busy)
                                        .on_click(cx.listener(|page, _, window, cx| {
                                            page.confirm_rollback = false;
                                            page.run(
                                                window,
                                                cx,
                                                json!({"type":"rollbackConfig"}),
                                                |page, result, _, _| {
                                                    page.report(result, "已回退管理配置");
                                                },
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("rollback-cancel")
                                        .label("取消")
                                        .disabled(self.busy)
                                        .on_click(cx.listener(|page, _, _, cx| {
                                            page.confirm_rollback = false;
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                    .when(!self.confirm_rollback, |panel| {
                        panel.child(
                            div().child(
                                Button::new("rollback-start")
                                    .label("回退配置…")
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|page, _, _, cx| {
                                        page.confirm_rollback = true;
                                        cx.notify();
                                    })),
                            ),
                        )
                    }),
            )
            .when(self.busy, |panel| {
                panel.child(div().text_sm().text_color(muted).child("正在处理…"))
            })
            .children(self.notice.as_ref().map(|notice| match notice {
                Ok(message) => div().text_color(muted).child(message.clone()),
                Err(message) => div().text_color(danger).child(message.clone()),
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_windows_device_names_and_invalid_directory_components() {
        for name in ["CON", "COM¹.txt", "LPT2", "folder.", "a/b", "", ".."] {
            assert!(!valid_leaf(name), "unexpectedly allowed {name:?}");
        }
        assert!(valid_leaf("恢复-工作"));
    }

    #[test]
    fn preview_defaults_do_not_copy_invalid_or_reserved_paths() {
        assert_eq!(safe_leaf("   ", 1), "MultiChrome-restored-1");
        assert_eq!(safe_leaf("Profile:工作", 2), "Profile-工作-restored-2");
        assert!(valid_leaf(&safe_leaf("CON.log", 3)));
    }
}
