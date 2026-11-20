use tauri::State;

use crate::cmd_log;
use crate::content_xml::{self, ContentChange, ContentReport};
use crate::AppState;

/// (07/11) Stage F: what the chosen MSFS user's `Content.xml` says.
#[tauri::command]
pub async fn content_report(state: State<'_, AppState>, user: Option<String>) -> Result<ContentReport, String> {
    content_xml::report(&state.db, &state.data_dir, user).await.map_err(|e| e.to_string())
}

/// Applies the marked changes. `stamp` is the fingerprint of the file you saw.
#[tauri::command]
pub async fn content_apply(
    state: State<'_, AppState>,
    user: String,
    stamp: String,
    changes: Vec<ContentChange>,
) -> Result<usize, String> {
    cmd_log!("content_apply", "{user}: {} cambios", changes.len());
    content_xml::apply(&state.db, &state.data_dir, user, stamp, changes)
        .await
        .map_err(|e| e.to_string())
}

/// Goes back to a backup.
#[tauri::command]
pub async fn content_restore(state: State<'_, AppState>, user: String, file: String) -> Result<(), String> {
    cmd_log!("content_restore", "{user}: {file}");
    content_xml::restore(&state.db, &state.data_dir, user, file).await.map_err(|e| e.to_string())
}
