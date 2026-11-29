//! (19/10) Stage 2 — commands of the sync with Fenix/PMDG TechLog.

use tauri::State;

use crate::techlog::{
    self, TechLogAircraft, TechLogFlight, TlActionRequest, TlActionResult, TlCabin, TlPendingOrder,
    TlReadings, TlSource,
};
use crate::techlog_pages::{
    self, TlCabinPage, TlCockpitPage, TlCockpitRequest, TlFlightDetail, TlFlightsPage, TlSeatInfo,
};
use crate::AppState;

/// TechLog state of a registration (`null` if no TechLog knows it).
#[tauri::command]
pub async fn techlog_aircraft(
    state: State<'_, AppState>,
    registration: String,
) -> Result<Option<TechLogAircraft>, String> {
    let mut a = techlog::aircraft(&registration).await.map_err(|e| e.to_string())?;
    if let Some(a) = a.as_mut() {
        // (29/11) With fixes waiting for the sim: the dispatch once they are
        // applied. Only when the defects explain TechLog's own dispatch, so a
        // reason SimFleet can't see is never hidden.
        if let Ok(cover) = techlog::pending_cover(&state.db, &registration).await {
            if !cover.is_empty() && techlog::dispatch_of_defects(&a.defects).status == a.dispatch.status {
                a.dispatch_pending = Some(techlog::dispatch_after(&a.defects, &a.checks, &cover));
            }
        }
        // (23/10) Names, defects and reasons in the app's language.
        crate::tl_i18n::localize_aircraft(a);
    }
    Ok(a)
}

/// Registrations (normalized) managed by TechLog → SimFleet doesn't apply its
/// own wear to them.
#[tauri::command]
pub async fn techlog_managed_registrations() -> Result<Vec<String>, String> {
    let mut v: Vec<String> = techlog::managed_registrations().await.into_keys().collect();
    v.sort();
    Ok(v)
}

/// Maintenance action in TechLog (repair, defer, service, check…).
/// (20/10) If TechLog is closed it opens it; if it doesn't let you choose the aircraft (the
/// sim has another loaded) the order is queued (`queued: true`).
#[tauri::command]
pub async fn techlog_action(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    request: TlActionRequest,
) -> Result<TlActionResult, String> {
    let reg = request.registration.clone();
    let mut r = techlog::action(&state.db, request)
        .await
        .map_err(|e| e.to_string())?;
    // (24/10) When queued, `message` is a code (`sim_closed`…) that the front translates.
    if !r.queued {
        r.message = crate::tl_i18n::sentence(&r.message);
    }
    // (23/10) Don't rely only on TechLog's live notice (if it switched
    // aircraft for the order, its event may not arrive): the bell and the
    // panels refresh right away.
    if r.ok && !r.queued {
        use tauri::Emitter;
        let _ = app.emit("techlog://changed", reg);
    }
    Ok(r)
}

/// (20/10) Queued orders of a registration.
#[tauri::command]
pub async fn techlog_pending(
    state: State<'_, AppState>,
    registration: String,
) -> Result<Vec<TlPendingOrder>, String> {
    techlog::pending(&state.db, &registration)
        .await
        .map_err(|e| e.to_string())
}

/// (20/10) Removes an order from the queue.
#[tauri::command]
pub async fn techlog_cancel_pending(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    techlog::cancel_pending(&state.db, id)
        .await
        .map_err(|e| e.to_string())
}

/// (20/10) Opens the TechLog app (minimized). `false` if it was already open.
#[tauri::command]
pub async fn techlog_launch(source: String) -> Result<bool, String> {
    let source = TlSource::parse(&source)
        .filter(|s| *s != TlSource::Simfleet)
        .ok_or_else(|| "not_installed".to_string())?;
    techlog::launch(source).await.map_err(|e| e.to_string())
}

/// (23/10) Cabin of the loaded Fenix (TechLog 2.1+). `null` if that registration
/// isn't the active aircraft of an open TechLog.
#[tauri::command]
pub async fn techlog_cabin(registration: String) -> Result<Option<TlCabin>, String> {
    techlog::cabin(&registration).await.map_err(|e| e.to_string())
}

/// (23/10) Live readings of the loaded Fenix (TechLog 2.2+). `null` if that
/// registration isn't the active aircraft of an open TechLog.
#[tauri::command]
pub async fn techlog_readings(registration: String) -> Result<Option<TlReadings>, String> {
    let mut r = techlog::readings(&registration).await.map_err(|e| e.to_string())?;
    if let Some(r) = r.as_mut() {
        crate::tl_i18n::localize_readings(r);
    }
    Ok(r)
}

/// (23/10) Cabin lights (`control: "lights"`, value "Bright"|"Dim1"|"Dim2"|"Off")
/// or water pre-select (`"preselect"`, value 0–100 in steps of 25).
#[tauri::command]
pub async fn techlog_cabin_set(
    registration: String,
    control: String,
    value: serde_json::Value,
) -> Result<TlActionResult, String> {
    let mut r = techlog::cabin_set(&registration, &control, &value)
        .await
        .map_err(|e| e.to_string())?;
    r.message = crate::tl_i18n::sentence(&r.message);
    Ok(r)
}

/// TechLog flight that corresponds to a FlightBook flight.
#[tauri::command]
pub async fn techlog_flight(
    registration: String,
    started_at: String,
    ended_at: Option<String>,
) -> Result<Option<TechLogFlight>, String> {
    let mut f = techlog::flight_for(&registration, &started_at, ended_at.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    if let Some(f) = f.as_mut() {
        crate::tl_i18n::localize_flight(f);
    }
    Ok(f)
}

// ---------------------------------------------------------------------------
// (01/11) Stage 5a: Cockpit, Cabin and Flights screens (Hangar → Maintenance)
// ---------------------------------------------------------------------------

/// Cockpit (profiles) of the aircraft: live only if it is the active one of its TechLog.
/// (02/11) Without Fenix/PMDG TechLog, the own Cockpit (standard switches).
#[tauri::command]
pub async fn techlog_cockpit(state: State<'_, AppState>, registration: String) -> Result<TlCockpitPage, String> {
    if managed(&registration).await {
        Ok(techlog_pages::cockpit(&registration).await)
    } else {
        crate::cockpit_std::page(&state.db, &registration)
            .await
            .map_err(|e| e.to_string())
    }
}

/// Order to the cockpit (read, save, restore, profiles, controls).
#[tauri::command]
pub async fn techlog_cockpit_action(
    state: State<'_, AppState>,
    request: TlCockpitRequest,
) -> Result<TlActionResult, String> {
    if !managed(&request.registration).await {
        return crate::cockpit_std::action(&state.db, request)
            .await
            .map_err(|e| e.to_string());
    }
    let mut r = techlog_pages::cockpit_action(request)
        .await
        .map_err(|e| e.to_string())?;
    r.message = crate::tl_i18n::sentence(&r.message);
    Ok(r)
}

/// Cabin plan (seats and equipment); the last one seen if it isn't the active one.
/// (02/11) Without Fenix/PMDG TechLog, the own Cabin.
#[tauri::command]
pub async fn techlog_cabin_plan(state: State<'_, AppState>, registration: String) -> Result<TlCabinPage, String> {
    Ok(if managed(&registration).await {
        techlog_pages::cabin_plan(&state.db, &registration).await
    } else {
        crate::mx::pages::own_cabin(&state.db, &registration).await
    })
}

/// Seats and blocked seats (preflight warning).
#[tauri::command]
pub async fn techlog_seat_info(
    state: State<'_, AppState>,
    registration: String,
) -> Result<Option<TlSeatInfo>, String> {
    if managed(&registration).await {
        techlog_pages::seat_info(&state.db, &registration).await
    } else {
        crate::mx::pages::own_seat_info(&state.db, &registration).await
    }
    .map_err(|e| e.to_string())
}

/// Aircraft flights in its TechLog (from its database; also with TechLog closed).
/// (02/11) Without Fenix/PMDG TechLog, those of the own Tech Log (FlightBook).
#[tauri::command]
pub async fn techlog_flights(
    state: State<'_, AppState>,
    registration: String,
    limit: Option<i64>,
) -> Result<Option<TlFlightsPage>, String> {
    let limit = limit.unwrap_or(100);
    if managed(&registration).await {
        techlog_pages::flights(&registration, limit).await
    } else {
        crate::mx::pages::own_flights(&state.db, &registration, limit).await
    }
    .map_err(|e| e.to_string())
}

/// Does this registration have Fenix/PMDG TechLog? (if not, the own Tech Log).
async fn managed(registration: &str) -> bool {
    techlog::managed_registrations()
        .await
        .contains_key(&techlog::airframe_reg(registration))
}

/// Detail of a flight (report, timeline, takeoff and captures, systems,
/// wear and profile).
#[tauri::command]
pub async fn techlog_flight_detail(
    state: State<'_, AppState>,
    registration: String,
    flight_id: i64,
) -> Result<Option<TlFlightDetail>, String> {
    if managed(&registration).await {
        techlog_pages::flight_detail(&registration, flight_id).await
    } else {
        crate::mx::pages::own_flight_detail(&state.db, &registration, flight_id).await
    }
    .map_err(|e| e.to_string())
}

/// Saves the text log (`kind = "log"`) or the JSON (`"json"`) of the
/// flight at the chosen path.
#[tauri::command]
pub async fn techlog_flight_save(
    registration: String,
    flight_id: i64,
    kind: String,
    path: String,
) -> Result<(), String> {
    techlog_pages::flight_save(&registration, flight_id, &kind, &path)
        .await
        .map_err(|e| e.to_string())
}

/// Deletes a flight in TechLog (irreversible; the front asks for confirmation).
#[tauri::command]
pub async fn techlog_flight_delete(
    app: tauri::AppHandle,
    registration: String,
    flight_id: i64,
) -> Result<TlActionResult, String> {
    let mut r = techlog_pages::flight_delete(&registration, flight_id)
        .await
        .map_err(|e| e.to_string())?;
    r.message = crate::tl_i18n::sentence(&r.message);
    if r.ok {
        use tauri::Emitter;
        let _ = app.emit("techlog://changed", registration);
    }
    Ok(r)
}
