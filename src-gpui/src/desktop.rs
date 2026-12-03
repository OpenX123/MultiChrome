use gpui_kit::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
};
use tray_icon::{
    Icon, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND},
        System::Threading::CreateMutexW,
        UI::WindowsAndMessaging::{
            FindWindowW, MB_ICONERROR, MB_OK, MessageBoxW, SW_HIDE, SW_RESTORE,
            SetForegroundWindow, ShowWindow,
        },
    },
    core::PCWSTR,
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

pub(crate) struct InstanceGuard(HANDLE);

impl InstanceGuard {
    pub(crate) fn acquire(data_dir: &Path, isolated: bool) -> Result<Option<Self>, String> {
        let name = if isolated {
            let mut hash = DefaultHasher::new();
            data_dir.to_string_lossy().to_lowercase().hash(&mut hash);
            format!("local.chromedesk.desktop-{:016x}-sim", hash.finish())
        } else {
            // Share the lock used by the legacy Tauri app for the default database.
            "local.chromedesk.desktop-sim".into()
        };
        let name = wide(&name);
        let handle = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }
            .map_err(|error| error.to_string())?;
        let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let guard = Self(handle);
        Ok((!exists).then_some(guard))
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub(crate) fn show_existing(title: &str) {
    let title = wide(title);
    for _ in 0..40 {
        if let Ok(hwnd) = unsafe { FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) } {
            restore(hwnd);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

pub(crate) fn show_error(error: &str) {
    let title = wide("MultiChrome");
    let message = wide(error);
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(message.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        )
    };
}

fn hwnd(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
        _ => None,
    }
}

pub(crate) fn hide(window: &Window) -> bool {
    let Some(hwnd) = hwnd(window) else {
        return false;
    };
    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
    true
}

fn restore(hwnd: HWND) {
    let _ = unsafe { ShowWindow(hwnd, SW_RESTORE) };
    let _ = unsafe { SetForegroundWindow(hwnd) };
}

pub(crate) fn show(window: &Window) {
    if let Some(hwnd) = hwnd(window) {
        restore(hwnd);
    }
    window.activate_window();
}

pub(crate) enum TrayAction {
    Show,
    Quit,
}

pub(crate) fn tray() -> Result<(TrayIcon, async_channel::Receiver<TrayAction>), String> {
    let image = image::load_from_memory_with_format(
        include_bytes!("../../src-tauri/icons/icon.ico"),
        image::ImageFormat::Ico,
    )
    .map_err(|error| error.to_string())?
    .into_rgba8();
    let (width, height) = image.dimensions();
    let icon =
        Icon::from_rgba(image.into_raw(), width, height).map_err(|error| error.to_string())?;
    let menu = Menu::new();
    let show = MenuItem::new("打开 MultiChrome", true, None);
    let quit = MenuItem::new("退出 MultiChrome", true, None);
    menu.append_items(&[&show, &quit])
        .map_err(|error| error.to_string())?;

    let tray = TrayIconBuilder::new()
        .with_icon(icon)
        .with_tooltip("MultiChrome")
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()
        .map_err(|error| error.to_string())?;
    let id = tray.id().clone();
    let show_id = show.id().clone();
    let quit_id = quit.id().clone();
    let (sender, receiver) = async_channel::unbounded();
    let clicks = sender.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if matches!(event, TrayIconEvent::DoubleClick { id: target, button: MouseButton::Left, .. } if id == target)
        {
            let _ = clicks.try_send(TrayAction::Show);
        }
    }));
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        let action = if event.id == show_id {
            TrayAction::Show
        } else if event.id == quit_id {
            TrayAction::Quit
        } else {
            return;
        };
        let _ = sender.try_send(action);
    })));
    Ok((tray, receiver))
}
