//! (v8.3 · Stage 6.2a) Tauri commands for OpenSky real flights.

use crate::aircraft_db::{self, AirlineFleet};
use crate::opensky::{self, OpenSkyStatus, SyncReport};
use crate::AppState;

/// (v8.3 · Stage 6.2b) An airline's real fleet (seen flying in 30
/// days + the user's aircraft).
#[tauri::command]
pub async fn airline_fleet(
    state: tauri::State<'_, AppState>,
    airline_icao: String,
) -> Result<AirlineFleet, String> {
    aircraft_db::fleet(&state.db, &airline_icao)
        .await
        .map_err(|e| e.to_string())
}

/// State of the connection and of the real-flights download.
#[tauri::command]
pub async fn opensky_status(state: tauri::State<'_, AppState>) -> Result<OpenSkyStatus, String> {
    opensky::status(&state.db).await.map_err(|e| e.to_string())
}

/// (v8.3) Tests and saves the activation code for the OpenSky keys.
/// If it works, it starts a download round in the background right away.
#[tauri::command]
pub async fn opensky_set_activation(
    state: tauri::State<'_, AppState>,
    code: String,
) -> Result<OpenSkyStatus, String> {
    opensky::set_activation(&state.db, &code)
        .await
        .map_err(|e| e.to_string())?;
    let (pool, http) = (state.db.clone(), state.http.clone());
    tauri::async_runtime::spawn(async move { opensky::run_cycle(&pool, &http).await });
    opensky::status(&state.db).await.map_err(|e| e.to_string())
}

/// (05/12) Switches OpenSky real flights on or off. Switching on starts a
/// download round in the background right away.
#[tauri::command]
pub async fn opensky_set_enabled(state: tauri::State<'_, AppState>, on: bool) -> Result<OpenSkyStatus, String> {
    opensky::set_enabled(&state.db, on).await.map_err(|e| e.to_string())?;
    if on && opensky::is_configured() {
        let (pool, http) = (state.db.clone(), state.http.clone());
        tauri::async_runtime::spawn(async move { opensky::run_cycle(&pool, &http).await });
    }
    opensky::status(&state.db).await.map_err(|e| e.to_string())
}

/// Downloads the pending windows now (without waiting for the 30 min sync).
#[tauri::command]
pub async fn opensky_sync_now(state: tauri::State<'_, AppState>) -> Result<SyncReport, String> {
    opensky::sync(&state.db, &state.http)
        .await
        .map_err(|e| e.to_string())
}
