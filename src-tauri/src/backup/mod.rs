mod paths;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use zip::read::ZipFile;
use zip::write::{FileOptions, SimpleFileOptions};
use zip::{AesMode, CompressionMethod, ZipArchive, ZipWriter};

use paths::*;

type Result<T> = std::result::Result<T, String>;
type Check<'a> = dyn FnMut() -> Result<()> + 'a;

const VERSION: u32 = 1;
const MANIFEST: &str = "manifest.json";
const CONFIG: &str = "config.json";
const MAX_METADATA_BYTES: u64 = 128 * 1024 * 1024;
const COPY_BUFFER: usize = 128 * 1024;
const TEMPORARY_NAMES: &[&str] = &[
    "SingletonLock",
    "SingletonCookie",
    "SingletonSocket",
    "DevToolsActivePort",
];

#[derive(Debug, Clone)]
pub struct Source {
    pub id: String,
    pub root: PathBuf,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackupMode {
    #[default]
    Full,
    Compact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackupKind {
    Config,
    Full,
    Compact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ExportPhase {
    Scanning,
    Writing,
    Verifying,
    CheckingSource,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportProgress {
    pub phase: ExportPhase,
    pub bytes: u64,
    pub total_bytes: Option<u64>,
    pub files: Option<u64>,
}

impl ExportProgress {
    fn new(phase: ExportPhase, total_bytes: Option<u64>) -> Self {
        Self {
            phase,
            bytes: 0,
            total_bytes,
            files: Some(0),
        }
    }

    fn record_file(&mut self, bytes: u64) {
        self.bytes = self.bytes.saturating_add(bytes);
        *self.files.get_or_insert(0) += 1;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    pub kind: BackupKind,
    pub created_at: u64,
    pub encrypted: bool,
    config_size: u64,
    config_sha256: String,
    pub environments: Vec<Environment>,
    #[serde(default, skip_deserializing, skip_serializing_if = "Value::is_null")]
    pub config: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Environment {
    pub id: String,
    pub total_bytes: u64,
    pub files: Vec<BackupFile>,
    pub directories: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BackupFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(PartialEq, Eq)]
struct SourceEntry {
    directory: bool,
    stamp: Identity,
}

struct SourceTree {
    id: String,
    root: PathBuf,
    entries: BTreeMap<String, SourceEntry>,
    _guards: Vec<File>,
}

pub fn export(
    destination: &Path,
    password: Option<&str>,
    config: &Value,
    sources: &[Source],
    check: &mut Check<'_>,
) -> Result<Manifest> {
    export_with_progress(destination, password, config, sources, check, &mut |_| {})
}

pub fn export_with_progress(
    destination: &Path,
    password: Option<&str>,
    config: &Value,
    sources: &[Source],
    check: &mut Check<'_>,
    progress: &mut dyn FnMut(u64),
) -> Result<Manifest> {
    export_with_progress_and_publish_check(
        destination,
        password,
        config,
        sources,
        check,
        progress,
        &mut || Ok(()),
    )
}

pub fn export_with_progress_and_publish_check(
    destination: &Path,
    password: Option<&str>,
    config: &Value,
    sources: &[Source],
    check: &mut Check<'_>,
    progress: &mut dyn FnMut(u64),
    before_publish: &mut Check<'_>,
) -> Result<Manifest> {
    let mut last_bytes = 0;
    export_with_mode_and_progress(
        destination,
        password,
        config,
        sources,
        BackupMode::Full,
        check,
        &mut |update| {
            if update.phase == ExportPhase::Writing && update.bytes > last_bytes {
                last_bytes = update.bytes;
                progress(update.bytes);
            }
        },
        before_publish,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn export_with_mode_and_progress(
    destination: &Path,
    password: Option<&str>,
    config: &Value,
    sources: &[Source],
    mode: BackupMode,
    check: &mut Check<'_>,
    progress: &mut dyn FnMut(ExportProgress),
    before_publish: &mut Check<'_>,
) -> Result<Manifest> {
    check()?;
    let password = password.filter(|value| !value.is_empty());
    if !sources.is_empty() && password.is_none() {
        return Err("Chrome 数据备份需要设置密码".into());
    }
    if !config.is_object() {
        return Err("管理配置必须是 JSON 对象".into());
    }
    let (destination, destination_guards) = future_path(destination)?;
    let parent = destination.parent().ok_or("找不到备份目标的父目录")?;
    let parent_handle = destination_guards.last().ok_or("无法确认备份目标父目录")?;
    let mut trees = Vec::<SourceTree>::new();
    let mut scanning = ExportProgress::new(ExportPhase::Scanning, None);
    progress(scanning);
    for source in sources {
        check()?;
        let (root, guards) = hold_directories(&source.root)?;
        if overlaps(&root, &destination)
            || trees
                .iter()
                .any(|tree| overlaps(&tree.root, &root) || tree.id == source.id)
        {
            return Err(format!("备份源目录或目标路径存在重叠：{}", root.display()));
        }
        validate_id(&source.id)?;
        let entries = inventory(&root, mode, check, &mut |bytes| {
            scanning.record_file(bytes);
            progress(scanning);
        })?;
        trees.push(SourceTree {
            id: source.id.clone(),
            root,
            entries,
            _guards: guards,
        });
    }

    let config_bytes = json_bytes(config)?;
    let estimate = trees.iter().flat_map(|tree| &tree.entries).fold(
        config_bytes.len() as u64 + 4096,
        |total, (name, entry)| {
            let size = if entry.directory { 0 } else { entry.stamp.size };
            total
                .saturating_add(size)
                .saturating_add(size / 100)
                .saturating_add(512 + name.len() as u64 * 2)
        },
    );
    space_check(parent, parent_handle, estimate, estimate)?;
    let mut temporary = tempfile::Builder::new()
        .prefix(".chromedesk-backup-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .map_err(|error| path_error(parent, error))?;
    let mut writer = ZipWriter::new(temporary.as_file_mut());
    let mut manifest = Manifest {
        version: VERSION,
        kind: match (sources.is_empty(), mode) {
            (true, _) => BackupKind::Config,
            (false, BackupMode::Full) => BackupKind::Full,
            (false, BackupMode::Compact) => BackupKind::Compact,
        },
        created_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_millis() as u64,
        encrypted: password.is_some(),
        config_size: config_bytes.len() as u64,
        config_sha256: format!("{:x}", Sha256::digest(&config_bytes)),
        environments: Vec::with_capacity(trees.len()),
        config: Value::Null,
    };
    let total_bytes = Some(scanning.bytes);
    let mut writing = ExportProgress::new(ExportPhase::Writing, total_bytes);
    progress(writing);
    write_json(&mut writer, CONFIG, &config_bytes, password, check)?;

    for (environment_index, tree) in trees.iter().enumerate() {
        let mut environment = Environment {
            id: tree.id.clone(),
            total_bytes: 0,
            files: Vec::new(),
            directories: Vec::new(),
        };
        for (relative, entry) in tree
            .entries
            .iter()
            .filter(|(relative, _)| !relative.is_empty())
        {
            check()?;
            if entry.directory {
                environment.directories.push(relative.clone());
                continue;
            }
            let path = tree.root.join(relative);
            let (_, _guards) = hold_directories(path.parent().ok_or("找不到备份源的父目录")?)?;
            let mut file = open_checked(&path, false)?;
            if identity(&file, &path)? != entry.stamp {
                return Err(path_error(&path, "文件在备份期间发生变化"));
            }
            let options = entry_options(password, CompressionMethod::Deflated).large_file(true);
            writer
                .start_file(
                    payload_name(environment_index, environment.files.len()),
                    options,
                )
                .map_err(zip_error)?;
            let sha256 = copy_hash(
                &mut file,
                &mut writer,
                entry.stamp.size,
                check,
                &mut |bytes| {
                    writing.bytes = writing.bytes.saturating_add(bytes);
                    progress(writing);
                },
            )
            .map_err(|error| path_error(&path, error))?;
            if identity(&file, &path)? != entry.stamp {
                return Err(path_error(&path, "文件在备份期间发生变化"));
            }
            environment.total_bytes = add_bytes(environment.total_bytes, entry.stamp.size)?;
            environment.files.push(BackupFile {
                path: relative.clone(),
                size: entry.stamp.size,
                sha256,
            });
            writing.record_file(0);
            progress(writing);
        }
        manifest.environments.push(environment);
    }

    write_json(
        &mut writer,
        MANIFEST,
        &json_bytes(&manifest)?,
        password,
        check,
    )?;
    writer
        .finish()
        .map_err(zip_error)?
        .sync_all()
        .map_err(|error| path_error(temporary.path(), error))?;
    check()?;
    {
        progress(ExportProgress::new(ExportPhase::Verifying, total_bytes));
        let mut archive = open_zip(temporary.as_file_mut())?;
        let verified = read_manifest(&mut archive, password, check)?;
        verify_payloads(
            &mut archive,
            &verified,
            password,
            check,
            &mut |bytes, files| {
                progress(ExportProgress {
                    phase: ExportPhase::Verifying,
                    bytes,
                    total_bytes,
                    files: Some(files),
                });
            },
        )?;
    }
    let mut checking = ExportProgress::new(ExportPhase::CheckingSource, None);
    progress(checking);
    for tree in &trees {
        if inventory(&tree.root, mode, check, &mut |bytes| {
            checking.record_file(bytes);
            progress(checking);
        })? != tree.entries
        {
            return Err(path_error(&tree.root, "数据目录在备份期间发生变化"));
        }
    }
    check()?;
    before_publish()?;
    temporary
        .persist_noclobber(&destination)
        .map_err(|error| path_error(&destination, error.error))?;
    manifest.config = config.clone();
    Ok(manifest)
}

pub fn inspect(path: &Path, password: Option<&str>) -> Result<Manifest> {
    Ok(open_verified(path, password, &mut || Ok(()))?.manifest)
}

pub struct VerifiedArchive {
    archive: ZipArchive<File>,
    _guards: Vec<File>,
    manifest: Manifest,
}

pub fn open_verified(
    path: &Path,
    password: Option<&str>,
    check: &mut Check<'_>,
) -> Result<VerifiedArchive> {
    check()?;
    let (mut archive, guards) = read_archive(path)?;
    let manifest = read_manifest(&mut archive, password, check)?;
    verify_payloads(&mut archive, &manifest, password, check, &mut |_, _| {})?;
    Ok(VerifiedArchive {
        archive,
        _guards: guards,
        manifest,
    })
}

impl VerifiedArchive {
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    #[allow(clippy::too_many_arguments)]
    pub fn restore(
        &mut self,
        password: Option<&str>,
        id: &str,
        destination: &Path,
        check: &mut Check<'_>,
        progress: &mut dyn FnMut(u64),
        staging_ready: &mut dyn FnMut(&Path) -> Result<()>,
        before_publish: &mut Check<'_>,
    ) -> Result<()> {
        restore_verified(
            &mut self.archive,
            &self.manifest,
            password,
            id,
            destination,
            check,
            progress,
            staging_ready,
            before_publish,
        )
    }
}

pub fn restore(
    path: &Path,
    password: Option<&str>,
    id: &str,
    destination: &Path,
    check: &mut Check<'_>,
) -> Result<()> {
    restore_with_progress(path, password, id, destination, check, &mut |_| {})
}

pub fn restore_with_progress(
    path: &Path,
    password: Option<&str>,
    id: &str,
    destination: &Path,
    check: &mut Check<'_>,
    progress: &mut dyn FnMut(u64),
) -> Result<()> {
    check()?;
    let (mut archive, _archive_guards) = read_archive(path)?;
    let manifest = read_manifest(&mut archive, password, check)?;
    restore_verified(
        &mut archive,
        &manifest,
        password,
        id,
        destination,
        check,
        progress,
        &mut |_| Ok(()),
        &mut || Ok(()),
    )
}

#[allow(clippy::too_many_arguments)]
fn restore_verified(
    archive: &mut ZipArchive<File>,
    manifest: &Manifest,
    password: Option<&str>,
    id: &str,
    destination: &Path,
    check: &mut Check<'_>,
    progress: &mut dyn FnMut(u64),
    staging_ready: &mut dyn FnMut(&Path) -> Result<()>,
    before_publish: &mut Check<'_>,
) -> Result<()> {
    check()?;
    let (index, environment) = manifest
        .environments
        .iter()
        .enumerate()
        .find(|(_, environment)| environment.id == id)
        .ok_or_else(|| format!("备份中没有环境 {id}"))?;
    let (destination, destination_guards) = future_path(destination)?;
    let parent = destination.parent().ok_or("找不到恢复目标的父目录")?;
    let parent_handle = destination_guards.last().ok_or("无法确认恢复目标父目录")?;
    let largest_file = environment
        .files
        .iter()
        .map(|file| file.size)
        .max()
        .unwrap_or(0);
    space_check(parent, parent_handle, environment.total_bytes, largest_file)?;
    let staging = tempfile::Builder::new()
        .prefix(".chromedesk-restore-")
        .tempdir_in(parent)
        .map_err(|error| path_error(parent, error))?;
    staging_ready(staging.path())?;
    let paths = environment_paths(environment)?;
    let mut copied = 0u64;
    let mut on_chunk = |bytes| {
        copied = copied.saturating_add(bytes);
        progress(copied);
    };

    for relative in paths.directories() {
        check()?;
        let path = staging.path().join(relative);
        let (_, _guards) = hold_directories(path.parent().ok_or("找不到暂存目录的父目录")?)?;
        fs::create_dir(&path).map_err(|error| path_error(&path, error))?;
        checked_metadata(&path, true)?;
    }
    for (file_index, file) in environment.files.iter().enumerate() {
        check()?;
        let path = staging.path().join(&file.path);
        let (_, _guards) = hold_directories(path.parent().ok_or("找不到暂存文件的父目录")?)?;
        let mut target = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|error| path_error(&path, error))?;
        let name = payload_name(index, file_index);
        verify_file(
            archive,
            password,
            &name,
            file,
            &mut target,
            check,
            &mut on_chunk,
        )?;
        target
            .sync_all()
            .map_err(|error| path_error(&path, error))?;
        checked_metadata(&path, false)?;
    }
    check()?;
    checked_metadata(staging.path(), true)?;
    before_publish()?;
    publish_directory(staging.path(), &destination)?;
    let _ = staging.keep();
    Ok(())
}

pub fn skip_source_entry(mode: BackupMode, relative: &Path, is_directory: bool) -> bool {
    let mut components = relative.iter();
    let Some(first) = components.next().and_then(|part| part.to_str()) else {
        return false;
    };
    let second = components.next();
    if !is_directory {
        return second.is_none()
            && TEMPORARY_NAMES
                .iter()
                .any(|name| name.eq_ignore_ascii_case(first));
    }
    if mode != BackupMode::Compact || components.next().is_some() {
        return false;
    }

    // Restrict the filter to well-known cache directories immediately inside a standard Profile.
    let standard_profile = first == "Default"
        || first.strip_prefix("Profile ").is_some_and(|number| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        });
    standard_profile
        && matches!(
            second.and_then(|part| part.to_str()),
            Some("Cache" | "Code Cache" | "GPUCache" | "DawnGraphiteCache" | "DawnWebGPUCache")
        )
}

fn inventory(
    root: &Path,
    mode: BackupMode,
    check: &mut Check<'_>,
    on_file: &mut dyn FnMut(u64),
) -> Result<BTreeMap<String, SourceEntry>> {
    let mut entries = BTreeMap::new();
    let mut paths = Paths::default();
    let mut pending = vec![String::new()];
    while let Some(relative) = pending.pop() {
        check()?;
        let directory = root.join(&relative);
        let (_, guards) = hold_directories(&directory)?;
        let stamp = identity(guards.last().ok_or("无法确认数据目录")?, &directory)?;
        entries.insert(
            relative.clone(),
            SourceEntry {
                directory: true,
                stamp,
            },
        );
        for item in fs::read_dir(&directory).map_err(|error| path_error(&directory, error))? {
            check()?;
            let item = item.map_err(|error| path_error(&directory, error))?;
            let name = item
                .file_name()
                .into_string()
                .map_err(|_| path_error(&item.path(), "文件名无法以 UTF-8 表示"))?;
            let child = if relative.is_empty() {
                name.clone()
            } else {
                format!("{relative}/{name}")
            };
            let file_type = item
                .file_type()
                .map_err(|error| path_error(&item.path(), error))?;
            let is_directory = file_type.is_dir();
            let file = open_checked(&item.path(), is_directory)?;
            if skip_source_entry(mode, Path::new(&child), is_directory) {
                continue;
            }
            paths.insert(&child, is_directory)?;
            if is_directory {
                pending.push(child);
            } else {
                let stamp = identity(&file, &item.path())?;
                on_file(stamp.size);
                entries.insert(
                    child,
                    SourceEntry {
                        directory: false,
                        stamp,
                    },
                );
            }
        }
    }
    Ok(entries)
}

fn read_archive(path: &Path) -> Result<(ZipArchive<File>, Vec<File>)> {
    let name = path.file_name().ok_or("备份文件缺少文件名")?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let (parent, guards) = hold_directories(parent)?;
    let file = open_checked(&parent.join(name), false)?;
    Ok((open_zip(file)?, guards))
}

fn open_zip<R: Read + Seek>(reader: R) -> Result<ZipArchive<R>> {
    let mut archive = ZipArchive::new(reader).map_err(zip_error)?;
    if archive.offset() != 0
        || archive.has_duplicate_names()
        || archive.has_overlapping_entries().map_err(zip_error)?
    {
        return Err("ZIP 文件含有重复、重叠或异常的归档条目".into());
    }
    archive.validate_header_consistency().map_err(zip_error)?;
    Ok(archive)
}

fn read_manifest<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    password: Option<&str>,
    check: &mut Check<'_>,
) -> Result<Manifest> {
    let index = archive
        .index_for_name(MANIFEST)
        .ok_or("ZIP 缺少 MultiChrome 备份清单")?;
    let encrypted = archive
        .get_aes_verification_key_and_salt(index)
        .map_err(zip_error)?
        .is_some();
    let password = if encrypted {
        Some(
            password
                .filter(|value| !value.is_empty())
                .ok_or("此备份需要密码")?,
        )
    } else {
        None
    };
    let manifest_size = archive.by_index_data(index).map_err(zip_error)?.size();
    validate_zip_entry(archive, MANIFEST, manifest_size, encrypted)?;
    let (bytes, _) = read_document(archive, MANIFEST, manifest_size, password, check)?;
    #[derive(Deserialize)]
    struct Version {
        version: u32,
    }
    let version: Version = serde_json::from_slice(&bytes).map_err(json_error)?;
    if version.version != VERSION {
        return Err(format!("备份格式版本 {} 不受支持", version.version));
    }
    let mut manifest: Manifest = serde_json::from_slice(&bytes).map_err(json_error)?;
    let has_environments = !manifest.environments.is_empty();
    if manifest.created_at == 0
        || manifest.encrypted != encrypted
        || matches!(manifest.kind, BackupKind::Full | BackupKind::Compact) != has_environments
        || has_environments && !encrypted
        || !valid_sha256(&manifest.config_sha256)
    {
        return Err("备份清单的类型、加密方式或必要字段不一致".into());
    }
    validate_zip_entry(archive, CONFIG, manifest.config_size, encrypted)?;
    let (bytes, digest) = read_document(archive, CONFIG, manifest.config_size, password, check)?;
    if digest != manifest.config_sha256 {
        return Err("管理配置的 SHA-256 校验失败".into());
    }
    manifest.config = serde_json::from_slice(&bytes).map_err(json_error)?;
    if !manifest.config.is_object() {
        return Err("管理配置必须是 JSON 对象".into());
    }

    let mut seen = HashSet::new();
    let mut entries = 2usize;
    for (index, environment) in manifest.environments.iter().enumerate() {
        check()?;
        validate_id(&environment.id)?;
        if !seen.insert(&environment.id) {
            return Err(format!("备份包含重复的环境 ID：{}", environment.id));
        }
        environment_paths(environment)?;
        let mut bytes = 0;
        for (file_index, file) in environment.files.iter().enumerate() {
            check()?;
            if !valid_sha256(&file.sha256) {
                return Err(path_error(Path::new(&file.path), "无效的 SHA-256"));
            }
            let name = payload_name(index, file_index);
            validate_zip_entry(archive, &name, file.size, encrypted)?;
            bytes = add_bytes(bytes, file.size)?;
        }
        entries += environment.files.len();
        if bytes != environment.total_bytes {
            return Err(format!("备份中的环境 {} 大小不一致", environment.id));
        }
    }
    if archive.len() != entries {
        return Err("ZIP 包含清单之外的条目".into());
    }
    Ok(manifest)
}

fn environment_paths(environment: &Environment) -> Result<Paths> {
    let mut paths = Paths::default();
    for directory in &environment.directories {
        paths.insert(directory, true)?;
    }
    for file in &environment.files {
        paths.insert(&file.path, false)?;
    }
    Ok(paths)
}

fn validate_zip_entry<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    size: u64,
    encrypted: bool,
) -> Result<()> {
    let index = archive
        .index_for_name(name)
        .ok_or_else(|| format!("ZIP 缺少归档条目 {name}"))?;
    let entry = archive.by_index_data(index).map_err(zip_error)?;
    if !entry.is_file()
        || entry.is_symlink()
        || entry.size() != size
        || !matches!(
            entry.compression(),
            CompressionMethod::Stored | CompressionMethod::Deflated
        )
        || entry.name_raw() != name.as_bytes()
        || entry.encrypted() != encrypted
        || entry
            .unix_mode()
            .is_some_and(|mode| !matches!(mode & 0o170000, 0 | 0o100000))
    {
        return Err(format!("ZIP 条目 {name} 的文件类型、大小或加密标记异常"));
    }
    let aes = archive
        .get_aes_verification_key_and_salt(index)
        .map_err(zip_error)?;
    if encrypted && !aes.is_some_and(|info| info.aes_mode == AesMode::Aes256) {
        return Err(format!("ZIP 条目 {name} 未使用 ZIP AES-256"));
    }
    Ok(())
}

fn verify_payloads<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    manifest: &Manifest,
    password: Option<&str>,
    check: &mut Check<'_>,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let mut bytes = 0u64;
    let mut files = 0u64;
    for (index, environment) in manifest.environments.iter().enumerate() {
        for (file_index, file) in environment.files.iter().enumerate() {
            let name = payload_name(index, file_index);
            verify_file(
                archive,
                password,
                &name,
                file,
                &mut io::sink(),
                check,
                &mut |chunk| {
                    bytes = bytes.saturating_add(chunk);
                    progress(bytes, files);
                },
            )?;
            files += 1;
            progress(bytes, files);
        }
    }
    Ok(())
}

fn verify_file<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    password: Option<&str>,
    name: &str,
    file: &BackupFile,
    target: &mut impl Write,
    check: &mut Check<'_>,
    on_chunk: &mut dyn FnMut(u64),
) -> Result<()> {
    let mut entry = read_entry(archive, name, password)?;
    let hash = copy_hash(&mut entry, target, file.size, check, on_chunk)
        .map_err(|error| path_error(Path::new(&file.path), error))?;
    if hash != file.sha256 {
        return Err(path_error(Path::new(&file.path), "SHA-256 校验失败"));
    }
    Ok(())
}

fn read_entry<'a, R: Read + Seek>(
    archive: &'a mut ZipArchive<R>,
    name: &str,
    password: Option<&str>,
) -> Result<ZipFile<'a, R>> {
    match password {
        Some(password) => archive.by_name_decrypt(name, password.as_bytes()),
        None => archive.by_name(name),
    }
    .map_err(zip_error)
}

fn read_document<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    size: u64,
    password: Option<&str>,
    check: &mut Check<'_>,
) -> Result<(Vec<u8>, String)> {
    if size > MAX_METADATA_BYTES || size == 0 {
        return Err(format!("ZIP 内的 {name} 大小不合法"));
    }
    let mut data = Vec::new();
    let mut source = read_entry(archive, name, password)?;
    let digest = copy_hash(&mut source, &mut data, size, check, &mut |_| {})?;
    Ok((data, digest))
}

fn copy_hash(
    source: &mut impl Read,
    target: &mut impl Write,
    expected: u64,
    check: &mut Check<'_>,
    on_chunk: &mut dyn FnMut(u64),
) -> Result<String> {
    let mut buf = [0u8; COPY_BUFFER];
    let mut size = 0u64;
    let mut digest = Sha256::new();
    loop {
        check()?;
        let count = source.read(&mut buf).map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        size = add_bytes(size, count as u64)?;
        if size > expected {
            return Err("实际大小超过清单或源目录记录的大小".into());
        }
        target
            .write_all(&buf[..count])
            .map_err(|error| error.to_string())?;
        digest.update(&buf[..count]);
        on_chunk(count as u64);
    }
    if size != expected {
        return Err(format!(
            "数据大小校验失败，预计 {expected} 字节，实际 {size} 字节"
        ));
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn write_json<W: Write + Seek>(
    writer: &mut ZipWriter<W>,
    name: &str,
    bytes: &[u8],
    password: Option<&str>,
    check: &mut Check<'_>,
) -> Result<()> {
    writer
        .start_file(name, entry_options(password, CompressionMethod::Stored))
        .map_err(zip_error)?;
    for chunk in bytes.chunks(COPY_BUFFER) {
        check()?;
        writer.write_all(chunk).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn entry_options(
    password: Option<&str>,
    compression: CompressionMethod,
) -> FileOptions<'_, 'static, ()> {
    let options = SimpleFileOptions::default()
        .compression_method(compression)
        .unix_permissions(0o600);
    match password {
        Some(password) => options.with_aes_encryption(AesMode::Aes256, password),
        None => options,
    }
}

fn json_bytes(value: &impl Serialize) -> Result<Vec<u8>> {
    let data = serde_json::to_vec(value).map_err(json_error)?;
    if data.len() as u64 > MAX_METADATA_BYTES {
        return Err("MultiChrome 备份清单或管理配置过大".into());
    }
    Ok(data)
}

fn payload_name(environment: usize, file: usize) -> String {
    format!("data/{environment}/{file}")
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|ch| ch.is_ascii_digit() || (b'a'..=b'f').contains(&ch))
}

fn validate_id(id: &str) -> Result<()> {
    if id.trim().is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
        return Err("备份清单中有无效的环境 ID".into());
    }
    Ok(())
}

fn add_bytes(left: u64, right: u64) -> Result<u64> {
    left.checked_add(right)
        .ok_or_else(|| "备份总字节数超出 ZIP64 范围".into())
}

fn json_error(error: serde_json::Error) -> String {
    format!("MultiChrome 备份文档解析失败：{error}")
}

fn zip_error(error: zip::result::ZipError) -> String {
    if matches!(error, zip::result::ZipError::InvalidPassword) {
        return "ZIP 密码错误或文件已经损坏".into();
    }
    format!("ZIP 归档读写或校验失败：{error}")
}
