fn main() {
    if std::env::var_os("CARGO_FEATURE_DESKTOP").is_some() {
        let windows = tauri_build::WindowsAttributes::new()
            .app_manifest(include_str!("windows-app-manifest.xml"));
        tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
            .expect("生成 MultiChrome Windows 应用清单失败");
    }
}
