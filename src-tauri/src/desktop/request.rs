use crate::{
    backup::BackupMode,
    store::{Environment, Group, Settings},
};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentInput {
    #[serde(flatten)]
    pub environment: Environment,
    #[serde(default)]
    pub create_directory: bool,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Start,
    Close,
    Focus,
    ForceClose,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "启动 Chrome",
            Self::Close => "正常关闭 Chrome",
            Self::Focus => "定位窗口",
            Self::ForceClose => "强制结束 Chrome",
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountAction {
    Open,
    Archive,
    Restore,
    Move,
}

#[derive(Deserialize)]
pub struct Destination {
    pub id: String,
    pub path: PathBuf,
}

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Request {
    State,
    Scan,
    OpenProfile {
        chrome_exe_path: PathBuf,
        user_data_dir: PathBuf,
        profile_directory: String,
    },
    OperateAccounts {
        ids: Vec<String>,
        action: AccountAction,
        group_id: Option<String>,
    },
    ReorderAccounts {
        ids: Vec<String>,
    },
    SaveEnvironment {
        environment: EnvironmentInput,
    },
    ImportShortcut {
        path: PathBuf,
    },
    RemoveEnvironments {
        ids: Vec<String>,
    },
    SaveGroup {
        group: Group,
    },
    RemoveGroup {
        id: String,
    },
    MoveEnvironments {
        ids: Vec<String>,
        group_id: Option<String>,
    },
    Operate {
        action: Action,
        ids: Vec<String>,
        window_handle: Option<String>,
    },
    Arrange {
        ids: Vec<String>,
        rows: u32,
        columns: u32,
        monitor_id: Option<String>,
    },
    SaveSettings {
        settings: Settings,
    },
    SaveSnapshot {
        name: String,
    },
    RestoreSnapshot {
        id: String,
    },
    CancelJob {
        id: String,
    },
    EstimateBackup {
        ids: Vec<String>,
        path: Option<PathBuf>,
        #[serde(default)]
        mode: BackupMode,
    },
    BackupDestinationSpace {
        path: PathBuf,
    },
    ExportBackup {
        path: PathBuf,
        password: Option<String>,
        ids: Option<Vec<String>>,
        #[serde(default)]
        mode: BackupMode,
        #[serde(default)]
        close_running: bool,
        #[serde(default)]
        reopen: bool,
    },
    InspectBackup {
        path: PathBuf,
        password: Option<String>,
    },
    RestoreBackup {
        path: PathBuf,
        password: Option<String>,
        import_config: bool,
        destinations: Vec<Destination>,
    },
    RollbackConfig,
}
