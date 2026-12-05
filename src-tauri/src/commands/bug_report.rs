//! (04/12) In-app problem reports (#23): thin commands over `bug_report`.

use crate::bug_report::{self, Collected, MyReport, Outcome, ReportInput, ReportReply};
use crate::simconnect_watcher::SharedState;
use crate::AppState;
use tauri::Manager;

/// What a report about `area` would carry (for the pilot to review).
#[tauri::command]
pub async fn bug_report_collect(
    area: String,
    state: tauri::State<'_, AppState>,
    watcher: tauri::State<'_, SharedState>,
) -> Result<Collected, String> {
    Ok(bug_report::collect(&state.db, &state.data_dir, &watcher, &area).await)
}

/// Sends a report (or keeps it to retry later).
#[tauri::command]
pub async fn bug_report_send(
    input: ReportInput,
    state: tauri::State<'_, AppState>,
    watcher: tauri::State<'_, SharedState>,
) -> Result<Outcome, String> {
    bug_report::send(&state.db, &state.data_dir, &watcher, &input).await
}

/// Reports kept for later.
#[tauri::command]
pub fn bug_report_pending(state: tauri::State<'_, AppState>) -> usize {
    bug_report::pending_count(&state.data_dir)
}

/// The pilot's reports with the developer's answers.
#[tauri::command]
pub async fn bug_report_mine(state: tauri::State<'_, AppState>) -> Result<Vec<MyReport>, String> {
    bug_report::mine(&state.data_dir).await
}

/// Marks the developer's answers as read.
#[tauri::command]
pub async fn bug_report_seen(reply_ids: Vec<i64>, state: tauri::State<'_, AppState>) -> Result<(), String> {
    bug_report::mark_seen(&state.data_dir, &reply_ids).await
}

/// The pilot writes to the developer in one of his reports.
#[tauri::command]
pub async fn bug_report_message(id: i64, body: String, state: tauri::State<'_, AppState>) -> Result<ReportReply, String> {
    bug_report::send_message(&state.data_dir, id, &body).await
}

/// The pilot says whether he was satisfied with a resolved report.
#[tauri::command]
pub async fn bug_report_rate(
    id: i64,
    satisfied: bool,
    comment: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    bug_report::rate(&state.data_dir, id, satisfied, comment.as_deref()).await
}

/// PNG data URL of SimFleet's main window as it looks right now.
#[tauri::command]
pub async fn capture_main_window(app: tauri::AppHandle) -> Result<Option<String>, String> {
    use base64::Engine;
    let Some(wv) = app.get_webview("main") else { return Ok(None) };
    let png = crate::commands::flightsim_embed::webview_png(&wv).await;
    Ok(png.map(|b| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(b))))
}
