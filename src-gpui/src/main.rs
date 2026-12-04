#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod account_model;
mod account_view;
mod accounts;
mod backend;
mod backup_page;
mod desktop;
mod environment;
mod jobs;
mod settings_page;
mod shell;
mod updater;
mod view_controls;
mod workspace;

use backend::Backend;
use gpui_kit::{
    AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, application, assets, init,
    open_window, px, size,
};
use std::{fs, path::PathBuf};

fn main() {
    if let Err(error) = run() {
        desktop::show_error(&error);
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|flag| flag == "--apply-update") {
        args.next();
        return updater::apply(args);
    }
    let override_dir = match args.next() {
        None => None,
        Some(flag) if flag == "--data-dir" => {
            Some(PathBuf::from(args.next().ok_or("--data-dir 需要目录参数")?))
        }
        Some(_) => return Err("可用参数为 --data-dir <目录>".into()),
    };
    if args.next().is_some() {
        return Err("可用参数为 --data-dir <目录>".into());
    }
    let default_dir = std::env::var_os("LOCALAPPDATA")
        .map(|path| PathBuf::from(path).join("local.chromedesk.desktop"));
    let data_dir = override_dir
        .clone()
        .or_else(|| default_dir.clone())
        .ok_or("无法定位本地应用数据")?;
    fs::create_dir_all(&data_dir).map_err(|error| error.to_string())?;
    let data_dir = data_dir.canonicalize().map_err(|error| error.to_string())?;
    let isolated = override_dir.is_some()
        && !default_dir
            .as_ref()
            .and_then(|path| path.canonicalize().ok())
            .is_some_and(|path| {
                path.to_string_lossy()
                    .eq_ignore_ascii_case(&data_dir.to_string_lossy())
            });
    let title = if isolated {
        format!(
            "MultiChrome · {}",
            data_dir.file_name().unwrap_or_default().to_string_lossy()
        )
    } else {
        "MultiChrome".into()
    };
    let Some(_instance) = desktop::InstanceGuard::acquire(&data_dir, isolated)? else {
        desktop::show_existing(&title);
        return Ok(());
    };
    let restart_data_dir = override_dir.map(|_| data_dir.clone());
    let backend = Backend::open(
        data_dir,
        !isolated && std::env::var_os("MULTICHROME_UPDATE_READY").is_none(),
    )?;

    application().with_assets(assets::Assets).run(move |cx| {
        init(cx);
        if let Ok(compact) = backend.compact_mode() {
            cx.set_global(settings_page::CompactView(compact));
        }
        let tray = desktop::tray();
        let bounds = Bounds::centered(None, size(px(1180.), px(770.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                ..Default::default()
            }),
            window_min_size: Some(size(px(760.), px(540.))),
            ..Default::default()
        };
        if let Err(error) = open_window(options, cx, |window, cx| {
            cx.new(|cx| shell::Shell::new(backend, restart_data_dir, tray, window, cx))
        }) {
            desktop::show_error(&format!("无法打开 MultiChrome 窗口\n{error}"));
            cx.quit();
        } else {
            updater::mark_ready();
        }
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
    Ok(())
}
