//! (16/11) Comandos del arreglo de AMD Adrenalin (Ajustes).

use tauri::{AppHandle, Emitter, State};

use crate::AppState;

#[cfg(windows)]
use crate::adrenalin::{self, LineView, RunView, Status, Trigger};

#[cfg(windows)]
#[tauri::command]
pub async fn adrenalin_status(state: State<'_, AppState>) -> Result<Status, String> {
    Ok(adrenalin::status(&state.db).await)
}

/// Últimas revisiones, la más reciente primero.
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

/// Revisa ahora. `Err` con el motivo si no se pudo revisar.
#[cfg(windows)]
#[tauri::command]
pub async fn adrenalin_run_now(app: AppHandle, state: State<'_, AppState>) -> Result<RunView, String> {
    adrenalin::run_and_log(&app, &state.db, Trigger::Manual).await
}

/// Guarda los ajustes gráficos de MSFS que tiene ahora Adrenalin.
#[cfg(windows)]
#[tauri::command]
pub async fn adrenalin_save_profile(app: AppHandle) -> Result<(bool, Vec<LineView>), String> {
    let (ok, lines) = tokio::task::spawn_blocking(adrenalin::save_profiles_blocking).await.map_err(|e| e.to_string())?;
    let _ = app.emit("adrenalin://changed", 0);
    Ok((ok, adrenalin::view_lines(&lines)))
}

/// Quita la tarea programada del script (Windows pide permiso). `true` si ya
/// no está.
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

/// Da el permiso para corregir: crea la tarea de SimFleet que solo cierra
/// Adrenalin (Windows pide permiso una vez). `true` si quedó creada.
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

/// Quita ese permiso (borra la tarea; Windows pide permiso). `true` si ya no está.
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

// Fuera de Windows no hay Adrenalin.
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
