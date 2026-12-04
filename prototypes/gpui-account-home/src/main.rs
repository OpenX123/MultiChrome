#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod model;
mod ui;

use gpui_kit::{
    App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, application, assets,
    init, open_window, px, size,
};
use std::path::PathBuf;
use std::time::Instant;

struct Options {
    fixture: Option<usize>,
    ready_file: Option<PathBuf>,
    metrics_file: Option<PathBuf>,
    query_file: Option<PathBuf>,
}

impl Options {
    fn parse() -> Result<Self, String> {
        let mut options = Self {
            fixture: None,
            ready_file: None,
            metrics_file: None,
            query_file: None,
        };
        let mut args = std::env::args_os().skip(1);
        while let Some(argument) = args.next() {
            let argument = argument.to_string_lossy();
            let value = args.next().ok_or_else(|| format!("{argument} 缺少参数"))?;
            match argument.as_ref() {
                "--fixture" => {
                    options.fixture = Some(
                        value
                            .to_string_lossy()
                            .parse()
                            .map_err(|_| "--fixture 需要一个非负的账号数量")?,
                    );
                }
                "--ready-file" => options.ready_file = Some(value.into()),
                "--metrics-file" => options.metrics_file = Some(value.into()),
                "--query-file" => options.query_file = Some(value.into()),
                _ => return Err(format!("未知参数 {argument}")),
            }
        }
        if options.query_file.is_some() && options.fixture.is_none() {
            return Err("--query-file 仅用于夹具模式".into());
        }
        Ok(options)
    }
}

fn main() -> Result<(), String> {
    let started = Instant::now();
    let options = Options::parse()?;
    application()
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            init(cx);
            let bounds = Bounds::centered(None, size(px(1180.), px(770.)), cx);
            let window_options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("MultiChrome GPUI".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            open_window(window_options, cx, |window, cx| {
                cx.new(|cx| ui::AccountHome::new(options, started, window, cx))
            })
            .expect("无法打开 MultiChrome GPUI 窗口");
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
