//! (29/11) Fleet report: a summary of the pilot's SimFleet (version, flight
//! totals, every finished flight and the installed add-ons) sent to the
//! licence server, for the owner's private admin website.
//!
//! · It goes to `public.fleet_report` (Supabase RPC) with the pilot's own
//!   licence session; the server takes it only from an active licence and
//!   stores it in a schema nobody else can read (`supabase/migrations/
//!   20261129000000_fleet_reports.sql`).
//! · It is sent 2 minutes after start and then, checked every 10 minutes,
//!   only when something changed (a new flight, an add-on) or every 12 hours.
//! · Documented in SECURITY.md (Data & privacy).
//! · The test environment never sends it unless `SIMFLEET_FLEET_REPORT_REAL`
//!   is set (it has its own data and usually no licence session).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};

/// Hash and time of the last report the server took (per PC, not synced).
const SENT_HASH: &str = "fleet_report_hash";
const SENT_AT: &str = "fleet_report_at";
const FIRST_DELAY: Duration = Duration::from_secs(120);
const CHECK_EVERY: Duration = Duration::from_secs(600);
/// Even with nothing new, a report this old is sent again (the dashboard
/// shows when each pilot last reported).
const REFRESH_HOURS: i64 = 12;

/// The last captured error the server took (`error_capture`, in memory like it).
static ERRORS_SENT: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub flights: i64,
    pub flight_hours: f64,
    pub distance_nm: f64,
    pub avg_landing_fpm: Option<i64>,
    pub best_landing_fpm: Option<i64>,
    pub last_flight_at: Option<String>,
}

/// Finished flights: the same rule as the app's FlightBook
/// (`isFinishedFlight`): completed and with an end or a landing.
const FINISHED: &str = "status = 'completed' AND (ended_at IS NOT NULL OR landing_fpm IS NOT NULL)";

/// A number column, whether SQLite stored it as an integer or a real.
fn num(r: &sqlx::sqlite::SqliteRow, col: &str) -> Option<f64> {
    r.try_get::<Option<f64>, _>(col)
        .ok()
        .flatten()
        .or_else(|| r.try_get::<Option<i64>, _>(col).ok().flatten().map(|v| v as f64))
}

/// The most points of a flown route the report carries per flight: enough to
/// draw the route on the admin map, small enough to keep the payload light.
const MAX_TRACK: usize = 120;

/// A finished flight's flown route, downsampled to `[[lat, lon], …]`, rounded
/// to ~11 m. Empty when the flight has fewer than two points (imported/VA
/// flights, or ones recorded before tracking existed).
async fn track(pool: &SqlitePool, flight_id: i64) -> Vec<[f64; 2]> {
    let round = |v: f64| (v * 1e5).round() / 1e5;
    let rows = sqlx::query("SELECT lat, lon FROM flight_log_track WHERE flight_id = ?1 ORDER BY ts ASC, id ASC")
        .bind(flight_id)
        .fetch_all(pool)
        .await
        .unwrap_or_default();
    // Drop loading/menu positions and menu/reload excursions (e.g. the MSFS
    // 2024 menu airport KBFI mid-flight) so the route isn't stretched across
    // the globe — same rule as list_track_for_flight.
    let ll: Vec<(f64, f64)> = rows.iter().map(|r| (r.get::<f64, _>("lat"), r.get::<f64, _>("lon"))).collect();
    let keep = crate::flight_log::track_keep_mask(&ll);
    let pts: Vec<[f64; 2]> = ll.iter().zip(&keep).filter(|(_, k)| **k).map(|((la, lo), _)| [*la, *lo]).collect();
    if pts.len() < 2 {
        return Vec::new();
    }
    let step = (pts.len() / MAX_TRACK).max(1);
    let mut out: Vec<[f64; 2]> = pts.iter().step_by(step).map(|p| [round(p[0]), round(p[1])]).collect();
    // Always keep the last point so the trace reaches the destination.
    if let Some(last) = pts.last() {
        let p = [round(last[0]), round(last[1])];
        if out.last() != Some(&p) {
            out.push(p);
        }
    }
    out
}

async fn flights(pool: &SqlitePool) -> anyhow::Result<Vec<Value>> {
    let rows = sqlx::query(&format!(
        "SELECT id, started_at, ended_at, origin_icao, destination_icao, aircraft_title,
                aircraft_registration, aircraft_airline, flight_number, flight_time_s, distance_nm,
                max_altitude_ft, landing_fpm, score_grade, score_total, score_max, passengers, fuel_used_kg
         FROM flight_log WHERE {FINISHED} ORDER BY id"
    ))
    .fetch_all(pool)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        let id = r.get::<i64, _>("id");
        out.push(json!({
            "localId": id,
            "startedAt": r.get::<Option<String>, _>("started_at"),
            "endedAt": r.get::<Option<String>, _>("ended_at"),
            "originIcao": r.get::<Option<String>, _>("origin_icao"),
            "destinationIcao": r.get::<Option<String>, _>("destination_icao"),
            "aircraft": r.get::<Option<String>, _>("aircraft_title"),
            "registration": r.get::<Option<String>, _>("aircraft_registration"),
            "airline": r.get::<Option<String>, _>("aircraft_airline"),
            "flightNumber": r.get::<Option<String>, _>("flight_number"),
            "flightTimeS": num(r, "flight_time_s").map(|v| v.round() as i64),
            "distanceNm": num(r, "distance_nm").map(|d| (d * 10.0).round() / 10.0),
            "maxAltitudeFt": num(r, "max_altitude_ft").map(|a| a.round() as i64),
            "landingFpm": num(r, "landing_fpm").map(|f| f.round() as i64),
            "scoreGrade": r.get::<Option<String>, _>("score_grade"),
            "scoreTotal": num(r, "score_total").map(|v| v.round() as i64),
            "scoreMax": num(r, "score_max").map(|v| v.round() as i64),
            "passengers": num(r, "passengers").map(|v| v.round() as i64),
            "fuelUsedKg": num(r, "fuel_used_kg").map(|f| f.round()),
            "track": track(pool, id).await,
        }));
    }
    Ok(out)
}

/// Totals over the finished flights.
pub fn stats(flights: &[Value]) -> Stats {
    let num = |f: &Value, k: &str| f.get(k).and_then(Value::as_f64);
    // 0 fpm means no touchdown was measured (imported flights): left out.
    let landings: Vec<i64> =
        flights.iter().filter_map(|f| f.get("landingFpm").and_then(Value::as_i64)).filter(|v| *v != 0).collect();
    Stats {
        flights: flights.len() as i64,
        flight_hours: (flights.iter().filter_map(|f| num(f, "flightTimeS")).sum::<f64>() / 360.0).round() / 10.0,
        distance_nm: flights.iter().filter_map(|f| num(f, "distanceNm")).sum::<f64>().round(),
        avg_landing_fpm: (!landings.is_empty()).then(|| landings.iter().sum::<i64>() / landings.len() as i64),
        // The softest touchdown: the one closest to zero.
        best_landing_fpm: landings.iter().copied().max(),
        last_flight_at: flights
            .iter()
            .filter_map(|f| f.get("startedAt").and_then(Value::as_str))
            .max()
            .map(str::to_string),
    }
}

/// «msfs2024» → «2024».
fn sim_label(pref: Option<String>) -> String {
    pref.unwrap_or_default().trim_start_matches("msfs").to_string()
}

async fn addons(pool: &SqlitePool, sim: &str) -> anyhow::Result<Vec<Value>> {
    let rows = sqlx::query(
        "SELECT folder_name, title, creator, package_version, content_type, enabled
         FROM community_packages ORDER BY folder_name",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            json!({
                "sim": sim,
                "package": r.get::<String, _>("folder_name"),
                "title": r.get::<Option<String>, _>("title"),
                "creator": r.get::<Option<String>, _>("creator"),
                "version": r.get::<Option<String>, _>("package_version"),
                "kind": r.get::<Option<String>, _>("content_type").map(|k| k.to_lowercase()),
                "enabled": num(r, "enabled").unwrap_or(1.0) != 0.0,
            })
        })
        .collect())
}

/// The whole report, as `fleet_report` takes it.
pub async fn build(pool: &SqlitePool) -> anyhow::Result<Value> {
    let flights = flights(pool).await?;
    let sim = sim_label(crate::settings_kv::get(pool, "pref_sim_version").await);
    let addons = addons(pool, &sim).await?;
    Ok(json!({
        "appVersion": env!("CARGO_PKG_VERSION"),
        "sim": sim,
        "deviceName": std::env::var("COMPUTERNAME").ok(),
        "stats": stats(&flights),
        "flights": flights,
        "addons": addons,
    }))
}

fn digest(report: &Value) -> String {
    let mut h = Sha256::new();
    h.update(serde_json::to_vec(report).unwrap_or_default());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether a report with this hash is due: something changed, or the last
/// one is older than `REFRESH_HOURS`.
pub fn due(hash: &str, sent_hash: Option<&str>, sent_at: Option<&str>, now: chrono::DateTime<chrono::Utc>) -> bool {
    if sent_hash != Some(hash) {
        return true;
    }
    sent_at
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .is_none_or(|t| now - t.with_timezone(&chrono::Utc) >= chrono::Duration::hours(REFRESH_HOURS))
}

#[derive(Debug, PartialEq)]
pub enum Sent {
    /// Nothing new since the last report.
    Unchanged,
    /// No licence session on this PC (signed out, or the test environment).
    NoSession,
    Sent { flights: i64, addons: i64 },
}

/// Builds the report and sends it if it is due.
pub async fn send_if_due(pool: &SqlitePool, data_dir: &std::path::Path) -> anyhow::Result<Sent> {
    let mut report = build(pool).await?;
    // The errors go with it but are not part of what "changed" means:
    // new errors alone are reason enough to send.
    let hash = digest(&report);
    let (errors, last_error) = crate::error_capture::since(ERRORS_SENT.load(Ordering::SeqCst));
    let sent_hash = crate::settings_kv::get(pool, SENT_HASH).await;
    let sent_at = crate::settings_kv::get(pool, SENT_AT).await;
    if errors.is_empty() && !due(&hash, sent_hash.as_deref(), sent_at.as_deref(), chrono::Utc::now()) {
        return Ok(Sent::Unchanged);
    }
    report["errors"] = serde_json::to_value(&errors)?;
    let Some(token) = crate::licensing::session_access_token(data_dir).await else {
        return Ok(Sent::NoSession);
    };
    let (url, key) = crate::licensing::supabase_project();
    let resp = reqwest::Client::new()
        .post(format!("{url}/rest/v1/rpc/fleet_report"))
        .header("apikey", key)
        .bearer_auth(token)
        .timeout(Duration::from_secs(30))
        .json(&json!({ "payload": report }))
        .send()
        .await?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("{status}: {}", body.get("message").and_then(Value::as_str).unwrap_or("?"));
    }
    ERRORS_SENT.store(last_error, Ordering::SeqCst);
    crate::settings_kv::set(pool, SENT_HASH, &hash).await?;
    crate::settings_kv::set(pool, SENT_AT, &chrono::Utc::now().to_rfc3339()).await?;
    Ok(Sent::Sent {
        flights: body.get("flights").and_then(Value::as_i64).unwrap_or(0),
        addons: body.get("addons").and_then(Value::as_i64).unwrap_or(0),
    })
}

/// Background task: first report after start, then a check every 10 minutes.
pub fn spawn(pool: SqlitePool, data_dir: PathBuf) {
    if crate::test_env::is_active() && !crate::test_env::fleet_report_real() {
        tracing::info!(target: "fleet_report", "test environment: the fleet report is not sent");
        return;
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_DELAY).await;
        loop {
            match send_if_due(&pool, &data_dir).await {
                Ok(Sent::Sent { flights, addons }) => {
                    tracing::info!(target: "fleet_report", "report sent ({flights} flights, {addons} add-ons)")
                }
                Ok(Sent::NoSession) => tracing::debug!(target: "fleet_report", "no licence session; not sent"),
                Ok(Sent::Unchanged) => {}
                Err(e) => tracing::warn!(target: "fleet_report", "report not sent: {e:#}"),
            }
            tokio::time::sleep(CHECK_EVERY).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_over_finished_flights() {
        let f = vec![
            json!({"flightTimeS": 3600, "distanceNm": 400.4, "landingFpm": -200, "startedAt": "2026-11-01T10:00:00Z"}),
            json!({"flightTimeS": 5400, "distanceNm": 600.0, "landingFpm": -100, "startedAt": "2026-11-20T10:00:00Z"}),
            json!({"flightTimeS": 1800, "distanceNm": null, "landingFpm": null, "startedAt": "2026-11-05T10:00:00Z"}),
            json!({"landingFpm": 0, "startedAt": "2026-11-02T10:00:00Z"}),
        ];
        let s = stats(&f);
        assert_eq!(s.flights, 4);
        assert_eq!(s.flight_hours, 3.0);
        assert_eq!(s.distance_nm, 1000.0);
        assert_eq!(s.avg_landing_fpm, Some(-150));
        assert_eq!(s.best_landing_fpm, Some(-100));
        assert_eq!(s.last_flight_at.as_deref(), Some("2026-11-20T10:00:00Z"));
        let empty = stats(&[]);
        assert_eq!((empty.flights, empty.avg_landing_fpm, empty.best_landing_fpm), (0, None, None));
    }

    #[test]
    fn sent_only_when_changed_or_old() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-29T12:00:00Z").unwrap().with_timezone(&chrono::Utc);
        assert!(due("a", None, None, now), "never sent");
        assert!(due("b", Some("a"), Some("2026-11-29T11:59:00Z"), now), "changed");
        assert!(!due("a", Some("a"), Some("2026-11-29T06:00:00Z"), now), "same, 6 h old");
        assert!(due("a", Some("a"), Some("2026-11-28T23:00:00Z"), now), "same, 13 h old");
    }

    #[test]
    fn sim_labels() {
        assert_eq!(sim_label(Some("msfs2024".into())), "2024");
        assert_eq!(sim_label(Some("msfs2020".into())), "2020");
        assert_eq!(sim_label(None), "");
    }

    /// The report from a database with the app's real schema.
    #[tokio::test]
    async fn report_from_the_database() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO flight_log (started_at, ended_at, origin_lat, origin_lon, origin_icao, destination_icao, aircraft_title,
                flight_time_s, distance_nm, landing_fpm, status, source)
             VALUES ('2026-11-28T10:00:00Z', '2026-11-28T11:00:00Z', 51.1, -114.0, 'CYYC', 'CYEG', 'Boeing 737', 3600, 150.0, -180, 'completed', 'simconnect'),
                    ('2026-11-29T10:00:00Z', NULL, 53.3, -113.6, 'CYEG', NULL, 'Boeing 737', NULL, NULL, NULL, 'completed', 'simconnect')",
        )
        .execute(&pool)
        .await
        .unwrap();
        // (0, 0) and (0, 90) are MSFS loading positions; (47.5, -122.3) is the
        // MSFS 2024 menu airport KBFI reached by a mid-flight teleport. All
        // three must be dropped, not drawn as lines across the globe.
        for (i, (lat, lon)) in [(51.1, -114.0), (0.0, 0.0), (47.5, -122.3), (51.5, -113.8), (0.0, 90.0), (53.5, -113.5)].iter().enumerate() {
            sqlx::query("INSERT INTO flight_log_track (flight_id, lat, lon, ts) VALUES (1, ?1, ?2, ?3)")
                .bind(lat).bind(lon).bind(format!("2026-11-28T10:3{i}:00Z")).execute(&pool).await.unwrap();
        }
        let r = build(&pool).await.unwrap();
        assert_eq!(r["flights"].as_array().unwrap().len(), 1, "the open flight is left out");
        assert_eq!(r["flights"][0]["originIcao"], "CYYC");
        assert_eq!(r["flights"][0]["track"].as_array().unwrap().len(), 3, "loading/menu positions are dropped from the route");
        assert_eq!(r["flights"][0]["track"][0][0], 51.1);
        assert_eq!(r["stats"]["flights"], 1);
        assert_eq!(r["appVersion"], env!("CARGO_PKG_VERSION"));
        assert!(r["addons"].is_array());
    }
}

#[cfg(test)]
mod real_tests {
    /// The report from a copy of a real database (never sent):
    /// `SIMFLEET_REPORT_DB=<copy> cargo test --lib report_from_a_real_copy -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn report_from_a_real_copy() {
        let path = std::env::var("SIMFLEET_REPORT_DB").expect("SIMFLEET_REPORT_DB");
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .connect(&format!("sqlite:{path}?mode=ro"))
            .await
            .unwrap();
        let r = super::build(&pool).await.unwrap();
        let bytes = serde_json::to_vec(&r).unwrap().len();
        println!("stats {}", r["stats"]);
        println!("flights {} · addons {} · {} KB", r["flights"].as_array().unwrap().len(), r["addons"].as_array().unwrap().len(), bytes / 1024);
        println!("last {}", r["flights"].as_array().unwrap().last().unwrap());
        println!("addon {}", r["addons"][0]);
    }
}
