//! (29/11) Live report: while SimFleet is open it tells the licence server
//! whether a flight is in progress and, if so, where the aircraft is, the
//! traced route, the squawk and the phase — plus the screen the pilot is on.
//! It is the heartbeat too: even parked it pings, so the admin website knows
//! who is using SimFleet right now.
//!
//! · It goes to `public.fleet_live` (Supabase RPC) with the pilot's licence
//!   session, read only by the owner's admin website (`20261129020000_fleet_live.sql`).
//! · Flying: a ping every 6 s with the live position; idle: every 20 s.
//! · The test environment does not send unless `SIMFLEET_FLEET_REPORT_REAL`.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use crate::simconnect_watcher::SharedState;

/// The screen the pilot is on (set by the frontend through `set_active_view`).
static ACTIVE_VIEW: Mutex<String> = Mutex::new(String::new());

/// (04/12) Recent screen changes, so the admin website can show what the pilot
/// did in the app ("navigation"). Each ping sends and clears these.
static NAV: Mutex<VecDeque<(String, String)>> = Mutex::new(VecDeque::new());
const NAV_CAP: usize = 100;

/// (04/12) The last screens visited, kept (not sent) for problem reports.
static HISTORY: Mutex<VecDeque<(String, String)>> = Mutex::new(VecDeque::new());
const HISTORY_CAP: usize = 30;

/// The last screens visited as `[{at, view}, …]`, oldest first (`bug_report`).
pub fn recent_views() -> Vec<Value> {
    let Ok(h) = HISTORY.lock() else { return Vec::new() };
    h.iter().map(|(at, view)| json!({ "at": at, "view": view })).collect()
}

pub fn set_active_view(view: &str) {
    let view: String = view.chars().take(48).collect();
    let mut changed = false;
    if let Ok(mut v) = ACTIVE_VIEW.lock() {
        if *v != view {
            *v = view.clone();
            changed = true;
        }
    }
    if changed && !view.is_empty() {
        if let Ok(mut h) = HISTORY.lock() {
            h.push_back((chrono::Utc::now().to_rfc3339(), view.clone()));
            while h.len() > HISTORY_CAP {
                h.pop_front();
            }
        }
        if let Ok(mut n) = NAV.lock() {
            n.push_back((chrono::Utc::now().to_rfc3339(), view));
            while n.len() > NAV_CAP {
                n.pop_front();
            }
        }
    }
}

pub fn active_view() -> Option<String> {
    ACTIVE_VIEW.lock().ok().map(|v| v.clone()).filter(|v| !v.is_empty())
}

/// Takes the buffered navigation as `[{at, view}, …]` and clears it.
fn take_nav() -> Vec<Value> {
    let Ok(mut n) = NAV.lock() else { return Vec::new() };
    n.drain(..).map(|(at, view)| json!({ "at": at, "view": view })).collect()
}

const FLYING_EVERY: Duration = Duration::from_secs(6);
const IDLE_EVERY: Duration = Duration::from_secs(20);
/// The traced route is sent downsampled to at most this many points.
const MAX_TRACK: usize = 300;

/// The track of the open flight, downsampled to `[[lat, lon], …]`.
async fn track(pool: &SqlitePool, flight_id: i64) -> Vec<[f64; 2]> {
    let rows = sqlx::query("SELECT lat, lon FROM flight_log_track WHERE flight_id = ?1 ORDER BY ts ASC, id ASC")
        .bind(flight_id)
        .fetch_all(pool)
        .await
        .unwrap_or_default();
    // Drop loading/menu positions and menu/reload excursions (e.g. the MSFS
    // 2024 menu airport KBFI mid-flight) so the map isn't stretched across the
    // globe — same rule as list_track_for_flight.
    let ll: Vec<(f64, f64)> = rows.iter().map(|r| (r.get::<f64, _>("lat"), r.get::<f64, _>("lon"))).collect();
    let keep = crate::flight_log::track_keep_mask(&ll);
    let pts: Vec<[f64; 2]> = ll.iter().zip(&keep).filter(|(_, k)| **k).map(|((la, lo), _)| [*la, *lo]).collect();
    let step = (pts.len() / MAX_TRACK).max(1);
    let mut out: Vec<[f64; 2]> = pts.iter().step_by(step).copied().collect();
    // Always keep the last point so the trace reaches the aircraft.
    if let Some(last) = pts.last() {
        if out.last() != Some(last) {
            out.push(*last);
        }
    }
    out
}

/// The flight number and callsign of the open flight, if any.
async fn open_flight(pool: &SqlitePool) -> Option<(i64, Option<String>, Option<String>)> {
    let row = sqlx::query("SELECT id, flight_number, callsign FROM flight_log WHERE ended_at IS NULL ORDER BY started_at DESC LIMIT 1")
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()?;
    Some((row.get("id"), row.get("flight_number"), row.get("callsign")))
}

fn sim_label(pref: Option<String>) -> Option<String> {
    pref.map(|p| p.trim_start_matches("msfs").to_string()).filter(|s| !s.is_empty())
}

/// Builds the payload for `fleet_live` from the watcher's live state.
pub async fn build(pool: &SqlitePool, watcher: &SharedState) -> Value {
    let status = watcher.lock().await.status.clone();
    let sim = sim_label(crate::settings_kv::get(pool, "pref_sim_version").await);
    let locale = crate::settings_kv::get(pool, "pref_language").await;
    let view = active_view();
    // A flight is in progress when SimConnect is live and we have a position.
    let flying = status.simconnect_connected && status.current_lat.is_some();
    if !flying {
        return json!({ "flying": false, "view": view, "sim": sim, "locale": locale, "nav": take_nav() });
    }
    let open = open_flight(pool).await;
    let (track_pts, flight_number, callsign, started_at) = match &open {
        Some((id, fnum, cs)) => (track(pool, *id).await, fnum.clone(), cs.clone(), None::<String>),
        None => (Vec::new(), None, None, None),
    };
    json!({
        "flying": true,
        "view": view,
        "sim": sim,
        "locale": locale,
        "nav": take_nav(),
        "flight": {
            "lat": status.current_lat,
            "lon": status.current_lon,
            "altFt": status.current_alt_ft,
            "gsKt": status.current_ground_speed_kt,
            "heading": status.current_heading_deg,
            "onGround": status.on_ground,
            "phase": status.phase_label,
            "squawk": status.squawk,
            "aircraft": status.aircraft_title,
            "registration": status.aircraft_registration,
            "airline": status.aircraft_airline,
            "callsign": callsign,
            "flightNumber": flight_number,
            "originIcao": status.origin_icao,
            "destinationIcao": status.destination_icao,
            "gate": status.current_gate,
            "distanceNm": status.distance_nm,
            "startedAt": started_at,
        },
        "track": track_pts,
    })
}

async fn send(pool: &SqlitePool, data_dir: &std::path::Path, watcher: &SharedState) -> anyhow::Result<bool> {
    let Some(token) = crate::licensing::session_access_token(data_dir).await else {
        return Ok(false);
    };
    let payload = build(pool, watcher).await;
    let (url, key) = crate::licensing::supabase_project();
    let resp = reqwest::Client::new()
        .post(format!("{url}/rest/v1/rpc/fleet_live"))
        .header("apikey", key)
        .bearer_auth(token)
        .timeout(Duration::from_secs(20))
        .json(&json!({ "payload": payload }))
        .send()
        .await?;
    if !resp.status().is_success() {
        let status = resp.status();
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        let message = body.get("message").and_then(Value::as_str).unwrap_or("?");
        // The licence stopped being active on the server: lock without waiting
        // for the 5-minute re-check.
        if message == "license_required" {
            crate::licensing::recheck_now();
        }
        anyhow::bail!("{status}: {message}");
    }
    Ok(payload.get("flying").and_then(Value::as_bool).unwrap_or(false))
}

/// Background task: pings the live state while SimFleet is open.
pub fn spawn(pool: SqlitePool, data_dir: PathBuf, watcher: SharedState) {
    if crate::test_env::is_active() && !crate::test_env::fleet_report_real() {
        tracing::info!(target: "live_report", "test environment: live state is not sent");
        return;
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(30)).await;
        loop {
            let flying = match send(&pool, &data_dir, &watcher).await {
                Ok(flying) => flying,
                Err(e) => {
                    tracing::debug!(target: "live_report", "live state not sent: {e:#}");
                    false
                }
            };
            tokio::time::sleep(if flying { FLYING_EVERY } else { IDLE_EVERY }).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sim_labels_and_view() {
        assert_eq!(sim_label(Some("msfs2024".into())).as_deref(), Some("2024"));
        assert_eq!(sim_label(Some("".into())), None);
        set_active_view("economy");
        assert_eq!(active_view().as_deref(), Some("economy"));
    }

    #[tokio::test]
    async fn idle_payload_has_no_flight() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new().connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        let watcher = crate::simconnect_watcher::disabled_state();
        let p = build(&pool, &watcher).await;
        assert_eq!(p["flying"], false);
        assert!(p.get("flight").is_none());
    }

    #[tokio::test]
    async fn flying_payload_has_position_and_track() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new().connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        sqlx::query("INSERT INTO flight_log (id, started_at, origin_lat, origin_lon, origin_icao, status, source) VALUES (1, '2026-11-29T10:00:00Z', 51.1, -114.0, 'CYYC', 'in_progress', 'simconnect')")
            .execute(&pool).await.unwrap();
        // The (0, 0) row is an MSFS loading/menu position and must be dropped.
        for (i, (lat, lon)) in [(51.1, -114.0), (0.0, 0.0), (51.5, -114.2), (52.0, -114.1)].iter().enumerate() {
            sqlx::query("INSERT INTO flight_log_track (flight_id, lat, lon, ts) VALUES (1, ?1, ?2, ?3)")
                .bind(lat).bind(lon).bind(format!("2026-11-29T10:0{i}:00Z")).execute(&pool).await.unwrap();
        }
        let watcher = crate::simconnect_watcher::disabled_state();
        {
            let mut g = watcher.lock().await;
            g.status.simconnect_connected = true;
            g.status.current_lat = Some(52.0);
            g.status.current_lon = Some(-114.1);
            g.status.squawk = Some(2000);
            g.status.phase_label = Some("climbing".into());
        }
        let p = build(&pool, &watcher).await;
        assert_eq!(p["flying"], true);
        assert_eq!(p["flight"]["squawk"], 2000);
        assert_eq!(p["track"].as_array().unwrap().len(), 3);
        assert_eq!(p["track"][2][0], 52.0);
    }
}
