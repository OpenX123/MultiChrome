use crate::{
    accounts::AccountHome,
    backend::Backend,
    backup_page::BackupPage,
    desktop::{self, TrayAction},
    environment::{EnvironmentEvent, EnvironmentPage},
    jobs::{self, JobsPage},
    settings_page::SettingsPage,
    updater::{self, AvailableUpdate},
    workspace::WorkspacePage,
};
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable, Theme, ThemeMode,
    button::{Button, ButtonVariants},
};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Window,
    div, prelude::*,
};
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};
use tray_icon::TrayIcon;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Accounts,
    Environments,
    Workspace,
    Backup,
    Settings,
    Jobs,
}

enum UpdateState {
    Idle,
    Checking,
    Available(AvailableUpdate),
    Installing,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Accounts => "账号",
            Self::Environments => "环境管理",
            Self::Workspace => "工作区",
            Self::Backup => "备份与恢复",
            Self::Settings => "设置",
            Self::Jobs => "任务队列",
        }
    }
}

pub(crate) struct Shell {
    backend: Backend,
    page: Page,
    accounts: Entity<AccountHome>,
    environments: Option<Entity<EnvironmentPage>>,
    workspace: Option<Entity<WorkspacePage>>,
    backup: Option<Entity<BackupPage>>,
    settings: Option<Entity<SettingsPage>>,
    jobs: Entity<JobsPage>,
    active_jobs: usize,
    theme: String,
    _tray: Option<TrayIcon>,
    tray_error: Option<String>,
    refresh_error: Option<String>,
    restart_data_dir: Option<PathBuf>,
    update: UpdateState,
    update_message: Option<String>,
}

impl Shell {
    pub(crate) fn new(
        backend: Backend,
        restart_data_dir: Option<PathBuf>,
        tray: Result<(TrayIcon, async_channel::Receiver<TrayAction>), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let accounts = cx.new(|cx| AccountHome::new(backend.clone(), window, cx));
        let jobs = cx.new(|_| JobsPage::new(backend.clone()));
        let (tray, tray_error) = match tray {
            Ok((tray, events)) => {
                cx.spawn_in(window, async move |shell, cx| {
                    while let Ok(action) = events.recv().await {
                        if shell
                            .update_in(cx, |shell, window, cx| match action {
                                TrayAction::Show => desktop::show(window),
                                TrayAction::Quit if matches!(shell.update, UpdateState::Installing) => {
                                    desktop::show(window)
                                }
                                TrayAction::Quit => cx.quit(),
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
                (Some(tray), None)
            }
            Err(error) => (None, Some(format!("托盘不可用：{error}"))),
        };
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let Some(shell) = weak.upgrade() else {
                return true;
            };
            let shell = shell.read(cx);
            if matches!(shell.update, UpdateState::Installing) {
                return false;
            }
            if shell._tray.is_some() && shell.backend.minimize_to_tray() {
                return !desktop::hide(window);
            }
            true
        });
        let weak = cx.entity().downgrade();
        window
            .observe_window_appearance(move |window, cx| {
                if weak
                    .upgrade()
                    .is_some_and(|shell| shell.read(cx).theme == "system")
                {
                    Theme::sync_system_appearance(Some(window), cx);
                }
            })
            .detach();

        let update_timer = cx.background_executor().clone();
        cx.spawn_in(window, async move |shell, cx| {
            loop {
                if shell
                    .update_in(cx, |shell, window, cx| shell.check_updates(false, window, cx))
                    .is_err()
                {
                    break;
                }
                update_timer.timer(Duration::from_secs(600)).await;
            }
        })
        .detach();

        let executor = cx.background_executor().clone();
        let polling = backend.clone();
        cx.spawn_in(window, async move |shell, cx| {
            loop {
                let backend = polling.clone();
                let state = executor
                    .spawn(async move { backend.request(json!({"type":"state"})) })
                    .await;
                if shell
                    .update_in(cx, |shell, window, cx| {
                        shell.accept_state(state, window, cx)
                    })
                    .is_err()
                {
                    break;
                }
                executor.timer(Duration::from_millis(1800)).await;
            }
        })
        .detach();
        Self {
            backend,
            page: Page::Accounts,
            accounts,
            environments: None,
            workspace: None,
            backup: None,
            settings: None,
            jobs,
            active_jobs: 0,
            theme: String::new(),
            _tray: tray,
            tray_error,
            refresh_error: None,
            restart_data_dir,
            update: UpdateState::Idle,
            update_message: None,
        }
    }

    fn check_updates(&mut self, manual: bool, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.update, UpdateState::Checking | UpdateState::Installing) {
            return;
        }
        let previous = std::mem::replace(&mut self.update, UpdateState::Checking);
        if manual {
            self.update_message = None;
        }
        cx.notify();
        let check = cx.background_spawn(async { updater::check() });
        cx.spawn_in(window, async move |shell, cx| {
            let result = check.await;
            let _ = shell.update_in(cx, |shell, _, cx| {
                shell.update = UpdateState::Idle;
                match result {
                    Ok(Some(update)) => {
                        shell.update = UpdateState::Available(update);
                        shell.update_message = None;
                    }
                    Ok(None) if manual => shell.update_message = Some("当前已是最新版本".into()),
                    Err(error) => {
                        shell.update = previous;
                        if manual {
                            shell.update_message = Some(format!("检查更新失败：{error}"));
                        }
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn install_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let UpdateState::Available(update) = &self.update else {
            return;
        };
        if self.active_jobs > 0 {
            self.update_message = Some("等待任务队列结束后即可更新".into());
            cx.notify();
            return;
        }
        let update = update.clone();
        self.update = UpdateState::Installing;
        self.update_message = Some("正在下载并校验更新，安装前会备份数据库。".into());
        cx.notify();
        let backend = self.backend.clone();
        let data_dir = self.restart_data_dir.clone();
        let download = update.clone();
        let install = cx.background_spawn(async move {
            let prepared = updater::prepare(download)?;
            backend.reserve_update()?;
            let result = prepared.launch(data_dir.as_deref());
            if result.is_err() {
                backend.release_update();
            }
            result
        });
        cx.spawn_in(window, async move |shell, cx| {
            let result = install.await;
            let _ = shell.update_in(cx, |shell, _, cx| match result {
                Ok(()) => cx.quit(),
                Err(error) => {
                    shell.update = UpdateState::Available(update);
                    shell.update_message = Some(format!("更新未完成：{error}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn accept_state(
        &mut self,
        state: Result<Value, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = match state {
            Ok(state) => {
                if self.refresh_error.take().is_some() {
                    cx.notify();
                }
                state
            }
            Err(error) => {
                if self.refresh_error.as_deref() != Some(error.as_str()) {
                    self.refresh_error = Some(error);
                    cx.notify();
                }
                return;
            }
        };
        let settings = &state["settings"];
        let theme = settings["theme"].as_str().unwrap_or("system");
        if self.theme != theme {
            self.theme = theme.to_owned();
            match theme {
                "light" => Theme::change(ThemeMode::Light, Some(window), cx),
                "dark" => Theme::change(ThemeMode::Dark, Some(window), cx),
                _ => Theme::sync_system_appearance(Some(window), cx),
            }
        }
        let jobs = state["jobs"].as_array().cloned().unwrap_or_default();
        let active_jobs = jobs.iter().filter(|job| jobs::active(job)).count();
        if active_jobs != self.active_jobs {
            self.active_jobs = active_jobs;
            cx.notify();
        }
        self.jobs.update(cx, |page, cx| page.set_jobs(jobs, cx));
        match self.page {
            Page::Accounts => self
                .accounts
                .update(cx, |page, cx| page.update_state(state, cx)),
            Page::Environments => {
                if let Some(page) = &self.environments {
                    page.update(cx, |page, cx| page.update_state(state, cx));
                }
            }
            Page::Workspace => {
                if let Some(page) = &self.workspace {
                    page.update(cx, |page, cx| page.update_state(state, cx));
                }
            }
            Page::Backup | Page::Settings | Page::Jobs => {}
        }
    }

    fn navigate(&mut self, destination: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == destination {
            return;
        }
        self.page = destination;
        let backend = self.backend.clone();
        match destination {
            Page::Accounts => self
                .accounts
                .update(cx, |page, cx| page.refresh(window, cx)),
            Page::Environments => match &self.environments {
                Some(page) => page.update(cx, |page, cx| page.refresh(window, cx)),
                None => {
                    let page = cx.new(|cx| EnvironmentPage::new(backend, window, cx));
                    cx.subscribe_in(&page, window, |shell, _, event, window, cx| {
                        let EnvironmentEvent::Backup(ids) = event;
                        shell.navigate(Page::Backup, window, cx);
                        if let Some(page) = &shell.backup {
                            page.update(cx, |page, cx| {
                                page.select_environments(ids.clone(), window, cx)
                            });
                        }
                    })
                    .detach();
                    self.environments = Some(page);
                }
            },
            Page::Workspace => match &self.workspace {
                Some(page) => page.update(cx, |page, cx| page.refresh(window, cx)),
                None => self.workspace = Some(cx.new(|cx| WorkspacePage::new(backend, window, cx))),
            },
            Page::Backup => match &self.backup {
                Some(page) => page.update(cx, |page, cx| page.refresh(window, cx)),
                None => self.backup = Some(cx.new(|cx| BackupPage::new(backend, window, cx))),
            },
            Page::Settings => match &self.settings {
                Some(page) => page.update(cx, |page, cx| page.refresh(window, cx)),
                None => self.settings = Some(cx.new(|cx| SettingsPage::new(backend, window, cx))),
            },
            Page::Jobs => {}
        }
        cx.notify();
    }

    fn current(&self) -> AnyElement {
        match self.page {
            Page::Accounts => self.accounts.clone().into_any_element(),
            Page::Environments => self
                .environments
                .as_ref()
                .unwrap()
                .clone()
                .into_any_element(),
            Page::Workspace => self.workspace.as_ref().unwrap().clone().into_any_element(),
            Page::Backup => self.backup.as_ref().unwrap().clone().into_any_element(),
            Page::Settings => self.settings.as_ref().unwrap().clone().into_any_element(),
            Page::Jobs => self.jobs.clone().into_any_element(),
        }
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().background;
        let foreground = cx.theme().foreground;
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let error = self
            .refresh_error
            .as_ref()
            .or(self.tray_error.as_ref())
            .cloned();
        let update_label = match &self.update {
            UpdateState::Idle => "检查更新".into(),
            UpdateState::Checking => "正在检查更新".into(),
            UpdateState::Available(update) => format!("更新到 v{}", update.version),
            UpdateState::Installing => "正在更新".into(),
        };
        let has_update = matches!(self.update, UpdateState::Available(_));
        let update_busy = matches!(self.update, UpdateState::Checking | UpdateState::Installing);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(background)
            .text_color(foreground)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(border)
                    .children(
                        [
                            Page::Accounts,
                            Page::Environments,
                            Page::Workspace,
                            Page::Backup,
                            Page::Settings,
                            Page::Jobs,
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(index, page)| {
                            let active = self.page == page;
                            let label = if page == Page::Jobs && self.active_jobs > 0 {
                                format!("{} ({})", page.title(), self.active_jobs)
                            } else {
                                page.title().into()
                            };
                            Button::new(("desktop-page", index))
                                .small()
                                .label(label)
                                .when(active, |button| button.primary())
                                .on_click(cx.listener(move |shell, _, window, cx| {
                                    shell.navigate(page, window, cx)
                                }))
                        }),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_sm().text_color(muted).child(concat!("v", env!("CARGO_PKG_VERSION"))))
                            .child(
                                Button::new("desktop-update")
                                    .small()
                                    .label(update_label)
                                    .disabled(update_busy)
                                    .when(has_update, |button| button.primary())
                                    .on_click(cx.listener(move |shell, _, window, cx| {
                                        if has_update {
                                            shell.install_update(window, cx);
                                        } else {
                                            shell.check_updates(true, window, cx);
                                        }
                                    })),
                            ),
                    ),
            )
            .when_some(self.update_message.clone(), |root, message| {
                root.child(div().flex_none().px_4().py_2().text_color(muted).child(message))
            })
            .when_some(error, |root, text| {
                root.child(
                    div()
                        .flex_none()
                        .px_4()
                        .py_2()
                        .text_color(muted)
                        .child(text),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(self.current()),
            )
    }
}
