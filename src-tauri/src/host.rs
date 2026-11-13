//! This shell as pado-core sees it: the Tauri app's data folder, native dialogs and events.
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager};

pub struct TauriHost(pub AppHandle);

impl pado_core::Host for TauriHost {
    fn data_dir(&self) -> Result<PathBuf, String> {
        self.0.path().app_local_data_dir().map_err(|e| e.to_string())
    }

    fn confirm(&self, ask: &pado_core::Confirm) -> bool {
        use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
        self.0
            .dialog()
            .message(ask.text)
            .title(ask.title)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(ask.ok.into(), ask.cancel.into()))
            .blocking_show()
    }

    fn emit(&self, event: &str, payload: serde_json::Value) {
        let _ = self.0.emit(event, payload);
    }
}
