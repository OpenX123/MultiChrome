use super::{
    Bounds, Instance, Monitor, OwnedHandle, Path, PathBuf, Window, process_creation, resolve_root,
    text, verify,
};
use std::collections::HashMap;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FLASHW_TRAY, FLASHWINFO, FindWindowExW, FlashWindowEx, GW_OWNER, GetClassNameW,
    GetForegroundWindow, GetWindow, GetWindowPlacement, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, HWND_MESSAGE, IsIconic, IsWindowVisible, IsZoomed,
    MONITORINFOF_PRIMARY, PostMessageW, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SWP_ASYNCWINDOWPOS,
    SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SetForegroundWindow, SetWindowPos,
    ShowWindowAsync, WINDOWPLACEMENT, WM_CLOSE,
};
use windows::core::{BOOL, PCWSTR, w};

struct PerMonitorDpi(DPI_AWARENESS_CONTEXT);

impl PerMonitorDpi {
    fn enter() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for PerMonitorDpi {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            let _ = unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

fn owner(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

fn window_title(hwnd: HWND) -> String {
    let length = unsafe { GetWindowTextLengthW(hwnd) }.clamp(0, 32_767) as usize;
    let mut buffer = vec![0; length + 1];
    unsafe { GetWindowTextW(hwnd, &mut buffer) };
    text(&buffer)
}

pub(super) fn singleton_roots() -> HashMap<u32, PathBuf> {
    let mut roots = HashMap::new();
    let mut ambiguous = std::collections::HashSet::new();
    let mut previous = None;
    // Chromium names its per-data-directory ProcessSingleton message window with the actual data root.
    while let Ok(hwnd) = unsafe {
        FindWindowExW(
            Some(HWND_MESSAGE),
            previous,
            w!("Chrome_MessageWindow"),
            PCWSTR::null(),
        )
    } {
        if hwnd.0.is_null() || Some(hwnd) == previous {
            break;
        }
        previous = Some(hwnd);
        let pid = owner(hwnd);
        if pid == 0 || ambiguous.contains(&pid) {
            continue;
        }
        let title = window_title(hwnd);
        let Ok(root) = resolve_root(Path::new(&title)) else {
            continue;
        };
        if let Some(previous_root) = roots.insert(pid, root.clone()) {
            if !super::same_path(&previous_root, &root) {
                roots.remove(&pid);
                ambiguous.insert(pid);
            }
        }
    }
    roots
}

fn browser_window(hwnd: HWND) -> bool {
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() || unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok() {
        return false;
    }
    let mut class = [0u16; 64];
    unsafe { GetClassNameW(hwnd, &mut class) };
    if text(&class) != "Chrome_WidgetWin_1" {
        return false;
    }
    let mut cloaked = 0u32;
    let status =
        unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4) };
    status.is_err() || cloaked == 0
}

fn rect_bounds(rect: RECT) -> Bounds {
    Bounds {
        x: rect.left,
        y: rect.top,
        width: rect.right - rect.left,
        height: rect.bottom - rect.top,
    }
}

fn monitor_info(handle: HMONITOR) -> Option<(Monitor, Bounds)> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    let status = unsafe {
        GetMonitorInfoW(
            handle,
            (&mut info as *mut MONITORINFOEXW).cast::<MONITORINFO>(),
        )
    };
    if !status.as_bool() {
        return None;
    }
    let device = text(&info.szDevice);
    let number = device.strip_prefix(r"\\.\DISPLAY").unwrap_or(&device);
    let label = format!(
        "显示器 {number}（{} × {}）",
        info.monitorInfo.rcMonitor.right - info.monitorInfo.rcMonitor.left,
        info.monitorInfo.rcMonitor.bottom - info.monitorInfo.rcMonitor.top
    );
    Some((
        Monitor {
            id: device,
            label,
            bounds: rect_bounds(info.monitorInfo.rcWork),
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        },
        rect_bounds(info.monitorInfo.rcMonitor),
    ))
}

unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    context: LPARAM,
) -> BOOL {
    let result = unsafe { &mut *(context.0 as *mut Vec<Monitor>) };
    if let Some((monitor, _)) = monitor_info(monitor) {
        result.push(monitor);
    }
    true.into()
}

pub fn monitors() -> Result<Vec<Monitor>, String> {
    let _dpi = PerMonitorDpi::enter();
    let mut values = Vec::<Monitor>::new();
    let success = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM((&mut values as *mut Vec<Monitor>) as isize),
        )
    };
    if !success.as_bool() || values.is_empty() {
        return Err("无法读取 Windows 显示器工作区".into());
    }
    values.sort_by(|left, right| {
        right
            .primary
            .cmp(&left.primary)
            .then(left.id.cmp(&right.id))
    });
    Ok(values)
}

fn window_record(hwnd: HWND) -> Option<Window> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
    let bounds = rect_bounds(rect);
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    let monitor = monitor_info(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) });
    let normal_bounds = if unsafe { GetWindowPlacement(hwnd, &mut placement) }.is_ok() {
        let mut normal = rect_bounds(placement.rcNormalPosition);
        if let Some((work, full)) = &monitor {
            normal.x += work.bounds.x - full.x;
            normal.y += work.bounds.y - full.y;
        }
        normal
    } else {
        bounds
    };
    let state = if unsafe { IsIconic(hwnd) }.as_bool() {
        "minimized"
    } else if unsafe { IsZoomed(hwnd) }.as_bool() {
        "maximized"
    } else {
        "normal"
    };
    Some(Window {
        handle: format!("{:x}", hwnd.0 as usize),
        title: window_title(hwnd),
        title_digest: None,
        bounds,
        normal_bounds,
        state: state.into(),
        monitor_id: monitor.map(|(info, _)| info.id),
    })
}

unsafe extern "system" fn collect_window(hwnd: HWND, context: LPARAM) -> BOOL {
    let result = unsafe { &mut *(context.0 as *mut HashMap<u32, Vec<Window>>) };
    if browser_window(hwnd) {
        if let Some(window) = window_record(hwnd) {
            result.entry(owner(hwnd)).or_default().push(window);
        }
    }
    true.into()
}

pub(super) fn browser_windows() -> Result<HashMap<u32, Vec<Window>>, String> {
    let _dpi = PerMonitorDpi::enter();
    let mut values = HashMap::new();
    unsafe {
        EnumWindows(
            Some(collect_window),
            LPARAM((&mut values as *mut HashMap<u32, Vec<Window>>) as isize),
        )
    }
    .map_err(|error| format!("无法枚举当前桌面的 Chrome 窗口：{error}"))?;
    Ok(values)
}

fn recheck_window(pid: u32, window: &Window, process: &OwnedHandle) -> Result<HWND, String> {
    let address = usize::from_str_radix(&window.handle, 16).map_err(|_| "Chrome 窗口句柄不可用")?;
    let hwnd = HWND(address as *mut _);
    process_creation(process.0)?;
    if owner(hwnd) == pid && browser_window(hwnd) {
        Ok(hwnd)
    } else {
        Err("Chrome 窗口已关闭或归属已变化".into())
    }
}

fn instance_windows(instance: &Instance) -> Result<Vec<Window>, String> {
    Ok(browser_windows()?.remove(&instance.pid).unwrap_or_default())
}

fn activate(hwnd: HWND) -> Result<(), String> {
    if unsafe { IsIconic(hwnd) }.as_bool() {
        let _ = unsafe { ShowWindowAsync(hwnd, SW_RESTORE) };
    }
    if unsafe { GetForegroundWindow() } == hwnd || unsafe { SetForegroundWindow(hwnd) }.as_bool() {
        return Ok(());
    }
    let flash = FLASHWINFO {
        cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
        hwnd,
        dwFlags: FLASHW_TRAY,
        uCount: 3,
        dwTimeout: 0,
    };
    let _ = unsafe { FlashWindowEx(&flash) };
    Err("Windows 暂未允许切换焦点，已在任务栏提示目标 Chrome 窗口".into())
}

pub fn focus(instance: &Instance) -> Result<(), String> {
    let process = verify(instance, PROCESS_ACCESS_RIGHTS(0))?;
    let window = instance_windows(instance)?
        .into_iter()
        .next()
        .ok_or("Chrome 正在后台运行，当前没有可定位的窗口")?;
    activate(recheck_window(instance.pid, &window, &process)?)
}

pub fn focus_window(instance: &Instance, handle: &str) -> Result<(), String> {
    let process = verify(instance, PROCESS_ACCESS_RIGHTS(0))?;
    let window = instance_windows(instance)?
        .into_iter()
        .find(|window| window.handle == handle)
        .ok_or("指定窗口已关闭或不属于此 Chrome 环境")?;
    activate(recheck_window(instance.pid, &window, &process)?)
}

pub(super) fn close_windows(instance: &Instance, process: &OwnedHandle) -> Result<(), String> {
    let windows = instance_windows(instance)?;
    if windows.is_empty() {
        return Err("Chrome 正在后台运行，没有可发送正常关闭请求的窗口".into());
    }
    let mut sent = 0;
    let mut errors = Vec::new();
    for window in &windows {
        let result = recheck_window(instance.pid, window, process).and_then(|hwnd| {
            unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }
                .map_err(|error| format!("Windows 未接收关闭请求：{error}"))
        });
        match result {
            Ok(()) => sent += 1,
            Err(error) => errors.push(error),
        }
    }
    if sent == 0 {
        return Err(errors.join("；"));
    }
    Ok(())
}

pub(super) fn grid(
    area: Bounds,
    rows: u32,
    cols: u32,
    count: usize,
) -> Result<Vec<Bounds>, String> {
    if rows == 0 || cols == 0 || rows > 60 || cols > 60 || area.width <= 0 || area.height <= 0 {
        return Err("窗口排列的行、列和工作区大小无效".into());
    }
    let rows = (rows as usize).max(count.div_ceil(cols as usize)) as i32;
    let cols = cols as i32;
    if area.width / cols < 100 || area.height / rows < 100 {
        return Err("选定显示器容不下这么多窗口，请减少窗口数或调整行列".into());
    }
    Ok((0..count)
        .map(|index| {
            let row = index as i32 / cols;
            let column = index as i32 % cols;
            let left = area.width * column / cols;
            let top = area.height * row / rows;
            Bounds {
                x: area.x + left,
                y: area.y + top,
                width: area.width * (column + 1) / cols - left,
                height: area.height * (row + 1) / rows - top,
            }
        })
        .collect())
}

pub(super) fn clamp_to_monitor(bounds: Bounds, area: Bounds) -> Bounds {
    let width = bounds.width.clamp(1, area.width.max(1));
    let height = bounds.height.clamp(1, area.height.max(1));
    Bounds {
        x: bounds
            .x
            .clamp(area.x, area.x.saturating_add((area.width - width).max(0))),
        y: bounds
            .y
            .clamp(area.y, area.y.saturating_add((area.height - height).max(0))),
        width,
        height,
    }
}

fn place(hwnd: HWND, bounds: Bounds, state: &str, align_visible_frame: bool) -> Result<(), String> {
    if unsafe { IsIconic(hwnd) }.as_bool() || unsafe { IsZoomed(hwnd) }.as_bool() {
        let _ = unsafe { ShowWindowAsync(hwnd, SW_RESTORE) };
    }
    // GetWindowRect includes invisible resize borders, while the grid describes the visible content.
    let mut outer = RECT::default();
    let mut frame = RECT::default();
    let mut bounds = bounds;
    if align_visible_frame
        && unsafe { GetWindowRect(hwnd, &mut outer) }.is_ok()
        && unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut frame as *mut RECT).cast(),
                std::mem::size_of::<RECT>() as u32,
            )
        }
        .is_ok()
    {
        let margins = [
            frame.left - outer.left,
            frame.top - outer.top,
            outer.right - frame.right,
            outer.bottom - frame.bottom,
        ];
        if margins.iter().all(|margin| (0..=32).contains(margin)) {
            bounds.x -= margins[0];
            bounds.y -= margins[1];
            bounds.width += margins[0] + margins[2];
            bounds.height += margins[1] + margins[3];
        }
    }
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            bounds.x,
            bounds.y,
            bounds.width,
            bounds.height,
            SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOZORDER,
        )
    }
    .map_err(|error| format!("无法调整 Chrome 窗口位置：{error}"))?;
    let state = match state {
        "maximized" => Some(SW_MAXIMIZE),
        "minimized" => Some(SW_MINIMIZE),
        _ => None,
    };
    if let Some(state) = state {
        if !unsafe { ShowWindowAsync(hwnd, state) }.as_bool() {
            return Err("无法恢复 Chrome 窗口的最大化或最小化状态".into());
        }
    }
    Ok(())
}

pub fn arrange(
    instances: &[Instance],
    rows: u32,
    cols: u32,
    monitor: Option<&str>,
) -> Result<(), String> {
    let _dpi = PerMonitorDpi::enter();
    let displays = monitors()?;
    let display = match monitor {
        Some(id) => displays
            .iter()
            .find(|display| display.id == id)
            .ok_or("所选显示器已断开，请重新选择")?,
        None => &displays[0],
    };
    let targets = instances
        .iter()
        .map(|instance| {
            Ok((
                instance,
                verify(instance, PROCESS_ACCESS_RIGHTS(0))?,
                instance_windows(instance)?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let count = targets.iter().map(|(_, _, windows)| windows.len()).sum();
    if count == 0 {
        return Err("所选 Chrome 环境没有可排列的窗口".into());
    }
    let grid = grid(display.bounds, rows, cols, count)?;
    let mut cells = grid.into_iter();
    for (instance, process, windows) in targets {
        for (window, cell) in windows.iter().zip(cells.by_ref()) {
            place(
                recheck_window(instance.pid, window, &process)?,
                cell,
                "normal",
                true,
            )?;
        }
    }
    Ok(())
}

fn fit_screen(bounds: Bounds, monitor: Option<&str>, displays: &[Monitor]) -> Bounds {
    let default_display = &displays[0];
    let display = if let Some(monitor) = monitor {
        displays
            .iter()
            .find(|display| display.id == monitor)
            .unwrap_or(default_display)
    } else {
        displays
            .iter()
            .max_by_key(|display| {
                let area = display.bounds;
                let width = bounds
                    .x
                    .saturating_add(bounds.width)
                    .min(area.x + area.width)
                    .saturating_sub(bounds.x.max(area.x));
                let height = bounds
                    .y
                    .saturating_add(bounds.height)
                    .min(area.y + area.height)
                    .saturating_sub(bounds.y.max(area.y));
                i64::from(width.max(0)) * i64::from(height.max(0))
            })
            .unwrap_or(default_display)
    };
    clamp_to_monitor(bounds, display.bounds)
}

pub(super) fn match_layout<'a>(
    actual: &'a [Window],
    saved: &'a [Window],
) -> Vec<(&'a Window, &'a Window)> {
    if let ([current], [previous]) = (actual, saved) {
        return vec![(current, previous)];
    }
    let digest = |window: &Window| {
        super::super::window_title_digest(&window.title).or_else(|| {
            window
                .title_digest
                .as_ref()
                .filter(|value| {
                    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
                .map(|value| value.to_ascii_lowercase())
        })
    };
    let mut actual_by_title = HashMap::<String, Vec<&Window>>::new();
    let mut saved_by_title = HashMap::<String, Vec<&Window>>::new();
    for window in actual {
        if let Some(digest) = digest(window) {
            actual_by_title.entry(digest).or_default().push(window);
        }
    }
    for window in saved {
        if let Some(digest) = digest(window) {
            saved_by_title.entry(digest).or_default().push(window);
        }
    }
    saved
        .iter()
        .filter_map(|window| {
            let title = digest(window)?;
            let [observed] = actual_by_title.get(&title)?.as_slice() else {
                return None;
            };
            let [_] = saved_by_title.get(&title)?.as_slice() else {
                return None;
            };
            Some((*observed, window))
        })
        .collect()
}

pub fn restore_windows(instance: &Instance, saved: &[Window]) -> Result<(), String> {
    if saved.is_empty() {
        return Ok(());
    }
    let _dpi = PerMonitorDpi::enter();
    let displays = monitors()?;
    let process = verify(instance, PROCESS_ACCESS_RIGHTS(0))?;
    let actual = instance_windows(instance)?;
    if actual.is_empty() {
        return Err("Chrome 恢复后还没有可用窗口".into());
    }
    let matched = match_layout(&actual, saved);
    for (window, layout) in &matched {
        place(
            recheck_window(instance.pid, window, &process)?,
            fit_screen(
                layout.normal_bounds,
                layout.monitor_id.as_deref(),
                &displays,
            ),
            &layout.state,
            false,
        )?;
    }
    if actual.len() != matched.len() || saved.len() != matched.len() {
        return Err(format!(
            "已恢复 {} 个可匹配的窗口。快照中 {} 个窗口未匹配，当前有 {} 个窗口未调整",
            matched.len(),
            saved.len() - matched.len(),
            actual.len() - matched.len()
        ));
    }
    Ok(())
}
