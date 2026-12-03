use super::*;

static SMOKE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn parses_windows_quotes_and_chinese_paths() {
    let flags = parse_command_line(
        r#""C:\Program Files\Google\Chrome\Application\chrome.exe" --user-data-dir="D:\浏览器 环境\甲" --profile-directory="Profile 1""#,
    )
    .unwrap();
    assert_eq!(flags.user_data.as_deref(), Some(r"D:\浏览器 环境\甲"));
    assert_eq!(flags.profile.as_deref(), Some("Profile 1"));
}

#[test]
fn treats_only_the_same_argument_as_the_directory_value() {
    let flags =
        parse_command_line(r#"chrome.exe --user-data-dir "D:\Other" --type=renderer"#).unwrap();
    assert_eq!(flags.user_data.as_deref(), Some(""));
    assert!(flags.child);
    let flags = parse_command_line(r#"chrome.exe --headless -- --type=gpu-process"#).unwrap();
    assert!(flags.headless);
    assert!(!flags.child);
}

#[test]
fn creation_time_requires_the_exact_wmi_microsecond() {
    let first = wmi_creation_time("20261203120000.123456-300").unwrap();
    let same = wmi_creation_time("20261203170000.123456+000").unwrap();
    assert_eq!(first, same);
    assert!(wmi_creation_time("20261203170000.12345*+000").is_none());
    assert!(wmi_creation_time("not a time").is_none());
}

#[test]
fn path_identity_is_case_insensitive_and_uses_final_directory() {
    let temp = std::env::temp_dir().join(format!("chromedesk-platform-{}", std::process::id()));
    std::fs::create_dir_all(&temp).unwrap();
    let path = resolve_root(&temp).unwrap();
    let alias = resolve_root(&temp.join(".")).unwrap();
    assert!(same_path(&path, &alias));
    assert!(same_path(
        &path,
        Path::new(&path.to_string_lossy().to_uppercase())
    ));
    assert!(resolve_root(Path::new("relative\u{5c}Profile")).is_err());
    std::fs::remove_dir(&temp).unwrap();
}

#[test]
fn profile_must_be_a_single_safe_folder() {
    assert!(validate_profile("Default").is_ok());
    assert!(validate_profile("Profile 1").is_ok());
    for invalid in [
        "",
        ".",
        "..",
        "..\\Default",
        "C:Default",
        "Default.",
        "a/b",
        "NUL",
    ] {
        assert!(validate_profile(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn layout_uses_monitor_work_area_and_keeps_windows_visible() {
    let area = Bounds {
        x: -1920,
        y: 20,
        width: 1920,
        height: 1040,
    };
    let cells = grid(area, 2, 3, 9).unwrap();
    assert_eq!(cells.len(), 9);
    assert_eq!(
        cells[0],
        Bounds {
            x: -1920,
            y: 20,
            width: 640,
            height: 346
        }
    );
    assert_eq!(
        cells[8],
        Bounds {
            x: -640,
            y: 713,
            width: 640,
            height: 347
        }
    );
    let outside = Bounds {
        x: 2000,
        y: -1000,
        width: 2400,
        height: 300,
    };
    assert_eq!(
        clamp_to_monitor(outside, area),
        Bounds {
            x: -1920,
            y: 20,
            width: 1920,
            height: 300
        }
    );
}

#[test]
fn layout_restore_ignores_duplicate_titles_and_old_handles() {
    let bounds = Bounds {
        x: 0,
        y: 0,
        width: 100,
        height: 100,
    };
    let window = |handle: &str, title: &str| Window {
        handle: handle.into(),
        title: title.into(),
        title_digest: None,
        bounds,
        normal_bounds: bounds,
        state: "normal".into(),
        monitor_id: None,
    };
    let saved = [window("1", "首页"), window("2", "重复"), window("3", "")];
    let current = [
        window("8", "重复"),
        window("1", "重复"),
        window("9", "首页"),
    ];
    let matches = match_layout(&current, &saved);
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].0.handle, "9");
    assert_eq!(matches[0].1.handle, "1");
    assert_eq!(match_layout(&current[..1], &saved[..1]).len(), 1);
    let mut archived = saved.clone();
    archived[0].title.clear();
    archived[0].title_digest = super::super::window_title_digest(" 首页  ");
    assert_eq!(match_layout(&current, &archived)[0].0.handle, "9");
}

#[test]
fn debug_port_files_accept_only_browser_paths_and_two_lines() {
    assert_eq!(
        cdp::parse_endpoint("31501\r\n/devtools/browser/14f9ca02-3c39-474f-8136-ff6c7dce886f\r\n"),
        Some((
            31501,
            "/devtools/browser/14f9ca02-3c39-474f-8136-ff6c7dce886f"
        )),
    );
    for invalid in [
        "0\n/devtools/browser/a",
        "100\n/devtools/page/a",
        "100\nhttp://other",
        "100\n/devtools/browser/../../x",
        "100\n/devtools/browser/a\nextra",
    ] {
        assert_eq!(cdp::parse_endpoint(invalid), None, "{invalid}");
    }
}

#[test]
fn reads_windows_shortcut_without_running_it() {
    let Some(exe) = locate_chrome() else { return };
    let directory = tempfile::Builder::new()
        .prefix("ChromeDesk 快捷方式 ")
        .tempdir()
        .unwrap();
    let root = directory.path().join("浏览器 根目录");
    std::fs::create_dir(&root).unwrap();
    let shortcut = directory.path().join("Chrome test.lnk");
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    assert!(initialized.is_ok());
    let _apartment = ComApartment(true);
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.unwrap();
    use windows::core::Interface;
    let file: IPersistFile = link.cast().unwrap();
    let exe_utf16 = wide(exe.as_os_str());
    let flags = format!(
        "--user-data-dir=\"{}\" --profile-directory=\"Profile 1\"",
        root.display()
    );
    let flags_utf16 = wide(OsStr::new(&flags));
    let shortcut_utf16 = wide(shortcut.as_os_str());
    unsafe {
        link.SetPath(PCWSTR(exe_utf16.as_ptr())).unwrap();
        link.SetArguments(PCWSTR(flags_utf16.as_ptr())).unwrap();
        file.Save(PCWSTR(shortcut_utf16.as_ptr()), true).unwrap();
    }
    let imported = import_shortcut(&shortcut).unwrap();
    assert!(same_path(&imported.exe, &exe));
    assert!(same_path(&imported.root, &resolve_root(&root).unwrap()));
    assert_eq!(imported.profile.as_deref(), Some("Profile 1"));
}

fn wait_for<T>(description: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(65);
    while Instant::now() < deadline {
        if let Some(result) = probe() {
            return result;
        }
        std::thread::sleep(Duration::from_millis(350));
    }
    panic!("ChromeDesk integration timeout: {description}");
}

fn find_test_instance(root: &Path, windows: usize) -> Option<Instance> {
    scan().unwrap().into_iter().find(|instance| {
        instance.windows.len() >= windows
            && instance
                .root
                .as_deref()
                .is_some_and(|path| same_path(path, root))
    })
}

fn launch_test_browser(exe: &Path, root: &Path, restore: bool, enhanced: bool) {
    launch_command(exe, root, Some("Default"), restore, enhanced)
        .unwrap()
        .args([
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-background-mode",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-default-apps",
            "--disable-features=ChromeWhatsNewUI",
        ])
        .spawn()
        .unwrap();
}

struct SmokeFixture(PathBuf);

impl SmokeFixture {
    fn close_and_remove(&self) -> Result<(), String> {
        use std::time::{Duration, Instant};
        let directory = resolve_root(&self.0)?;
        let temp = resolve_root(&std::env::temp_dir())?;
        if !directory
            .parent()
            .is_some_and(|parent| same_path(parent, &temp))
            || !directory
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("ChromeDesk test "))
        {
            return Err("Refusing to remove a path outside the specified temporary ChromeDesk test directory.".into());
        }
        let mut roots = Vec::new();
        for item in fs::read_dir(&directory).map_err(|error| error.to_string())? {
            let item = item.map_err(|error| error.to_string())?;
            if !item
                .file_type()
                .map_err(|error| error.to_string())?
                .is_dir()
            {
                continue;
            }
            let root = resolve_root(&item.path())?;
            if !item.file_name().to_string_lossy().starts_with("环境 ")
                || !root
                    .parent()
                    .is_some_and(|parent| same_path(parent, &directory))
                || !root.join("First Run").is_file()
            {
                return Err("Unexpected directory in the ChromeDesk smoke fixture.".into());
            }
            roots.push(root);
        }
        if roots.is_empty() {
            return Err("Unexpected ChromeDesk smoke fixture layout.".into());
        }
        for instance in scan()? {
            if instance
                .root
                .as_deref()
                .is_some_and(|root| roots.iter().any(|candidate| same_path(root, candidate)))
            {
                close(&instance)?;
            }
        }
        let deadline = Instant::now() + Duration::from_secs(12);
        while Instant::now() < deadline {
            let current = scan()?;
            if roots
                .iter()
                .all(|root| matches!(directory_in_use(root, &current), Ok(false)))
            {
                return fs::remove_dir_all(directory).map_err(|error| error.to_string());
            }
            std::thread::sleep(Duration::from_millis(350));
        }
        Err("The ChromeDesk smoke fixture is still in use.".into())
    }
}

impl Drop for SmokeFixture {
    fn drop(&mut self) {
        if self.0.exists() {
            if let Err(error) = self.close_and_remove() {
                eprintln!("Fixture kept at {} ({error})", self.0.display());
            }
        }
    }
}

#[test]
#[ignore = "cleanup for a specifically named ChromeDesk smoke fixture directory"]
fn windows_smoke_cleanup() {
    let _guard = SMOKE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(path) = std::env::var_os("CHROMEDESK_SMOKE_CLEANUP_ROOT") {
        let fixture = SmokeFixture(PathBuf::from(path));
        fixture.close_and_remove().unwrap();
    }
}

#[test]
#[ignore = "requires interactive Windows desktop and opens five isolated Chrome instances"]
fn windows_smoke_five_independent_instances() {
    let _guard = SMOKE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let exe = locate_chrome().expect("Installed Google Chrome required");
    let fixture = SmokeFixture(
        tempfile::Builder::new()
            .prefix("ChromeDesk test ")
            .tempdir()
            .unwrap()
            .keep(),
    );
    let roots = (1..=5)
        .map(|id| {
            let root = fixture.0.join(format!("环境 {id}"));
            fs::create_dir(&root).unwrap();
            fs::write(root.join("First Run"), "").unwrap();
            let root = resolve_root(&root).unwrap();
            launch_test_browser(&exe, &root, false, false);
            root
        })
        .collect::<Vec<_>>();
    let concurrent = wait_for("five distinct Chrome processes and windows", || {
        let current = scan().unwrap();
        let matched: Option<Vec<_>> = roots
            .iter()
            .map(|root| {
                current.iter().find(|instance| {
                    instance.windows.len() == 1
                        && instance
                            .root
                            .as_deref()
                            .is_some_and(|candidate| same_path(root, candidate))
                })
            })
            .collect();
        matched.map(|instances| {
            instances
                .iter()
                .map(|instance| instance.pid)
                .collect::<HashSet<_>>()
        })
    });
    assert_eq!(concurrent.len(), 5);
    eprintln!(
        "Five isolated data roots had five live browser processes and five windows concurrently."
    );
    fixture.close_and_remove().unwrap();
}

#[test]
#[ignore = "requires interactive Windows desktop and launches isolated Chrome processes"]
fn windows_smoke_two_roots_close_and_restore() {
    let _guard = SMOKE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let exe = locate_chrome().expect("Installed Google Chrome required");
    let directory = tempfile::Builder::new()
        .prefix("ChromeDesk test ")
        .tempdir()
        .unwrap();
    // Keep the fixture if a test fails while Chrome is still using it.
    let fixture = SmokeFixture(directory.keep());
    let directory = &fixture.0;
    let a = directory.join("环境 甲");
    let b = directory.join("环境 乙");
    for root in [&a, &b] {
        fs::create_dir(root).unwrap();
        fs::write(root.join("First Run"), "").unwrap();
    }
    let a = resolve_root(&a).unwrap();
    let b = resolve_root(&b).unwrap();
    assert!(same_path(&launch_root(&exe, &a).unwrap(), &a));
    assert!(same_path(&launch_root(&exe, &b).unwrap(), &b));
    launch_test_browser(&exe, &a, false, true);
    launch_test_browser(&exe, &b, false, false);
    let first = wait_for("first disposable Chrome", || find_test_instance(&a, 1));
    let second = wait_for("second disposable Chrome", || find_test_instance(&b, 1));
    assert_ne!(first.pid, second.pid);
    eprintln!("Each Default profile belongs to an independent process.");
    for (root, file, title) in [
        (&a, "smoke-a.html", "ChromeDesk 测试甲"),
        (&b, "smoke-b.html", "ChromeDesk 测试乙"),
    ] {
        let page = directory.join(file);
        fs::write(
            &page,
            format!("<meta charset=utf-8><title>{title}</title><p>{title}</p>"),
        )
        .unwrap();
        let mut data_dir = OsString::from("--user-data-dir=");
        data_dir.push(root);
        Command::new(&exe)
            .arg(data_dir)
            .args(["--profile-directory=Default", "--new-window"])
            .arg(page)
            .spawn()
            .unwrap();
    }
    let first = wait_for("two windows in first disposable Chrome", || {
        find_test_instance(&a, 2)
    });
    let second = wait_for("two windows in second disposable Chrome", || {
        find_test_instance(&b, 2)
    });
    assert_eq!(first.windows.len(), 2);
    assert_eq!(second.windows.len(), 2);
    assert!(directory_in_use(&a, &scan().unwrap()).unwrap());
    let mut last = String::new();
    let pages = wait_for("verified enhanced page set", || {
        let result = page_targets(&first);
        let current = format!("{result:?}");
        if current != last {
            eprintln!("Fixture page probe: {current}");
            last = current;
        }
        result
            .ok()
            .filter(|pages| pages.iter().any(|url| url.ends_with("/smoke-a.html")))
    });
    assert!(pages.len() >= 2);
    let port_file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(a.join("DevToolsActivePort"))
        .unwrap();
    let fresh = port_file.metadata().unwrap().modified().unwrap();
    port_file.set_modified(std::time::UNIX_EPOCH).unwrap();
    let stale_refused = page_targets(&first).is_err();
    port_file.set_modified(fresh).unwrap();
    drop(port_file);
    assert!(stale_refused);
    let mut forged = first.clone();
    forged.root = Some(b.clone());
    assert!(close(&forged).is_err());
    let mut reused = first.clone();
    reused.created = "20000101000000.000000+000".into();
    assert!(close(&reused).is_err());
    arrange(&[first.clone(), second.clone()], 2, 2, None).unwrap();
    wait_for(
        "placement differs for the two windows in each environment",
        || {
            let first = find_test_instance(&a, 2)?;
            let second = find_test_instance(&b, 2)?;
            (first.windows[0].bounds != first.windows[1].bounds
                && second.windows[0].bounds != second.windows[1].bounds)
                .then_some(())
        },
    );
    let saved = find_test_instance(&a, 2).unwrap().windows;
    close(&first).unwrap();
    let mut last = String::new();
    wait_for(
        "enhanced main process and background processes exit",
        || {
            let current = scan().unwrap();
            let use_state = directory_in_use(&a, &current);
            let state = format!(
                "{use_state:?}, main process present: {}",
                current.iter().any(|instance| instance.pid == first.pid)
            );
            if state != last {
                eprintln!("Fixture close probe: {state}");
                last = state;
            }
            matches!(use_state, Ok(false)).then_some(())
        },
    );
    assert_eq!(find_test_instance(&b, 2).unwrap().pid, second.pid);
    eprintln!("Closing A leaves B and its two windows running.");
    launch_test_browser(&exe, &a, true, true);
    let restored = wait_for("restored Chrome windows", || find_test_instance(&a, 2));
    wait_for(
        "Chrome native restore returns the saved collection of pages",
        || (page_targets(&restored).ok()? == pages).then_some(()),
    );
    let restored = wait_for("restored Chrome windows have matching titles", || {
        let candidate = find_test_instance(&a, 2)?;
        (match_layout(&candidate.windows, &saved).len() == saved.len()).then_some(candidate)
    });
    restore_windows(&restored, &saved).unwrap();
    wait_for("restored windows have the saved normal positions", || {
        let candidate = find_test_instance(&a, 2)?;
        let matched = match_layout(&candidate.windows, &saved);
        let close = |observed: i32, expected: i32| observed.abs_diff(expected) <= 32;
        (matched.len() == saved.len()
            && matched.iter().all(|(current, old)| {
                close(current.normal_bounds.x, old.normal_bounds.x)
                    && close(current.normal_bounds.y, old.normal_bounds.y)
                    && close(current.normal_bounds.width, old.normal_bounds.width)
                    && close(current.normal_bounds.height, old.normal_bounds.height)
            }))
        .then_some(())
    });
    close(&restored).unwrap();
    close(&second).unwrap();
    wait_for("both test data roots no longer in use", || {
        let current = scan().unwrap();
        (matches!(directory_in_use(&a, &current), Ok(false))
            && matches!(directory_in_use(&b, &current), Ok(false)))
        .then_some(())
    });
    let zip_path = directory.join("full-test.zip");
    let restored_root = directory.join("环境 备份恢复");
    let password = Some("chrome-desk-smoke-test");
    crate::backup::export(
        &zip_path,
        password,
        &serde_json::json!({"fixture": true}),
        &[crate::backup::Source {
            id: "fixture".into(),
            root: a.clone(),
        }],
        &mut || Ok(()),
    )
    .unwrap();
    crate::backup::restore(&zip_path, password, "fixture", &restored_root, &mut || {
        Ok(())
    })
    .unwrap();
    for file in ["Local State", "Default/Preferences"] {
        assert_eq!(
            fs::read(a.join(file)).unwrap(),
            fs::read(restored_root.join(file)).unwrap()
        );
    }
    eprintln!(
        "The real Chrome Local State and Default Preferences round-tripped through an encrypted ZIP."
    );
    fixture.close_and_remove().unwrap();
}
