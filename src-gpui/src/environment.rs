use crate::backend::Backend;
use gpui_kit::accesskit::Role;
use gpui_kit::base::Disableable;
use gpui_kit::component::{
    ActiveTheme, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
};
use gpui_kit::{
    Context, Div, Entity, EventEmitter, IntoElement, ParentElement, PathPromptOptions, Render,
    Stateful, Styled, Window, div, prelude::*, px,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize,
        },
        UI::Shell::{
            FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NODEREFERENCELINKS, FileOpenDialog,
            IFileOpenDialog, SIGDN_FILESYSPATH,
        },
    },
    core::{HRESULT, w},
};

#[derive(Clone, Copy, PartialEq)]
enum StatusFilter {
    All,
    Active,
    Stopped,
    NeedsBinding,
}

impl StatusFilter {
    fn label(self) -> &'static str {
        match self {
            Self::All => "全部状态",
            Self::Active => "运行中",
            Self::Stopped => "已停止",
            Self::NeedsBinding => "待绑定",
        }
    }

    fn matches(self, item: &Value) -> bool {
        match self {
            Self::All => true,
            Self::Active => matches!(
                field(item, "status"),
                "running" | "background" | "starting" | "closing" | "blocked"
            ),
            Self::Stopped => matches!(field(item, "status"), "stopped" | "failed"),
            Self::NeedsBinding => flag(item, "needsBinding"),
        }
    }
}

struct EnvironmentForm {
    id: Option<String>,
    name: Entity<InputState>,
    executable: Entity<InputState>,
    directory: Entity<InputState>,
    profile: Entity<InputState>,
    note: Entity<InputState>,
    folder_name: Entity<InputState>,
    group: Option<String>,
    create: bool,
    profiles: Vec<String>,
}

struct ArrangeForm {
    ids: Vec<String>,
    rows: Entity<InputState>,
    columns: Entity<InputState>,
    monitor: Option<String>,
}

struct ScanView {
    result: Value,
    query: Entity<InputState>,
    selected: HashSet<String>,
    expanded: HashSet<String>,
}

enum View {
    List,
    Detail(String),
    Edit(EnvironmentForm),
    Arrange(ArrangeForm),
    Move {
        ids: Vec<String>,
        group: Option<String>,
    },
    Scan(ScanView),
    Confirm {
        title: &'static str,
        detail: String,
        request: Value,
        done: &'static str,
        return_to_list: bool,
    },
}

enum After {
    State,
    Scan,
    Shortcut,
    Mutation {
        message: &'static str,
        list: bool,
        clear_selection: bool,
    },
    ImportScan,
}

pub(crate) struct EnvironmentPage {
    backend: Backend,
    state: Value,
    search: Entity<InputState>,
    view: View,
    status_filter: StatusFilter,
    group_filter: Option<String>,
    selected: HashSet<String>,
    busy: bool,
    notice: Option<(bool, String)>,
}

pub(crate) enum EnvironmentEvent {
    Backup(Vec<String>),
}

impl EventEmitter<EnvironmentEvent> for EnvironmentPage {}

impl EnvironmentPage {
    pub(crate) fn new(backend: Backend, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = input("", "搜索环境名称、资料目录、账号或分组", window, cx);
        cx.subscribe_in(&search, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let mut page = Self {
            backend,
            state: Value::Null,
            search,
            view: View::List,
            status_filter: StatusFilter::All,
            group_filter: None,
            selected: HashSet::new(),
            busy: false,
            notice: None,
        };
        page.refresh(window, cx);
        page
    }

    pub(crate) fn update_state(&mut self, state: Value, cx: &mut Context<Self>) {
        self.selected.retain(|id| {
            collection(&state, "environments")
                .iter()
                .any(|item| field(item, "id") == id)
        });
        if let Some(group) = self.group_filter.as_deref()
            && !group.is_empty()
            && !collection(&state, "groups")
                .iter()
                .any(|item| field(item, "id") == group)
        {
            self.group_filter = None;
        }
        if self.state != state {
            self.state = state;
            cx.notify();
        }
    }

    pub(crate) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request(json!({ "type": "state" }), After::State, window, cx);
    }

    pub(crate) fn scan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request(json!({ "type": "scan" }), After::Scan, window, cx);
    }

    fn request(
        &mut self,
        request: Value,
        after: After,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run(move |backend| backend.request(request), after, window, cx);
    }

    fn run(
        &mut self,
        work: impl FnOnce(Backend) -> Result<Value, String> + Send + 'static,
        after: After,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        if !matches!(after, After::State) {
            self.notice = None;
        }
        cx.notify();
        let backend = self.backend.clone();
        let reload = matches!(
            after,
            After::Scan | After::Mutation { .. } | After::ImportScan
        );
        let task = cx.background_spawn(async move {
            let result = work(backend.clone());
            let state = if reload && result.is_ok() {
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
                    Ok(value) => page.handle_result(after, value, window, cx),
                    Err(error) => page.notice = Some((true, error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn handle_result(
        &mut self,
        after: After,
        value: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match after {
            After::State => self.update_state(value, cx),
            After::Shortcut => self.edit(&value, window, cx),
            After::Scan => {
                let items = collection(&value, "candidates");
                let selected = items
                    .iter()
                    .filter(|item| !self.is_registered(item))
                    .map(|item| field(item, "userDataDir").to_owned())
                    .collect();
                let expanded = items
                    .iter()
                    .find(|item| !collection(item, "profiles").is_empty())
                    .map(|item| field(item, "userDataDir").to_owned())
                    .into_iter()
                    .collect();
                let query = input("", "搜索扫描结果、邮箱或 Profile", window, cx);
                cx.subscribe_in(&query, window, |_, _, event, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
                .detach();
                self.view = View::Scan(ScanView {
                    result: value,
                    query,
                    selected,
                    expanded,
                });
            }
            After::Mutation {
                message,
                list,
                clear_selection,
            } => {
                self.notice = Some((
                    false,
                    value["message"].as_str().unwrap_or(message).to_owned(),
                ));
                if clear_selection {
                    self.selected.clear();
                }
                if list {
                    self.view = View::List;
                }
            }
            After::ImportScan => {
                let count = value["imported"].as_u64().unwrap_or_default();
                let errors: Vec<_> = collection(&value, "errors")
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                let message = if errors.is_empty() {
                    format!("已登记 {count} 个环境")
                } else {
                    format!("已登记 {count} 个环境。{}", errors.join("；"))
                };
                self.notice = Some((!errors.is_empty(), message));
                if errors.is_empty() {
                    self.view = View::List;
                }
            }
        }
    }

    fn edit(&mut self, item: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let chrome = optional(item, "chromeExePath")
            .unwrap_or_else(|| field(&self.state, "chromePath").to_owned());
        self.notice = None;
        self.view = View::Edit(EnvironmentForm {
            id: optional(item, "id"),
            name: input(field(item, "name"), "例如 工作资料", window, cx),
            executable: input(chrome, "选择 chrome.exe", window, cx),
            directory: input(
                field(item, "userDataDir"),
                "包含 Local State 的数据根目录",
                window,
                cx,
            ),
            profile: input(
                field(item, "launchProfileDir"),
                "留空使用 Chrome 默认选择",
                window,
                cx,
            ),
            note: input(
                field(item, "manualAccountLabel"),
                "用于识别账号",
                window,
                cx,
            ),
            folder_name: input("", "例如 research", window, cx),
            group: optional(item, "groupId"),
            create: false,
            profiles: collection(item, "profiles")
                .iter()
                .filter_map(|profile| optional(profile, "directory"))
                .collect(),
        });
    }

    fn submit_environment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let View::Edit(form) = &self.view else {
            return;
        };
        let directory = form.directory.read(cx).value();
        let leaf = form.folder_name.read(cx).value();
        let root = if form.create {
            match child_data_path(directory.as_ref(), leaf.as_ref()) {
                Ok(root) => root,
                Err(error) => {
                    self.error(error, cx);
                    return;
                }
            }
        } else {
            directory.trim().to_owned()
        };
        let request = json!({
            "type": "saveEnvironment",
            "environment": {
                "id": form.id.as_deref().unwrap_or_default(),
                "name": form.name.read(cx).value().trim(),
                "chromeExePath": form.executable.read(cx).value().trim(),
                "userDataDir": root,
                "launchProfileDir": nonempty(form.profile.read(cx).value().as_ref()),
                "groupId": form.group,
                "manualAccountLabel": nonempty(form.note.read(cx).value().as_ref()),
                "createDirectory": form.create,
            },
        });
        self.request(
            request,
            After::Mutation {
                message: "已保存环境",
                list: true,
                clear_selection: false,
            },
            window,
            cx,
        );
    }

    fn error(&mut self, error: String, cx: &mut Context<Self>) {
        self.notice = Some((true, error));
        cx.notify();
    }

    fn choose(
        &mut self,
        target: Entity<InputState>,
        directory: bool,
        label: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: !directory,
            directories: directory,
            multiple: false,
            prompt: Some(label.into()),
        });
        cx.spawn_in(window, async move |page, cx| {
            let outcome = picker.await;
            let _ = page.update_in(cx, |page, window, cx| match outcome {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        target.update(cx, |input, cx| {
                            input.set_value(path.to_string_lossy().into_owned(), window, cx)
                        });
                    }
                }
                Ok(Ok(None)) => {}
                Ok(Err(error)) => page.error(error.to_string(), cx),
                Err(error) => page.error(error.to_string(), cx),
            });
        })
        .detach();
    }

    fn choose_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = window
            .window_handle()
            .ok()
            .and_then(|handle| match handle.as_raw() {
                RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
                _ => None,
            });
        self.busy = true;
        cx.notify();
        let (send, receive) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let result = prompt_shortcut(owner);
            let _ = send.send_blocking(result);
        });
        cx.spawn_in(window, async move |page, cx| {
            let result = receive.recv().await;
            let _ = page.update_in(cx, |page, window, cx| {
                page.busy = false;
                match result {
                    Ok(Ok(Some(path))) => {
                        if path
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
                        {
                            page.request(
                                json!({ "type": "importShortcut", "path": path }),
                                After::Shortcut,
                                window,
                                cx,
                            );
                        } else {
                            page.error("请选择 Windows 快捷方式（.lnk）。".into(), cx);
                        }
                    }
                    Ok(Ok(None)) => cx.notify(),
                    Ok(Err(error)) => page.error(error, cx),
                    Err(error) => page.error(error.to_string(), cx),
                }
            });
        })
        .detach();
    }

    fn visible_rows<'a>(&'a self, query: &str) -> Vec<&'a Value> {
        let query = query.trim().to_lowercase();
        collection(&self.state, "environments")
            .iter()
            .filter(|row| {
                self.status_filter.matches(row)
                    && self
                        .group_filter
                        .as_deref()
                        .is_none_or(|id| field(row, "groupId") == id)
                    && (query.is_empty()
                        || ["name", "userDataDir", "manualAccountLabel"]
                            .into_iter()
                            .any(|key| field(row, key).to_lowercase().contains(&query))
                        || self
                            .group_label(field(row, "groupId"))
                            .to_lowercase()
                            .contains(&query)
                        || collection(row, "profiles").iter().any(|profile| {
                            ["name", "email", "directory"]
                                .into_iter()
                                .any(|key| field(profile, key).to_lowercase().contains(&query))
                        }))
            })
            .collect()
    }

    fn group_label(&self, id: &str) -> &str {
        collection(&self.state, "groups")
            .iter()
            .find(|group| field(group, "id") == id)
            .map_or("未分组", |group| field(group, "name"))
    }

    fn find_environment(&self, id: &str) -> Option<&Value> {
        collection(&self.state, "environments")
            .iter()
            .find(|item| field(item, "id") == id)
    }

    fn is_registered(&self, candidate: &Value) -> bool {
        flag(candidate, "registered")
            || collection(&self.state, "environments").iter().any(|item| {
                path_key(field(item, "userDataDir")) == path_key(field(candidate, "userDataDir"))
            })
    }

    fn operate(
        &mut self,
        action: &'static str,
        ids: Vec<String>,
        handle: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        let count = ids.len();
        let request =
            json!({ "type": "operate", "action": action, "ids": ids, "windowHandle": handle });
        match action {
            "close" | "forceClose" => {
                let forced = action == "forceClose";
                self.view = View::Confirm {
                    title: if forced {
                        "强制结束 Chrome"
                    } else {
                        "关闭 Chrome"
                    },
                    detail: if forced {
                        format!(
                            "将强制结束所选 {count} 个环境的 Chrome。每个数据目录里的所有个人资料窗口都会关闭，未保存的网页内容可能丢失。"
                        )
                    } else {
                        format!(
                            "将正常关闭所选 {count} 个环境。每个数据目录里的所有个人资料窗口都会关闭。"
                        )
                    },
                    request,
                    done: "已提交 Chrome 关闭任务",
                    return_to_list: true,
                };
                cx.notify();
            }
            _ => self.request(
                request,
                After::Mutation {
                    message: if action == "focus" {
                        "已提交窗口定位"
                    } else {
                        "已提交 Chrome 启动"
                    },
                    list: false,
                    clear_selection: false,
                },
                window,
                cx,
            ),
        }
    }

    fn remove(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        self.view = View::Confirm {
            title: "移除环境登记",
            detail: format!(
                "将移除 {} 个环境的登记。各环境原有的 Chrome 资料仍保存在原目录。",
                ids.len()
            ),
            request: json!({ "type": "removeEnvironments", "ids": ids }),
            done: "已移除环境登记",
            return_to_list: true,
        };
        cx.notify();
    }

    fn arrange(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let settings = &self.state["settings"];
        self.view = View::Arrange(ArrangeForm {
            ids,
            rows: input(
                settings["defaultRows"].as_u64().unwrap_or(2).to_string(),
                "1–12",
                window,
                cx,
            ),
            columns: input(
                settings["defaultColumns"].as_u64().unwrap_or(2).to_string(),
                "1–12",
                window,
                cx,
            ),
            monitor: None,
        });
        self.notice = None;
        cx.notify();
    }

    fn submit_arrange(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let View::Arrange(form) = &self.view else {
            return;
        };
        let rows = layout_number(form.rows.read(cx).value().as_ref());
        let columns = layout_number(form.columns.read(cx).value().as_ref());
        let (Some(rows), Some(columns)) = (rows, columns) else {
            self.error("行数和列数都应是 1 到 12 的整数。".into(), cx);
            return;
        };
        self.request(
            json!({ "type": "arrange", "ids": form.ids, "rows": rows, "columns": columns, "monitorId": form.monitor }),
            After::Mutation { message: "已提交窗口排列", list: true, clear_selection: false }, window, cx,
        );
    }

    fn import_scan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let View::Scan(scan) = &self.view else {
            return;
        };
        let candidates: Vec<_> = collection(&scan.result, "candidates")
            .iter()
            .filter(|item| {
                scan.selected.contains(field(item, "userDataDir")) && !self.is_registered(item)
            })
            .cloned()
            .collect();
        if candidates.is_empty() {
            return;
        }
        self.run(
            move |backend| {
                let mut imported = 0;
                let mut errors = Vec::new();
                for item in candidates {
                    match backend.request(
                        json!({ "type": "saveEnvironment", "environment": candidate_draft(&item) }),
                    ) {
                        Ok(_) => imported += 1,
                        Err(error) => errors.push(format!("{}：{error}", field(&item, "name"))),
                    }
                }
                Ok(json!({ "imported": imported, "errors": errors }))
            },
            After::ImportScan,
            window,
            cx,
        );
    }
}

fn input<V>(
    value: impl Into<String>,
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState>
where
    V: 'static,
{
    let value = value.into();
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(value)
    })
}

fn field<'a>(item: &'a Value, name: &str) -> &'a str {
    item[name].as_str().unwrap_or_default()
}

fn optional(item: &Value, name: &str) -> Option<String> {
    nonempty(field(item, name)).map(str::to_owned)
}

fn nonempty(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty()).then_some(text)
}

fn flag(item: &Value, name: &str) -> bool {
    item[name].as_bool().unwrap_or_default()
}

fn collection<'a>(item: &'a Value, name: &str) -> &'a [Value] {
    item[name].as_array().map_or(&[], Vec::as_slice)
}

fn child_data_path(parent: &str, leaf: &str) -> Result<String, String> {
    let leaf = leaf.trim();
    if leaf.is_empty()
        || leaf == "."
        || leaf == ".."
        || leaf.ends_with('.')
        || leaf
            .chars()
            .any(|ch| ch.is_control() || r#"\/:*?"<>|"#.contains(ch))
    {
        return Err("请输入有效的单个 Windows 文件夹名称。".into());
    }
    let parent = Path::new(parent.trim());
    if !parent.is_absolute() {
        return Err("请选择新文件夹的上级目录。".into());
    }
    Ok(parent.join(leaf).to_string_lossy().into_owned())
}

fn layout_number(text: &str) -> Option<u32> {
    text.trim()
        .parse()
        .ok()
        .filter(|number| (1..=12).contains(number))
}

fn path_key(path: &str) -> String {
    let normalized = path
        .trim_end_matches(['/', '\\'])
        .replace('/', "\\")
        .to_lowercase();
    if let Some(id) = normalized.strip_prefix(r"\\?\unc\") {
        format!(r"\\{id}")
    } else {
        normalized
            .strip_prefix(r"\\?\")
            .unwrap_or(&normalized)
            .to_owned()
    }
}

fn prompt_shortcut(owner: Option<isize>) -> Result<Option<PathBuf>, String> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    // The Windows dialog owns its COM objects on this dedicated STA thread.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() }
        .map_err(|error| error.to_string())?;
    let _apartment = Apartment;
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }
            .map_err(|error| error.to_string())?;
    // Preserve the shortcut itself instead of letting the Shell resolve it to chrome.exe.
    unsafe {
        dialog
            .SetOptions(FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_NODEREFERENCELINKS)
            .map_err(|error| error.to_string())?;
        dialog
            .SetTitle(w!("选择 Chrome 快捷方式（.lnk）"))
            .map_err(|error| error.to_string())?;
        match dialog.Show(owner.map(|handle| HWND(handle as *mut _))) {
            Err(error) if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => {
                return Ok(None);
            }
            Err(error) => return Err(error.to_string()),
            Ok(()) => {}
        }
        let item = dialog.GetResult().map_err(|error| error.to_string())?;
        let path = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|error| error.to_string())?;
        let decoded = path.to_string();
        CoTaskMemFree(Some(path.0.cast()));
        decoded
            .map(PathBuf::from)
            .map(Some)
            .map_err(|error| error.to_string())
    }
}

fn candidate_draft(item: &Value) -> Value {
    json!({
        "name": field(item, "name"),
        "chromeExePath": field(item, "chromeExePath"),
        "userDataDir": field(item, "userDataDir"),
        "launchProfileDir": optional(item, "launchProfileDir"),
    })
}

fn status_label(item: &Value) -> &'static str {
    if flag(item, "needsBinding") {
        return "待绑定";
    }
    match field(item, "status") {
        "running" => "运行中",
        "background" => "后台运行",
        "stopped" => "已停止",
        "starting" => "启动中",
        "closing" => "关闭中",
        "blocked" => "待处理",
        "failed" => "失败",
        _ => "状态未知",
    }
}

pub(crate) fn format_timestamp(value: &Value) -> String {
    value
        .as_i64()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|date| {
            date.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}

fn form_field(title: &'static str, child: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().font_semibold().child(title))
        .child(child)
}

fn section(title: &'static str) -> Div {
    div().text_lg().font_semibold().child(
        div()
            .id(title)
            .role(Role::Heading)
            .aria_label(title)
            .child(title),
    )
}

fn tiny_action(
    id: impl Into<gpui_kit::ElementId>,
    label: impl Into<gpui_kit::SharedString>,
    busy: bool,
) -> Button {
    Button::new(id).label(label).small().disabled(busy)
}

impl EnvironmentPage {
    fn controls(&self, cx: &mut Context<Self>) -> Div {
        let mut controls = div().flex().flex_wrap().gap_2().items_center().child(
            Input::new(&self.search)
                .aria_label("搜索环境")
                .w_full()
                .max_w(px(300.)),
        );
        controls = controls
            .child(
                tiny_action("scan-environments", "扫描 Chrome", self.busy)
                    .on_click(cx.listener(|page, _, window, cx| page.scan(window, cx))),
            )
            .child(
                tiny_action("import-environment-shortcut", "导入快捷方式", self.busy)
                    .on_click(cx.listener(|page, _, window, cx| page.choose_shortcut(window, cx))),
            )
            .child(
                tiny_action("add-environment", "添加环境", self.busy)
                    .primary()
                    .on_click(cx.listener(|page, _, window, cx| {
                        page.edit(&Value::Null, window, cx);
                        cx.notify();
                    })),
            );
        controls
    }

    fn group_choices(
        &self,
        selected: Option<&str>,
        target: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let choices = std::iter::once(("", "未分组")).chain(
            collection(&self.state, "groups")
                .iter()
                .map(|group| (field(group, "id"), field(group, "name"))),
        );
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .children(choices.enumerate().map(|(index, (id, label))| {
                let active = selected.unwrap_or_default() == id;
                let id = nonempty(id).map(str::to_owned);
                tiny_action((target, index), label.to_owned(), self.busy)
                    .when(active, |button| button.primary())
                    .on_click(cx.listener(move |page, _, _, cx| {
                        match &mut page.view {
                            View::Move { group, .. } => *group = id.clone(),
                            View::Edit(form) => form.group = id.clone(),
                            _ => {}
                        }
                        cx.notify();
                    }))
            }))
    }

    fn filter_controls(&self, cx: &mut Context<Self>) -> Div {
        let statuses = [
            StatusFilter::All,
            StatusFilter::Active,
            StatusFilter::Stopped,
            StatusFilter::NeedsBinding,
        ];
        let groups = std::iter::once((None, "全部分组"))
            .chain(std::iter::once((Some(""), "未分组")))
            .chain(
                collection(&self.state, "groups")
                    .iter()
                    .map(|group| (Some(field(group, "id")), field(group, "name"))),
            );
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(statuses.into_iter().enumerate().map(|(index, status)| {
                        tiny_action(("environment-status-filter", index), status.label(), false)
                            .when(self.status_filter == status, |button| button.primary())
                            .on_click(cx.listener(move |page, _, _, cx| {
                                page.status_filter = status;
                                page.selected.clear();
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(groups.enumerate().map(|(index, (group, label))| {
                        let active = self.group_filter.as_deref() == group;
                        let group = group.map(str::to_owned);
                        tiny_action(("environment-group-filter", index), label.to_owned(), false)
                            .when(active, |button| button.primary())
                            .on_click(cx.listener(move |page, _, _, cx| {
                                page.group_filter = group.clone();
                                page.selected.clear();
                                cx.notify();
                            }))
                    })),
            )
    }

    fn batch_controls(&self, ids: Vec<String>, cx: &mut Context<Self>) -> Div {
        let start = ids.clone();
        let close = ids.clone();
        let arrange = ids.clone();
        let moving = ids.clone();
        let backup = ids.clone();
        let count = ids.len();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(div().font_semibold().child(format!("已选 {count} 项")))
            .child(
                tiny_action("start-selected-environments", "启动选中", self.busy).on_click(
                    cx.listener(move |page, _, window, cx| {
                        page.operate("start", start.clone(), None, window, cx)
                    }),
                ),
            )
            .child(
                tiny_action("close-selected-environments", "关闭选中", self.busy).on_click(
                    cx.listener(move |page, _, window, cx| {
                        page.operate("close", close.clone(), None, window, cx)
                    }),
                ),
            )
            .child(
                tiny_action("arrange-selected-environments", "排列窗口", self.busy).on_click(
                    cx.listener(move |page, _, window, cx| {
                        page.arrange(arrange.clone(), window, cx)
                    }),
                ),
            )
            .child(
                tiny_action("move-selected-environments", "移动分组", self.busy).on_click(
                    cx.listener(move |page, _, _, cx| {
                        page.view = View::Move {
                            ids: moving.clone(),
                            group: None,
                        };
                        page.notice = None;
                        cx.notify();
                    }),
                ),
            )
            .child(
                tiny_action("remove-selected-environments", "移除登记", self.busy)
                    .on_click(cx.listener(move |page, _, _, cx| page.remove(ids.clone(), cx))),
            )
            .child(
                tiny_action("backup-selected-environments", "备份选中", self.busy).on_click(
                    cx.listener(move |_, _, _, cx| {
                        cx.emit(EnvironmentEvent::Backup(backup.clone()))
                    }),
                ),
            )
            .child(
                tiny_action("clear-selected-environments", "清空选择", false).on_click(
                    cx.listener(|page, _, _, cx| {
                        page.selected.clear();
                        cx.notify();
                    }),
                ),
            )
    }

    fn group_batch(&self, cx: &mut Context<Self>) -> Option<Div> {
        let group = self.group_filter.as_deref().filter(|id| !id.is_empty())?;
        let ids: Vec<_> = collection(&self.state, "environments")
            .iter()
            .filter(|item| field(item, "groupId") == group)
            .map(|item| field(item, "id").to_owned())
            .collect();
        if ids.is_empty() {
            return None;
        }
        let start = ids.clone();
        let close = ids.clone();
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("本组 {} 个环境", ids.len())),
                )
                .child(
                    tiny_action("start-environment-group", "启动本组", self.busy).on_click(
                        cx.listener(move |page, _, window, cx| {
                            page.operate("start", start.clone(), None, window, cx)
                        }),
                    ),
                )
                .child(
                    tiny_action("close-environment-group", "关闭本组", self.busy).on_click(
                        cx.listener(move |page, _, window, cx| {
                            page.operate("close", close.clone(), None, window, cx)
                        }),
                    ),
                )
                .child(
                    tiny_action("arrange-environment-group", "排列本组", self.busy).on_click(
                        cx.listener(move |page, _, window, cx| {
                            page.arrange(ids.clone(), window, cx)
                        }),
                    ),
                ),
        )
    }

    fn environment_row(&self, index: usize, row: &Value, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = field(row, "id").to_owned();
        let name = field(row, "name").to_owned();
        let for_select = id.clone();
        let for_open = id.clone();
        let for_detail = id.clone();
        let windows = collection(row, "windows").len();
        let pending = matches!(field(row, "status"), "starting" | "closing");
        let action = if windows > 0 { "focus" } else { "start" };
        let label = if windows > 0 { "定位" } else { "启动" };
        let note = field(row, "manualAccountLabel");
        let account = if note.is_empty() {
            collection(row, "profiles")
                .iter()
                .find_map(|p| optional(p, "email"))
        } else {
            Some(note.to_owned())
        };
        let subtitle = account
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| field(row, "userDataDir").to_owned());
        let compact = cx
            .try_global::<crate::settings_page::CompactView>()
            .is_some_and(|mode| mode.0);
        div()
            .id(("environment-row", index))
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py(if compact { px(4.) } else { px(9.) })
            .border_b_1()
            .border_color(cx.theme().border)
            .when(self.selected.contains(&id), |row| {
                row.bg(cx.theme().secondary)
            })
            .child(
                Checkbox::new(("choose-environment", index))
                    .accessibility_label(format!("选择 {name}"))
                    .checked(self.selected.contains(&id))
                    .on_click(cx.listener(move |page, checked, _, cx| {
                        if *checked {
                            page.selected.insert(for_select.clone());
                        } else {
                            page.selected.remove(&for_select);
                        }
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().font_semibold().truncate().child(name))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .w(px(95.))
                    .truncate()
                    .child(self.group_label(field(row, "groupId")).to_owned()),
            )
            .child(div().w(px(72.)).font_semibold().child(status_label(row)))
            .child(
                div()
                    .w(px(58.))
                    .text_right()
                    .child(format!("{windows} 窗口")),
            )
            .child(
                tiny_action(
                    ("open-environment", index),
                    label,
                    self.busy || pending || flag(row, "needsBinding"),
                )
                .on_click(cx.listener(move |page, _, window, cx| {
                    page.operate(action, vec![for_open.clone()], None, window, cx)
                })),
            )
            .child(
                tiny_action(("environment-details", index), "详情", false).on_click(cx.listener(
                    move |page, _, _, cx| {
                        page.view = View::Detail(for_detail.clone());
                        page.notice = None;
                        cx.notify();
                    },
                )),
            )
    }

    fn list_view(&self, cx: &mut Context<Self>) -> Div {
        let query = self.search.read(cx).value();
        let rows = self.visible_rows(query.as_ref());
        let visible: Vec<String> = rows.iter().map(|row| field(row, "id").to_owned()).collect();
        let picked = visible
            .iter()
            .filter(|id| self.selected.contains(*id))
            .cloned()
            .collect::<Vec<_>>();
        let selected_count = picked.len();
        let row_count = rows.len();
        let all = collection(&self.state, "environments");
        let active = all
            .iter()
            .filter(|item| StatusFilter::Active.matches(item))
            .count();
        let windows: usize = all
            .iter()
            .map(|item| collection(item, "windows").len())
            .sum();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.controls(cx))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{} 个已登记 · {active} 个运行中 · {windows} 个可见窗口",
                        all.len()
                    )),
            )
            .children(optional(&self.state, "scanError").map(|error| {
                div()
                    .text_color(cx.theme().danger)
                    .child(format!("Chrome 状态：{error}"))
            }))
            .child(self.filter_controls(cx))
            .children(self.group_batch(cx))
            .when(selected_count > 0, |container| {
                container.child(self.batch_controls(picked, cx))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .min_h(px(37.))
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_3()
                            .bg(cx.theme().secondary)
                            .child(
                                Checkbox::new("select-visible-environments")
                                    .accessibility_label("选择全部可见环境")
                                    .checked(row_count > 0 && row_count == selected_count)
                                    .indeterminate(selected_count > 0 && selected_count < row_count)
                                    .on_click(cx.listener(move |page, checked, _, cx| {
                                        if *checked {
                                            page.selected.extend(visible.iter().cloned());
                                        } else {
                                            for id in &visible {
                                                page.selected.remove(id);
                                            }
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .font_semibold()
                                    .child(format!("环境列表 · {row_count} 项")),
                            )
                            .child(div().w(px(95.)).child("分组"))
                            .child(div().w(px(72.)).child("状态"))
                            .child(div().w(px(60.)).text_right().child("窗口"))
                            .child(div().w(px(97.)).text_right().child("操作")),
                    )
                    .when(rows.is_empty(), |panel| {
                        panel.child(
                            div()
                                .px_5()
                                .py_8()
                                .text_color(cx.theme().muted_foreground)
                                .child(if all.is_empty() {
                                    "尚未登记环境，可扫描 Chrome、导入快捷方式或添加环境。"
                                } else {
                                    "没有符合当前筛选的环境。"
                                }),
                        )
                    })
                    .children(
                        rows.into_iter()
                            .enumerate()
                            .map(|(index, row)| self.environment_row(index, row, cx)),
                    ),
            )
    }

    fn details(&self, id: &str, cx: &mut Context<Self>) -> Div {
        let Some(item) = self.find_environment(id) else {
            return div().child("这个环境已被移除。");
        };
        let edit = item.clone();
        let start = id.to_owned();
        let close = id.to_owned();
        let force = id.to_owned();
        let remove = id.to_owned();
        let root = field(item, "userDataDir").to_owned();
        let exe = field(item, "chromeExePath").to_owned();
        let group = self.group_label(field(item, "groupId")).to_owned();
        let profile_dir = nonempty(field(item, "launchProfileDir"))
            .unwrap_or("Chrome 默认选择")
            .to_owned();
        let not_bound = flag(item, "needsBinding");
        let mode = match field(item, "managementMode") {
            "enhanced" => "增强管理",
            "basic" => "基础管理",
            _ => "自动识别",
        };
        let active = StatusFilter::Active.matches(item);
        let pending = matches!(field(item, "status"), "starting" | "closing");
        let mut content = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_xl()
                    .font_semibold()
                    .child(field(item, "name").to_owned()),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{group} · {} · {mode} · 最后使用 {}",
                        status_label(item),
                        format_timestamp(&item["lastUsedAt"])
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        tiny_action(
                            "edit-environment",
                            if not_bound {
                                "重新绑定"
                            } else {
                                "编辑环境"
                            },
                            self.busy,
                        )
                        .primary()
                        .on_click(cx.listener(
                            move |page, _, window, cx| {
                                page.edit(&edit, window, cx);
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        tiny_action(
                            "start-env-details",
                            "启动",
                            self.busy || not_bound || pending,
                        )
                        .on_click(cx.listener(
                            move |page, _, window, cx| {
                                page.operate("start", vec![start.clone()], None, window, cx)
                            },
                        )),
                    )
                    .child(
                        tiny_action(
                            "close-env-details",
                            "正常关闭",
                            self.busy || not_bound || !active || pending,
                        )
                        .on_click(cx.listener(
                            move |page, _, window, cx| {
                                page.operate("close", vec![close.clone()], None, window, cx)
                            },
                        )),
                    )
                    .child(
                        tiny_action(
                            "force-close-env-details",
                            "强制结束",
                            self.busy || not_bound || !active || pending,
                        )
                        .on_click(cx.listener(
                            move |page, _, window, cx| {
                                page.operate("forceClose", vec![force.clone()], None, window, cx)
                            },
                        )),
                    )
                    .child(
                        tiny_action("remove-env-details", "移除登记", self.busy).on_click(
                            cx.listener(move |page, _, _, cx| {
                                page.remove(vec![remove.clone()], cx)
                            }),
                        ),
                    ),
            )
            .when(not_bound, |content| {
                content.child(
                    div()
                        .text_color(cx.theme().warning)
                        .child("此环境需要选择本机的 Chrome 程序和数据根目录后才能运行。"),
                )
            })
            .children(
                optional(item, "lastError")
                    .map(|error| div().text_color(cx.theme().danger).child(error)),
            )
            .child(form_field("用户数据根目录", root.clone()))
            .child(form_field("Chrome 程序", exe.clone()))
            .child(form_field("启动 Profile", profile_dir))
            .children(
                optional(item, "manualAccountLabel").map(|note| form_field("账号备注", note)),
            );

        let windows = collection(item, "windows");
        content = content
            .child(section("Chrome 窗口"))
            .when(windows.is_empty(), |body| body.child("当前没有可见窗口。"));
        for (index, window) in windows.iter().enumerate() {
            let handle = field(window, "handle").to_owned();
            let label =
                optional(window, "title").unwrap_or_else(|| format!("Chrome 窗口 {}", index + 1));
            let id = id.to_owned();
            content = content.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .px_3()
                    .py_2()
                    .bg(cx.theme().secondary)
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .child(
                        tiny_action(
                            ("focus-profile-window", index),
                            "定位",
                            self.busy || not_bound || handle.is_empty(),
                        )
                        .on_click(cx.listener(
                            move |page, _, window, cx| {
                                page.operate(
                                    "focus",
                                    vec![id.clone()],
                                    Some(handle.clone()),
                                    window,
                                    cx,
                                )
                            },
                        )),
                    ),
            );
        }
        let profiles = collection(item, "profiles");
        content = content
            .child(section("Chrome 个人资料"))
            .when(profiles.is_empty(), |body| body.child("未读取到个人资料。"));
        for (index, item) in profiles.iter().enumerate() {
            let directory = field(item, "directory").to_owned();
            let name = optional(item, "name").unwrap_or_else(|| directory.clone());
            let email = optional(item, "email").unwrap_or_else(|| directory.clone());
            let request = json!({ "type": "openProfile", "chromeExePath": exe, "userDataDir": root, "profileDirectory": directory });
            content = content.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .px_3()
                    .py_2()
                    .bg(cx.theme().secondary)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().child(name))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .truncate()
                                    .child(email),
                            ),
                    )
                    .child(
                        tiny_action(
                            ("open-bound-profile", index),
                            "打开资料",
                            self.busy || not_bound,
                        )
                        .on_click(cx.listener(
                            move |page, _, window, cx| {
                                page.request(
                                    request.clone(),
                                    After::Mutation {
                                        message: "已请求打开资料",
                                        list: false,
                                        clear_selection: false,
                                    },
                                    window,
                                    cx,
                                )
                            },
                        )),
                    ),
            );
        }
        content
    }

    fn path_field(
        &self,
        title: &'static str,
        state: &Entity<InputState>,
        directory: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let target = state.clone();
        form_field(
            title,
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(state).aria_label(title)),
                )
                .child(tiny_action(title, "浏览…", self.busy).on_click(cx.listener(
                    move |page, _, window, cx| {
                        page.choose(target.clone(), directory, title, window, cx);
                    },
                ))),
        )
    }

    fn edit_view(&self, form: &EnvironmentForm, cx: &mut Context<Self>) -> Div {
        let id = form.id.clone();
        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .max_w(px(740.))
            .child(section(if id.is_some() {
                "编辑环境"
            } else {
                "添加环境"
            }))
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child("一个环境绑定一个 Chrome 用户数据根目录，可以包含多个个人资料。"),
            );
        if id.is_none() {
            body = body.child(
                div().flex().gap_2().items_center().children(
                    [false, true]
                        .into_iter()
                        .enumerate()
                        .map(|(index, create)| {
                            tiny_action(
                                ("environment-directory-mode", index),
                                if create {
                                    "新建数据目录"
                                } else {
                                    "接入现有目录"
                                },
                                self.busy,
                            )
                            .when(form.create == create, |button| button.primary())
                            .on_click(cx.listener(
                                move |page, _, _, cx| {
                                    if let View::Edit(form) = &mut page.view {
                                        form.create = create;
                                    }
                                    cx.notify();
                                },
                            ))
                        }),
                ),
            );
        }
        body = body
            .child(form_field(
                "环境名称",
                Input::new(&form.name).aria_label("环境名称"),
            ))
            .child(self.path_field("Chrome 程序", &form.executable, false, cx))
            .child(self.path_field(
                if form.create {
                    "新目录的上一级文件夹"
                } else {
                    "用户数据根目录"
                },
                &form.directory,
                true,
                cx,
            ));
        if form.create {
            body = body.child(form_field(
                "新文件夹名称",
                Input::new(&form.folder_name).aria_label("新文件夹名称"),
            ));
        }
        body = body.child(form_field(
            "启动 Profile",
            Input::new(&form.profile).aria_label("启动 Profile"),
        ));
        if !form.profiles.is_empty() {
            let target = form.profile.clone();
            body = body.child(div().flex().flex_wrap().gap_2().children(
                form.profiles.iter().enumerate().map(|(index, profile)| {
                    let profile = profile.clone();
                    let target = target.clone();
                    tiny_action(
                        ("environment-profile-name", index),
                        profile.clone(),
                        self.busy,
                    )
                    .on_click(cx.listener(move |_, _, window, cx| {
                        target.update(cx, |input, cx| input.set_value(profile.clone(), window, cx))
                    }))
                }),
            ));
        }
        body.child(form_field(
            "分组",
            self.group_choices(form.group.as_deref(), "choose-environment-group", cx),
        ))
        .child(form_field(
            "账号备注",
            Input::new(&form.note).aria_label("账号备注"),
        ))
        .child(
            tiny_action("save-environment", "保存环境", self.busy)
                .primary()
                .on_click(cx.listener(|page, _, window, cx| page.submit_environment(window, cx))),
        )
    }

    fn arrange_view(&self, form: &ArrangeForm, cx: &mut Context<Self>) -> Div {
        let options = std::iter::once((None, "自动选择")).chain(
            collection(&self.state, "monitors")
                .iter()
                .map(|monitor| (Some(field(monitor, "id")), field(monitor, "name"))),
        );
        let rows = form.rows.clone();
        let columns = form.columns.clone();
        let monitor_choices = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(options.enumerate().map(|(index, (monitor, label))| {
                let chosen = monitor == form.monitor.as_deref();
                let monitor = monitor.map(str::to_owned);
                tiny_action(
                    ("arrange-choose-monitor", index),
                    label.to_owned(),
                    self.busy,
                )
                .when(chosen, |button| button.primary())
                .on_click(cx.listener(move |page, _, _, cx| {
                    if let View::Arrange(form) = &mut page.view {
                        form.monitor = monitor.clone();
                    }
                    cx.notify();
                }))
            }));
        let presets = div().flex().flex_wrap().gap_2().children(
            [
                ("两列", "1", "2"),
                ("四宫格", "2", "2"),
                ("六宫格", "2", "3"),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (label, row, col))| {
                let rows = rows.clone();
                let columns = columns.clone();
                tiny_action(("arrange-preset", index), label, self.busy).on_click(cx.listener(
                    move |_, _, window, cx| {
                        rows.update(cx, |input, cx| input.set_value(row, window, cx));
                        columns.update(cx, |input, cx| input.set_value(col, window, cx));
                    },
                ))
            }),
        );
        let windows: usize = form
            .ids
            .iter()
            .filter_map(|id| self.find_environment(id))
            .map(|item| collection(item, "windows").len())
            .sum();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .max_w(px(740.))
            .child(section("排列窗口"))
            .child(format!(
                "已选 {} 个环境，当前有 {windows} 个可见窗口。",
                form.ids.len()
            ))
            .child(form_field("显示器", monitor_choices))
            .child(form_field("常用布局", presets))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(div().flex_1().child(form_field(
                        "行数",
                        Input::new(&form.rows).aria_label("行数"),
                    )))
                    .child(div().flex_1().child(form_field(
                        "列数",
                        Input::new(&form.columns).aria_label("列数"),
                    ))),
            )
            .child(
                tiny_action(
                    "submit-environment-arrange",
                    "排列窗口",
                    self.busy || windows == 0,
                )
                .primary()
                .on_click(cx.listener(|page, _, window, cx| page.submit_arrange(window, cx))),
            )
    }

    fn move_view(&self, ids: &[String], group: Option<&str>, cx: &mut Context<Self>) -> Div {
        let req = json!({ "type": "moveEnvironments", "ids": ids, "groupId": group });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .max_w(px(700.))
            .child(section("移动到分组"))
            .child(format!("选择这 {} 个环境的目标分组。", ids.len()))
            .child(self.group_choices(group, "move-environment-to-group", cx))
            .child(
                tiny_action("submit-move-environments", "移动环境", self.busy)
                    .primary()
                    .on_click(cx.listener(move |page, _, window, cx| {
                        page.request(
                            req.clone(),
                            After::Mutation {
                                message: "已更新环境分组",
                                list: true,
                                clear_selection: true,
                            },
                            window,
                            cx,
                        )
                    })),
            )
    }

    fn scan_view(&self, scan: &ScanView, cx: &mut Context<Self>) -> Div {
        let items = collection(&scan.result, "candidates");
        let total_profiles: usize = items
            .iter()
            .map(|item| collection(item, "profiles").len())
            .sum();
        let found = scan.result["unknown"].as_u64().unwrap_or_default();
        let needle = scan.query.read(cx).value().trim().to_lowercase();
        let pending = items
            .iter()
            .filter(|item| {
                scan.selected.contains(field(item, "userDataDir")) && !self.is_registered(item)
            })
            .count();
        let mut results = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(section("扫描 Chrome"))
            .child(format!(
                "发现 {} 个环境 · {total_profiles} 个个人资料",
                items.len()
            ))
            .when(found > 0, |section| {
                section.child(div().text_color(cx.theme().warning).child(format!(
                    "有 {found} 个 Chrome 进程未能确认数据目录，可以手动登记。"
                )))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(
                        Input::new(&scan.query)
                            .aria_label("搜索扫描结果")
                            .w_full()
                            .max_w(px(330.)),
                    )
                    .child(
                        tiny_action("scan-environments-again", "重新扫描", self.busy)
                            .on_click(cx.listener(|page, _, window, cx| page.scan(window, cx))),
                    )
                    .child(
                        tiny_action(
                            "import-discovered-environments",
                            format!("登记所选环境 ({pending})"),
                            self.busy || pending == 0,
                        )
                        .primary()
                        .on_click(cx.listener(|page, _, window, cx| page.import_scan(window, cx))),
                    ),
            );
        let mut visible = 0;
        for (index, item) in items.iter().enumerate() {
            let root = field(item, "userDataDir").to_owned();
            let name = field(item, "name").to_owned();
            let profiles = collection(item, "profiles");
            let root_match = needle.is_empty()
                || root.to_lowercase().contains(&needle)
                || name.to_lowercase().contains(&needle);
            let profile_matches = profiles
                .iter()
                .filter(|profile| {
                    root_match
                        || ["name", "email", "directory"]
                            .into_iter()
                            .any(|field_name| -> bool {
                                field(profile, field_name).to_lowercase().contains(&needle)
                            })
                })
                .collect::<Vec<_>>();
            if !root_match && profile_matches.is_empty() {
                continue;
            }
            visible += 1;
            let selected = scan.selected.contains(&root);
            let expanded = scan.expanded.contains(&root) || !needle.is_empty();
            let registered = self.is_registered(item);
            let for_toggle = root.clone();
            let for_select = root.clone();
            let for_edit = item.clone();
            let mut card = div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Checkbox::new(("select-discovered", index))
                                .accessibility_label(format!("登记 {name}"))
                                .checked(selected && !registered)
                                .disabled(registered || self.busy)
                                .on_click(cx.listener(move |page, checked, _, cx| {
                                    if let View::Scan(scan) = &mut page.view {
                                        if *checked {
                                            scan.selected.insert(for_select.clone());
                                        } else {
                                            scan.selected.remove(&for_select);
                                        }
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().font_semibold().truncate().child(name))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .truncate()
                                        .child(root.clone()),
                                ),
                        )
                        .child(div().text_sm().child(if registered {
                            "已登记"
                        } else {
                            "待登记"
                        }))
                        .child(
                            tiny_action(
                                ("expand-discovered", index),
                                if expanded {
                                    "收起资料"
                                } else {
                                    "展开资料"
                                },
                                profiles.is_empty(),
                            )
                            .on_click(cx.listener(
                                move |page, _, _, cx| {
                                    if let View::Scan(scan) = &mut page.view
                                        && !scan.expanded.remove(&for_toggle)
                                    {
                                        scan.expanded.insert(for_toggle.clone());
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            tiny_action(
                                ("edit-discovered", index),
                                "登记设置",
                                registered || self.busy,
                            )
                            .on_click(cx.listener(
                                move |page, _, window, cx| {
                                    page.edit(&for_edit, window, cx);
                                    cx.notify();
                                },
                            )),
                        ),
                );
            if expanded {
                for (profile_index, profile) in profile_matches.into_iter().enumerate() {
                    let name = optional(profile, "name")
                        .unwrap_or_else(|| field(profile, "directory").to_owned());
                    let email = optional(profile, "email")
                        .unwrap_or_else(|| field(profile, "directory").to_owned());
                    let request = json!({ "type": "openProfile", "chromeExePath": field(item, "chromeExePath"),
                        "userDataDir": root, "profileDirectory": field(profile, "directory") });
                    card = card.child(
                        div()
                            .id(("discovered-profile-group", index * 100_000 + profile_index))
                            .ml_5()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(cx.theme().secondary)
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(format!("{name} · {email}")),
                            )
                            .child(
                                tiny_action("open-discovered-profile", "打开资料", self.busy)
                                    .on_click(cx.listener(move |page, _, window, cx| {
                                        page.request(
                                            request.clone(),
                                            After::Mutation {
                                                message: "已请求打开资料",
                                                list: false,
                                                clear_selection: false,
                                            },
                                            window,
                                            cx,
                                        )
                                    })),
                            ),
                    );
                }
            }
            results = results.child(card);
        }
        if visible == 0 {
            results = results.child(div().text_color(cx.theme().muted_foreground).child(
                if items.is_empty() {
                    "暂无扫描结果，可在环境管理手动登记。"
                } else {
                    "没有匹配的环境或个人资料。"
                },
            ));
        }
        results
    }
}

impl Render for EnvironmentPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = matches!(&self.view, View::List);
        let view = match &self.view {
            View::List => self.list_view(cx),
            View::Detail(id) => self.details(id, cx),
            View::Edit(form) => self.edit_view(form, cx),
            View::Arrange(form) => self.arrange_view(form, cx),
            View::Move { ids, group } => self.move_view(ids, group.as_deref(), cx),
            View::Scan(scan) => self.scan_view(scan, cx),
            View::Confirm {
                title,
                detail,
                request,
                done,
                return_to_list,
            } => {
                let request = request.clone();
                let list = *return_to_list;
                let message = *done;
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .max_w(px(640.))
                    .child(section(title))
                    .child(detail.clone())
                    .child(
                        tiny_action("confirm-environment-action", "确认执行", self.busy)
                            .danger()
                            .on_click(cx.listener(move |page, _, window, cx| {
                                page.request(
                                    request.clone(),
                                    After::Mutation {
                                        message,
                                        list,
                                        clear_selection: list,
                                    },
                                    window,
                                    cx,
                                )
                            })),
                    )
            }
        };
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
                    .justify_between()
                    .gap_3()
                    .child(div().text_xl().font_semibold().child("环境管理"))
                    .child(if list {
                        tiny_action("refresh-environments", "刷新环境", self.busy)
                            .on_click(cx.listener(|page, _, window, cx| page.refresh(window, cx)))
                    } else {
                        tiny_action("back-to-environments", "返回环境列表", self.busy).on_click(
                            cx.listener(|page, _, _, cx| {
                                page.view = View::List;
                                page.notice = None;
                                cx.notify();
                            }),
                        )
                    }),
            )
            .children(self.notice.as_ref().map(|(error, text)| {
                div()
                    .id("environment-notice")
                    .role(if *error { Role::Alert } else { Role::Status })
                    .aria_label(text.clone())
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(cx.theme().secondary)
                    .text_color(if *error {
                        cx.theme().danger
                    } else {
                        cx.theme().foreground
                    })
                    .child(text.clone())
            }))
            .when(self.busy, |body| {
                body.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("正在处理环境请求…"),
                )
            })
            .child(
                div()
                    .id("environment-page-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pr_1()
                    .child(view),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creating_an_environment_requires_one_relative_leaf() {
        assert_eq!(
            child_data_path(r"C:\fixture", " Profile 1 ").unwrap(),
            r"C:\fixture\Profile 1"
        );
        for leaf in ["", "..", r"..\outside", "C:outside", "outside/", "outside."] {
            assert!(child_data_path(r"C:\fixture", leaf).is_err());
        }
        assert!(child_data_path(r".\fixture", "profile").is_err());
    }

    #[test]
    fn discovery_detects_the_same_extended_windows_path() {
        assert_eq!(
            path_key(r"\\?\C:\Fixture\Profile\"),
            path_key("c:/fixture/profile")
        );
        assert_eq!(
            path_key(r"\\?\UNC\Desktop\share\fixture\"),
            path_key(r"\\desktop\share\fixture")
        );
    }
}
