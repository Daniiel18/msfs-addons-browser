//! (#22) Own flight autosave: settings and the saves of a flight.

use crate::flight_autosave::{self, AutosaveConfig, FlightSave};
use crate::AppState;

#[tauri::command]
pub async fn autosave_config(state: tauri::State<'_, AppState>) -> Result<AutosaveConfig, String> {
    Ok(flight_autosave::load_config(&state.db).await)
}

/// Stores the settings (clamped to sane values) and applies them at once.
#[tauri::command]
pub async fn autosave_set_config(
    config: AutosaveConfig,
    state: tauri::State<'_, AppState>,
) -> Result<AutosaveConfig, String> {
    flight_autosave::save_config(&state.db, config).await.map_err(|e| e.to_string())
}

/// The saves of a flight, newest first.
#[tauri::command]
pub async fn flight_saves(flight_id: i64, state: tauri::State<'_, AppState>) -> Result<Vec<FlightSave>, String> {
    flight_autosave::list(&state.db, flight_id).await.map_err(|e| e.to_string())
}

/// Folders Settings opens: SimFleet's saves and PMDG's panel states.
#[tauri::command]
pub fn autosave_folders(state: tauri::State<'_, AppState>) -> flight_autosave::AutosaveFolders {
    flight_autosave::folders(&state.data_dir)
}

/// (05/12) The pilot picks the saves folder (`None`: back to the default
/// inside the sim's folder).
#[tauri::command]
pub async fn autosave_set_dir(
    path: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<flight_autosave::AutosaveFolders, String> {
    let dir = path.map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).map(std::path::PathBuf::from);
    flight_autosave::set_dir(&state.db, dir).await.map_err(|e| e.to_string())?;
    Ok(flight_autosave::folders(&state.data_dir))
}

/// (05/12) Opens a folder in Windows Explorer (created first when missing),
/// as MSFS_Autosave does.
#[tauri::command]
pub fn autosave_open_dir(path: String) -> Result<(), String> {
    let dir = std::path::PathBuf::from(path.trim());
    if dir.as_os_str().is_empty() {
        return Err("not_found".into());
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::process::Command::new("explorer.exe").arg(&dir).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

/// (05/12) «Save now» for the current flight. Errors: "not_connected".
/// The result arrives as `autosave://saved`.
#[tauri::command]
pub async fn autosave_save_now(
    watcher: tauri::State<'_, crate::simconnect_watcher::SharedState>,
) -> Result<(), String> {
    if !watcher.lock().await.status.simconnect_connected {
        return Err("not_connected".into());
    }
    flight_autosave::request_manual_save();
    Ok(())
}

/// Loads a .FLT in the sim: one of a flight's saves (`flight_id` given, that
/// flight continues) or any file the pilot picked (copied first, never
/// touched). The watcher sends it; the result arrives as `autosave://loaded`.
/// Errors: "not_connected" (no sim), "not_found".
#[tauri::command]
pub async fn autosave_load(
    path: String,
    flight_id: Option<i64>,
    state: tauri::State<'_, AppState>,
    watcher: tauri::State<'_, crate::simconnect_watcher::SharedState>,
) -> Result<(), String> {
    if !watcher.lock().await.status.simconnect_connected {
        return Err("not_connected".into());
    }
    let target = flight_autosave::prepare_for_load(&state.data_dir, std::path::Path::new(&path)).map_err(|e| {
        tracing::warn!(target: "autosave", "cannot prepare {path}: {e:#}");
        if e.to_string() == "not_found" { "not_found".to_string() } else { e.to_string() }
    })?;
    flight_autosave::request_load(flight_autosave::LoadRequest { path: target, flight_id });
    Ok(())
}
