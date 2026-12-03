use super::*;
use serde_json::json;

#[test]
fn compact_backup_excludes_only_rebuildable_cache_paths_and_round_trips() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("profile");
    let cached = [
        "Default/Cache/Cache_Data/data",
        "Default/Code Cache/js/data",
        "Profile 2/GPUCache/data",
        "Profile 2/DawnGraphiteCache/data",
        "Profile 2/DawnWebGPUCache/data",
    ];
    let retained = [
        "Local State",
        "Default/Bookmarks",
        "Default/History",
        "Default/Extensions/example/data",
        "Default/Network/Cookies",
        "Default/Sessions/Tabs",
        "Default/Service Worker/CacheStorage/Cache/data",
        "Profile 2/IndexedDB/data",
        "Profile 2/Local Storage/leveldb/data",
        "Profile work/Cache/data",
        "GPUCache/data",
        "DawnGraphiteCache/data",
        "DawnWebGPUCache/data",
        "Default/Cache settings/data",
        "Profile 2/Cache",
    ];
    for relative in cached.iter().chain(retained.iter()) {
        let file = root.join(relative);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, relative).unwrap();
    }

    let sources = [Source {
        id: "primary".into(),
        root: root.clone(),
    }];
    let full = export(
        &fixture.path().join("full.zip"),
        Some("fixture-password"),
        &json!({}),
        &sources,
        &mut || Ok(()),
    )
    .unwrap();
    assert_eq!(full.kind, BackupKind::Full);
    assert_eq!(
        full.environments[0].files.len(),
        cached.len() + retained.len()
    );

    let archive = fixture.path().join("compact.zip");
    assert!(
        export_with_mode_and_progress(
            &archive,
            None,
            &json!({}),
            &sources,
            BackupMode::Compact,
            &mut || Ok(()),
            &mut |_| {},
            &mut || Ok(()),
        )
        .is_err()
    );
    export_with_mode_and_progress(
        &archive,
        Some("fixture-password"),
        &json!({}),
        &sources,
        BackupMode::Compact,
        &mut || Ok(()),
        &mut |_| {},
        &mut || Ok(()),
    )
    .unwrap();
    assert!(inspect(&archive, None).is_err());
    let preview = inspect(&archive, Some("fixture-password")).unwrap();
    assert_eq!(preview.kind, BackupKind::Compact);
    assert_eq!(preview.environments[0].files.len(), retained.len());
    let destination = fixture.path().join("restored");
    restore(
        &archive,
        Some("fixture-password"),
        "primary",
        &destination,
        &mut || Ok(()),
    )
    .unwrap();
    for relative in retained {
        assert_eq!(
            fs::read(destination.join(relative)).unwrap(),
            relative.as_bytes()
        );
    }
    for relative in cached {
        assert!(!destination.join(relative).exists());
        assert_eq!(fs::read(root.join(relative)).unwrap(), relative.as_bytes());
    }
}

#[test]
fn export_reports_scan_write_readback_and_source_check_progress() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("profile");
    fs::create_dir_all(root.join("Default")).unwrap();
    let payload_size = COPY_BUFFER * 3 + 17;
    fs::write(root.join("Default/History"), vec![1; payload_size]).unwrap();
    let mut progress = Vec::new();
    let archive = fixture.path().join("full.zip");
    export_with_mode_and_progress(
        &archive,
        Some("fixture-password"),
        &json!({}),
        &[Source {
            id: "primary".into(),
            root,
        }],
        BackupMode::Full,
        &mut || Ok(()),
        &mut |update| progress.push(update),
        &mut || Ok(()),
    )
    .unwrap();

    let phase_order: Vec<_> =
        progress
            .iter()
            .map(|update| update.phase)
            .fold(Vec::new(), |mut phases, phase| {
                if phases.last() != Some(&phase) {
                    phases.push(phase);
                }
                phases
            });
    assert_eq!(
        phase_order,
        [
            ExportPhase::Scanning,
            ExportPhase::Writing,
            ExportPhase::Verifying,
            ExportPhase::CheckingSource
        ],
    );
    for phase in [ExportPhase::Writing, ExportPhase::Verifying] {
        let updates: Vec<_> = progress
            .iter()
            .filter(|update| update.phase == phase)
            .collect();
        assert_eq!(updates[0].bytes, 0);
        assert_eq!(updates.last().unwrap().bytes, payload_size as u64);
        assert!(updates.len() > 2);
        assert!(
            updates
                .iter()
                .all(|update| update.total_bytes == Some(payload_size as u64))
        );
        assert!(
            updates
                .windows(2)
                .all(|pair| pair[0].bytes <= pair[1].bytes)
        );
    }
    assert_eq!(progress[0].files, Some(0));
    assert_eq!(progress.last().unwrap().files, Some(1));
}

#[test]
fn encrypted_backup_preserves_multiple_profiles_and_empty_directories() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("profile");
    fs::create_dir_all(root.join("Default/empty")).unwrap();
    fs::create_dir(root.join("Profile 2")).unwrap();
    fs::write(root.join("Local State"), b"state").unwrap();
    fs::write(root.join("Profile 2/标记"), b"bookmarks").unwrap();
    fs::write(root.join("Default/zero"), []).unwrap();
    fs::write(root.join("DevToolsActivePort"), b"9222").unwrap();
    let archive = fixture.path().join("profile.zip");
    let config = json!({"environments": [{"root": "PRIVATE_PROFILE_PATH"}]});
    export(
        &archive,
        Some("fixture-password"),
        &config,
        &[Source {
            id: "primary".into(),
            root,
        }],
        &mut || Ok(()),
    )
    .unwrap();
    assert!(inspect(&archive, Some("wrong-password")).is_err());
    let preview = inspect(&archive, Some("fixture-password")).unwrap();
    assert_eq!(preview.config, config);
    assert_eq!(preview.environments[0].id, "primary");
    assert_eq!(preview.environments[0].total_bytes, 14);
    let raw = fs::read(&archive).unwrap();
    for private in [
        "PRIVATE_PROFILE_PATH",
        "Profile 2",
        "Local State",
        "primary",
    ] {
        assert!(
            !raw.windows(private.len())
                .any(|window| window == private.as_bytes())
        );
    }
    let destination = fixture.path().join("restored");
    restore(
        &archive,
        Some("fixture-password"),
        "primary",
        &destination,
        &mut || Ok(()),
    )
    .unwrap();
    assert_eq!(fs::read(destination.join("Local State")).unwrap(), b"state");
    assert_eq!(
        fs::read(destination.join("Profile 2/标记")).unwrap(),
        b"bookmarks"
    );
    assert_eq!(fs::read(destination.join("Default/zero")).unwrap(), b"");
    assert!(destination.join("Default/empty").is_dir());
    assert!(!destination.join("DevToolsActivePort").exists());
}

#[test]
fn manifest_paths_cannot_escape_or_alias_windows_destinations() {
    for path in [
        "../outside",
        "C:/outside",
        "/outside",
        "Default/file:stream",
        "Default/CON.txt",
        "Default/COM¹.log",
        "Default/folder./outside",
        "Default\\outside",
    ] {
        assert!(validate_path(path).is_err(), "accepted {path}");
    }
    let mut paths = Paths::default();
    paths.insert("Default/History", false).unwrap();
    assert!(paths.insert("default/Other", false).is_err());
    assert!(paths.insert("Default/HISTORY", false).is_err());
    assert!(paths.insert("Default/History/subdir", true).is_err());
}

#[test]
fn interrupted_export_never_publishes_or_overwrites_a_zip() {
    use std::cell::Cell;

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("profile");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("History"), vec![7; 2 * 1024 * 1024]).unwrap();
    let archive = fixture.path().join("profile.zip");
    let sources = [Source {
        id: "one".into(),
        root,
    }];
    let copied = Cell::new(0);
    let error = export_with_progress(
        &archive,
        Some("pw"),
        &json!({}),
        &sources,
        &mut || {
            if copied.get() > 0 {
                Err("模拟外部启动".into())
            } else {
                Ok(())
            }
        },
        &mut |bytes| copied.set(bytes),
    )
    .unwrap_err();
    assert!(error.contains("模拟外部启动"), "{error}");
    assert!(copied.get() > 0 && copied.get() < 2 * 1024 * 1024);
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 1);

    fs::write(&archive, b"previous backup").unwrap();
    assert!(export(&archive, Some("pw"), &json!({}), &sources, &mut || Ok(())).is_err());
    assert_eq!(fs::read(archive).unwrap(), b"previous backup");
}

#[test]
fn configuration_backup_round_trips_without_a_password() {
    let fixture = tempfile::tempdir().unwrap();
    let archive = fixture.path().join("config.zip");
    let config = json!({"groups": ["工作"], "settings": {"autoRestore": false}});
    let result = export(&archive, None, &config, &[], &mut || Ok(())).unwrap();
    assert_eq!(result.kind, BackupKind::Config);
    assert_eq!(inspect(&archive, None).unwrap().config, config);
    let bare_zip = ZipArchive::new(File::open(archive).unwrap()).unwrap();
    assert_eq!(bare_zip.len(), 2);
}

#[test]
fn final_check_failure_preserves_the_existing_destination() {
    let fixture = tempfile::tempdir().unwrap();
    let archive = fixture.path().join("config.zip");
    let error = export_with_progress_and_publish_check(
        &archive,
        None,
        &json!({}),
        &[],
        &mut || Ok(()),
        &mut |_| {},
        &mut || {
            assert!(!archive.exists());
            fs::write(&archive, b"concurrent export").unwrap();
            Err("模拟发布前检查失败".into())
        },
    )
    .unwrap_err();
    assert!(error.contains("模拟发布前检查失败"));
    assert_eq!(fs::read(&archive).unwrap(), b"concurrent export");
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 1);
}

#[cfg(windows)]
#[test]
fn drive_junction_in_source_is_rejected() {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("profile");
    let outside = fixture.path().join("outside");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("Preferences"), b"outside profile").unwrap();
    let command = std::process::Command::new("cmd.exe")
        .current_dir(fixture.path())
        .args(["/D", "/C", "mklink", "/J", "profile\\junction", "outside"])
        .output()
        .unwrap();
    assert!(
        command.status.success(),
        "{}",
        String::from_utf8_lossy(&command.stderr)
    );
    let archive = fixture.path().join("profile.zip");
    let error = export(
        &archive,
        Some("pw"),
        &json!({}),
        &[Source {
            id: "one".into(),
            root: source,
        }],
        &mut || Ok(()),
    )
    .unwrap_err();
    assert!(
        error.contains("junction") && error.contains("重解析点"),
        "{error}"
    );
    assert!(!archive.exists());
}

#[test]
fn preview_rejects_traversal_and_undeclared_entries() {
    let fixture = tempfile::tempdir().unwrap();
    let archive = fixture.path().join("untrusted.zip");
    let valid_hash = format!("{:x}", Sha256::digest(b"state"));

    untrusted_archive(&archive, "../outside", &valid_hash, false);
    assert!(
        inspect(&archive, Some("pw"))
            .unwrap_err()
            .contains("不安全")
    );
    let destination = fixture.path().join("new-directory");
    assert!(restore(&archive, Some("pw"), "one", &destination, &mut || Ok(())).is_err());
    assert!(!destination.exists());
    assert!(!fixture.path().join("outside").exists());

    untrusted_archive(&archive, "Local State", &valid_hash, true);
    assert!(
        inspect(&archive, Some("pw"))
            .unwrap_err()
            .contains("清单之外")
    );
}

#[test]
fn checksum_failure_cleans_restore_staging() {
    let fixture = tempfile::tempdir().unwrap();
    let archive = fixture.path().join("untrusted.zip");
    untrusted_archive(&archive, "Local State", &"0".repeat(64), false);
    assert!(
        inspect(&archive, Some("pw"))
            .unwrap_err()
            .contains("SHA-256")
    );
    let destination = fixture.path().join("new-directory");
    let error = restore(&archive, Some("pw"), "one", &destination, &mut || Ok(())).unwrap_err();
    assert!(error.contains("SHA-256"));
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 1);
}

#[test]
fn interrupted_restore_cleans_up_after_writing_bytes() {
    use std::cell::Cell;

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("profile");
    fs::create_dir(&root).unwrap();
    let size = 256 * 1024;
    fs::write(root.join("History"), vec![7; size]).unwrap();
    let archive = fixture.path().join("profile.zip");
    let latest = Cell::new(0);
    export_with_progress(
        &archive,
        Some("pw"),
        &json!({}),
        &[Source {
            id: "one".into(),
            root,
        }],
        &mut || Ok(()),
        &mut |bytes| {
            assert!(bytes > latest.get());
            latest.set(bytes);
        },
    )
    .unwrap();
    assert_eq!(latest.get(), size as u64);

    latest.set(0);
    let destination = fixture.path().join("new-directory");
    let error = restore_with_progress(
        &archive,
        Some("pw"),
        "one",
        &destination,
        &mut || {
            if latest.get() > 0 {
                Err("模拟取消".into())
            } else {
                Ok(())
            }
        },
        &mut |bytes| latest.set(bytes),
    )
    .unwrap_err();
    assert!(error.contains("模拟取消"));
    assert!(latest.get() > 0 && latest.get() < size as u64);
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 2);
}

fn untrusted_archive(path: &Path, relative: &str, sha256: &str, extra_entry: bool) {
    let mut zip = ZipWriter::new(File::create(path).unwrap());
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .with_aes_encryption(AesMode::Aes256, "pw");
    let config = b"{}";
    let manifest = json!({
        "version": 1, "kind": "full", "createdAt": 1234, "encrypted": true,
        "configSize": config.len(), "configSha256": format!("{:x}", Sha256::digest(config)),
        "environments": [{"id": "one", "totalBytes": 5, "directories": [], "files": [{"path": relative, "size": 5, "sha256": sha256}]}]
    });
    zip.start_file("manifest.json", options).unwrap();
    zip.write_all(manifest.to_string().as_bytes()).unwrap();
    zip.start_file("config.json", options).unwrap();
    zip.write_all(config).unwrap();
    zip.start_file("data/0/0", options).unwrap();
    zip.write_all(b"state").unwrap();
    if extra_entry {
        zip.start_file("outside", options).unwrap();
        zip.write_all(b"unlisted").unwrap();
    }
    zip.finish().unwrap();
}

#[test]
#[ignore = "需要在临时目录进行超过 8 GiB 的磁盘读写"]
fn zip64_round_trips_payload_larger_than_four_gib() {
    use std::io::SeekFrom;

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("large-profile");
    fs::create_dir(&root).unwrap();
    let mut data = File::create(root.join("History")).unwrap();
    let offset = u64::from(u32::MAX) + 4096;
    data.seek(SeekFrom::Start(offset)).unwrap();
    data.write_all(b"large-file-end").unwrap();
    drop(data);

    let archive = fixture.path().join("profile.zip");
    let result = export(
        &archive,
        Some("pw"),
        &json!({}),
        &[Source {
            id: "one".into(),
            root,
        }],
        &mut || Ok(()),
    )
    .unwrap();
    assert_eq!(result.environments[0].total_bytes, offset + 14);
    let destination = fixture.path().join("restored");
    restore(&archive, Some("pw"), "one", &destination, &mut || Ok(())).unwrap();
    let mut data = File::open(destination.join("History")).unwrap();
    assert_eq!(data.metadata().unwrap().len(), offset + 14);
    data.seek(SeekFrom::Start(offset)).unwrap();
    let mut tail = Vec::with_capacity(14);
    data.read_to_end(&mut tail).unwrap();
    assert_eq!(tail, b"large-file-end");
}
