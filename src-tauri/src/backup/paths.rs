use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::Result;

#[derive(Default)]
pub(super) struct Paths(HashMap<String, PathEntry>);

struct PathEntry {
    path: String,
    directory: bool,
    explicit: bool,
}

impl Paths {
    pub(super) fn insert(&mut self, path: &str, directory: bool) -> Result<()> {
        validate_path(path)?;
        let parents = path
            .match_indices('/')
            .map(|(index, _)| (&path[..index], true, false));
        for (part, directory, explicit) in parents.chain([(path, directory, true)]) {
            let item = self
                .0
                .entry(part.to_uppercase())
                .or_insert_with(|| PathEntry {
                    path: part.to_string(),
                    directory,
                    explicit: false,
                });
            if item.path != part || item.directory != directory || explicit && item.explicit {
                return Err(format!("备份内的路径重复或发生冲突：{part}"));
            }
            item.explicit |= explicit;
        }
        Ok(())
    }

    pub(super) fn directories(&self) -> Vec<&str> {
        let mut paths: Vec<_> = self
            .0
            .values()
            .filter(|item| item.directory)
            .map(|item| item.path.as_str())
            .collect();
        // Sorting complete relative names places each parent before its children.
        paths.sort_unstable();
        paths
    }
}

pub(super) fn validate_path(path: &str) -> Result<()> {
    if path.encode_utf16().count() > 30_000 || path.split('/').any(|part| !valid_component(part)) {
        return Err(format!("备份含有不安全的 Windows 路径：{path}"));
    }
    Ok(())
}

fn valid_component(part: &str) -> bool {
    if part.is_empty()
        || part.ends_with(['.', ' '])
        || part.encode_utf16().count() > 255
        || part
            .chars()
            .any(|ch| ch < '\u{20}' || "<>:\"/\\|?*".contains(ch))
    {
        return false;
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or(part)
        .trim_end_matches(' ')
        .to_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) && !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

pub(super) fn future_path(path: &Path) -> Result<(PathBuf, Vec<File>)> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| valid_component(name))
        .ok_or_else(|| format!("文件或目录名称无效：{}", path.display()))?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let (parent, guards) = hold_directories(parent)?;
    let path = parent.join(name);
    require_absent(&path)?;
    Ok((path, guards))
}

pub(super) fn require_absent(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(format!("目标已经存在，请选择新路径：{}", path.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(path_error(path, error)),
    }
}

pub(super) fn hold_directories(path: &Path) -> Result<(PathBuf, Vec<File>)> {
    let absolute = std::path::absolute(path).map_err(|error| path_error(path, error))?;
    if absolute
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(format!("路径含有上级目录引用：{}", path.display()));
    }
    let mut ancestors: Vec<_> = absolute
        .ancestors()
        .filter(|part| part.has_root())
        .collect();
    ancestors.reverse();
    let mut guards = Vec::with_capacity(ancestors.len());
    for ancestor in ancestors {
        guards.push(open_checked(ancestor, true)?);
    }
    let real_path = fs::canonicalize(absolute).map_err(|error| path_error(path, error))?;
    Ok((real_path, guards))
}

pub(super) fn open_checked(path: &Path, directory: bool) -> Result<File> {
    let before = checked_metadata(path, directory)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
            FILE_SHARE_WRITE,
        };
        let flags = if directory {
            FILE_FLAG_BACKUP_SEMANTICS
        } else {
            0
        };
        let sharing = if directory {
            FILE_SHARE_READ | FILE_SHARE_WRITE
        } else {
            FILE_SHARE_READ
        };
        options
            .custom_flags(flags | FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(sharing);
    }
    let file = options
        .open(path)
        .map_err(|error| path_error(path, error))?;
    let after = file.metadata().map_err(|error| path_error(path, error))?;
    verify_metadata(path, &after, directory)?;
    if !directory
        && (before.modified().ok() != after.modified().ok() || before.len() != after.len())
    {
        return Err(format!("路径在打开时发生变化：{}", path.display()));
    }
    Ok(file)
}

pub(super) fn checked_metadata(path: &Path, directory: bool) -> Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path).map_err(|error| path_error(path, error))?;
    verify_metadata(path, &metadata, directory)?;
    Ok(metadata)
}

fn verify_metadata(path: &Path, metadata: &fs::Metadata, directory: bool) -> Result<()> {
    let links = metadata.file_type().is_symlink();
    #[cfg(windows)]
    let links = {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        links || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    };
    if links {
        return Err(format!("路径包含符号链接或重解析点：{}", path.display()));
    }
    if (directory && !metadata.is_dir()) || (!directory && !metadata.is_file()) {
        return Err(format!("路径类型与备份要求不符：{}", path.display()));
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Identity {
    volume: u64,
    index: u64,
    modified: SystemTime,
    pub(super) size: u64,
}

pub(super) fn identity(file: &File, path: &Path) -> Result<Identity> {
    let metadata = file.metadata().map_err(|error| path_error(path, error))?;
    #[cfg(windows)]
    let (volume, index) = {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // The file owns a live handle for the duration of this call.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(path_error(path, io::Error::last_os_error()));
        }
        (
            u64::from(info.dwVolumeSerialNumber),
            u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
        )
    };
    #[cfg(unix)]
    let (volume, index) = {
        use std::os::unix::fs::MetadataExt;
        (metadata.dev(), metadata.ino())
    };
    Ok(Identity {
        volume,
        index,
        size: metadata.len(),
        modified: metadata
            .modified()
            .map_err(|error| path_error(path, error))?,
    })
}

pub(super) fn overlaps(left: &Path, right: &Path) -> bool {
    let left = left.to_string_lossy().to_uppercase();
    let right = right.to_string_lossy().to_uppercase();
    Path::new(&left).starts_with(Path::new(&right))
        || Path::new(&right).starts_with(Path::new(&left))
}

pub(super) fn space_check(
    parent: &Path,
    parent_handle: &File,
    bytes: u64,
    largest_file: u64,
) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use std::ptr::null_mut;
        use windows_sys::Win32::Storage::FileSystem::{
            GetDiskFreeSpaceExW, GetVolumeInformationByHandleW,
        };
        let mut available = 0;
        let wide = wide_path(parent);
        // The NUL-terminated path and output variables remain valid through the call.
        if unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, null_mut(), null_mut()) }
            == 0
        {
            return Err(path_error(parent, io::Error::last_os_error()));
        }
        if bytes > available {
            return Err(format!(
                "目标卷可用空间不足，预计需要 {bytes} 字节，可用 {available} 字节"
            ));
        }
        let mut file_system = [0u16; 32];
        // The directory owns the handle, and the buffer is available for the duration of the call.
        if unsafe {
            GetVolumeInformationByHandleW(
                parent_handle.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                file_system.as_mut_ptr(),
                file_system.len() as u32,
            )
        } == 0
        {
            return Err(path_error(parent, io::Error::last_os_error()));
        }
        let name = String::from_utf16_lossy(
            &file_system[..file_system
                .iter()
                .position(|ch| *ch == 0)
                .unwrap_or(file_system.len())],
        );
        if matches!(name.as_str(), "FAT" | "FAT32") && largest_file > u64::from(u32::MAX) {
            return Err(format!(
                "目标卷的 {name} 文件系统无法保存大于 4 GiB 的单个文件"
            ));
        }
    }
    #[cfg(not(windows))]
    let _ = (parent, parent_handle, bytes, largest_file);
    Ok(())
}

pub(super) fn publish_directory(from: &Path, to: &Path) -> Result<()> {
    require_absent(to)?;
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
        let (from, to_wide) = (wide_path(from), wide_path(to));
        // WRITE_THROUGH flushes the move; omitting REPLACE_EXISTING preserves any concurrent target.
        if unsafe { MoveFileExW(from.as_ptr(), to_wide.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
            return Err(path_error(to, io::Error::last_os_error()));
        }
    }
    #[cfg(not(windows))]
    fs::rename(from, to).map_err(|error| path_error(to, error))?;
    Ok(())
}

#[cfg(windows)]
fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

pub(super) fn path_error(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{}：{error}", path.display())
}
