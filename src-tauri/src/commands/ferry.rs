//! (v8.3 · Stage 6.1) Tauri commands for aircraft location and transfers.
//! (6.2d) + live state of the real aircraft and reservations.

use crate::ferry::{self, AircraftLocation, Ferry, FerryQuote, Reservation};
use crate::AppState;

/// Where an aircraft is (last landing, real flight or transfer), whether it is on a
/// transfer and, if the build includes OpenSky, whether the real aircraft is flying now.
#[tauri::command]
pub async fn aircraft_location(
    state: tauri::State<'_, AppState>,
    registration: String,
) -> Result<AircraftLocation, String> {
    ferry::location_live(&state.db, &state.http, &registration)
        .await
        .map_err(|e| e.to_string())
}

/// Cost and duration of a transfer between two airports.
#[tauri::command]
pub async fn ferry_quote(
    state: tauri::State<'_, AppState>,
    from_icao: String,
    to_icao: String,
    model: Option<String>,
) -> Result<FerryQuote, String> {
    ferry::quote(&state.db, &from_icao, &to_icao, model.as_deref())
        .await
        .map_err(|e| e.to_string())
}

/// Requests a transfer of the aircraft to `to_icao` (from wherever it is).
#[tauri::command]
pub async fn ferry_request(
    state: tauri::State<'_, AppState>,
    registration: String,
    to_icao: String,
    model: Option<String>,
) -> Result<Ferry, String> {
    ferry::request(&state.db, Some(&state.http), &registration, &to_icao, model.as_deref())
        .await
        .map_err(|e| e.to_string())
}

/// Cancels a requested transfer that has not arrived yet (not charged).
#[tauri::command]
pub async fn ferry_cancel(state: tauri::State<'_, AppState>, id: i64) -> Result<(), String> {
    ferry::cancel(&state.db, id).await.map_err(|e| e.to_string())
}

/// (6.2d) Reserves an aircraft: on landing it stays for the user.
#[tauri::command]
pub async fn aircraft_reserve(
    state: tauri::State<'_, AppState>,
    registration: String,
) -> Result<Reservation, String> {
    ferry::reserve(&state.db, &state.http, &registration)
        .await
        .map_err(|e| e.to_string())
}

/// (6.2d) Cancels an active reservation.
#[tauri::command]
pub async fn aircraft_reservation_cancel(state: tauri::State<'_, AppState>, id: i64) -> Result<(), String> {
    ferry::cancel_reservation(&state.db, id)
        .await
        .map_err(|e| e.to_string())
}
