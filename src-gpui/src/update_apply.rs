use super::{
    AvailableUpdate, Kind, MAX_ASSET_BYTES, PreparedUpdate, STAGING_PREFIX, verify_and_copy, wide,
};
use serde::{Deserialize, Serialize};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER,
            ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, FILETIME, GetLastError, HANDLE, WAIT_OBJECT_0,
            WAIT_TIMEOUT,
        },
        Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_READ, REPLACE_FILE_FLAGS, ReplaceFileW,
        },
        System::{
            Registry::{
                HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
                RegSetKeyValueW,
            },
            Threading::{
                CreateMutexW, GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_NAME_FORMAT,
                PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
                WaitForSingleObject,
            },
        },
    },
    core::{PCWSTR, PWSTR, w},
};

const APP_EXE: &str = "MultiChrome.exe";
const HELPER_EXE: &str = "MultiChrome-update.exe";
const PLAN_FILE: &str = "plan.json";
const READY_FILE: &str = "ready";
const READY_ENV: &str = "MULTICHROME_UPDATE_READY";
const HELPER_PID_ENV: &str = "MULTICHROME_UPDATE_HELPER_PID";
const BACKUP_EXE: &str = "previous.exe";
const UNINSTALL_KEY: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\MultiChrome");

#[derive(Deserialize, Serialize)]
struct Plan {
    target: PathBuf,
    parent_pid: u32,
    parent_creation: u64,
    data_dir: Option<PathBuf>,
    update: AvailableUpdate,
}

impl PreparedUpdate {
    pub(crate) fn launch(self, data_dir: Option<&Path>) -> Result<(), String> {
        let target = env::current_exe().map_err(|e| format!("读取 MultiChrome 路径失败：{e}"))?;
        validate_target(&target)?;
        if install_kind(&target)? != self.update.kind {
            return Err("MultiChrome 安装方式已变化，请重新检查更新".into());
        }
        let data_dir = data_dir
            .map(std::path::absolute)
            .transpose()
            .map_err(|e| format!("解析数据目录失败：{e}"))?;
        let plan = Plan {
            target,
            parent_pid: std::process::id(),
            parent_creation: creation_time(unsafe { GetCurrentProcess() })?,
            data_dir,
            update: self.update,
        };
        let helper = self.stage.path().join(HELPER_EXE);
        fs::copy(&plan.target, &helper).map_err(|e| format!("创建更新程序失败：{e}"))?;
        let plan_path = self.stage.path().join(PLAN_FILE);
        let plan_file =
            File::create_new(plan_path).map_err(|e| format!("创建更新计划失败：{e}"))?;
        serde_json::to_writer(&plan_file, &plan).map_err(|e| format!("保存更新计划失败：{e}"))?;
        plan_file
            .sync_all()
            .map_err(|e| format!("保存更新计划失败：{e}"))?;
        Command::new(helper)
            .arg("--apply-update")
            .env_remove(READY_ENV)
            .env_remove(HELPER_PID_ENV)
            .spawn()
            .map_err(|e| format!("启动更新程序失败：{e}"))?;
        let _ = self.stage.keep();
        Ok(())
    }
}

pub(crate) fn apply(mut args: impl Iterator<Item = OsString>) -> Result<(), String> {
    if args.next().is_some() {
        return Err("更新程序收到了额外参数".into());
    }
    let helper = env::current_exe().map_err(|e| format!("读取更新程序路径失败：{e}"))?;
    let stage = helper.parent().ok_or("更新程序路径无效")?;
    if helper.file_name() != Some(OsStr::new(HELPER_EXE)) || !valid_stage(stage) {
        return Err("更新程序只能从 MultiChrome 创建的临时目录启动".into());
    }
    let file = File::open(stage.join(PLAN_FILE)).map_err(|e| format!("打开更新计划失败：{e}"))?;
    let mut json = Vec::new();
    file.take(256 * 1024 + 1)
        .read_to_end(&mut json)
        .map_err(|e| format!("读取更新计划失败：{e}"))?;
    if json.len() > 256 * 1024 {
        return Err("更新计划超出大小限制".into());
    }
    let plan: Plan = serde_json::from_slice(&json).map_err(|e| format!("更新计划格式无效：{e}"))?;
    plan.update.validate()?;
    validate_target(&plan.target)?;
    let _guard = lock_target(&plan.target)?;
    wait_for_parent(&plan)?;
    let result = update_and_restart(stage, &plan);
    if let Err(reason) = result {
        if plan.target.is_file() {
            if let Err(restart) = app_command(&plan).spawn() {
                return Err(format!("{reason}\n重新启动 MultiChrome 失败：{restart}"));
            }
        }
        return Err(reason);
    }
    Ok(())
}

pub(crate) fn mark_ready() {
    let Some(path) = env::var_os(READY_ENV).map(PathBuf::from) else {
        return;
    };
    let Some(stage) = path.parent().filter(|stage| valid_stage(stage)) else {
        return;
    };
    if path.file_name() != Some(OsStr::new(READY_FILE)) {
        return;
    }
    let Some(helper_pid) = env::var(HELPER_PID_ENV)
        .ok()
        .and_then(|pid| pid.parse::<u32>().ok())
    else {
        return;
    };
    if let Ok(mut ready) = File::create_new(&path) {
        let _ = write!(ready, "{}", std::process::id());
    }
    let stage = stage.to_owned();
    thread::spawn(move || {
        if let Ok(process) = open_process(helper_pid)
            && let Some(process) = process
        {
            let Ok(image) = process_image(process.0) else {
                return;
            };
            if !same_path(&image, &stage.join(HELPER_EXE))
                || unsafe { WaitForSingleObject(process.0, 120_000) } != WAIT_OBJECT_0
            {
                return;
            }
        }
        if !stage.join("complete").is_file() {
            return;
        }
        for name in [HELPER_EXE, PLAN_FILE, READY_FILE, "complete"] {
            let _ = fs::remove_file(stage.join(name));
        }
        let _ = fs::remove_dir(stage);
    });
}

fn valid_stage(stage: &Path) -> bool {
    stage.is_absolute()
        && stage
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| {
                name.starts_with(STAGING_PREFIX) && name.len() > STAGING_PREFIX.len()
            })
        && stage
            .parent()
            .is_some_and(|parent| same_path(parent, &env::temp_dir()))
        && fs::symlink_metadata(stage).is_ok_and(|metadata| {
            metadata.is_dir() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
        })
}

fn same_path(first: &Path, second: &Path) -> bool {
    match (fs::canonicalize(first), fs::canonicalize(second)) {
        (Ok(first), Ok(second)) => first
            .to_string_lossy()
            .eq_ignore_ascii_case(&second.to_string_lossy()),
        _ => false,
    }
}

fn validate_target(path: &Path) -> Result<(), String> {
    let expected_name = path
        .file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| name.eq_ignore_ascii_case(APP_EXE));
    if !path.is_absolute() || !expected_name {
        return Err(format!("更新目标必须是当前的 {APP_EXE}"));
    }
    let metadata =
        fs::symlink_metadata(path).map_err(|e| format!("读取 MultiChrome 程序失败：{e}"))?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || metadata.permissions().readonly()
    {
        return Err("MultiChrome 程序需要是可写的普通文件".into());
    }
    Ok(())
}

pub(super) fn install_kind(target: &Path) -> Result<Kind, String> {
    if let Some(registered) = read_uninstall_value(w!("InstallLocation"))? {
        let registered = PathBuf::from(registered);
        if registered.is_absolute()
            && target
                .parent()
                .is_some_and(|parent| same_path(parent, &registered))
        {
            return Ok(Kind::Installed);
        }
    }
    Ok(Kind::Portable)
}

fn read_uninstall_value(value: PCWSTR) -> Result<Option<OsString>, String> {
    let mut directory = vec![0_u16; 32_768];
    let mut bytes = (directory.len() * size_of::<u16>()) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            UNINSTALL_KEY,
            value,
            RRF_RT_REG_SZ,
            None,
            Some(directory.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    match status {
        ERROR_SUCCESS => {
            let units = bytes as usize / size_of::<u16>();
            let length = directory[..units]
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(units);
            Ok(Some(OsString::from_wide(&directory[..length])))
        }
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
        _ => Err(format!(
            "读取 MultiChrome 安装信息失败：{}",
            io::Error::from_raw_os_error(status.0 as i32)
        )),
    }
}

fn restore_registered_version(previous: Option<OsString>) -> Result<(), String> {
    let value = w!("DisplayVersion");
    let status = match previous {
        Some(previous) => {
            let previous = wide(previous);
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    UNINSTALL_KEY,
                    value,
                    REG_SZ.0,
                    Some(previous.as_ptr().cast()),
                    (previous.len() * size_of::<u16>()) as u32,
                )
            }
        }
        None => match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, UNINSTALL_KEY, value) } {
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => ERROR_SUCCESS,
            status => status,
        },
    };
    if status != ERROR_SUCCESS {
        return Err(format!(
            "恢复 Windows 安装版本记录失败：{}",
            io::Error::from_raw_os_error(status.0 as i32)
        ));
    }
    Ok(())
}

struct ProcessHandle(HANDLE);

impl Drop for ProcessHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn lock_target(target: &Path) -> Result<ProcessHandle, String> {
    let mut hasher = DefaultHasher::new();
    fs::canonicalize(target)
        .map_err(|e| format!("打开更新目标失败：{e}"))?
        .to_string_lossy()
        .to_lowercase()
        .hash(&mut hasher);
    let name = wide(format!(
        "Local\\MultiChrome-update-{:016x}",
        hasher.finish()
    ));
    let guard = ProcessHandle(
        unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }
            .map_err(|e| format!("建立 MultiChrome 更新锁失败：{e}"))?,
    );
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Err("当前的 MultiChrome 程序已经在更新".into());
    }
    Ok(guard)
}

fn open_process(pid: u32) -> Result<Option<ProcessHandle>, String> {
    if pid == 0 {
        return Err("更新计划的进程 ID 无效".into());
    }
    match unsafe {
        OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        )
    } {
        Ok(handle) => Ok(Some(ProcessHandle(handle))),
        Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => Ok(None),
        Err(error) => Err(format!("读取 MultiChrome 进程失败：{error}")),
    }
}

fn creation_time(handle: HANDLE) -> Result<u64, String> {
    let (mut creation, mut exit, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) }
        .map_err(|e| format!("读取 MultiChrome 进程启动时间失败：{e}"))?;
    Ok((u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime))
}

fn process_image(handle: HANDLE) -> Result<PathBuf, String> {
    let mut utf16 = vec![0_u16; 32_768];
    let mut length = utf16.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(utf16.as_mut_ptr()),
            &mut length,
        )
    }
    .map_err(|e| format!("读取 MultiChrome 进程路径失败：{e}"))?;
    Ok(PathBuf::from(OsString::from_wide(
        &utf16[..length as usize],
    )))
}

fn wait_for_parent(plan: &Plan) -> Result<(), String> {
    let Some(process) = open_process(plan.parent_pid)? else {
        return Ok(());
    };
    if creation_time(process.0)? != plan.parent_creation {
        return Ok(());
    }
    if unsafe { WaitForSingleObject(process.0, 0) } == WAIT_OBJECT_0 {
        return Ok(());
    }
    let image = match process_image(process.0) {
        Ok(image) => image,
        Err(_) if unsafe { WaitForSingleObject(process.0, 0) } == WAIT_OBJECT_0 => return Ok(()),
        Err(error) => return Err(error),
    };
    if !same_path(&image, &plan.target) {
        return Err("更新计划的目标程序与已启动的 MultiChrome 路径不匹配".into());
    }
    match unsafe { WaitForSingleObject(process.0, 60_000) } {
        WAIT_OBJECT_0 => Ok(()),
        WAIT_TIMEOUT => Err("等待 MultiChrome 退出超时，更新已取消".into()),
        _ => Err(format!(
            "等待 MultiChrome 退出失败：{}",
            io::Error::last_os_error()
        )),
    }
}

fn app_command(plan: &Plan) -> Command {
    let mut command = Command::new(&plan.target);
    command.env_remove(READY_ENV).env_remove(HELPER_PID_ENV);
    if let Some(data_dir) = &plan.data_dir {
        command.arg("--data-dir").arg(data_dir);
    }
    command
}

fn update_and_restart(stage: &Path, plan: &Plan) -> Result<(), String> {
    if install_kind(&plan.target)? != plan.update.kind {
        return Err("MultiChrome 安装方式已变化，更新已取消".into());
    }
    let package = stage.join(plan.update.kind.asset_name());
    // Hold the same read-only file open with deny-write/delete sharing through verification and use.
    let mut asset = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&package)
        .map_err(|e| format!("打开更新包失败：{e}"))?;
    verify_and_copy(&mut asset, io::sink(), &plan.update)?;
    io::Seek::rewind(&mut asset).map_err(|e| format!("回到更新包开头失败：{e}"))?;
    let directory = plan.target.parent().ok_or("MultiChrome 安装目录无效")?;
    let workspace = tempfile::Builder::new()
        .prefix(".multichrome-update-")
        .tempdir_in(directory)
        .map_err(|e| format!("MultiChrome 所在目录需要可写：{e}"))?;
    let backup = workspace.path().join(BACKUP_EXE);
    let mut previous_version = None;
    let updated = match plan.update.kind {
        Kind::Portable => {
            let replacement = workspace.path().join("next.exe");
            extract_portable(&mut asset, &replacement)?;
            replace_executable(&plan.target, &replacement, Some(&backup))
        }
        Kind::Installed => {
            previous_version = Some(read_uninstall_value(w!("DisplayVersion"))?);
            let mut backup_file =
                File::create_new(&backup).map_err(|e| format!("创建旧版本备份失败：{e}"))?;
            io::copy(
                &mut File::open(&plan.target).map_err(|e| format!("打开旧版本程序失败：{e}"))?,
                &mut backup_file,
            )
            .and_then(|_| backup_file.sync_all())
            .map_err(|e| format!("备份旧版本程序失败：{e}"))?;
            run_installer(&package, directory)
        }
    };
    let result = updated.and_then(|()| restart_and_confirm(plan, stage));
    if let Err(reason) = result {
        if backup.exists() {
            if let Err(error) = restore_executable(&plan.target, &backup) {
                let recovery = workspace.keep();
                return Err(format!(
                    "{reason}\n恢复旧版本失败：{error}\n旧版程序保存在 {}",
                    recovery.join(BACKUP_EXE).display()
                ));
            }
        }
        if let Some(previous_version) = previous_version {
            restore_registered_version(previous_version)
                .map_err(|error| format!("{reason}\n{error}"))?;
        }
        return Err(format!("{reason}\n已保留或恢复之前的 MultiChrome 版本。"));
    }
    drop(asset);
    let _ = fs::remove_file(&package);
    let _ = File::create_new(stage.join("complete"));
    Ok(())
}

fn extract_portable(asset: impl Read + io::Seek, replacement: &Path) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(asset).map_err(|e| format!("更新 ZIP 格式无效：{e}"))?;
    if zip.has_duplicate_names() {
        return Err("更新 ZIP 包含重复文件".into());
    }
    let mut executable = zip
        .by_name(APP_EXE)
        .map_err(|e| format!("读取更新 ZIP 中根目录的 MultiChrome.exe 失败：{e}"))?;
    let size = executable.size();
    if !executable.is_file() || size < 2 || size > MAX_ASSET_BYTES {
        return Err("更新 ZIP 中的 MultiChrome.exe 类型或大小无效".into());
    }
    let mut magic = [0_u8; 2];
    executable
        .read_exact(&mut magic)
        .map_err(|e| format!("读取新程序失败：{e}"))?;
    if &magic != b"MZ" {
        return Err("更新 ZIP 中的 MultiChrome.exe 不是 Windows 可执行文件".into());
    }
    let mut output = File::create_new(replacement).map_err(|e| format!("创建新程序失败：{e}"))?;
    output
        .write_all(&magic)
        .map_err(|e| format!("写入新程序失败：{e}"))?;
    let copied = io::copy(&mut executable.take(size - 1), &mut output)
        .map_err(|e| format!("解压新程序失败：{e}"))?;
    if copied != size - 2 {
        return Err("更新 ZIP 中的新程序大小无效".into());
    }
    output
        .sync_all()
        .map_err(|e| format!("保存新程序失败：{e}"))
}

fn replace_executable(
    target: &Path,
    replacement: &Path,
    backup: Option<&Path>,
) -> Result<(), String> {
    let target = wide(target);
    let replacement = wide(replacement);
    let backup = backup.map(wide);
    unsafe {
        ReplaceFileW(
            PCWSTR(target.as_ptr()),
            PCWSTR(replacement.as_ptr()),
            backup
                .as_deref()
                .map_or(PCWSTR::null(), |path| PCWSTR(path.as_ptr())),
            REPLACE_FILE_FLAGS(0),
            None,
            None,
        )
    }
    .map_err(|e| format!("替换 MultiChrome 程序失败：{e}"))
}

fn restore_executable(target: &Path, backup: &Path) -> Result<(), String> {
    if target.exists() {
        return replace_executable(target, backup, None);
    }
    fs::rename(backup, target).map_err(|e| format!("恢复原程序文件失败：{e}"))
}

fn run_installer(package: &Path, directory: &Path) -> Result<(), String> {
    let mut destination = OsString::from("/D=");
    destination.push(directory);
    let mut child = Command::new(package)
        .arg("/S")
        .raw_arg(destination)
        .env_remove(READY_ENV)
        .env_remove(HELPER_PID_ENV)
        .spawn()
        .map_err(|e| format!("启动 MultiChrome 安装程序失败：{e}"))?;
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("MultiChrome 安装程序失败（{status}）")),
            Ok(None) => {}
            Err(error) => {
                return stop_child(child, format!("等待 MultiChrome 安装程序失败：{error}"));
            }
        }
        if Instant::now() >= deadline {
            return stop_child(child, "MultiChrome 安装程序等待超时".into());
        }
        thread::sleep(Duration::from_millis(150));
    }
}

fn restart_and_confirm(plan: &Plan, stage: &Path) -> Result<(), String> {
    let ready = stage.join(READY_FILE);
    let mut child = app_command(plan)
        .env(READY_ENV, &ready)
        .env(HELPER_PID_ENV, std::process::id().to_string())
        .spawn()
        .map_err(|e| format!("启动新版本失败：{e}"))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    let expected_pid = child.id().to_string();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Err(format!("新版 MultiChrome 启动后退出（{status}）")),
            Ok(None) => {}
            Err(error) => {
                return stop_child(child, format!("检查新版 MultiChrome 启动状态失败：{error}"));
            }
        }
        if fs::read_to_string(&ready).is_ok_and(|pid| pid == expected_pid) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return stop_child(child, "等待新版 MultiChrome 窗口打开超时".into());
        }
        thread::sleep(Duration::from_millis(150));
    }
}

fn stop_child(mut child: Child, reason: String) -> Result<(), String> {
    if let Err(error) = child.kill() {
        return Err(format!("{reason}，关闭本次启动的进程失败：{error}"));
    }
    let _ = child.wait();
    Err(reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_extraction_only_writes_a_regular_root_executable() {
        fn archive(name: &str, bytes: &[u8]) -> io::Cursor<Vec<u8>> {
            let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
            writer.finish().unwrap()
        }

        let workspace = tempfile::tempdir().unwrap();
        let destination = workspace.path().join("next.exe");
        for (name, bytes) in [
            ("nested/MultiChrome.exe", &b"MZ test"[..]),
            ("../../MultiChrome.exe", &b"MZ test"[..]),
            (APP_EXE, &b"invalid format"[..]),
        ] {
            assert!(extract_portable(archive(name, bytes), &destination).is_err());
            assert!(!destination.exists());
        }
        extract_portable(archive(APP_EXE, b"MZ test"), &destination).unwrap();
        assert_eq!(fs::read(destination).unwrap(), b"MZ test");
    }

    #[test]
    fn windows_executable_replacement_keeps_old_bytes_for_rollback() {
        let workspace = tempfile::tempdir().unwrap();
        let target = workspace.path().join(APP_EXE);
        let next = workspace.path().join("next.exe");
        let backup = workspace.path().join(BACKUP_EXE);
        fs::write(&target, b"MZ old version").unwrap();
        assert!(replace_executable(&target, &next, Some(&backup)).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"MZ old version");
        fs::write(&next, b"MZ updated version").unwrap();
        replace_executable(&target, &next, Some(&backup)).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"MZ updated version");
        assert_eq!(fs::read(&backup).unwrap(), b"MZ old version");
        restore_executable(&target, &backup).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"MZ old version");
        assert!(!backup.exists());
    }

    #[test]
    fn a_second_helper_cannot_update_the_same_executable_concurrently() {
        let workspace = tempfile::tempdir().unwrap();
        let target = workspace.path().join(APP_EXE);
        fs::write(&target, b"MZ old version").unwrap();
        let original = lock_target(&target).unwrap();
        assert!(lock_target(&target).is_err());
        drop(original);
        assert!(lock_target(&target).is_ok());
    }
}
