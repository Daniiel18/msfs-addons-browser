//! (16/11) AMD Adrenalin fix commands (Settings).

use tauri::{AppHandle, Emitter, State};

use crate::AppState;

#[cfg(windows)]
use crate::adrenalin::{self, LineView, RunView, Status, Trigger};

#[cfg(windows)]
#[tauri::command]
pub async fn adrenalin_status(state: State<'_, AppState>) -> Result<Status, String> {
    Ok(adrenalin::status(&state.db).await)
}

/// Latest checks, most recent first.
#[cfg(windows)]
#[tauri::command]
pub async fn adrenalin_runs(state: State<'_, AppState>, limit: Option<i64>) -> Result<Vec<RunView>, String> {
    adrenalin::runs(&state.db, limit.unwrap_or(50).clamp(1, 500)).await.map_err(|e| e.to_string())
}

#[cfg(windows)]
#[tauri::command]
pub async fn adrenalin_set_enabled(app: AppHandle, state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    adrenalin::set_enabled(&state.db, enabled).await.map_err(|e| e.to_string())?;
    let _ = app.emit("adrenalin://changed", 0);
    Ok(())
}

/// Checks now. `Err` with the reason if it could not be checked.
#[cfg(windows)]
#[tauri::command]
pub async fn adrenalin_run_now(app: AppHandle, state: State<'_, AppState>) -> Result<RunView, String> {
    adrenalin::run_and_log(&app, &state.db, Trigger::Manual).await
}

/// Saves the MSFS graphics settings that Adrenalin currently has.
#[cfg(windows)]
#[tauri::command]
pub async fn adrenalin_save_profile(app: AppHandle) -> Result<(bool, Vec<LineView>), String> {
    let (ok, lines) = tokio::task::spawn_blocking(adrenalin::save_profiles_blocking).await.map_err(|e| e.to_string())?;
    let _ = app.emit("adrenalin://changed", 0);
    Ok((ok, adrenalin::view_lines(&lines)))
}

/// (28/11) The recommended GPU tuning to offer once on this PC, if any.
#[cfg(windows)]
#[tauri::command]
pub async fn adrenalin_gpu_offer(state: State<'_, AppState>) -> Result<Option<adrenalin::gpu_tuning::Offer>, String> {
    Ok(adrenalin::gpu_offer(&state.db).await)
}

/// Applies the recommended GPU tuning for `model` (the pilot said yes).
#[cfg(windows)]
#[tauri::command]
pub async fn adrenalin_gpu_offer_apply(app: AppHandle, model: String) -> Result<(bool, Vec<LineView>), String> {
    let (ok, lines) = tokio::task::spawn_blocking(move || adrenalin::apply_gpu_preset_blocking(&model))
        .await
        .map_err(|e| e.to_string())?;
    let _ = app.emit("adrenalin://changed", 0);
    Ok((ok, adrenalin::view_lines(&lines)))
}

/// «Don't ask again» for that card model on this PC.
#[cfg(windows)]
#[tauri::command]
pub async fn adrenalin_gpu_offer_decline(state: State<'_, AppState>, model: String) -> Result<(), String> {
    adrenalin::gpu_offer_decline(&state.db, &model).await.map_err(|e| e.to_string())
}

/// Removes the script's scheduled task (Windows asks for permission). `true` if it is
/// no longer there.
#[cfg(windows)]
#[tauri::command]
pub async fn adrenalin_remove_old_task(app: AppHandle) -> Result<bool, String> {
    let gone = tokio::task::spawn_blocking(adrenalin::system::remove_old_task)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))?;
    let _ = app.emit("adrenalin://changed", 0);
    Ok(gone)
}

/// Grants the permission to fix: creates SimFleet's task that only closes
/// Adrenalin (Windows asks for permission once). `true` if it was created.
#[cfg(windows)]
#[tauri::command]
pub async fn adrenalin_grant_permission(app: AppHandle) -> Result<bool, String> {
    let ok = tokio::task::spawn_blocking(adrenalin::system::grant_close_task)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))?;
    let _ = app.emit("adrenalin://changed", 0);
    Ok(ok)
}

/// Removes that permission (deletes the task; Windows asks for permission). `true` if it is no longer there.
#[cfg(windows)]
#[tauri::command]
pub async fn adrenalin_revoke_permission(app: AppHandle) -> Result<bool, String> {
    let gone = tokio::task::spawn_blocking(adrenalin::system::revoke_close_task)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))?;
    let _ = app.emit("adrenalin://changed", 0);
    Ok(gone)
}

// There is no Adrenalin outside Windows.
#[cfg(not(windows))]
mod other {
    use super::*;
    const NO: &str = "AMD Adrenalin solo existe en Windows";
    #[tauri::command]
    pub async fn adrenalin_status(_state: State<'_, AppState>) -> Result<serde_json::Value, String> {
        Err(NO.into())
    }
    #[tauri::command]
    pub async fn adrenalin_runs(_state: State<'_, AppState>, _limit: Option<i64>) -> Result<Vec<serde_json::Value>, String> {
        Ok(Vec::new())
    }
    #[tauri::command]
    pub async fn adrenalin_set_enabled(_app: AppHandle, _state: State<'_, AppState>, _enabled: bool) -> Result<(), String> {
        Err(NO.into())
    }
    #[tauri::command]
    pub async fn adrenalin_run_now(_app: AppHandle, _state: State<'_, AppState>) -> Result<serde_json::Value, String> {
        Err(NO.into())
    }
    #[tauri::command]
    pub async fn adrenalin_save_profile(_app: AppHandle) -> Result<serde_json::Value, String> {
        Err(NO.into())
    }
    #[tauri::command]
    pub async fn adrenalin_remove_old_task(_app: AppHandle) -> Result<bool, String> {
        Err(NO.into())
    }
    #[tauri::command]
    pub async fn adrenalin_gpu_offer(_state: State<'_, AppState>) -> Result<Option<serde_json::Value>, String> {
        Ok(None)
    }
    #[tauri::command]
    pub async fn adrenalin_gpu_offer_apply(_app: AppHandle, _model: String) -> Result<serde_json::Value, String> {
        Err(NO.into())
    }
    #[tauri::command]
    pub async fn adrenalin_gpu_offer_decline(_state: State<'_, AppState>, _model: String) -> Result<(), String> {
        Err(NO.into())
    }
    #[tauri::command]
    pub async fn adrenalin_grant_permission(_app: AppHandle) -> Result<bool, String> {
        Err(NO.into())
    }
    #[tauri::command]
    pub async fn adrenalin_revoke_permission(_app: AppHandle) -> Result<bool, String> {
        Err(NO.into())
    }
}
#[cfg(not(windows))]
pub use other::*;
