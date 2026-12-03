use super::{err, root_key};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRecord {
    pub id: String,
    pub user_data_dir: String,
    pub profile_directory: String,
    pub group_id: Option<String>,
    #[serde(default)]
    pub archived: bool,
    pub last_opened_at: Option<u64>,
    pub sort_order: Option<i64>,
}

impl AccountRecord {
    pub fn validate(&self) -> Result<(), String> {
        if !Path::new(&self.user_data_dir).is_absolute()
            || self.user_data_dir.chars().any(char::is_control)
        {
            return Err("Chrome 账号需要有效的绝对数据根目录".into());
        }
        let profile = &self.profile_directory;
        if profile.is_empty()
            || profile.ends_with([' ', '.'])
            || profile
                .chars()
                .any(|ch| ch.is_control() || r#"\/:*?"<>|"#.contains(ch))
        {
            return Err("Chrome 账号的 Profile 必须是数据根目录下的一个子目录名称".into());
        }
        if self
            .last_opened_at
            .is_some_and(|time| i64::try_from(time).is_err())
        {
            return Err("Chrome 账号的最近打开时间超出范围".into());
        }
        Ok(())
    }
}

pub fn account_id(root: &Path, profile: &str) -> String {
    let path = root.to_string_lossy().replace('/', "\\").to_lowercase();
    let path = if let Some(unc) = path.strip_prefix(r"\\?\unc\") {
        format!(r"\\{unc}")
    } else if let Some(disk) = path
        .strip_prefix(r"\\?\")
        .filter(|path| path.as_bytes().get(1) == Some(&b':'))
    {
        disk.to_owned()
    } else {
        path
    };

    // Portable metadata can refer to roots that do not exist on this machine.
    let mut normalized = PathBuf::new();
    for part in Path::new(&path).components() {
        if part == Component::ParentDir {
            if matches!(
                normalized.components().next_back(),
                Some(Component::Normal(_))
            ) {
                normalized.pop();
            }
        } else {
            normalized.push(part.as_os_str());
        }
    }
    let mut hash = Sha256::new();
    hash.update(root_key(&normalized.to_string_lossy()));
    hash.update([0]);
    hash.update(profile.to_lowercase());
    format!("{:x}", hash.finalize())
}

pub(super) fn read_accounts(conn: &Connection) -> Result<Vec<AccountRecord>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, user_data_dir, profile_directory, group_id, archived, last_opened_at, sort_order
             FROM accounts ORDER BY id",
        )
        .map_err(err)?;
    let rows = stmt
        .query_map([], |row| {
            let last_opened_at = row
                .get::<_, Option<i64>>(5)?
                .map(|time| {
                    u64::try_from(time)
                        .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(5, time))
                })
                .transpose()?;
            Ok(AccountRecord {
                id: row.get(0)?,
                user_data_dir: row.get(1)?,
                profile_directory: row.get(2)?,
                group_id: row.get(3)?,
                archived: row.get(4)?,
                last_opened_at,
                sort_order: row.get(6)?,
            })
        })
        .map_err(err)?;
    rows.collect::<Result<_, _>>().map_err(err)
}

pub(super) fn put_account(
    conn: &Connection,
    record: &AccountRecord,
    preserve_archived: bool,
) -> Result<(), String> {
    record.validate()?;
    super::validate_group(conn, record.group_id.as_deref())?;
    let id = account_id(Path::new(&record.user_data_dir), &record.profile_directory);
    conn.execute(
        "INSERT INTO accounts (id, user_data_dir, profile_directory, group_id, archived, last_opened_at, sort_order)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET
             user_data_dir = excluded.user_data_dir,
             profile_directory = excluded.profile_directory,
             group_id = excluded.group_id,
             archived = excluded.archived OR (?8 AND accounts.archived),
             last_opened_at = excluded.last_opened_at,
             sort_order = excluded.sort_order",
        params![
            id,
            record.user_data_dir,
            record.profile_directory,
            record.group_id,
            record.archived,
            record.last_opened_at.map(|time| time as i64),
            record.sort_order,
            preserve_archived
        ],
    )
    .map_err(err)?;
    Ok(())
}
