//! (v6.1) Tauri command for the airline economy.
//!
//! The module is backend-only for now (there is no screen). This command already
//! leaves the contract ready for when the UI is built: it recalculates the ledger
//! consuming the current `flight_log` data (+ GSX receipts) and returns it.

use crate::airline_economy::{self, AirlineLedger, AirlinePolicy, BalancePoint};
use crate::AppState;

/// Returns the economic ledger per airline (base value, income, costs,
/// net and balance). It recalculates from the current flights on every call.
#[tauri::command]
pub async fn airline_economy(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<AirlineLedger>, String> {
    airline_economy::list_economy(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (v6.1) Time series of an airline's balance ("bank") for the detail
/// chart. Rebuilds the curve flight by flight from the P&L cache.
#[tauri::command]
pub async fn airline_balance_history(
    state: tauri::State<'_, AppState>,
    key: String,
) -> Result<Vec<BalancePoint>, String> {
    airline_economy::balance_history(&state.db, &key)
        .await
        .map_err(|e| e.to_string())
}

/// (v6.1) An airline's management policy (maintenance + services).
#[tauri::command]
pub async fn airline_policy(
    state: tauri::State<'_, AppState>,
    key: String,
) -> Result<AirlinePolicy, String> {
    airline_economy::get_policy(&state.db, &key)
        .await
        .map_err(|e| e.to_string())
}

/// (v6.1) Saves an airline's policy and recalculates the ledger.
#[tauri::command]
pub async fn set_airline_policy(
    state: tauri::State<'_, AppState>,
    key: String,
    policy: AirlinePolicy,
) -> Result<(), String> {
    airline_economy::set_policy(&state.db, &key, &policy)
        .await
        .map_err(|e| e.to_string())
}

/// (v6.1) Maintenance of an airline's fleet (wear per component).
#[tauri::command]
pub async fn airline_fleet_maintenance(
    state: tauri::State<'_, AppState>,
    key: String,
) -> Result<Vec<crate::aircraft_maintenance::AircraftMaint>, String> {
    crate::aircraft_maintenance::fleet_maintenance(&state.db, &key)
        .await
        .map_err(|e| e.to_string())
}

/// (v6.1) Real maintenance history of a registration (services done).
#[tauri::command]
pub async fn aircraft_maintenance_history(
    state: tauri::State<'_, AppState>,
    registration: String,
) -> Result<Vec<crate::aircraft_maintenance::MaintRecord>, String> {
    crate::aircraft_maintenance::maintenance_history(&state.db, &registration)
        .await
        .map_err(|e| e.to_string())
}

/// (v6.2.19) Aircraft approaching maintenance (>=75% wear in some
/// component) — feeds the notification bell.
#[tauri::command]
pub async fn maintenance_alerts(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<crate::aircraft_maintenance::MaintAlert>, String> {
    crate::aircraft_maintenance::maintenance_alerts(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (#10) Baggage GSX loaded for a flight, hold by hold (empty without a
/// handling receipt matched to it).
#[tauri::command]
pub async fn flight_gsx_baggage(
    state: tauri::State<'_, AppState>,
    flight_id: i64,
) -> Result<Vec<airline_economy::GsxHold>, String> {
    airline_economy::gsx_baggage(&state.db, flight_id)
        .await
        .map_err(|e| e.to_string())
}

/// (#8) The ledgers of the last recompute, without recomputing (instant).
#[tauri::command]
pub async fn airline_economy_stored(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<AirlineLedger>, String> {
    airline_economy::stored_ledgers(&state.db)
        .await
        .map_err(|e| e.to_string())
}
