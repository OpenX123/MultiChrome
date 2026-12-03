use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=../src-tauri/icons/icon.ico");
    let path = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("multichrome.rc");
    let resource = format!(
        "#define MULTICHROME_VERSION_NUMBER {},{},{},0\n#define MULTICHROME_VERSION_STRING \"{}\"\n{}",
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH"),
        env!("CARGO_PKG_VERSION"),
        include_str!("app.rc"),
    );
    fs::write(&path, resource).expect("无法写入 MultiChrome Windows 资源");
    embed_resource::compile(path, embed_resource::NONE)
        .manifest_required()
        .expect("无法生成 MultiChrome Windows 资源");
}
