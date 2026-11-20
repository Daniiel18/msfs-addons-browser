//! (8.4.x) Turnaround services charged by two systems at once.
//!
//! Potable water, lavatories and catering can be ordered in the Tech Log
//! (SimFleet's or Fenix/PMDG TechLog) AND in GSX: the aircraft is serviced
//! once, but Finanzas charged them twice (the Tech Log when ordered and
//! GSX's receipt when split per flight). User's decision: GSX charges.
//!
//! How: the Tech Log charge stays in the history and, if in the SAME
//! turnaround GSX charges that service, a refund line is added right next to it
//! (`refund:gsx:<original component>`, negative amount, same
//! date). Traceable accounting: nothing is deleted and the net is a single charge.
//!
//! Turnaround = between the aircraft's arrival (last flight finished before the
//! charge) and its next departure. A GSX line belongs to that turnaround if GSX
//! assigned it to that arrival flight ("arr" side) or to the departure one ("dep" side):
//! the same split the economy uses, so only what GSX
//! ACTUALLY charges counts (not aborted attempts nor what has no flight yet).
//!
//! It is idempotent and goes both ways: it adds the missing refunds,
//! adjusts their amount if the original charge changed and removes (noting it
//! for the cloud) those that no longer apply — e.g. if the flight with the
//! GSX receipt was deleted, the Tech Log charge counts again.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use chrono::{DateTime, Utc};
use sqlx::{Row, SqlitePool};

/// Prefix of a refund's component in `maintenance_log`.
pub const REFUND_PREFIX: &str = "refund:gsx:";

/// Turnaround service that the Tech Log and GSX can both charge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Svc {
    Water,
    Waste,
    Catering,
}

impl Svc {
    /// Key for the texts (`economy.svc*`).
    pub fn label_key(self) -> &'static str {
        match self {
            Svc::Water => "economy.svcWater",
            Svc::Waste => "economy.svcWaste",
            Svc::Catering => "economy.svcCatering",
        }
    }
}

/// Service of a Tech Log charge (`mx:service:WATER`,
/// `techlog:service:CATERING`…). `None` if it is not one of these.
pub fn svc_of_charge(component: &str) -> Option<Svc> {
    let rest = component
        .strip_prefix("mx:service:")
        .or_else(|| component.strip_prefix("techlog:service:"))?;
    match rest.split(':').next()?.to_ascii_uppercase().as_str() {
        "WATER" => Some(Svc::Water),
        "WASTE" => Some(Svc::Waste),
        "CATERING" => Some(Svc::Catering),
        _ => None,
    }
}

/// Service of a line on a GSX receipt ("Potable water (medium
/// aircraft)", "Lavatory service…", catering). Cancellation fees are
/// not the service.
pub fn svc_of_gsx(kind: &str, service: &str) -> Option<Svc> {
    if kind == "catering" {
        return Some(Svc::Catering);
    }
    if kind != "handling" {
        return None;
    }
    let s = service.to_ascii_lowercase();
    if s.contains("cancel") || s.contains("call-out") {
        return None;
    }
    if s.contains("lavatory") || s.contains("toilet") || s.contains("waste") {
        return Some(Svc::Waste);
    }
    s.contains("water").then_some(Svc::Water)
}

/// A finished flight, to place the turnarounds.
#[derive(Debug, Clone)]
pub struct Span {
    pub id: i64,
    /// Normalized registration (`airline_economy::normalize_reg`).
    pub reg: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

/// A GSX line that GSX charges to a flight.
#[derive(Debug, Clone)]
pub struct Cover {
    pub reg: String,
    pub svc: Svc,
    pub flight_id: i64,
    /// Arrival side (otherwise, departure).
    pub arr: bool,
}

/// (arrival flight, departure flight) of the turnaround in which `reg` was
/// at `at`: the last flight finished before and the first that finishes after.
fn turnaround(reg: &str, at: DateTime<Utc>, spans: &[Span]) -> (Option<i64>, Option<i64>) {
    let mine = spans.iter().filter(|s| s.reg == reg);
    let arrival = mine.clone().filter(|s| s.end <= at).max_by_key(|s| s.end).map(|s| s.id);
    let departure = mine.filter(|s| s.end > at).min_by_key(|s| s.start).map(|s| s.id);
    (arrival, departure)
}

/// Does GSX charge `svc` in the turnaround in which `reg` was at `at`?
pub fn covered(reg: &str, svc: Svc, at: DateTime<Utc>, spans: &[Span], covers: &[Cover]) -> bool {
    let (arrival, departure) = turnaround(reg, at, spans);
    covers.iter().any(|c| {
        c.reg == reg
            && c.svc == svc
            && ((c.arr && Some(c.flight_id) == arrival) || (!c.arr && Some(c.flight_id) == departure))
    })
}

fn parse_at(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .ok()
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
                .ok()
                .map(|n| n.and_utc())
        })
}

/// What changed in one pass.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Outcome {
    /// Charges (registration, component, date) that are now refunded.
    pub refunded: Vec<(String, String, String)>,
    pub updated: usize,
    pub removed: usize,
}

/// Brings the `maintenance_log` refunds up to date with the turnarounds
/// (`spans`) and what GSX charges (`covers`).
pub async fn reconcile(pool: &SqlitePool, spans: &[Span], covers: &[Cover]) -> Result<Outcome> {
    let rows = sqlx::query(
        "SELECT id, registration, component, cost, serviced_at FROM maintenance_log
          WHERE component LIKE 'mx:service:%' OR component LIKE 'techlog:service:%' OR component LIKE 'refund:gsx:%'",
    )
    .fetch_all(pool)
    .await?;
    // Refunds that should exist: (registration, original component, date) → amount.
    let mut wanted: HashMap<(String, String, String), f64> = HashMap::new();
    // Reembolsos que existen: misma clave → (id, importe).
    let mut existing: HashMap<(String, String, String), (i64, f64)> = HashMap::new();
    for r in &rows {
        let reg: String = r.try_get("registration").unwrap_or_default();
        let component: String = r.try_get("component").unwrap_or_default();
        let cost: f64 = r.try_get("cost").unwrap_or(0.0);
        let at: String = r.try_get("serviced_at").unwrap_or_default();
        if let Some(original) = component.strip_prefix(REFUND_PREFIX) {
            existing.insert((reg, original.to_string(), at), (r.try_get("id").unwrap_or(0), cost));
            continue;
        }
        let (Some(svc), Some(when)) = (svc_of_charge(&component), parse_at(&at)) else { continue };
        if cost > 0.0 && covered(&reg, svc, when, spans, covers) {
            wanted.insert((reg, component, at), -cost);
        }
    }

    let mut out = Outcome::default();
    for (key, amount) in &wanted {
        let (reg, original, at) = key;
        match existing.get(key) {
            Some((_, have)) if (have - amount).abs() < 0.005 => {}
            Some((id, _)) => {
                sqlx::query("UPDATE maintenance_log SET cost = ?2 WHERE id = ?1")
                    .bind(id)
                    .bind(amount)
                    .execute(pool)
                    .await?;
                out.updated += 1;
            }
            None => {
                let component = format!("{REFUND_PREFIX}{original}");
                sqlx::query(
                    "INSERT OR IGNORE INTO maintenance_log (registration, component, cost, serviced_at) VALUES (?1,?2,?3,?4)")
                    .bind(reg)
                    .bind(&component)
                    .bind(amount)
                    .bind(at)
                    .execute(pool)
                    .await?;
                let mk = crate::ledger_sync::maint_key(reg, &component, at);
                crate::ledger_sync::revive(pool, crate::ledger_sync::KIND_MAINT, &mk).await?;
                tracing::info!(target: "economy", "{reg}: {original} is charged by GSX at that stop → refund of {:.0} USD", -amount);
                out.refunded.push(key.clone());
            }
        }
    }
    let stale: HashSet<_> = existing.keys().filter(|k| !wanted.contains_key(*k)).cloned().collect();
    for key in stale {
        let (id, _) = existing[&key];
        let (reg, original, at) = &key;
        sqlx::query("DELETE FROM maintenance_log WHERE id = ?1").bind(id).execute(pool).await?;
        let mk = crate::ledger_sync::maint_key(reg, &format!("{REFUND_PREFIX}{original}"), at);
        crate::ledger_sync::record(pool, crate::ledger_sync::KIND_MAINT, &mk).await?;
        tracing::info!(target: "economy", "{reg}: removed the refund for {original} ({at}): GSX no longer charges it at that stop");
        out.removed += 1;
    }
    Ok(out)
}

/// `reconcile` with what is stored: the FlightBook flights and the GSX lines
/// with the flight the economy's last pass split them to.
pub async fn reconcile_from_db(pool: &SqlitePool) -> Result<Outcome> {
    let spans: Vec<Span> = crate::flight_log::list_entries(pool)
        .await?
        .iter()
        .filter_map(|e| {
            let reg = crate::airline_economy::normalize_reg(e.aircraft_registration.as_deref()?);
            let start = parse_at(&e.started_at)?;
            let end = e.ended_at.as_deref().and_then(parse_at).unwrap_or(start);
            (!reg.is_empty()).then_some(Span { id: e.id, reg, start, end })
        })
        .collect();
    let covers: Vec<Cover> = sqlx::query(
        "SELECT kind, service, side, registration, flight_id FROM gsx_charge
          WHERE flight_id IS NOT NULL AND is_cost = 1 AND amount_usd > 0",
    )
    .fetch_all(pool)
    .await?
    .iter()
    .filter_map(|r| {
        let kind: String = r.try_get("kind").ok()?;
        let service: String = r.try_get("service").ok()?;
        Some(Cover {
            reg: r.try_get("registration").ok()?,
            svc: svc_of_gsx(&kind, &service)?,
            flight_id: r.try_get("flight_id").ok()?,
            arr: r.try_get::<String, _>("side").ok()? == "arr",
        })
    })
    .collect();
    reconcile(pool, &spans, &covers).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        parse_at(s).unwrap()
    }

    /// The real C-GORP flights from 26–28/10.
    fn cgorp() -> Vec<Span> {
        let f = |id, a, b| Span { id, reg: "CGORP".into(), start: t(a), end: t(b) };
        vec![
            f(281, "2026-10-27T03:43:46Z", "2026-10-27T06:30:36Z"), // KSFO → CYYC
            f(282, "2026-10-27T14:52:44Z", "2026-10-27T19:42:10Z"), // CYYC → MMPR
            f(283, "2026-10-27T20:32:14Z", "2026-10-28T01:17:35Z"), // MMPR → CYYC
        ]
    }

    #[test]
    fn services_are_recognised_on_both_sides() {
        assert_eq!(svc_of_charge("mx:service:WATER"), Some(Svc::Water));
        assert_eq!(svc_of_charge("techlog:service:WASTE"), Some(Svc::Waste));
        assert_eq!(svc_of_charge("mx:service:CATERING"), Some(Svc::Catering));
        assert_eq!(svc_of_charge("mx:service:ENG_OIL:1"), None);
        assert_eq!(svc_of_charge("mx:check:A"), None);
        assert_eq!(svc_of_gsx("handling", "Potable water (medium aircraft)"), Some(Svc::Water));
        assert_eq!(svc_of_gsx("handling", "Lavatory service (medium aircraft)"), Some(Svc::Waste));
        assert_eq!(svc_of_gsx("catering", "Hot meal service"), Some(Svc::Catering));
        assert_eq!(svc_of_gsx("handling", "Call-out fee (service cancelled before start)"), None);
        assert_eq!(svc_of_gsx("handling", "Passenger boarding"), None);
        assert_eq!(svc_of_gsx("fuel", "Jet-A1 fuel"), None);
    }

    /// The real cases: water ordered in the Tech Log at MMPR (19:51, after
    /// flight 282 arrived) and the GSX water charged at the departure of 283; the lavatories
    /// at CYYC (06:37, after 281 arrived) and GSX's "Lavatory" at the arrival
    /// of 281.
    #[test]
    fn the_same_turnaround_is_found_from_the_gsx_split() {
        let spans = cgorp();
        let covers = vec![
            Cover { reg: "CGORP".into(), svc: Svc::Water, flight_id: 283, arr: false },
            Cover { reg: "CGORP".into(), svc: Svc::Waste, flight_id: 281, arr: true },
        ];
        assert!(covered("CGORP", Svc::Water, t("2026-10-27T19:51:19Z"), &spans, &covers));
        assert!(covered("CGORP", Svc::Waste, t("2026-10-27T06:37:16Z"), &spans, &covers));
        // Another service, another turnaround or another aircraft: no.
        assert!(!covered("CGORP", Svc::Catering, t("2026-10-27T19:51:19Z"), &spans, &covers));
        assert!(!covered("CGORP", Svc::Water, t("2026-10-27T07:00:00Z"), &spans, &covers));
        assert!(!covered("CGORP", Svc::Waste, t("2026-10-27T19:51:19Z"), &spans, &covers));
        assert!(!covered("CFAKE", Svc::Water, t("2026-10-27T19:51:19Z"), &spans, &covers));
    }

    /// A service ordered with the departure flight already open (before
    /// takeoff) still belongs to that turnaround.
    #[test]
    fn a_service_before_takeoff_belongs_to_the_departing_flight() {
        let spans = cgorp();
        let covers = vec![Cover { reg: "CGORP".into(), svc: Svc::Water, flight_id: 283, arr: false }];
        assert!(covered("CGORP", Svc::Water, t("2026-10-27T20:35:00Z"), &spans, &covers));
    }

    /// With a COPY of the real database (does not run by default):
    /// `REFUND_DB=<copy .db> cargo test --lib refunds_real_copy -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn refunds_real_copy() {
        let Ok(path) = std::env::var("REFUND_DB") else { return };
        let pool = SqlitePool::connect(&format!("sqlite:{path}")).await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        let o = reconcile_from_db(&pool).await.unwrap();
        for (reg, comp, at) in &o.refunded {
            println!("reembolso: {reg} {comp} {at}");
        }
        println!("{o:?}");
        assert_eq!(reconcile_from_db(&pool).await.unwrap(), Outcome::default(), "idempotente");
    }

    async fn pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    async fn ledger(pool: &SqlitePool) -> Vec<(String, f64)> {
        sqlx::query_as("SELECT component, cost FROM maintenance_log ORDER BY component, serviced_at")
            .fetch_all(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn refunds_follow_what_gsx_bills() {
        let pool = pool().await;
        for (comp, cost, at) in [
            ("mx:service:WATER", 45.0, "2026-10-27T19:51:19.934852400+00:00"),
            ("mx:service:WASTE", 53.0, "2026-10-27T06:37:16.892178900+00:00"),
            ("mx:service:CABIN_CLEAN", 188.0, "2026-10-27T06:54:21.315030600+00:00"),
        ] {
            sqlx::query("INSERT INTO maintenance_log (registration, component, cost, serviced_at) VALUES ('CGORP', ?1, ?2, ?3)")
                .bind(comp)
                .bind(cost)
                .bind(at)
                .execute(&pool)
                .await
                .unwrap();
        }
        let spans = cgorp();
        let covers = vec![
            Cover { reg: "CGORP".into(), svc: Svc::Water, flight_id: 283, arr: false },
            Cover { reg: "CGORP".into(), svc: Svc::Waste, flight_id: 281, arr: true },
        ];
        let o = reconcile(&pool, &spans, &covers).await.unwrap();
        assert_eq!(o.refunded.len(), 2);
        let total: f64 = ledger(&pool).await.iter().map(|(_, c)| c).sum();
        assert_eq!(total, 188.0, "water and toilets are charged by GSX; cleaning is not");
        // Idempotente.
        assert_eq!(reconcile(&pool, &spans, &covers).await.unwrap(), Outcome::default());

        // The water receipt's flight is deleted: the Tech Log charge counts again.
        let o = reconcile(&pool, &spans, &covers[1..]).await.unwrap();
        assert_eq!(o.removed, 1);
        let total: f64 = ledger(&pool).await.iter().map(|(_, c)| c).sum();
        assert_eq!(total, 188.0 + 45.0);
        let dead: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sync_tombstone WHERE kind = 'maint' AND revived_at IS NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(dead, 1, "the cloud must not return the removed refund");

        // And if it is covered again, the refund comes back (and the deletion is revived).
        reconcile(&pool, &spans, &covers).await.unwrap();
        let total: f64 = ledger(&pool).await.iter().map(|(_, c)| c).sum();
        assert_eq!(total, 188.0);
        let dead: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sync_tombstone WHERE kind = 'maint' AND (revived_at IS NULL OR deleted_at > revived_at)",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(dead, 0);

        // If the original charge changes amount, the refund follows it.
        sqlx::query("UPDATE maintenance_log SET cost = 50 WHERE component = 'mx:service:WATER'")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(reconcile(&pool, &spans, &covers).await.unwrap().updated, 1);
        let total: f64 = ledger(&pool).await.iter().map(|(_, c)| c).sum();
        assert_eq!(total, 188.0);
    }
}
