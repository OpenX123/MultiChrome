use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

mod accounts;
#[cfg(test)]
mod tests;

pub use accounts::{AccountRecord, account_id};
use accounts::{put_account, read_accounts};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Environment {
    pub id: String,
    pub name: String,
    pub chrome_exe_path: String,
    pub user_data_dir: String,
    pub launch_profile_dir: Option<String>,
    pub group_id: Option<String>,
    pub manual_account_label: Option<String>,
    pub last_used_at: Option<u64>,
    pub binding_required: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub theme: String,
    pub concurrency: usize,
    pub restore_on_start: bool,
    pub default_rows: u32,
    pub default_columns: u32,
    pub minimize_to_tray: bool,
    pub enhanced_management: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            concurrency: 2,
            restore_on_start: false,
            default_rows: 2,
            default_columns: 2,
            minimize_to_tray: false,
            enhanced_management: false,
        }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.theme.as_str(), "system" | "light" | "dark")
            || !(1..=8).contains(&self.concurrency)
            || !(1..=12).contains(&self.default_rows)
            || !(1..=12).contains(&self.default_columns)
        {
            return Err("主题、启动并发数或窗口布局设置无效".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub id: String,
    pub name: String,
    pub created_at: u64,
    pub kind: String,
    pub layouts: BTreeMap<String, Value>,
    #[serde(default)]
    pub pages: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Config {
    pub environments: Vec<Environment>,
    pub groups: Vec<Group>,
    pub settings: Settings,
    pub snapshots: Vec<Snapshot>,
    #[serde(default)]
    pub accounts: Vec<AccountRecord>,
}

impl Config {
    pub fn exportable(mut self) -> Self {
        for snapshot in &mut self.snapshots {
            snapshot.pages.clear();
            for layout in snapshot.layouts.values_mut() {
                if let Some(windows) = layout.as_array_mut() {
                    for window in windows {
                        if let Some(fields) = window.as_object_mut() {
                            if let Some(title) = fields
                                .get("title")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|title| !title.is_empty())
                            {
                                let digest = format!("{:x}", Sha256::digest(title.as_bytes()));
                                fields.insert("titleDigest".into(), Value::String(digest));
                            }
                            fields.insert("handle".into(), Value::String(String::new()));
                            fields.insert("title".into(), Value::String(String::new()));
                        }
                    }
                }
            }
        }
        self
    }
}

pub struct Store(Connection);

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn encode<T: Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(err)
}

fn decode<T: DeserializeOwned>(value: &str) -> Result<T, String> {
    serde_json::from_str(value).map_err(err)
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn root_key(path: &str) -> String {
    path.trim_end_matches(['/', '\\'])
        .replace('/', "\\")
        .to_lowercase()
}

fn read_rows<T: DeserializeOwned>(conn: &Connection, sql: &str) -> Result<Vec<T>, String> {
    let mut stmt = conn.prepare(sql).map_err(err)?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(err)?;
    rows.map(|row| decode(&row.map_err(err)?)).collect()
}

fn read_setting<T: DeserializeOwned>(conn: &Connection, key: &str) -> Result<Option<T>, String> {
    let payload: Option<String> = conn
        .query_row(
            "SELECT value_json FROM settings WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()
        .map_err(err)?;
    payload.map(|data| decode(&data)).transpose()
}

fn write_setting<T: Serialize>(conn: &Connection, key: &str, value: &T) -> Result<(), String> {
    conn.execute("INSERT INTO settings VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
        params![key, encode(value)?]).map_err(err)?;
    Ok(())
}

fn validate_group(conn: &Connection, group_id: Option<&str>) -> Result<(), String> {
    if let Some(group_id) = group_id {
        let found = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM groups WHERE id = ?1)",
                [group_id],
                |r| r.get::<_, bool>(0),
            )
            .map_err(err)?;
        if !found {
            return Err("指定分组不存在".into());
        }
    }
    Ok(())
}

fn put_environment(conn: &Connection, value: &Environment) -> Result<(), String> {
    if value.id.is_empty()
        || value.name.trim().is_empty()
        || !Path::new(&value.user_data_dir).is_absolute()
    {
        return Err("环境需要有效的名称、ID 和数据根目录".into());
    }
    validate_group(conn, value.group_id.as_deref())?;
    let key = root_key(&value.user_data_dir);
    let conflict = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM environments WHERE root_key = ?1 AND id <> ?2)",
            params![key, value.id],
            |row| row.get::<_, bool>(0),
        )
        .map_err(err)?;
    if conflict {
        return Err("该 Chrome 数据目录已登记".into());
    }
    conn.execute("INSERT INTO environments VALUES (?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET root_key = excluded.root_key, payload = excluded.payload",
        params![value.id, key, encode(value)?]).map_err(err)?;
    Ok(())
}

fn put_group(conn: &Connection, value: &Group) -> Result<(), String> {
    if value.id.is_empty()
        || value.name.trim().is_empty()
        || value.color.len() != 7
        || !value.color.starts_with('#')
        || !value.color[1..].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("分组需要名称和有效的颜色".into());
    }
    conn.execute("INSERT INTO groups VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET payload = excluded.payload",
        params![value.id, encode(value)?]).map_err(err)?;
    Ok(())
}

fn put_snapshot(conn: &Connection, value: &Snapshot) -> Result<(), String> {
    let timestamp = i64::try_from(value.created_at).map_err(|_| "快照时间超出范围")?;
    conn.execute("INSERT INTO workspace_snapshots VALUES (?1, ?2, ?3, ?4) ON CONFLICT(id) DO UPDATE SET kind = excluded.kind, created_at = excluded.created_at, payload = excluded.payload",
        params![value.id, value.kind, timestamp, encode(value)?]).map_err(err)?;
    conn.execute(
        "DELETE FROM workspace_snapshots WHERE kind = 'auto' AND id NOT IN
        (SELECT id FROM workspace_snapshots WHERE kind = 'auto' ORDER BY created_at DESC LIMIT 20)",
        [],
    )
    .map_err(err)?;
    Ok(())
}

fn read_config(conn: &Connection) -> Result<Config, String> {
    Ok(Config {
        environments: read_rows(conn, "SELECT payload FROM environments ORDER BY rowid")?,
        groups: read_rows(conn, "SELECT payload FROM groups ORDER BY rowid")?,
        snapshots: read_rows(
            conn,
            "SELECT payload FROM workspace_snapshots ORDER BY created_at DESC",
        )?,
        settings: read_setting(conn, "preferences")?.unwrap_or_default(),
        accounts: read_accounts(conn)?,
    })
}

fn apply_config(conn: &Connection, config: &Config) -> Result<(), String> {
    config.settings.validate()?;
    for group in &config.groups {
        put_group(conn, group)?;
    }
    for environment in &config.environments {
        put_environment(conn, environment)?;
    }
    for account in &config.accounts {
        put_account(conn, account, true)?;
    }
    for snapshot in &config.snapshots {
        put_snapshot(conn, snapshot)?;
    }
    write_setting(conn, "preferences", &config.settings)
}

impl Store {
    #[cfg(feature = "native-ui")]
    pub(crate) fn backup_for_update(&self, directory: &Path) -> Result<std::path::PathBuf, String> {
        std::fs::create_dir_all(directory).map_err(err)?;
        let snapshot = tempfile::Builder::new()
            .prefix("before-update-")
            .suffix(".sqlite3")
            .tempfile_in(directory)
            .map_err(err)?
            .into_temp_path();
        let path = snapshot.to_str().ok_or("数据库备份路径无法表示为 UTF-8")?;
        self.0.execute("VACUUM INTO ?1", [path]).map_err(err)?;
        {
            let database = Connection::open_with_flags(&snapshot, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(err)?;
            let result: String = database.query_row("PRAGMA integrity_check", [], |row| row.get(0)).map_err(err)?;
            if result != "ok" {
                return Err(result);
            }
        }
        std::fs::File::options().write(true).open(&snapshot).and_then(|file| file.sync_all()).map_err(err)?;
        snapshot.keep().map_err(err)
    }

    pub fn at(path: impl AsRef<Path>) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(err)?;
        conn.execute_batch("
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;
            BEGIN;
            CREATE TABLE IF NOT EXISTS environments (
                id TEXT PRIMARY KEY NOT NULL, root_key TEXT UNIQUE NOT NULL, payload TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS groups (id TEXT PRIMARY KEY NOT NULL, payload TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS accounts (
                id TEXT PRIMARY KEY NOT NULL,
                user_data_dir TEXT NOT NULL,
                profile_directory TEXT NOT NULL,
                group_id TEXT REFERENCES groups(id) ON DELETE SET NULL,
                archived INTEGER NOT NULL CHECK (archived IN (0, 1)),
                last_opened_at INTEGER CHECK (last_opened_at >= 0),
                sort_order INTEGER
            );
            CREATE TABLE IF NOT EXISTS workspace_snapshots (
                id TEXT PRIMARY KEY NOT NULL, kind TEXT NOT NULL, created_at INTEGER NOT NULL, payload TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS operation_logs (
                id INTEGER PRIMARY KEY, created_at INTEGER NOT NULL, label TEXT NOT NULL, state TEXT NOT NULL,
                completed INTEGER NOT NULL, total INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY NOT NULL, value_json TEXT NOT NULL);
            PRAGMA user_version = 2;
            COMMIT;
        ").map_err(err)?;
        Ok(Self(conn))
    }

    #[cfg(feature = "account-preview")]
    pub(crate) fn account_preview_snapshot(path: &Path) -> Result<Self, String> {
        let mut preview = Self::at(":memory:")?;
        if !path.try_exists().map_err(err)? {
            return Ok(preview);
        }

        let mut source =
            Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(err)?;
        let source = source.transaction().map_err(err)?;
        let has_accounts = source
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'accounts')",
                [],
                |row| row.get::<_, bool>(0),
            )
            .map_err(err)?;
        let config = Config {
            environments: read_rows(&source, "SELECT payload FROM environments ORDER BY rowid")?,
            groups: read_rows(&source, "SELECT payload FROM groups ORDER BY rowid")?,
            settings: read_setting(&source, "preferences")?.unwrap_or_default(),
            accounts: if has_accounts {
                read_accounts(&source)?
            } else {
                Vec::new()
            },
            ..Config::default()
        };
        source.commit().map_err(err)?;

        let target = preview.0.transaction().map_err(err)?;
        apply_config(&target, &config)?;
        target.commit().map_err(err)?;
        Ok(preview)
    }

    #[cfg(feature = "native-ui")]
    pub(crate) fn compact_mode(&self) -> Result<bool, String> {
        Ok(read_setting(&self.0, "gpuiCompact")?.unwrap_or(false))
    }

    #[cfg(feature = "native-ui")]
    pub(crate) fn save_compact_mode(&self, compact: bool) -> Result<(), String> {
        write_setting(&self.0, "gpuiCompact", &compact)
    }

    #[cfg(feature = "native-ui")]
    pub(crate) fn account_sort_mode(&self) -> Result<String, String> {
        Ok(read_setting(&self.0, "gpuiAccountSort")?.unwrap_or_else(|| "name".into()))
    }

    #[cfg(feature = "native-ui")]
    pub(crate) fn save_account_sort_mode(&self, mode: &str) -> Result<(), String> {
        let known = match mode.split_once(':') {
            Some((field, "asc" | "desc")) => matches!(field,
                "name" | "email" | "domain" | "group" | "profile" | "environment" | "status" | "recent"),
            _ => matches!(mode, "name" | "domain" | "recent" | "manual"),
        };
        if !known {
            return Err("未知的账号排序方式".into());
        }
        write_setting(&self.0, "gpuiAccountSort", &mode)
    }

    #[cfg(feature = "native-ui")]
    pub(crate) fn account_view(&self) -> Result<Option<Value>, String> {
        read_setting(&self.0, "gpuiAccountView")
    }

    #[cfg(feature = "native-ui")]
    pub(crate) fn save_account_view(&self, view: &Value) -> Result<(), String> {
        write_setting(&self.0, "gpuiAccountView", view)
    }

    pub fn config(&mut self) -> Result<Config, String> {
        let transaction = self.0.transaction().map_err(err)?;
        let data = read_config(&transaction)?;
        transaction.commit().map_err(err)?;
        Ok(data)
    }

    pub fn put_environment(&mut self, value: &Environment) -> Result<(), String> {
        put_environment(&self.0, value)
    }

    pub fn account_records(&self) -> Result<Vec<AccountRecord>, String> {
        read_accounts(&self.0)
    }

    pub fn put_accounts(&mut self, records: &[AccountRecord]) -> Result<(), String> {
        let tx = self.0.transaction().map_err(err)?;
        for record in records {
            put_account(&tx, record, false)?;
        }
        tx.commit().map_err(err)
    }

    pub fn remove_environments(&mut self, ids: &[String]) -> Result<(), String> {
        let tx = self.0.transaction().map_err(err)?;
        for id in ids {
            tx.execute("DELETE FROM environments WHERE id = ?1", [id])
                .map_err(err)?;
        }
        tx.commit().map_err(err)
    }

    pub fn put_group(&mut self, value: &Group) -> Result<(), String> {
        put_group(&self.0, value)
    }

    pub fn remove_group(&mut self, id: &str) -> Result<(), String> {
        let tx = self.0.transaction().map_err(err)?;
        let environments: Vec<Environment> = read_rows(&tx, "SELECT payload FROM environments")?;
        for mut environment in environments
            .into_iter()
            .filter(|env| env.group_id.as_deref() == Some(id))
        {
            environment.group_id = None;
            put_environment(&tx, &environment)?;
        }
        tx.execute("DELETE FROM groups WHERE id = ?1", [id])
            .map_err(err)?;
        tx.commit().map_err(err)
    }

    pub fn move_environments(
        &mut self,
        ids: &[String],
        group_id: Option<String>,
    ) -> Result<(), String> {
        let tx = self.0.transaction().map_err(err)?;
        for id in ids {
            let payload: String = tx
                .query_row(
                    "SELECT payload FROM environments WHERE id = ?1",
                    [id],
                    |r| r.get(0),
                )
                .map_err(err)?;
            let mut environment: Environment = decode(&payload)?;
            environment.group_id = group_id.clone();
            put_environment(&tx, &environment)?;
        }
        tx.commit().map_err(err)
    }

    pub fn settings(&self) -> Result<Settings, String> {
        Ok(read_setting(&self.0, "preferences")?.unwrap_or_default())
    }

    pub fn put_settings(&mut self, settings: &Settings) -> Result<(), String> {
        settings.validate()?;
        write_setting(&self.0, "preferences", settings)
    }

    pub fn put_snapshot(&mut self, snapshot: &Snapshot) -> Result<(), String> {
        let tx = self.0.transaction().map_err(err)?;
        put_snapshot(&tx, snapshot)?;
        tx.commit().map_err(err)
    }

    pub fn import_config(&mut self, config: &Config) -> Result<(), String> {
        self.commit_config(config, false)
    }

    pub fn validate_import(&mut self, config: &Config) -> Result<(), String> {
        let tx = self.0.transaction().map_err(err)?;
        apply_config(&tx, config)?;
        tx.rollback().map_err(err)
    }

    pub fn commit_config(&mut self, config: &Config, finish_restore: bool) -> Result<(), String> {
        let tx = self.0.transaction().map_err(err)?;
        write_setting(&tx, "before_import", &read_config(&tx)?)?;
        apply_config(&tx, config)?;
        if finish_restore {
            tx.execute("DELETE FROM settings WHERE key = 'pending_restore'", [])
                .map_err(err)?;
        }
        tx.commit().map_err(err)
    }

    pub fn rollback_config(&mut self) -> Result<(), String> {
        let tx = self.0.transaction().map_err(err)?;
        let mut prior: Config =
            read_setting(&tx, "before_import")?.ok_or("没有可回退的导入记录")?;
        let mut archived: BTreeMap<_, _> = read_accounts(&tx)?
            .into_iter()
            .filter(|record| record.archived)
            .map(|record| (record.id.clone(), record))
            .collect();
        for record in &mut prior.accounts {
            if archived.remove(&record.id).is_some() {
                record.archived = true;
            }
        }
        for mut record in archived.into_values() {
            if record
                .group_id
                .as_ref()
                .is_some_and(|id| prior.groups.iter().all(|group| &group.id != id))
            {
                record.group_id = None;
            }
            prior.accounts.push(record);
        }
        tx.execute_batch(
            "DELETE FROM environments; DELETE FROM accounts; DELETE FROM groups; DELETE FROM workspace_snapshots;",
        )
        .map_err(err)?;
        apply_config(&tx, &prior)?;
        tx.execute("DELETE FROM settings WHERE key = 'before_import'", [])
            .map_err(err)?;
        tx.commit().map_err(err)
    }

    pub fn pending_restore(&self) -> Result<Option<Value>, String> {
        read_setting(&self.0, "pending_restore")
    }

    pub fn set_pending_restore(&mut self, record: Option<&Value>) -> Result<(), String> {
        if let Some(record) = record {
            return write_setting(&self.0, "pending_restore", record);
        }
        self.0
            .execute("DELETE FROM settings WHERE key = 'pending_restore'", [])
            .map_err(err)?;
        Ok(())
    }

    pub fn log_job(
        &mut self,
        label: &str,
        state: &str,
        completed: usize,
        total: usize,
    ) -> Result<(), String> {
        self.0.execute("INSERT INTO operation_logs (created_at,label,state,completed,total) VALUES (?1,?2,?3,?4,?5)",
            params![now() as i64, label, state, completed as i64, total as i64]).map_err(err)?;
        self.0
            .execute(
                "DELETE FROM operation_logs WHERE id < (SELECT max(id) - 500 FROM operation_logs)",
                [],
            )
            .map_err(err)?;
        Ok(())
    }
}

#[cfg(all(test, feature = "account-preview"))]
mod account_preview_tests {
    use super::*;

    #[test]
    fn account_preview_reads_committed_wal_without_writing_source() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("test.sqlite3");
        let profile_root = directory.path().join("profiles");
        let mut source = Store::at(&path).unwrap();
        source
            .put_group(&Group {
                id: "work".into(),
                name: "工作".into(),
                color: "#64748b".into(),
            })
            .unwrap();
        let record = AccountRecord {
            id: account_id(&profile_root, "Profile 1"),
            user_data_dir: profile_root.to_string_lossy().into_owned(),
            profile_directory: "Profile 1".into(),
            group_id: Some("work".into()),
            archived: false,
            last_opened_at: None,
            sort_order: None,
        };
        source.put_accounts(&[record]).unwrap();
        let wal = directory.path().join("test.sqlite3-wal");
        assert!(wal.is_file());
        let original = std::fs::read(&path).unwrap();
        let original_wal = std::fs::read(&wal).unwrap();

        let mut preview = Store::account_preview_snapshot(&path).unwrap();
        let config = preview.config().unwrap();
        assert_eq!(config.groups[0].name, "工作");
        assert_eq!(config.accounts[0].group_id.as_deref(), Some("work"));
        let mut account = config.accounts.into_iter().next().unwrap();
        account.last_opened_at = Some(1234);
        preview.put_accounts(&[account]).unwrap();
        assert_eq!(
            preview.account_records().unwrap()[0].last_opened_at,
            Some(1234)
        );
        assert_eq!(source.account_records().unwrap()[0].last_opened_at, None);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(std::fs::read(wal).unwrap(), original_wal);
    }

    #[test]
    fn account_preview_does_not_create_a_missing_source() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("missing.sqlite3");
        let preview = Store::account_preview_snapshot(&path).unwrap();
        assert!(preview.account_records().unwrap().is_empty());
        assert!(!path.exists());
    }
}
