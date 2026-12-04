use multichrome::NativeDesktop;
use serde_json::Value;
use std::path::PathBuf;

#[derive(Clone)]
pub(crate) struct Backend(NativeDesktop);

impl Backend {
    pub(crate) fn open(data_dir: PathBuf, restore_on_start: bool) -> Result<Self, String> {
        let desktop = NativeDesktop::open(data_dir)?;
        desktop.start_background(restore_on_start);
        Ok(Self(desktop))
    }

    pub(crate) fn request(&self, request: Value) -> Result<Value, String> {
        self.0.request(request)
    }

    pub(crate) fn reserve_update(&self) -> Result<(), String> {
        self.0.reserve_update().map(|_| ())
    }

    pub(crate) fn release_update(&self) {
        self.0.release_update();
    }

    pub(crate) fn compact_mode(&self) -> Result<bool, String> {
        self.0.compact_mode()
    }

    pub(crate) fn save_compact_mode(&self, compact: bool) -> Result<(), String> {
        self.0.save_compact_mode(compact)
    }

    pub(crate) fn minimize_to_tray(&self) -> bool {
        self.0.minimize_to_tray().unwrap_or(false)
    }

    pub(crate) fn account_sort_mode(&self) -> String {
        self.0.account_sort_mode().unwrap_or_else(|_| "name".into())
    }

    pub(crate) fn account_view(&self) -> Result<Option<Value>, String> {
        self.0.account_view()
    }

    pub(crate) fn save_account_view(&self, view: &Value) -> Result<(), String> {
        self.0.save_account_view(view)
    }
}
