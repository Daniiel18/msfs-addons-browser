//! (19/10) Stage 3 — commands of SimFleet's own Tech Log.

use tauri::State;

use crate::techlog::{TechLogAircraft, TechLogFlight, TlActionRequest, TlActionResult};
use crate::AppState;

/// Maintenance state of a registration in SimFleet's Tech Log (if it doesn't
/// exist, it is registered as a new aircraft). `title` helps choose the profile.
#[tauri::command]
pub async fn mx_aircraft(
    state: State<'_, AppState>,
    registration: String,
    title: Option<String>,
) -> Result<Option<TechLogAircraft>, String> {
    let mut a = crate::mx::store::aircraft_view(&state.db, &registration, title.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    // (23/10) Names, defects and reasons in the app's language.
    if let Some(a) = a.as_mut() {
        crate::tl_i18n::localize_aircraft(a);
    }
    Ok(a)
}

/// Maintenance action (repair, defer, replace, service, check…).
/// `in_flight` error if the aircraft is flying.
#[tauri::command]
pub async fn mx_action(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    request: TlActionRequest,
) -> Result<TlActionResult, String> {
    let mut r = crate::mx::store::action(&state.db, request)
        .await
        .map_err(|e| e.to_string())?;
    r.message = crate::tl_i18n::sentence(&r.message);
    // (23/10) The alerts bell and the panels refresh with this event:
    // without it, a repaired aircraft kept warning until the app was restarted.
    if r.ok {
        use tauri::Emitter;
        let _ = app.emit("mx://changed", 0);
        // Repaired or replaced: its failure is removed from the aircraft.
        crate::mx::failures::changed();
    }
    Ok(r)
}

/// (14/11) Failures SimFleet has set on the aircraft and whether the feature is on.
#[tauri::command]
pub async fn mx_failures_status(state: State<'_, AppState>) -> Result<crate::mx::failures::FailuresStatus, String> {
    Ok(crate::mx::failures::status(&state.db).await)
}

/// (16/11) PMDG's EULA, read from the installed PMDG (`None` if there is none).
#[tauri::command]
pub async fn pmdg_eula() -> Result<Option<crate::mx::pmdg_setup::Eula>, String> {
    tokio::task::spawn_blocking(crate::mx::pmdg_setup::eula)
        .await
        .map_err(|e| e.to_string())
}

/// (16/11) The user accepts PMDG's EULA: from now on SimFleet uses its SDK.
#[tauri::command]
pub async fn pmdg_eula_accept(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    crate::mx::pmdg_setup::accept_eula(&state.db)
        .await
        .map_err(|e| e.to_string())?;
    crate::mx::failures::changed();
    use tauri::Emitter;
    let _ = app.emit("mx://changed", 0);
    Ok(())
}

/// Turns the failures on the aircraft on or off. Turning it off removes the ones SimFleet set.
#[tauri::command]
pub async fn mx_failures_set_enabled(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    crate::mx::failures::set_enabled(&state.db, enabled)
        .await
        .map_err(|e| e.to_string())
}

/// Ritmo de desgaste actual (piezas, cabina).
#[tauri::command]
pub async fn mx_get_wear_rates(state: State<'_, AppState>) -> Result<(f64, f64), String> {
    Ok(crate::mx::store::get_wear_rates(&state.db).await)
}

/// Changes the wear rate without jumps in the parts' remaining %.
#[tauri::command]
pub async fn mx_set_wear_rates(
    state: State<'_, AppState>,
    life: f64,
    cabin: f64,
) -> Result<(), String> {
    crate::mx::store::set_wear_rates(&state.db, life, cabin)
        .await
        .map_err(|e| e.to_string())
}

/// Maintenance record of a FlightBook flight.
#[tauri::command]
pub async fn mx_flight(
    state: State<'_, AppState>,
    flight_id: i64,
) -> Result<Option<TechLogFlight>, String> {
    let mut f = crate::mx::store::flight_view(&state.db, flight_id)
        .await
        .map_err(|e| e.to_string())?;
    if let Some(f) = f.as_mut() {
        crate::tl_i18n::localize_flight(f);
    }
    Ok(f)
}
