use super::*;

fn environment(id: &str, path: &str) -> Environment {
    Environment {
        id: id.into(),
        name: id.into(),
        chrome_exe_path: r"C:\Chrome\chrome.exe".into(),
        user_data_dir: path.into(),
        ..Environment::default()
    }
}

#[test]
fn duplicate_roots_are_rejected_without_overwriting_existing_data() {
    let mut db = Store::at(":memory:").unwrap();
    db.put_environment(&environment("first", r"C:\Chrome\Work"))
        .unwrap();
    assert!(
        db.put_environment(&environment("second", r"c:\chrome\work"))
            .is_err()
    );
    let data = db.config().unwrap();
    assert_eq!(data.environments.len(), 1);
    assert_eq!(data.environments[0].id, "first");
}

#[test]
fn imported_configuration_can_be_rolled_back() {
    let mut db = Store::at(":memory:").unwrap();
    db.put_environment(&environment("original", r"C:\Chrome\Original"))
        .unwrap();
    let mut config = db.config().unwrap();
    config
        .environments
        .push(environment("added", r"C:\Chrome\Added"));
    config.settings.theme = "dark".into();
    db.import_config(&config).unwrap();
    assert_eq!(db.config().unwrap().environments.len(), 2);
    db.rollback_config().unwrap();
    let restored = db.config().unwrap();
    assert_eq!(restored.settings.theme, "system");
    assert_eq!(restored.environments[0].id, "original");
    assert_eq!(restored.environments.len(), 1);
}

#[test]
fn import_preflight_does_not_commit() {
    let mut db = Store::at(":memory:").unwrap();
    db.put_environment(&environment("original", r"C:\Chrome\Original"))
        .unwrap();
    let mut proposal = db.config().unwrap();
    proposal
        .environments
        .push(environment("new", r"C:\Chrome\New"));
    db.validate_import(&proposal).unwrap();
    assert_eq!(db.config().unwrap().environments.len(), 1);
    assert!(db.rollback_config().is_err());
}

#[test]
fn export_removes_sensitive_window_fields_and_keeps_the_layout() {
    use serde_json::json;
    let snapshot = Snapshot {
        id: "example".into(),
        name: "workspace".into(),
        created_at: 5,
        kind: "manual".into(),
        layouts: BTreeMap::from([(
            "work".into(),
            json!([
                {"title":"Private page", "handle":"1234", "normalBounds":{"x":20}}
            ]),
        )]),
        pages: BTreeMap::from([(
            "work".into(),
            vec!["https://example.invalid/private".into()],
        )]),
    };
    let config = Config {
        snapshots: vec![snapshot],
        ..Config::default()
    }
    .exportable();
    let snapshot = &config.snapshots[0];
    assert!(snapshot.pages.is_empty());
    let window = &snapshot.layouts["work"][0];
    assert_eq!(window["title"], "");
    assert_eq!(window["handle"], "");
    assert_eq!(window["normalBounds"]["x"], 20);
    assert_eq!(window["titleDigest"].as_str().unwrap().len(), 64);
}

fn account(root: &str, profile: &str, archived: bool) -> Value {
    serde_json::json!({
        "id": format!("{root}/{profile}"),
        "userDataDir": root,
        "profileDirectory": profile,
        "groupId": "work",
        "archived": archived,
        "lastOpenedAt": 1_800_000_000_000u64,
        "sortOrder": 4
    })
}

fn account_config(accounts: Vec<Value>) -> Config {
    serde_json::from_value(serde_json::json!({
        "environments": [],
        "groups": [{"id":"work", "name":"Work", "color":"#2255ff"}],
        "settings": {},
        "snapshots": [],
        "accounts": accounts
    }))
    .unwrap()
}

fn exported_accounts(db: &mut Store) -> Vec<Value> {
    let mut exported = serde_json::to_value(db.config().unwrap().exportable()).unwrap();
    serde_json::from_value(exported["accounts"].take()).unwrap_or_default()
}

#[test]
fn account_export_keeps_metadata_for_each_profile_in_one_chrome_root() {
    let mut db = Store::at(":memory:").unwrap();
    db.import_config(&account_config(vec![
        account(r"C:\Chrome\Work", "Default", false),
        account(r"C:\Chrome\Work", "Profile 1", true),
    ]))
    .unwrap();
    let exported = exported_accounts(&mut db);
    assert_eq!(exported.len(), 2);
    let profile = exported
        .iter()
        .find(|item| item["profileDirectory"] == "Profile 1")
        .unwrap();
    assert_eq!(profile["groupId"], "work");
    assert_eq!(profile["archived"], true);
    assert_eq!(profile["lastOpenedAt"], 1_800_000_000_000u64);
    assert_eq!(profile["sortOrder"], 4);
}

#[test]
fn active_import_of_windows_path_alias_preserves_local_archive() {
    let mut db = Store::at(":memory:").unwrap();
    db.import_config(&account_config(vec![account(
        r"C:\Chrome\Work",
        "Default",
        true,
    )]))
    .unwrap();
    let mut incoming = account(r"\\?\c:\chrome\work\", "DEFAULT", false);
    incoming["sortOrder"] = serde_json::json!(7);
    db.import_config(&account_config(vec![incoming])).unwrap();
    let exported = exported_accounts(&mut db);
    assert_eq!(exported.len(), 1);
    assert_eq!(exported[0]["archived"], true);
    assert_eq!(exported[0]["sortOrder"], 7);
}

#[test]
fn deleting_group_detaches_archived_account() {
    let mut db = Store::at(":memory:").unwrap();
    db.import_config(&account_config(vec![account(
        r"C:\Chrome\Work",
        "Default",
        true,
    )]))
    .unwrap();
    db.remove_group("work").unwrap();
    let exported = exported_accounts(&mut db);
    assert_eq!(exported.len(), 1);
    assert_eq!(exported[0]["groupId"], Value::Null);
    assert_eq!(exported[0]["archived"], true);
}

#[test]
fn rollback_restores_account_metadata_and_keeps_archived_profiles_hidden() {
    let mut db = Store::at(":memory:").unwrap();
    db.import_config(&account_config(vec![account(
        r"C:\Chrome\Work",
        "Default",
        false,
    )]))
    .unwrap();
    let mut changed = account(r"c:/chrome/work/", "DEFAULT", true);
    changed["sortOrder"] = serde_json::json!(8);
    db.import_config(&account_config(vec![
        changed,
        account(r"C:\Chrome\Work", "Profile 1", false),
    ]))
    .unwrap();
    db.rollback_config().unwrap();
    let exported = exported_accounts(&mut db);
    assert_eq!(exported.len(), 1);
    assert_eq!(exported[0]["profileDirectory"], "Default");
    assert_eq!(exported[0]["sortOrder"], 4);
    assert_eq!(exported[0]["archived"], true);
}

#[test]
fn rollback_keeps_new_archive_without_a_group_that_was_removed() {
    let mut db = Store::at(":memory:").unwrap();
    db.import_config(&account_config(vec![account(
        r"C:\Chrome\Work",
        "Default",
        true,
    )]))
    .unwrap();
    db.rollback_config().unwrap();
    assert!(db.config().unwrap().groups.is_empty());
    let exported = exported_accounts(&mut db);
    assert_eq!(exported.len(), 1);
    assert_eq!(exported[0]["archived"], true);
    assert_eq!(exported[0]["groupId"], Value::Null);
}

#[test]
fn old_portable_configuration_keeps_existing_account_archives() {
    let mut db = Store::at(":memory:").unwrap();
    db.import_config(&account_config(vec![account(
        r"C:\Chrome\Work",
        "Default",
        true,
    )]))
    .unwrap();
    let old_backup: Config = serde_json::from_value(serde_json::json!({
        "environments": [], "groups": [], "settings": {"theme": "dark"}, "snapshots": []
    }))
    .unwrap();
    db.import_config(&old_backup).unwrap();
    assert_eq!(db.settings().unwrap().theme, "dark");
    let exported = exported_accounts(&mut db);
    assert_eq!(exported.len(), 1);
    assert_eq!(exported[0]["archived"], true);
}

#[test]
fn invalid_account_group_rolls_back_the_entire_import() {
    let mut db = Store::at(":memory:").unwrap();
    let mut invalid = account(r"C:\Chrome\Work", "Profile 1", true);
    invalid["groupId"] = serde_json::json!("missing");
    let config = account_config(vec![account(r"C:\Chrome\Work", "Default", true), invalid]);
    assert!(db.import_config(&config).is_err());
    assert!(db.config().unwrap().groups.is_empty());
    assert!(exported_accounts(&mut db).is_empty());
}

#[test]
fn existing_environment_database_accepts_account_metadata_after_migration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chromedesk.sqlite");
    let old = Connection::open(&path).unwrap();
    old.execute_batch(
        "CREATE TABLE environments (
            id TEXT PRIMARY KEY NOT NULL, root_key TEXT UNIQUE NOT NULL, payload TEXT NOT NULL
        );
        CREATE TABLE groups (id TEXT PRIMARY KEY NOT NULL, payload TEXT NOT NULL);
        PRAGMA user_version = 1;",
    )
    .unwrap();
    put_environment(&old, &environment("work", r"C:\Chrome\Work")).unwrap();
    drop(old);

    let mut db = Store::at(&path).unwrap();
    assert_eq!(db.config().unwrap().environments[0].id, "work");
    assert!(db.account_records().unwrap().is_empty());
    let mut record: AccountRecord =
        serde_json::from_value(account(r"C:\Chrome\Work", "Profile 1", true)).unwrap();
    record.group_id = None;
    db.put_accounts(&[record]).unwrap();
    drop(db);

    let mut reopened = Store::at(path).unwrap();
    assert_eq!(reopened.config().unwrap().environments.len(), 1);
    let records = reopened.account_records().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].profile_directory, "Profile 1");
    assert!(records[0].archived);
}

#[test]
fn explicit_account_updates_can_unarchive_one_profile_without_unarchiving_another() {
    let mut db = Store::at(":memory:").unwrap();
    db.import_config(&account_config(vec![
        account(r"C:\Chrome\Work", "Default", true),
        account(r"C:\Chrome\Work", "Profile 1", true),
    ]))
    .unwrap();
    let mut record = db
        .account_records()
        .unwrap()
        .into_iter()
        .find(|record| record.profile_directory == "Default")
        .unwrap();
    record.archived = false;
    db.put_accounts(&[record]).unwrap();
    let records = db.account_records().unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(
        records
            .iter()
            .filter(|record| record.archived)
            .map(|record| record.profile_directory.as_str())
            .collect::<Vec<_>>(),
        ["Profile 1"]
    );
}
