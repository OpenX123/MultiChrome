use super::*;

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
