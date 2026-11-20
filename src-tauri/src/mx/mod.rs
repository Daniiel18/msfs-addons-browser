//! (19/10) Stage 3 — SimFleet's own Tech Log.
//!
//! It replaces the previous damage/wear system for all aircraft that do
//! NOT have Fenix/PMDG TechLog (iFly 737 MAX, PMDG 777, iniBuilds A350/A310,
//! FlyByWire A32NX and any other with a generic catalog). Same model
//! as TechLog (parts with life, MEL, checks, GO/NO-GO). It is "record only"
//! except on the Fenix A320 without TechLog installed, where failed parts
//! put their failure on the aircraft (`failures`).
//!
//!   · `catalog`  — per-family catalogs and profile detection.
//!   · `recorder` — in-flight recorder (fed by the watcher).
//!   · `store`    — rules when closing the flight, views and actions.
//!   · `failures` — failures on the aircraft according to the state of its parts.

pub mod catalog;
pub mod failures;
// (16/11) In-flight failures: evaluation of the parts while the flight is open.
pub mod live;
pub mod pmdg;
// (16/11) PMDG EULA and `EnableCDUBroadcast` in the aircraft options.
pub mod pmdg_setup;
// (02/11) Stage 5b: Flights, Cabin and Cockpit of the own Tech Log.
pub mod pages;
pub mod recorder;
pub mod store;

/// The previous wear system (aircraft_maintenance: tires/brakes/oil…
/// derived from flights + auto-service + notices) is retired: now this Tech Log
/// handles it and, for Fenix/PMDG, their TechLog.
pub const LEGACY_WEAR_ENABLED: bool = false;

use sqlx::SqlitePool;
use tauri::{AppHandle, Emitter};

/// (3B) The airline's overnight maintenance: once per local day, as soon as
/// SimFleet is open past midnight (if the PC was off at midnight,
/// it is done when opening it).
pub fn spawn_nightly(app: AppHandle, pool: SqlitePool) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(90)).await;
        loop {
            let today = chrono::Local::now().date_naive().to_string();
            let last: Option<String> =
                sqlx::query_scalar("SELECT value FROM settings WHERE key = 'mx_nightly_last'")
                    .fetch_optional(&pool)
                    .await
                    .ok()
                    .flatten();
            if last.as_deref() != Some(today.as_str()) {
                match store::nightly(&pool).await {
                    Ok(n) => {
                        let _ = crate::settings_kv::set(&pool, "mx_nightly_last", &today).await;
                        if n > 0 {
                            let _ = app.emit("mx://changed", 0);
                            failures::changed();
                        }
                    }
                    Err(e) => tracing::warn!(target: "mx", "mantenimiento nocturno: {e}"),
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(30 * 60)).await;
        }
    });
}

/// The watcher closed the flight: applies its record to the Tech Log.
pub async fn flight_closed(pool: &SqlitePool, app: &AppHandle, flight_id: i64, landing_fpm: Option<i64>) {
    // Never at the same time as an in-flight evaluation: both write the parts.
    let _guard = live::WRITE.lock().await;
    let Some(rec) = recorder::take(flight_id) else {
        return;
    };
    match store::commit_flight(pool, rec, landing_fpm).await {
        Ok(()) => {
            let _ = app.emit("mx://changed", flight_id);
            failures::changed();
            // (21/10) The FlightBook score is computed before the
            // Tech Log record exists: it is recalculated for its rules.
            if let Err(e) = crate::scoring::score_flight(pool, flight_id).await {
                tracing::debug!(target: "mx", "recalculate score of flight {flight_id}: {e:#}");
            }
        }
        Err(e) => tracing::warn!(target: "mx", "could not apply flight {flight_id} to the Tech Log: {e}"),
    }
}
