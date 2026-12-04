use super::*;

#[cfg(feature = "native-ui")]
#[test]
fn native_account_view_is_optional_and_persists_separately_from_legacy_sort() {
    let directory = tempfile::tempdir().unwrap();
    let native = NativeDesktop::open(directory.path().to_owned()).unwrap();
    native.save_account_sort_mode("recent:desc").unwrap();
    assert_eq!(native.account_view().unwrap(), None);
    let view = json!({
        "grouping": {"field": "domain"},
        "filters": [{"field": "name", "operator": "contains", "value": "工作"}],
        "sorting": [{"field": "name", "direction": "asc"}],
    });
    native.save_account_view(&view).unwrap();
    drop(native);

    let reopened = NativeDesktop::open(directory.path().to_owned()).unwrap();
    assert_eq!(reopened.account_view().unwrap(), Some(view.clone()));
    assert_eq!(reopened.account_sort_mode().unwrap(), "recent:desc");

    let updated = json!({"grouping": null, "filters": [], "sorting": []});
    reopened.reserve_update().unwrap();
    assert!(reopened.save_account_view(&updated).is_err());
    assert_eq!(reopened.account_view().unwrap(), Some(view));
    reopened.release_update();
    reopened.save_account_view(&updated).unwrap();
    assert_eq!(reopened.account_view().unwrap(), Some(updated));
}

#[cfg(feature = "native-ui")]
#[test]
fn native_account_sort_preferences_keep_the_field_and_direction() {
    let directory = tempfile::tempdir().unwrap();
    let native = NativeDesktop::open(directory.path().to_owned()).unwrap();
    assert_eq!(native.account_sort_mode().unwrap(), "name");
    for mode in ["domain", "recent", "manual", "name:desc", "profile:asc", "group:desc", "recent:asc"] {
        native.save_account_sort_mode(mode).unwrap();
        assert_eq!(native.account_sort_mode().unwrap(), mode);
    }
    assert!(native.save_account_sort_mode("unknown:asc").is_err());
    assert!(native.save_account_sort_mode("manual:desc").is_err());
    drop(native);
    let reopened = NativeDesktop::open(directory.path().to_owned()).unwrap();
    assert_eq!(reopened.account_sort_mode().unwrap(), "recent:asc");
}

#[cfg(feature = "native-ui")]
#[test]
fn update_snapshot_preserves_committed_data_and_reserves_the_backend() {
    let directory = tempfile::tempdir().unwrap();
    let native = NativeDesktop::open(directory.path().to_owned()).unwrap();
    native.save_compact_mode(true).unwrap();
    native.0.working.store(true, Ordering::Release);
    assert!(native.reserve_update().is_err());
    assert!(native.0.working.load(Ordering::Acquire));
    native.0.working.store(false, Ordering::Release);

    let path = native.reserve_update().unwrap();
    assert!(path.starts_with(directory.path().join("update-backups")));
    assert!(Store::at(path).unwrap().compact_mode().unwrap());
    assert!(native.save_compact_mode(false).is_err());
    assert!(native.request(json!({"type": "removeGroup", "id": "example"})).is_err());
    native.release_update();
    native.save_compact_mode(false).unwrap();
    assert!(!native.compact_mode().unwrap());
}

#[cfg(feature = "native-ui")]
#[test]
fn native_backend_reads_legacy_data_and_persists_desktop_changes() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("chromedesk.sqlite3");
    {
        let mut legacy = Store::at(&database).unwrap();
        legacy.put_group(&crate::store::Group {
            id: "legacy".into(),
            name: "Original group".into(),
            color: "#276749".into(),
        }).unwrap();
    }

    let native = NativeDesktop::open(directory.path().to_owned()).unwrap();
    let state = native.request(json!({"type": "state"})).unwrap();
    assert_eq!(state["groups"][0]["id"], "legacy");
    assert!(!native.compact_mode().unwrap());
    native.save_compact_mode(true).unwrap();
    assert_eq!(native.account_sort_mode().unwrap(), "name");
    native.save_account_sort_mode("manual").unwrap();
    native.request(json!({
        "type": "saveGroup",
        "group": {"id": "legacy", "name": "Edited in GPUI", "color": "#276749"}
    })).unwrap();
    drop(native);

    let mut reopened = Store::at(&database).unwrap();
    assert_eq!(reopened.config().unwrap().groups[0].name, "Edited in GPUI");
    let reopened = NativeDesktop::open(directory.path().to_owned()).unwrap();
    assert!(reopened.compact_mode().unwrap());
    assert_eq!(reopened.account_sort_mode().unwrap(), "manual");
}

#[test]
fn archiving_a_profile_only_updates_chromedesk_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let root_dir = temp.path().join("chrome-data");
    fs::create_dir(&root_dir).unwrap();
    let root = root_dir.as_path();
    let database = temp.path().join("chromedesk.sqlite3");
    fs::create_dir(root.join("Default")).unwrap();
    let local_state = root.join("Local State");
    let original = br#"{"profile":{"info_cache":{"Default":{"name":"contact@example.test"}}}}"#;
    fs::write(&local_state, original).unwrap();
    let marker = root.join("Default").join("Preferences");
    fs::write(&marker, b"original fixture").unwrap();
    let core = Core::new(Store::at(&database).unwrap(), temp.path().into());
    core.store
        .lock()
        .unwrap()
        .put_environment(&Environment {
            id: "fixture".into(),
            name: "Fixture".into(),
            user_data_dir: root.display().to_string(),
            chrome_exe_path: root.join("chrome.exe").display().to_string(),
            ..Environment::default()
        })
        .unwrap();
    let initial = core.state().unwrap();
    let account = initial["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|account| account["userDataDir"] == root.display().to_string())
        .unwrap();
    assert_eq!(account["email"], "contact@example.test");
    let id = account["id"].as_str().unwrap().to_owned();
    core.request(
        serde_json::from_value(json!({"type":"operateAccounts","ids":[id],"action":"archive"}))
            .unwrap(),
    )
    .unwrap();
    drop(core);
    let core = Core::new(Store::at(&database).unwrap(), temp.path().into());
    let archived = core.state().unwrap();
    assert!(
        archived["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|account| account["id"] == id && account["archived"] == true)
    );
    assert_eq!(fs::read(local_state).unwrap(), original);
    assert_eq!(fs::read(marker).unwrap(), b"original fixture");
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
    let launch_error = core
        .request(
            serde_json::from_value(json!({"type":"operateAccounts","ids":[id],"action":"open"}))
                .unwrap(),
        )
        .unwrap_err();
    assert!(launch_error.contains("已归档"));
    core.request(
        serde_json::from_value(json!({"type":"operateAccounts","ids":[id],"action":"restore"}))
            .unwrap(),
    )
    .unwrap();
    assert!(
        core.state().unwrap()["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|account| account["id"] == id && account["archived"] == false)
    );
}

#[test]
fn account_batch_cancellation_preserves_started_items_and_skips_the_queue() {
    let job = Job::new(
        "打开 Chrome 账号",
        (0..5)
            .map(|index| (index.to_string(), format!("Account {index}")))
            .collect(),
    );
    let sync = std::sync::Barrier::new(2);
    job.run_items(2, |_| {
        sync.wait();
        job.cancel();
        sync.wait();
        Ok("已发送".into())
    });
    job.finish();
    let result = job.view();
    assert_eq!(result.state, "cancelled");
    assert_eq!(
        result
            .items
            .iter()
            .filter(|item| item.state == "done")
            .count(),
        2
    );
    assert_eq!(
        result
            .items
            .iter()
            .filter(|item| item.state == "cancelled")
            .count(),
        3
    );
}

#[test]
fn reordering_filtered_accounts_keeps_unselected_slots() {
    let temp = tempfile::tempdir().unwrap();
    let mut records: Vec<_> = (0..4)
        .map(|index| {
            let directory = format!("Profile {index}");
            store::AccountRecord {
                id: store::account_id(temp.path(), &directory),
                user_data_dir: temp.path().display().to_string(),
                profile_directory: directory,
                group_id: None,
                archived: false,
                last_opened_at: None,
                sort_order: Some(index),
            }
        })
        .collect();
    let mut database = Store::at(":memory:").unwrap();
    database.put_accounts(&records).unwrap();
    let core = Core::new(database, temp.path().into());
    core.request(
        serde_json::from_value(json!({
            "type":"reorderAccounts",
            "ids":[records[2].id, records[0].id],
        }))
        .unwrap(),
    )
    .unwrap();
    let mut actual = core.store.lock().unwrap().account_records().unwrap();
    actual.retain(|record| record.user_data_dir == temp.path().display().to_string());
    actual.sort_by_key(|record| record.sort_order);
    records.swap(0, 2);
    assert_eq!(
        actual.iter().map(|record| &record.id).collect::<Vec<_>>(),
        records.iter().map(|record| &record.id).collect::<Vec<_>>()
    );
}

#[test]
fn scan_includes_profiles_from_a_stopped_registered_root() {
    let temp = tempfile::tempdir().unwrap();
    let mut cache = serde_json::Map::new();
    for index in 0..97 {
        let dir = format!("Profile {index}");
        fs::create_dir(temp.path().join(&dir)).unwrap();
        cache.insert(dir, json!({"name":format!("账号 {index}")}));
    }
    cache.insert("Profile 999".into(), json!({"name":"已缺失"}));
    cache.insert("../outside".into(), json!({"name":"无效路径"}));
    fs::write(
        temp.path().join("Local State"),
        json!({"profile":{"info_cache":cache}}).to_string(),
    )
    .unwrap();
    let exe = temp.path().join("chrome.exe");
    let env = Environment {
        id: "registered".into(),
        name: "已登记".into(),
        chrome_exe_path: exe.display().to_string(),
        user_data_dir: temp.path().display().to_string(),
        ..Environment::default()
    };
    let result = scan_candidates(&[], &[env], Some((exe, temp.path().into())));
    assert_eq!(result.len(), 1);
    assert_eq!(result[0]["profiles"].as_array().unwrap().len(), 97);
    assert_eq!(result[0]["registered"], true);
    assert_eq!(result[0]["windowCount"], 0);
}

fn finished(core: &Core) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while core.working.load(Ordering::Acquire) {
        assert!(
            Instant::now() < deadline,
            "ZIP integration task did not finish"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let result = core.jobs.lock().unwrap().views().remove(0);
    assert_eq!(result.state, "done", "{:?}", result.items[0].message);
}

#[test]
fn management_zip_import_and_rollback_through_desktop_requests() {
    let temp = tempfile::tempdir().unwrap();
    let backup_path = temp.path().join("config.zip");
    let source = Core::new(Store::at(":memory:").unwrap(), temp.path().to_path_buf());
    source
        .store
        .lock()
        .unwrap()
        .put_environment(&Environment {
            id: "archive-env".into(),
            name: "测试环境".into(),
            chrome_exe_path: temp.path().join("chrome.exe").display().to_string(),
            user_data_dir: temp.path().join("profile").display().to_string(),
            ..Environment::default()
        })
        .unwrap();
    let export = serde_json::from_value(json!({
        "type": "exportBackup", "path": backup_path, "password": "test-password"
    }))
    .unwrap();
    source.request(export).unwrap();
    finished(&source);

    let receiver = Core::new(Store::at(":memory:").unwrap(), temp.path().to_path_buf());
    let inspect = serde_json::from_value(json!({
        "type": "inspectBackup", "path": backup_path, "password": "test-password"
    }))
    .unwrap();
    let preview = receiver.request(inspect).unwrap();
    assert_eq!(preview["configCount"], 1);
    assert_eq!(preview["configuration"][0]["name"], "测试环境");
    assert_eq!(preview["configuration"][0]["pathStatus"], "需要重新绑定");
    let restore = serde_json::from_value(json!({
        "type": "restoreBackup", "path": backup_path, "password": "test-password",
        "importConfig": true, "destinations": []
    }))
    .unwrap();
    receiver.request(restore).unwrap();
    finished(&receiver);
    let config = receiver.store.lock().unwrap().config().unwrap();
    assert!(config.environments[0].binding_required);
    assert!(!config.settings.restore_on_start);
    receiver.request(Request::RollbackConfig).unwrap();
    assert!(
        receiver
            .store
            .lock()
            .unwrap()
            .config()
            .unwrap()
            .environments
            .is_empty()
    );
}

#[test]
fn compact_backup_requests_estimate_export_and_restore_the_same_payload() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("chrome-data");
    let cache = root.join("Default/Cache");
    let offline = root.join("Default/Service Worker/CacheStorage");
    fs::create_dir_all(&cache).unwrap();
    fs::create_dir_all(&offline).unwrap();
    fs::write(cache.join("fixture"), b"rebuildable").unwrap();
    fs::write(offline.join("fixture"), b"offline").unwrap();
    let exe = temp.path().join("chrome.exe");
    fs::write(&exe, b"fixture").unwrap();
    let core = Core::new(Store::at(":memory:").unwrap(), temp.path().to_path_buf());
    core.store
        .lock()
        .unwrap()
        .put_environment(&Environment {
            id: "fixture".into(),
            name: "备份样本".into(),
            chrome_exe_path: exe.display().to_string(),
            user_data_dir: root.display().to_string(),
            ..Environment::default()
        })
        .unwrap();
    let request = |value| {
        core.request(serde_json::from_value(value).unwrap())
            .unwrap()
    };
    let full = request(json!({"type":"estimateBackup","ids":["fixture"]}));
    let compact = request(json!({"type":"estimateBackup","ids":["fixture"],"mode":"compact"}));
    assert_eq!(full["bytes"], b"rebuildableoffline".len());
    assert_eq!(compact["bytes"], b"offline".len());

    let path = temp.path().join("compact.zip");
    let password = "fixture-passphrase";
    request(
        json!({"type":"exportBackup","path":path,"password":password,
        "ids":["fixture"],"mode":"compact"}),
    );
    finished(&core);
    let view = request(json!({"type":"inspectBackup","path":path,"password":password}));
    assert_eq!(view["kind"], "compact");
    assert_eq!(view["encrypted"], true);
    assert_eq!(view["environments"][0]["bytes"], compact["bytes"]);

    let restored = temp.path().join("restored");
    request(
        json!({"type":"restoreBackup","path":path,"password":password,"importConfig":false,
        "destinations":[{"id":"fixture","path":restored}]}),
    );
    finished(&core);
    assert_eq!(
        fs::read(restored.join("Default/Service Worker/CacheStorage/fixture")).unwrap(),
        b"offline"
    );
    assert!(!restored.join("Default/Cache").exists());
    assert_eq!(fs::read(cache.join("fixture")).unwrap(), b"rebuildable");
}

#[test]
fn state_lists_sixty_registered_environments_without_launching_them() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = Store::at(":memory:").unwrap();
    for index in 0..60 {
        let name = format!("环境 {index:02}");
        store
            .put_environment(&Environment {
                id: index.to_string(),
                name: name.clone(),
                chrome_exe_path: temp.path().join("chrome.exe").display().to_string(),
                user_data_dir: temp.path().join(&name).display().to_string(),
                ..Environment::default()
            })
            .unwrap();
    }
    let core = Core::new(store, temp.path().to_path_buf());
    let state = core.request(Request::State).unwrap();
    assert_eq!(state["environments"].as_array().unwrap().len(), 60);
    assert_eq!(state["environments"][59]["name"], "环境 59");
    assert_eq!(state["environments"][59]["needsBinding"], true);
    assert!(state["jobs"].as_array().unwrap().is_empty());
}
