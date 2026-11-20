//! Tauri commands for Google Drive synchronization.
//!
//! They map 1:1 to `crate::cloud_sync` functions. They only deal with:
//!   · Accepting parameters from the frontend.
//!   · Mapping errors to `Result<_, String>` (Tauri serializes).
//!   · Logging via `CmdTimer` for diagnostics.

use crate::cloud_sync::{
    self, CloudConfig, CloudTestReport, DownloadReport, OauthStart, UploadReport,
};
use crate::logger::CmdTimer;
use crate::{cmd_log, AppState};

#[tauri::command]
pub async fn cloud_get_config(
    state: tauri::State<'_, AppState>,
) -> Result<CloudConfig, String> {
    cloud_sync::get_config(&state.db)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cloud_start_oauth(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<OauthStart, String> {
    let _t = CmdTimer::start("cloud_start_oauth");
    cloud_sync::start_oauth(state.db.clone(), state.http.clone(), app)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cloud_disconnect(
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    cmd_log!("cloud_disconnect", "");
    cloud_sync::disconnect(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (v3.5.0 F3) Upload ALL the local content to the cloud. Overwrites
/// the remote snapshot with the current state (all flights, all
/// tracks, all settings with `pref_*`).
#[tauri::command]
pub async fn cloud_upload_all(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<UploadReport, String> {
    let _t = CmdTimer::start("cloud_upload_all");
    cloud_sync::upload_all(&state.db, &state.http, Some(&app))
        .await
        .map_err(|e| e.to_string())
}

/// (v3.5.0 F3) Download ONLY the missing flights from the cloud. Existing
/// local ones are NOT overwritten. Auto-closes any downloaded flight
/// with `ended_at = NULL` to avoid the "FLYING NOW phantom" bug.
#[tauri::command]
pub async fn cloud_download_missing(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<DownloadReport, String> {
    let _t = CmdTimer::start("cloud_download_missing");
    cloud_sync::download_missing(&state.db, &state.http, Some(&app))
        .await
        .map_err(|e| e.to_string())
}

/// (v2.0.2) Step-by-step diagnostic. It never fails — it returns the
/// report with the completed/failed steps so the frontend
/// shows them to the user.
#[tauri::command]
pub async fn cloud_test_connection(
    state: tauri::State<'_, AppState>,
) -> Result<CloudTestReport, String> {
    let _t = CmdTimer::start("cloud_test_connection");
    Ok(cloud_sync::test_connection(&state.db, &state.http).await)
}

/// (v3.5.0) Purges the cloud snapshot — deletes the Drive file
/// and resets `last_sync_at`. Local flights are NOT touched. Returns
/// the counts of the remote snapshot before deleting it for honest
/// feedback to the user.
#[tauri::command]
pub async fn cloud_purge(
    state: tauri::State<'_, AppState>,
) -> Result<cloud_sync::PurgeReport, String> {
    let _t = CmdTimer::start("cloud_purge");
    cloud_sync::purge(&state.db, &state.http)
        .await
        .map_err(|e| e.to_string())
}

// ─── (v2.0.1) Folder sync — alternativa simple a OAuth ────────────────────────

