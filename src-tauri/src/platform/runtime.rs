use super::{Bounds, Instance, Monitor, Shortcut, Window};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::process::Command;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, FILETIME, HANDLE, HLOCAL, LocalFree,
    SYSTEMTIME,
};
use windows::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
use windows::Win32::Security::{EqualSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IPersistFile, STGM_READ,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ, RRF_NOEXPAND, RRF_RT_ANY, RegGetValueW,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetProcessTimes, OpenProcess, OpenProcessToken,
    PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
};
use windows::Win32::System::Time::SystemTimeToFileTime;
use windows::Win32::UI::Shell::{CommandLineToArgvW, IShellLinkW, ShellLink};
use windows::core::{PCWSTR, PWSTR};
use wmi::WMIConnection;

#[path = "cdp.rs"]
mod cdp;
#[cfg(test)]
#[path = "tests.rs"]
mod tests;
#[path = "window.rs"]
mod window;

pub use window::{arrange, focus, focus_window, monitors, restore_windows};
#[cfg(test)]
use window::{clamp_to_monitor, grid, match_layout};

#[derive(Debug, Default)]
struct Flags {
    user_data: Option<String>,
    profile: Option<String>,
    child: bool,
    headless: bool,
    ambiguous_root: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ProcessRow {
    process_id: u32,
    parent_process_id: u32,
    creation_date: Option<String>,
    executable_path: Option<String>,
    command_line: Option<String>,
}

fn text(buffer: &[u16]) -> String {
    String::from_utf16_lossy(&buffer[..buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len())])
}

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(std::iter::once(0)).collect()
}

fn display_path(path: PathBuf) -> PathBuf {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return path;
    };
    let raw = path.as_os_str().encode_wide().collect::<Vec<_>>();
    match prefix.kind() {
        Prefix::VerbatimDisk(_) => PathBuf::from(OsString::from_wide(&raw[4..])),
        Prefix::VerbatimUNC(_, _) => {
            let normal = [92, 92]
                .into_iter()
                .chain(raw[8..].iter().copied())
                .collect::<Vec<_>>();
            PathBuf::from(OsString::from_wide(&normal))
        }
        _ => path,
    }
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    let normalized = |path: &Path| {
        display_path(path.to_path_buf())
            .as_os_str()
            .encode_wide()
            .map(|unit| {
                if unit == u16::from(b'/') {
                    u16::from(b'\\')
                } else {
                    unit
                }
            })
            .collect::<Vec<_>>()
    };
    unsafe { CompareStringOrdinal(&normalized(a), &normalized(b), true) == CSTR_EQUAL }
}

pub fn resolve_root(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() || !path.is_dir() {
        return Err(format!(
            "Chrome 数据根目录需要是已存在的绝对路径（{}）",
            path.display()
        ));
    }
    fs::canonicalize(path)
        .map(display_path)
        .map_err(|error| format!("无法确认 Chrome 数据目录（{}）：{error}", path.display()))
}

pub fn validate_exe(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() || !is_chrome_name(path) || !path.is_file() {
        return Err(format!(
            "请提供已存在的 chrome.exe 绝对路径（{}）",
            path.display()
        ));
    }
    fs::canonicalize(path)
        .map(display_path)
        .map_err(|error| format!("无法确认 Chrome 可执行文件（{}）：{error}", path.display()))
}

fn is_chrome_name(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("chrome.exe"))
}

fn parse_command_line(line: &str) -> Result<Flags, String> {
    let input = wide(OsStr::new(line));
    let mut count = 0;
    let argv = unsafe { CommandLineToArgvW(PCWSTR(input.as_ptr()), &mut count) };
    if argv.is_null() {
        return Err("无法解析 Chrome 的 Windows 命令行".into());
    }
    let mut flags = Flags::default();
    for argument in unsafe { std::slice::from_raw_parts(argv, count as usize) }
        .iter()
        .skip(1)
    {
        let Ok(argument) = (unsafe { PCWSTR(argument.0).to_string() }) else {
            flags.ambiguous_root = true;
            continue;
        };
        if argument == "--" {
            break;
        }
        let Some(switch) = argument
            .strip_prefix("--")
            .or_else(|| argument.strip_prefix('-'))
            .or_else(|| argument.strip_prefix('/'))
        else {
            continue;
        };
        let (key, value) = switch.split_once('=').unwrap_or((switch, ""));
        match key.to_ascii_lowercase().as_str() {
            "user-data-dir" => {
                if flags
                    .user_data
                    .as_deref()
                    .is_some_and(|previous| previous != value)
                {
                    flags.ambiguous_root = true;
                }
                flags.user_data = Some(value.to_owned());
            }
            "profile-directory" => flags.profile = Some(value.to_owned()),
            "type" => flags.child |= !value.is_empty(),
            "headless" => flags.headless = true,
            _ => {}
        }
    }
    let _ = unsafe { LocalFree(Some(HLOCAL(argv.cast()))) };
    Ok(flags)
}

fn validate_profile(profile: &str) -> Result<(), String> {
    let basename = profile
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let reserved = matches!(basename.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            basename.strip_prefix(prefix).is_some_and(|digit| {
                matches!(
                    digit,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
    if profile.is_empty()
        || profile.ends_with([' ', '.'])
        || reserved
        || profile
            .chars()
            .any(|ch| ch.is_control() || r#"\/:*?"<>|"#.contains(ch))
    {
        return Err("Chrome Profile 必须是数据根目录下的一个子目录名称".into());
    }
    Ok(())
}

fn read_registry_string(
    hive: HKEY,
    key: &str,
    name: Option<&str>,
) -> Result<Option<String>, String> {
    let key = wide(OsStr::new(key));
    let name = name.map(|s| wide(OsStr::new(s)));
    let name = name.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
    let mut bytes = 0;
    let mut kind = REG_SZ;
    let status = unsafe {
        RegGetValueW(
            hive,
            PCWSTR(key.as_ptr()),
            name,
            RRF_RT_ANY | RRF_NOEXPAND,
            Some(&mut kind),
            None,
            Some(&mut bytes),
        )
    };
    if status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    if status.0 != 0 || kind != REG_SZ || bytes == 0 || bytes > 64 * 1024 {
        return Err(format!(
            "无法确定 Chrome 注册表配置（Windows 错误 {}）",
            status.0
        ));
    }
    let mut buffer = vec![0u16; (bytes as usize).div_ceil(2)];
    let status = unsafe {
        RegGetValueW(
            hive,
            PCWSTR(key.as_ptr()),
            name,
            RRF_RT_ANY | RRF_NOEXPAND,
            Some(&mut kind),
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status.0 != 0 || kind != REG_SZ {
        return Err(format!(
            "读取 Chrome 注册表配置失败（Windows 错误 {}）",
            status.0
        ));
    }
    Ok(Some(text(&buffer)))
}

fn chrome_channel(exe: &Path) -> Option<&'static str> {
    let parent = exe.parent()?.parent()?;
    if !exe
        .parent()?
        .file_name()?
        .eq_ignore_ascii_case("Application")
    {
        return None;
    }
    for channel in ["Chrome", "Chrome Beta", "Chrome Dev", "Chrome SxS"] {
        if parent.file_name()?.eq_ignore_ascii_case(channel)
            && parent.parent()?.file_name()?.eq_ignore_ascii_case("Google")
        {
            return Some(channel);
        }
    }
    parent
        .file_name()?
        .eq_ignore_ascii_case("Chromium")
        .then_some("Chromium")
}

fn default_root(exe: &Path) -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    let channel = chrome_channel(exe)?;
    let base = if channel == "Chromium" {
        base
    } else {
        base.join("Google")
    };
    Some(base.join(channel).join("User Data"))
}

pub fn installed_profile_root(exe: &Path) -> Option<PathBuf> {
    let root = policy_root(exe).ok()?.or_else(|| default_root(exe))?;
    resolve_root(&root).ok()
}

fn is_default_root(root: &Path) -> bool {
    let Some(base) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return true;
    };
    [
        "Google\\Chrome",
        "Google\\Chrome Beta",
        "Google\\Chrome Dev",
        "Google\\Chrome SxS",
        "Chromium",
    ]
    .iter()
    .map(|channel| base.join(channel).join("User Data"))
    .any(|candidate| {
        let candidate = resolve_root(&candidate).unwrap_or(candidate);
        same_path(&candidate, root)
    })
}

fn policy_root(exe: &Path) -> Result<Option<PathBuf>, String> {
    let keys = if chrome_channel(exe) == Some("Chromium") {
        vec![r"SOFTWARE\Policies\Chromium"]
    } else if chrome_channel(exe).is_some() {
        vec![r"SOFTWARE\Policies\Google\Chrome"]
    } else {
        vec![
            r"SOFTWARE\Policies\Google\Chrome",
            r"SOFTWARE\Policies\Chromium",
        ]
    };
    let mut roots = Vec::new();
    for key in keys {
        let mut value = read_registry_string(HKEY_LOCAL_MACHINE, key, Some("UserDataDir"))?;
        if value.is_none() {
            value = read_registry_string(HKEY_CURRENT_USER, key, Some("UserDataDir"))?;
        }
        let Some(value) = value else { continue };
        let mut expanded = value;
        for (variable, env_name) in [
            ("local_app_data", "LOCALAPPDATA"),
            ("roaming_app_data", "APPDATA"),
            ("profile", "USERPROFILE"),
            ("windows", "WINDIR"),
            ("user_name", "USERNAME"),
            ("machine_name", "COMPUTERNAME"),
            ("program_files", "ProgramFiles"),
        ] {
            let variable = format!("\u{24}{{{variable}}}");
            if expanded.contains(&variable) {
                let replacement = std::env::var(env_name)
                    .map_err(|_| "无法展开 Chrome UserDataDir 策略中的变量".to_owned())?;
                expanded = expanded.replace(&variable, &replacement);
            }
        }
        if expanded.contains("\u{24}{")
            || expanded.contains('%')
            || !Path::new(&expanded).is_absolute()
        {
            return Err("Chrome UserDataDir 策略含有无法确认的路径".into());
        }
        roots.push(PathBuf::from(expanded));
    }
    if roots.len() > 1 && !same_path(&roots[0], &roots[1]) {
        return Err(
            "Chrome 与 Chromium 有不同的 UserDataDir 策略，无法确认当前可执行文件的目标目录".into(),
        );
    }
    Ok(roots.into_iter().next())
}

fn launch_root(exe: &Path, root: &Path) -> Result<PathBuf, String> {
    let root = resolve_root(root)?;
    if let Some(policy) = policy_root(exe)? {
        let overridden = resolve_root(&policy).map_err(|_| {
            format!(
                "Chrome UserDataDir 策略指向无法确认的目录（{}）",
                policy.display()
            )
        })?;
        if !same_path(&root, &overridden) {
            return Err(format!(
                "Chrome UserDataDir 策略会改用 {}，本次启动已拦截",
                overridden.display()
            ));
        }
    }
    Ok(root)
}

pub fn locate_chrome() -> Option<PathBuf> {
    let key = r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\chrome.exe";
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        if let Ok(Some(path)) = read_registry_string(hive, key, None) {
            if let Ok(exe) = validate_exe(Path::new(path.trim_matches('"'))) {
                return Some(exe);
            }
        }
    }
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|base| PathBuf::from(base).join(r"Google\Chrome\Application\chrome.exe"))
        .find_map(|path| validate_exe(&path).ok())
}

pub fn launch(
    exe: &Path,
    root: &Path,
    profile: Option<&str>,
    restore: bool,
    enhanced: bool,
) -> Result<(), String> {
    launch_command(exe, root, profile, restore, enhanced)?
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("无法启动 Chrome：{error}"))
}

fn launch_command(
    exe: &Path,
    root: &Path,
    profile: Option<&str>,
    restore: bool,
    enhanced: bool,
) -> Result<Command, String> {
    let exe = validate_exe(exe)?;
    let root = launch_root(&exe, root)?;
    let mut command = Command::new(&exe);
    let mut flag = OsString::from("--user-data-dir=");
    flag.push(root.as_os_str());
    command.arg(flag);
    if let Some(profile) = profile {
        validate_profile(profile)?;
        command.arg(format!("--profile-directory={profile}"));
    }
    if restore {
        command.arg("--restore-last-session");
    }
    if enhanced && !is_default_root(&root) {
        command.args([
            "--remote-debugging-address=127.0.0.1",
            "--remote-debugging-port=0",
        ]);
    }
    Ok(command)
}

struct ComApartment(bool);

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

pub fn import_shortcut(path: &Path) -> Result<Shortcut, String> {
    if !path.is_absolute()
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        || !path.is_file()
    {
        return Err("请选择一个已存在的 Windows .lnk 快捷方式".into());
    }
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    // RPC_E_CHANGED_MODE means the current thread already belongs to a COM apartment.
    if initialized.is_err() && initialized.0 as u32 != 0x80010106 {
        return Err(format!("无法初始化快捷方式读取：{initialized:?}"));
    }
    let _apartment = ComApartment(initialized.is_ok());
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
        .map_err(|error| format!("无法创建 Windows 快捷方式读取器：{error}"))?;
    use windows::core::Interface;
    let file: IPersistFile = link
        .cast()
        .map_err(|error| format!("无法打开快捷方式：{error}"))?;
    let path_utf16 = wide(path.as_os_str());
    unsafe { file.Load(PCWSTR(path_utf16.as_ptr()), STGM_READ) }
        .map_err(|error| format!("无法读取快捷方式：{error}"))?;
    let mut target = vec![0u16; 32_768];
    let mut arguments = vec![0u16; 32_768];
    unsafe { link.GetPath(&mut target, std::ptr::null_mut(), 0) }
        .map_err(|error| format!("无法读取快捷方式的程序路径：{error}"))?;
    unsafe { link.GetArguments(&mut arguments) }
        .map_err(|error| format!("无法读取快捷方式参数：{error}"))?;
    let exe = validate_exe(Path::new(&text(&target)))?;
    let flags = parse_command_line(&format!("chrome.exe {}", text(&arguments)))?;
    if flags.child || flags.ambiguous_root {
        return Err("快捷方式目标目录有歧义，或目标不是 Chrome 浏览器主进程".into());
    }
    let root = if let Some(policy) = policy_root(&exe)? {
        resolve_root(&policy)?
    } else if let Some(root) = flags.user_data.as_deref().filter(|value| !value.is_empty()) {
        resolve_root(Path::new(root))?
    } else if !flags.headless {
        resolve_root(&default_root(&exe).ok_or("无法确定快捷方式对应的 Chrome 默认数据目录")?)?
    } else {
        return Err("无头模式快捷方式没有指定目录".into());
    };
    let profile = flags.profile.filter(|profile| !profile.is_empty());
    if let Some(profile) = &profile {
        validate_profile(profile)?;
    }
    Ok(Shortcut { exe, root, profile })
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn current_session() -> Result<u32, String> {
    let mut session = 0;
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }
        .map_err(|error| format!("无法确认当前 Windows 会话：{error}"))?;
    Ok(session)
}

fn query_processes(pid: Option<u32>) -> Result<Vec<ProcessRow>, String> {
    let query = format!(
        "SELECT ProcessId, ParentProcessId, CreationDate, ExecutablePath, CommandLine FROM Win32_Process WHERE Name = 'chrome.exe' AND SessionId = {}{}",
        current_session()?,
        pid.map(|pid| format!(" AND ProcessId = {pid}"))
            .unwrap_or_default()
    );
    WMIConnection::new()
        .and_then(|connection| connection.raw_query(query))
        .map_err(|error| format!("无法扫描当前 Windows 会话的 Chrome 进程：{error}"))
}

fn timestamp(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

fn wmi_creation_time(value: &str) -> Option<u64> {
    if value.len() != 25 || !value.is_ascii() || value.as_bytes()[14] != b'.' {
        return None;
    }
    let offset = value[21..].parse::<i64>().ok()?;
    if !matches!(value.as_bytes()[21], b'+' | b'-') {
        return None;
    }
    let time = SYSTEMTIME {
        wYear: value[0..4].parse().ok()?,
        wMonth: value[4..6].parse().ok()?,
        wDay: value[6..8].parse().ok()?,
        wHour: value[8..10].parse().ok()?,
        wMinute: value[10..12].parse().ok()?,
        wSecond: value[12..14].parse().ok()?,
        ..Default::default()
    };
    let mut counter = FILETIME::default();
    unsafe { SystemTimeToFileTime(&time, &mut counter) }.ok()?;
    let micros = value[15..21].parse::<i64>().ok()?;
    let ticks = timestamp(counter) as i64 + micros * 10 - offset * 600_000_000;
    u64::try_from(ticks).ok()
}

fn process_creation(process: HANDLE) -> Result<u64, String> {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut system = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut system, &mut user) }
        .map_err(|error| format!("无法验证 Chrome 进程创建时间：{error}"))?;
    if timestamp(exited) != 0 {
        return Err("Chrome 进程已经退出".into());
    }
    Ok(timestamp(created))
}

fn process_exe(process: HANDLE) -> Result<PathBuf, String> {
    let mut path = vec![0; 32_768];
    let mut length = path.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut length,
        )
    }
    .map_err(|error| format!("无法验证 Chrome 进程的可执行文件：{error}"))?;
    validate_exe(Path::new(&OsString::from_wide(&path[..length as usize])))
}

fn token_user(process: HANDLE) -> Result<Vec<usize>, String> {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }
        .map_err(|error| format!("无法读取 Chrome 进程的 Windows 用户：{error}"))?;
    let token = OwnedHandle(token);
    let mut bytes = 0;
    let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut bytes) };
    if bytes < std::mem::size_of::<TOKEN_USER>() as u32 || bytes > 65_536 {
        return Err("无法确定 Chrome 进程令牌中的用户信息大小".into());
    }
    let mut buffer = vec![0usize; (bytes as usize).div_ceil(std::mem::size_of::<usize>())];
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            bytes,
            &mut bytes,
        )
    }
    .map_err(|error| format!("无法读取 Chrome 用户身份：{error}"))?;
    Ok(buffer)
}

fn is_current_user(process: HANDLE, current: &[usize]) -> Result<bool, String> {
    let actual = token_user(process)?;
    let token = |buffer: &[usize]| unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() }.User.Sid;
    Ok(unsafe { EqualSid(token(current), token(&actual)) }.is_ok())
}

fn configured_root(exe: &Path, flags: &Flags) -> Option<PathBuf> {
    if flags.ambiguous_root {
        return None;
    }
    if let Some(path) = policy_root(exe).ok()? {
        return resolve_root(&path).ok();
    }
    if let Some(argument) = flags
        .user_data
        .as_deref()
        .filter(|argument| !argument.is_empty())
    {
        return resolve_root(Path::new(argument)).ok();
    }
    if flags.headless {
        return None;
    }
    resolve_root(&default_root(exe)?).ok()
}

fn matched_root(exe: &Path, flags: &Flags, singleton: Option<&Path>) -> Option<PathBuf> {
    let configured = configured_root(exe, flags)?;
    let actual = singleton?;
    same_path(&configured, actual).then_some(configured)
}

pub fn scan() -> Result<Vec<Instance>, String> {
    let rows = query_processes(None)?;
    let current = token_user(unsafe { GetCurrentProcess() })?;
    let singleton = window::singleton_roots();
    let mut windows = window::browser_windows()?;
    let mut instances = Vec::new();
    for row in rows {
        let flags = row
            .command_line
            .as_deref()
            .and_then(|line| parse_command_line(line).ok());
        if flags.as_ref().is_some_and(|flags| flags.child) {
            continue;
        }
        let mut exe = row
            .executable_path
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_default();
        let mut root = None;
        if let Ok(process) =
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, row.process_id) }
        {
            let process = OwnedHandle(process);
            let same_user = is_current_user(process.0, &current);
            if matches!(same_user, Ok(false)) {
                continue;
            }
            if matches!(same_user, Ok(true)) {
                if let (Ok(actual_exe), Some(flags), Some(created)) = (
                    process_exe(process.0),
                    &flags,
                    row.creation_date.as_deref().and_then(wmi_creation_time),
                ) {
                    if exe.is_absolute()
                        && same_path(&resolve_executable_for_comparison(&exe), &actual_exe)
                        && matches!(process_creation(process.0), Ok(actual) if actual / 10 == created / 10)
                    {
                        root = matched_root(
                            &actual_exe,
                            flags,
                            singleton.get(&row.process_id).map(PathBuf::as_path),
                        );
                        exe = actual_exe;
                    }
                }
            }
        }
        instances.push(Instance {
            root,
            exe,
            pid: row.process_id,
            created: row.creation_date.unwrap_or_default(),
            windows: windows.remove(&row.process_id).unwrap_or_default(),
        });
    }
    instances.sort_by_key(|instance| instance.pid);
    Ok(instances)
}

fn resolve_executable_for_comparison(exe: &Path) -> PathBuf {
    validate_exe(exe).unwrap_or_else(|_| exe.to_path_buf())
}

fn verify(instance: &Instance, access: PROCESS_ACCESS_RIGHTS) -> Result<OwnedHandle, String> {
    let root = instance
        .root
        .as_ref()
        .ok_or("Chrome 数据目录归属未知，请重新扫描确认")?;
    let process = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | access,
            false,
            instance.pid,
        )
    }
    .map(OwnedHandle)
    .map_err(|error| format!("无法打开 Chrome 进程进行归属核验：{error}"))?;
    let creation = wmi_creation_time(&instance.created).ok_or("Chrome 进程创建时间未知")?;
    if process_creation(process.0)? / 10 != creation / 10
        || !same_path(&process_exe(process.0)?, &instance.exe)
    {
        return Err("Chrome 进程身份已变化，请重新扫描".into());
    }
    let current = token_user(unsafe { GetCurrentProcess() })?;
    let mut session = 0;
    unsafe { ProcessIdToSessionId(instance.pid, &mut session) }
        .map_err(|error| format!("无法验证 Chrome 所属 Windows 会话：{error}"))?;
    if !is_current_user(process.0, &current)? || session != current_session()? {
        return Err("Chrome 属于其他 Windows 用户或会话".into());
    }
    let row = query_processes(Some(instance.pid))?
        .into_iter()
        .next()
        .ok_or("Chrome 主进程已退出")?;
    if row.creation_date.as_deref().and_then(wmi_creation_time) != Some(creation) {
        return Err("Chrome 主进程已变化，请重新扫描".into());
    }
    let flags = parse_command_line(
        row.command_line
            .as_deref()
            .ok_or("无法读取 Chrome 命令行")?,
    )?;
    let singleton = window::singleton_roots();
    let observed = matched_root(
        &instance.exe,
        &flags,
        singleton.get(&instance.pid).map(PathBuf::as_path),
    );
    if flags.child
        || !observed
            .as_deref()
            .is_some_and(|observed| same_path(observed, root))
    {
        return Err("Chrome 数据目录归属已变化或无法核实，请重新扫描".into());
    }
    process_creation(process.0)?;
    Ok(process)
}

pub fn force_close(instance: &Instance) -> Result<(), String> {
    let process = verify(instance, PROCESS_TERMINATE)?;
    unsafe { TerminateProcess(process.0, 1) }
        .map_err(|error| format!("无法结束已核实的 Chrome 主进程：{error}"))
}

pub fn close(instance: &Instance) -> Result<(), String> {
    let process = verify(instance, PROCESS_ACCESS_RIGHTS(0))?;
    match cdp::close(instance, &process) {
        Ok(true) => Ok(()),
        Ok(false) => window::close_windows(instance, &process),
        Err(error) => Err(error),
    }
}

pub fn page_targets(instance: &Instance) -> Result<Vec<String>, String> {
    let process = verify(instance, PROCESS_ACCESS_RIGHTS(0))?;
    cdp::page_targets(instance, &process)
}

fn directory_lock_active(root: &Path) -> Result<bool, String> {
    // Chromium holds this file open for writing with read-only sharing until its singleton exits.
    // An exclusive read probe also detects a holder in another Windows session.
    match fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(root.join("lockfile"))
    {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) if matches!(error.raw_os_error(), Some(5 | 32 | 33 | 303)) => Ok(true),
        Err(error) => Err(format!("无法核验 Chrome 数据根目录的使用锁：{error}")),
    }
}

pub fn directory_in_use(path: &Path, instances: &[Instance]) -> Result<bool, String> {
    let candidate = resolve_root(path)?;
    if instances
        .iter()
        .filter_map(|instance| instance.root.as_deref())
        .any(|root| same_path(root, &candidate))
    {
        return Ok(true);
    }
    if directory_lock_active(&candidate)? {
        return Ok(true);
    }
    let rows = query_processes(None)?;
    let by_pid = rows
        .iter()
        .map(|row| (row.process_id, row))
        .collect::<HashMap<_, _>>();
    let confirmed = instances
        .iter()
        .filter_map(|instance| {
            Some((
                instance.pid,
                (
                    wmi_creation_time(&instance.created)?,
                    instance.root.as_deref()?,
                ),
            ))
        })
        .collect::<HashMap<_, _>>();
    for row in &rows {
        let flags = row
            .command_line
            .as_deref()
            .and_then(|line| parse_command_line(line).ok());
        let creation = row.creation_date.as_deref().and_then(wmi_creation_time);
        if let Some((time, root)) = confirmed.get(&row.process_id) {
            if creation == Some(*time) && !same_path(root, &candidate) {
                continue;
            }
        }
        let Some(flags) = flags.filter(|flags| flags.child && !flags.ambiguous_root) else {
            return Err("有 Chrome 主进程的目录归属未知，无法确认目标目录已完全退出".into());
        };
        let mut visited = HashSet::new();
        let mut process = row;
        let mut owner = None;
        while visited.insert(process.process_id) {
            let Some(parent) = by_pid.get(&process.parent_process_id) else {
                break;
            };
            let Some(parent_time) = parent.creation_date.as_deref().and_then(wmi_creation_time)
            else {
                break;
            };
            let Some(child_time) = process.creation_date.as_deref().and_then(wmi_creation_time)
            else {
                break;
            };
            if parent_time > child_time {
                break;
            }
            if let Some((time, root)) = confirmed.get(&parent.process_id) {
                if *time == parent_time {
                    owner = Some(*root);
                    break;
                }
            }
            process = parent;
        }
        if let Some(owner) = owner {
            if same_path(owner, &candidate) {
                return Ok(true);
            }
            continue;
        }
        if let Some((exe, _)) = row
            .executable_path
            .as_deref()
            .zip(flags.user_data.as_deref().filter(|value| !value.is_empty()))
        {
            if let Some(root) = configured_root(Path::new(exe), &flags) {
                if same_path(&root, &candidate) {
                    return Ok(true);
                }
                continue;
            }
        }
        return Err("有 Chrome 后台进程尚未退出或目录归属未知".into());
    }
    directory_lock_active(&candidate)
}
