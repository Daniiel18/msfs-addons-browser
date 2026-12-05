//! (28/11) GSX → Tech Log: turnaround services GSX did, applied to the aircraft.
//!
//! Source: the receipts GSX writes for every service it performs and bills
//! (`%APPDATA%\Virtuali\GSX\Receipts`, the same files Finances reads). A
//! receipt line is a service that really happened, so it is the reliable
//! signal; nothing is guessed from the sim.
//!
//! | GSX service (receipt line)      | Tech Log item | What happens here                          |
//! |---------------------------------|---------------|--------------------------------------------|
//! | Potable water                   | WATER         | SimFleet's Tech Log: tank full             |
//! | Lavatory service                | WASTE         | SimFleet's Tech Log: tank empty            |
//! | Catering receipt                | CATERING      | SimFleet's Tech Log: catering loaded       |
//! | Fuel, boarding, deboarding,     | —             | no Tech Log item (Finances and the         |
//! | baggage, pushback, de-icing,    |               | FlightBook already use them)               |
//! | GPU, jetway, stairs, buses      |               |                                            |
//!
//! Aircraft kept by an external TechLog (Fenix/PMDG) are left alone: TechLog
//! records GSX catering itself ("%, by GSX"), and no water or lavatory
//! service by GSX has been seen on those aircraft to verify a sync with it.
//!
//! No charge is made: GSX's receipt is what Finances charges. Only receipts
//! newer than the last check count (the first run just takes the mark), and
//! a service whose aircraft has flown since is history, not applied.

use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::{DateTime, NaiveDateTime, Utc};
use sqlx::SqlitePool;

use crate::service_refunds::Svc;

/// (05/12) Wakes the once-a-minute receipt check early (a GSX service just
/// completed). The time mark still keeps every receipt to a single use.
static CHECK_SOON: once_cell::sync::Lazy<tokio::sync::Notify> = once_cell::sync::Lazy::new(tokio::sync::Notify::new);

pub fn check_soon() {
    CHECK_SOON.notify_one();
}

/// Waits for the next check: a minute, or a few seconds after [`check_soon`]
/// (GSX writes the receipt as the service ends).
pub async fn wait_next() {
    tokio::select! {
        _ = tokio::time::sleep(std::time::Duration::from_secs(60)) => {}
        _ = CHECK_SOON.notified() => {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        }
    }
}

/// Setting with the time (RFC 3339) of the newest receipt already looked at.
const SINCE_KEY: &str = "gsx_service_sync.since";

/// A turnaround service read from a receipt.
#[derive(Debug, Clone, PartialEq)]
pub struct Done {
    pub reg: String,
    pub airport: String,
    pub svc: Svc,
    /// When the receipt was written (real time; the file name has sim time).
    pub at: DateTime<Utc>,
}

/// Tech Log consumable of a service.
pub fn consumable_key(svc: Svc) -> &'static str {
    match svc {
        Svc::Water => "WATER",
        Svc::Waste => "WASTE",
        Svc::Catering => "CATERING",
    }
}

fn receipts_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let p = PathBuf::from(std::env::var_os("APPDATA")?).join("Virtuali").join("GSX").join("Receipts");
    p.is_dir().then_some(p)
}

/// `<sim time>_<ICAO>_<registration>` → (ICAO, registration).
fn parse_stem(stem: &str) -> Option<(String, String)> {
    let mut parts = stem.splitn(3, '_');
    let ts = parts.next()?;
    NaiveDateTime::parse_from_str(ts, "%Y%m%dT%H%M%SZ").ok()?;
    let icao = parts.next()?.to_ascii_uppercase();
    let reg = crate::airline_economy::normalize_reg(parts.next()?);
    (!icao.is_empty() && !reg.is_empty()).then_some((icao, reg))
}

/// Services of one receipt (`kind` = "handling" or "catering").
fn services_of(kind: &str, json: &str) -> Vec<Svc> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return Vec::new() };
    let items = match v.get("items") {
        Some(serde_json::Value::Array(a)) => a.clone(),
        Some(o @ serde_json::Value::Object(_)) => vec![o.clone()],
        _ => Vec::new(),
    };
    let mut out: Vec<Svc> = items
        .iter()
        .filter_map(|it| it.get("description").and_then(|d| d.as_str()))
        .filter_map(|d| crate::service_refunds::svc_of_gsx(kind, d))
        .collect();
    out.dedup();
    out
}

/// Services on the receipts written after `since`.
pub fn read_since(base: &Path, since: DateTime<Utc>) -> Vec<Done> {
    let mut out = Vec::new();
    for (sub, kind) in [("Handling", "handling"), ("Catering", "catering")] {
        let Ok(rd) = std::fs::read_dir(base.join(sub)) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let Some(at) = e.metadata().and_then(|m| m.modified()).ok().map(DateTime::<Utc>::from) else { continue };
            if at <= since {
                continue;
            }
            let Some((airport, reg)) = p.file_stem().and_then(|s| s.to_str()).and_then(parse_stem) else { continue };
            let Ok(json) = std::fs::read_to_string(&p) else { continue };
            for svc in services_of(kind, &json) {
                out.push(Done { reg: reg.clone(), airport: airport.clone(), svc, at });
            }
        }
    }
    out.sort_by_key(|d| d.at);
    out
}

/// Did `reg` start a flight after `at`? Then the service is history.
async fn flown_since(pool: &SqlitePool, reg: &str, at: DateTime<Utc>) -> bool {
    let rows: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT aircraft_registration FROM flight_log WHERE started_at > ?1",
    )
    .bind(at.format("%Y-%m-%dT%H:%M:%SZ").to_string())
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    rows.into_iter().flatten().any(|r| crate::airline_economy::normalize_reg(&r) == reg)
}

/// Applies the new GSX services. Returns those applied.
pub async fn sync(pool: &SqlitePool) -> Result<Vec<Done>> {
    let Some(base) = receipts_dir() else { return Ok(Vec::new()) };
    let Some(since) = crate::settings_kv::get(pool, SINCE_KEY)
        .await
        .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
        .map(|d| d.with_timezone(&Utc))
    else {
        // First run: only from now on (old receipts are long consumed).
        crate::settings_kv::set(pool, SINCE_KEY, &Utc::now().to_rfc3339()).await?;
        return Ok(Vec::new());
    };
    let done = tokio::task::spawn_blocking(move || read_since(&base, since)).await?;
    let Some(newest) = done.iter().map(|d| d.at).max() else { return Ok(Vec::new()) };
    let external: std::collections::HashSet<String> = crate::techlog::managed_registrations()
        .await
        .keys()
        .map(|r| crate::airline_economy::normalize_reg(r))
        .collect();
    let mut applied = Vec::new();
    for d in done {
        if external.contains(&d.reg) || flown_since(pool, &d.reg, d.at).await {
            continue;
        }
        match crate::mx::store::serviced_by_gsx(pool, &d.reg, consumable_key(d.svc)).await {
            Ok(true) => {
                tracing::info!(target: "mx", "GSX {:?} at {} applied to {}'s Tech Log", d.svc, d.airport, d.reg);
                applied.push(d);
            }
            Ok(false) => {}
            Err(e) => tracing::warn!(target: "mx", "GSX service for {}: {e:#}", d.reg),
        }
    }
    crate::settings_kv::set(pool, SINCE_KEY, &newest.to_rfc3339()).await?;
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HANDLING: &str = r#"{"items":[
        {"description":"Passenger boarding","amount":"$1"},
        {"description":"Lavatory service (medium aircraft)","amount":"$1"},
        {"description":"Lavatory service (medium aircraft)","amount":"$1"},
        {"description":"Potable water (medium aircraft)","amount":"$1"},
        {"description":"Call-out fee (service cancelled before start)","amount":"$1"}]}"#;

    #[test]
    fn receipt_lines_become_tech_log_services() {
        assert_eq!(services_of("handling", HANDLING), vec![Svc::Waste, Svc::Water]);
        assert_eq!(services_of("catering", r#"{"items":[{"description":"Hot meal service"}]}"#), vec![Svc::Catering]);
        assert!(services_of("handling", r#"{"items":[{"description":"Pushback service"}]}"#).is_empty());
        assert!(services_of("handling", "not json").is_empty());
    }

    #[test]
    fn file_names_give_airport_and_registration() {
        assert_eq!(parse_stem("20261111T233016Z_KFLL_C-GORP"), Some(("KFLL".into(), "CGORP".into())));
        assert_eq!(parse_stem("garbage_KFLL_C-GORP"), None);
    }

    #[test]
    fn only_receipts_after_the_mark_are_read() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("Handling")).unwrap();
        std::fs::write(tmp.path().join("Handling/20261111T233016Z_KFLL_C-GORP.json"), HANDLING).unwrap();
        let before = Utc::now() - chrono::Duration::hours(1);
        let got = read_since(tmp.path(), before);
        assert_eq!(got.iter().map(|d| (d.reg.as_str(), d.svc)).collect::<Vec<_>>(), [("CGORP", Svc::Waste), ("CGORP", Svc::Water)]);
        assert!(read_since(tmp.path(), Utc::now() + chrono::Duration::hours(1)).is_empty());
    }
}
