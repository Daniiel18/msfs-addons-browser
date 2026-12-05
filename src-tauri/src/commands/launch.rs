//! (02/11) Stage 6 — startup sequence commands.

use tauri::State;

use crate::dispatch::DispatchChanges;
use crate::launch_flow::{self, DetectedApp, LaunchRun, LaunchSequence, LaunchStep, SimInfo};
use crate::AppState;

/// The sequences (the first time, with the example ones).
#[tauri::command]
pub async fn launch_sequences(state: State<'_, AppState>) -> Result<Vec<LaunchSequence>, String> {
    launch_flow::list(&state.db).await.map_err(|e| e.to_string())
}

/// Saves a sequence and returns the new list.
#[tauri::command]
pub async fn launch_sequence_save(
    state: State<'_, AppState>,
    sequence: LaunchSequence,
) -> Result<Vec<LaunchSequence>, String> {
    launch_flow::save(&state.db, sequence).await.map_err(|e| e.to_string())?;
    launch_flow::list(&state.db).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn launch_sequence_delete(state: State<'_, AppState>, id: i64) -> Result<Vec<LaunchSequence>, String> {
    launch_flow::delete(&state.db, id).await.map_err(|e| e.to_string())?;
    launch_flow::list(&state.db).await.map_err(|e| e.to_string())
}

/// Simulation apps found on the PC.
#[tauri::command]
pub async fn launch_detected_apps() -> Result<Vec<DetectedApp>, String> {
    tokio::task::spawn_blocking(launch_flow::detect_apps)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn launch_sim_info() -> Result<SimInfo, String> {
    Ok(launch_flow::sim_info().await)
}

/// Starts a sequence (`test_all` = «Test all»). `changes`: already
/// confirmed addons, which are applied before opening anything.
#[tauri::command]
pub async fn launch_run(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    sequence_id: i64,
    test_all: bool,
    changes: Option<DispatchChanges>,
) -> Result<LaunchRun, String> {
    launch_flow::run(app, &state.db, sequence_id, test_all, changes)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn launch_status() -> Option<LaunchRun> {
    launch_flow::status()
}

#[tauri::command]
pub fn launch_cancel() {
    launch_flow::cancel();
}

/// «Continue now»: stops waiting at the current step.
#[tauri::command]
pub fn launch_skip_wait() {
    launch_flow::skip_wait();
}

/// (05/12) The sequence that opened the sim for this flight, if any (the
/// interrupted-flight notice reopens the sim with it).
#[tauri::command]
pub async fn launch_sequence_for_flight(state: State<'_, AppState>, flight_id: i64) -> Result<Option<i64>, String> {
    let started: Option<String> = sqlx::query_scalar("SELECT started_at FROM flight_log WHERE id = ?1")
        .bind(flight_id)
        .fetch_optional(&state.db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(match started {
        Some(s) => launch_flow::sequence_for_flight(&state.db, &s).await,
        None => None,
    })
}

/// «Test»: opens only that step, now.
#[tauri::command]
pub async fn launch_test_step(state: State<'_, AppState>, step: LaunchStep) -> Result<String, String> {
    launch_flow::test_step(&state.db, step).await.map(str::to_string).map_err(|e| e.to_string())
}

/// (07/11) Stage F: the scripts of these steps that do not yet have your permission.
#[tauri::command]
pub async fn launch_scripts_pending(
    state: State<'_, AppState>,
    steps: Vec<LaunchStep>,
) -> Result<Vec<launch_flow::ScriptPermission>, String> {
    Ok(launch_flow::scripts_pending(&state.db, &steps).await)
}

/// You give permission to those versions of the scripts.
#[tauri::command]
pub async fn launch_scripts_approve(state: State<'_, AppState>, hashes: Vec<String>) -> Result<(), String> {
    launch_flow::approve_scripts(&state.db, hashes).await.map_err(|e| e.to_string())
}
