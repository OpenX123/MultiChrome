use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub handle: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_digest: Option<String>,
    pub bounds: Bounds,
    pub normal_bounds: Bounds,
    pub state: String,
    pub monitor_id: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Instance {
    pub root: Option<PathBuf>,
    pub exe: PathBuf,
    pub pid: u32,
    pub created: String,
    pub windows: Vec<Window>,
}

#[derive(Clone, Debug)]
pub struct Shortcut {
    pub exe: PathBuf,
    pub root: PathBuf,
    pub profile: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Monitor {
    pub id: String,
    pub label: String,
    pub bounds: Bounds,
    pub primary: bool,
}

#[cfg(windows)]
mod runtime;
#[cfg(windows)]
pub use runtime::*;

pub fn window_title_digest(title: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    let trimmed = title.trim();
    (!trimmed.is_empty()).then(|| format!("{:x}", Sha256::digest(trimmed.as_bytes())))
}
