//! Tauri commands for `flight_log`.
//!
//! Exposed to the frontend to list the history, read a flight's
//! trace, delete entries and populate with demo data for
//! UI validation without needing MSFS running.

use crate::flight_log::{
    self, FlightLogEntry, FlightTrackPoint, UpdateEntryInput,
};
use crate::vas_acars::{self, VasImportReport};
use crate::simconnect_watcher::FlightStatus;
use crate::AppState;
use serde::Deserialize;
use tauri::Manager;

#[tauri::command]
pub async fn list_flight_log(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<FlightLogEntry>, String> {
    flight_log::list_entries(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (v6 #2a) Hangar analytics — top aircraft by registration, most
/// frequented airports, accumulated miles/time and wear health (FPM).
#[tauri::command]
pub async fn hangar_analytics(
    state: tauri::State<'_, AppState>,
) -> Result<flight_log::HangarAnalytics, String> {
    flight_log::hangar_analytics(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (26/10) Card of an aircraft type, an airline or some destinations of the
/// Hangar panels.
#[tauri::command]
pub async fn hangar_insight(
    filter: flight_log::InsightFilter,
    state: tauri::State<'_, AppState>,
) -> Result<flight_log::HangarInsight, String> {
    flight_log::hangar_insight(&state.db, &filter)
        .await
        .map_err(|e| e.to_string())
}

/// (v6 #2a) Pilot profile + level/XP (identity by email, XP by points).
#[tauri::command]
pub async fn pilot_profile(
    state: tauri::State<'_, AppState>,
) -> Result<flight_log::PilotProfile, String> {
    flight_log::pilot_profile(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (04/12) Pilot name: where it stands (ask on first start?).
#[tauri::command]
pub async fn pilot_name_state(state: tauri::State<'_, AppState>) -> Result<crate::pilot_name::PilotNameState, String> {
    Ok(crate::pilot_name::state(&state.db, &state.data_dir).await)
}

/// (04/12) Saves the pilot name (empty: the Google name) and returns the
/// profile with it; every view listening to `pilot://profile` reloads.
#[tauri::command]
pub async fn pilot_name_set(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    name: String,
) -> Result<flight_log::PilotProfile, String> {
    use tauri::Emitter;
    crate::pilot_name::set(&state.db, &state.data_dir, &name).await.map_err(|e| e.to_string())?;
    let profile = flight_log::pilot_profile(&state.db).await.map_err(|e| e.to_string())?;
    let _ = app.emit("pilot://profile", &profile);
    Ok(profile)
}

/// (v4.23.0) INTERRUPTED flights (status='partial', unreviewed) — the
/// frontend shows a modal for each one on opening the app asking
/// whether to keep or delete it.
#[tauri::command]
pub async fn list_incomplete_flights(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<FlightLogEntry>, String> {
    flight_log::list_unacked_partial(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (v4.23.0) "Keep" an incomplete flight: it becomes completed (visible
/// in the FlightBook with its partial track) and isn't asked about again.
#[tauri::command]
pub async fn keep_partial_flight(
    id: i64,
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<(), String> {
    use tauri::Emitter;
    // (#11) A flight whose sim ended mid-flight is still open: it is closed
    // as partial first, as the watcher would have done on reconnecting far away.
    if flight_log::interrupted_flight(&state.db).await == Some(id) {
        flight_log::close_flight_as_partial(&state.db, id)
            .await
            .map_err(|e| e.to_string())?;
        let _ = flight_log::clear_interrupted(&state.db).await;
        crate::mx::flight_closed(&state.db, &app, id, None).await;
    }
    flight_log::keep_partial_flight(&state.db, id)
        .await
        .map_err(|e| e.to_string())?;
    let _ = app.emit("flightlog://changed", ());
    Ok(())
}

/// Returns the real polyline (list of track points every ~10s)
/// for the indicated flight. The UI invokes it on clicking a flight in
/// the FlightBook list to show the real route on the map
/// instead of the approximate great-circle.
#[tauri::command]
pub async fn get_flight_track(
    flight_id: i64,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<FlightTrackPoint>, String> {
    flight_log::list_track_for_flight(&state.db, flight_id)
        .await
        .map_err(|e| e.to_string())
}

// (v6.2.18) `get_flight_weather` REMOVED: the Weather button/modal of the
// FlightBook was removed in v6.2.7 and the frontend never called it again. With it
// go `flight_log::WeatherSample`, `list_weather_for_flight` and the
// `openmeteo` module (historical weather reconstruction), which were left dead.

/// (v3.26.0 — P7.10) Analyzes the flight's trace and returns the damage
/// verdict (CLEAN / STRESSED / DAMAGED) based on overspeed, stall, oil
/// pressure and G-force. "no_data" for old / VAS flights that
/// didn't capture these simvars.
#[tauri::command]
pub async fn analyze_flight_damage(
    flight_id: i64,
    state: tauri::State<'_, AppState>,
) -> Result<crate::damage::DamageReport, String> {
    crate::damage::analyze(&state.db, flight_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_flight_log_entry(
    id: i64,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    flight_log::delete_entry(&state.db, id)
        .await
        .map_err(|e| e.to_string())?;
    if flight_log::interrupted_flight(&state.db).await == Some(id) {
        let _ = flight_log::clear_interrupted(&state.db).await;
    }
    // (v6.2.18) Notifies the views (FlightBook, dashboard) — before only
    // force_close emitted the event and the rest was left outdated.
    use tauri::Emitter;
    let _ = app.emit("flightlog://changed", ());
    Ok(())
}

/// Input for `update_flight_log_entry` from the frontend. Each
/// field is optional — `None` means "don't touch". The frontend
/// only sends the fields the user actually edited.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateEntryDto {
    pub flight_time_s: Option<i64>,
    pub passengers: Option<i64>,
    pub cargo_kg: Option<i64>,
    pub fuel_used_kg: Option<i64>,
    pub departure_gate: Option<String>,
    pub arrival_gate: Option<String>,
    pub aircraft_registration: Option<String>,
    /// (v4.0.0 — P6.2) Editable origin and destination — the watcher
    /// sometimes detects the spawn ICAO wrongly or the VAS flight imports
    /// with anomalous ICAOs. The user corrects them here.
    pub origin_icao: Option<String>,
    pub destination_icao: Option<String>,
    /// (19/10) Editable flight no. and callsign (sometimes mistyped in
    /// SimBrief). Empty string = clear.
    pub flight_number: Option<String>,
    pub callsign: Option<String>,
}

/// Edits fields manually — used by the "Edit" button of the flight's
/// detail panel. Lets the user correct what the
/// watcher detected wrongly (wrong gate, block time inflated by
/// an undetected pause in old versions, passengers without GSX).
#[tauri::command]
pub async fn update_flight_log_entry(
    app: tauri::AppHandle,
    id: i64,
    input: UpdateEntryDto,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    use tauri::Emitter;
    let mapped = UpdateEntryInput {
        flight_time_s: input.flight_time_s,
        passengers: input.passengers,
        cargo_kg: input.cargo_kg,
        fuel_used_kg: input.fuel_used_kg,
        departure_gate: input.departure_gate,
        arrival_gate: input.arrival_gate,
        aircraft_registration: input.aircraft_registration,
        origin_icao: input.origin_icao,
        destination_icao: input.destination_icao,
        flight_number: input.flight_number,
        callsign: input.callsign,
    };
    flight_log::update_entry(&state.db, id, &mapped)
        .await
        .map_err(|e| e.to_string())?;
    if mapped.passengers.is_some()
        || mapped.cargo_kg.is_some()
        || mapped.fuel_used_kg.is_some()
        || mapped.origin_icao.is_some()
        || mapped.destination_icao.is_some()
        || mapped.callsign.is_some()
    {
        let pool = state.db.clone();
        tokio::spawn(async move {
            if let Err(e) = crate::airline_economy::recompute(&pool).await {
                tracing::warn!(target: "economy", "recompute after editing flight: {e:#}");
            }
        });
    }
    let _ = app.emit("flightlog://changed", ());
    Ok(())
}

/// Returns the watcher's current state: is MSFS running? which
/// flight fits as "active"? The watcher emits events when it
/// changes, but the frontend also needs a getter for the
/// initial mount.
#[tauri::command]
pub async fn get_flight_status(app: tauri::AppHandle) -> Result<FlightStatus, String> {
    let state = app
        .try_state::<crate::simconnect_watcher::SharedState>()
        .ok_or_else(|| "watcher state no inicializado".to_string())?;
    let guard = state.lock().await;
    Ok(guard.status.clone())
}

// =============================================================================
// (v3.5.0 + F2) VAS-ACARS import — fallback when user has no MSFS logbook
// =============================================================================

/// Deletes ALL flights of a specific source (`source` field).
/// Used by the "Delete all imported flights" button in Settings
/// to clean up erroneous imports during trial and error without touching
/// the SimConnect captures (source='simconnect').
///
/// Returns `(flights_deleted, tracks_deleted)` for UI feedback.
/// Tracks are deleted by CASCADE in the schema — we count them before
/// to show the total.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteBySourceReport {
    pub flights_deleted: u64,
    pub tracks_deleted: u64,
}

#[tauri::command]
pub async fn delete_flights_by_source(
    source: String,
    state: tauri::State<'_, AppState>,
) -> Result<DeleteBySourceReport, String> {
    tracing::warn!(
        target: "flight_log",
        "delete_flights_by_source invoked: source={}",
        source
    );
    let (flights, tracks) = flight_log::delete_by_source(&state.db, &source)
        .await
        .map_err(|e| {
            tracing::error!(target: "flight_log", "delete_by_source failed: {}", e);
            e.to_string()
        })?;
    tracing::info!(
        target: "flight_log",
        "deleted {} flights ({} tracks) from source={}",
        flights, tracks, source
    );
    Ok(DeleteBySourceReport {
        flights_deleted: flights,
        tracks_deleted: tracks,
    })
}

/// Imports all VAS-ACARS `.bin` files into `flight_log`. Deduplicates by
/// `external_id` (UUID = filename), so pressing again doesn't generate dupes.
///
/// V1 limitations:
///   · We only extract **origin** (resolved via nearest-airport over
///     the spawn position). The destination stays NULL — the ICAOs don't
///     live in the `.bin` (see the `vas_acars` module doc).
///   · The aircraft is recognized by patterns in the `aircraft.CFG` path
///     (Fenix, PMDG, iniBuilds, FBW, Aerosoft, Headwind). If there is no
///     match, fallback to the livery name.
#[tauri::command]
pub async fn vas_acars_import(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<VasImportReport, String> {
    use tauri::Emitter;
    tracing::info!(target: "vas_acars", "import invoked");
    let report = vas_acars::import_all(&state.db, Some(&app))
        .await
        .map_err(|e| {
            tracing::error!(target: "vas_acars", "import failed: {}", e);
            e.to_string()
        })?;

    // (v3.6.5 fix L1) Emit `flightlog://changed` so the frontend store
    // refreshes entries AND airlines. Without this, the airline chips
    // didn't reappear after re-importing (the user reported it:
    // "when I import again the tags don't show up again").
    // The SimConnect watcher emits this event at finish_flight, but
    // the VAS import path omitted it — the universal subscription in
    // useFlightLogStore.bootstrap calls both reload() and
    // reloadAirlines() on receiving it.
    let _ = app.emit("flightlog://changed", ());

    // (v3.6.1 fix I5) Auto-upload to the cloud after the batch — if the
    // user is connected to Google Drive. That is what they asked for:
    // "the score syncs to the cloud automatically". We do it
    // ONCE at the end of the batch (not per flight) so as not to spam the
    // API. Errors are logged + emitted as a `score:upload:error` event
    // but do NOT abort the import (the data is already persisted locally).
    if report.imported_count > 0 || report.updated_count > 0 {
        let pool_c = state.db.clone();
        let http_c = state.http.clone();
        let app_c = app.clone();
        tokio::spawn(async move {
            let _ = app_c.emit(
                "score:upload:started",
                &serde_json::json!({ "source": "vas-acars-batch" }),
            );
            match crate::cloud_sync::upload_all(&pool_c, &http_c, None).await {
                Ok(rep) => {
                    tracing::info!(
                        target: "vas_acars",
                        "auto-upload after VAS import OK: {:?}", rep
                    );
                    let _ = app_c.emit("score:upload:success", &rep);
                }
                Err(e) => {
                    tracing::warn!(
                        target: "vas_acars",
                        "auto-upload after VAS import failed (probably not connected to cloud — ignoring): {:#}",
                        e
                    );
                    // We don't emit an error if the user isn't connected
                    // — it would be noise. Only if connected and the upload failed.
                }
            }
        });
    }

    Ok(report)
}

/// (v7) Progress of all achievements, computed from the flight history.
#[tauri::command]
pub async fn list_achievements(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<crate::achievements::AchievementProgress>, String> {
    crate::achievements::compute_achievements(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (04/12) Crew VS friends: the pilot's crew (identity, friend code, friends).
#[tauri::command]
pub async fn crew_get(state: tauri::State<'_, AppState>) -> Result<crate::crew::CrewState, String> {
    crate::crew::get(&state.db, &state.data_dir).await
}

#[tauri::command]
pub async fn crew_add(state: tauri::State<'_, AppState>, code: String) -> Result<crate::crew::CrewState, String> {
    crate::crew::add(&state.db, &state.data_dir, &code).await
}

#[tauri::command]
pub async fn crew_respond(
    state: tauri::State<'_, AppState>,
    identity: String,
    accept: bool,
) -> Result<crate::crew::CrewState, String> {
    crate::crew::respond(&state.db, &state.data_dir, &identity, accept).await
}

/// (04/12) Friends' activity panel: live status and latest flight of each friend.
#[tauri::command]
pub async fn crew_activity(state: tauri::State<'_, AppState>) -> Result<serde_json::Value, String> {
    crate::crew::activity(&state.data_dir).await
}

#[tauri::command]
pub async fn crew_remove(state: tauri::State<'_, AppState>, identity: String) -> Result<crate::crew::CrewState, String> {
    crate::crew::remove(&state.db, &state.data_dir, &identity).await
}
