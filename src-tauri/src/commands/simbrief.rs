use crate::simbrief::{self, SimBriefFlight, SimBriefRefreshResult};
use crate::AppState;

#[tauri::command]
pub async fn get_simbrief_pilot_id(
    state: tauri::State<'_, AppState>,
) -> Result<Option<String>, String> {
    simbrief::get_pilot_id(&state.db).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_simbrief_pilot_id(
    pilot_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let trimmed = pilot_id.trim();
    if trimmed.is_empty() {
        return Err(crate::tr!("simbrief.pilotIdEmpty"));
    }
    simbrief::set_pilot_id(&state.db, trimmed)
        .await
        .map_err(|e| e.to_string())
}

/// Downloads the latest SimBrief OFP and persists it if it is new.
/// If there is no `simbrief_pilot_id` configured in settings, it returns
/// an error so that the UI asks the user to configure it.
#[tauri::command]
pub async fn refresh_simbrief(
    state: tauri::State<'_, AppState>,
) -> Result<SimBriefRefreshResult, String> {
    let pilot_id = simbrief::get_pilot_id(&state.db)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| crate::tr!("simbrief.configurePilotIdRefresh"))?;
    simbrief::refresh_latest(&state.db, &state.http, &pilot_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_simbrief_flights(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<SimBriefFlight>, String> {
    let mut rows = simbrief::list_flights(&state.db)
        .await
        .map_err(|e| e.to_string())?;
    // (19/10) The UI (OFP list, Home, map, pre-flight) only sees MY OFPs:
    // same ownership rule as the link + those marked "Not mine".
    let owner = simbrief::ownership_filter(&state.db).await;
    rows.retain(|r| simbrief::ofp_is_mine(r, &owner));
    Ok(rows)
}

/// (19/10) UNFILTERED list (shared SimBrief account). Only to
/// locate the RIVAL's plan in the Crew VS panel; the rest of the UI uses
/// `list_simbrief_flights` (only my OFPs).
#[tauri::command]
pub async fn list_simbrief_flights_all(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<SimBriefFlight>, String> {
    simbrief::list_flights(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (19/10) "Not mine" button: excludes the OFP forever (and unlinks it
/// from the flight in progress if it was linked).
#[tauri::command]
pub async fn simbrief_exclude_ofp(
    ofp_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    simbrief::exclude_ofp(&state.db, &ofp_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_simbrief_flight(
    ofp_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    simbrief::delete_flight(&state.db, &ofp_id)
        .await
        .map_err(|e| e.to_string())
}

