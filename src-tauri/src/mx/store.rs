//! (19/10) Stage 3A: rules and persistence of SimFleet's own Tech Log.
//!
//! Same model as Fenix/PMDG TechLog (see ANALISIS-TECHLOG.md):
//!   · each part has its own life, fixed on installation with a
//!     deterministic 0.7–1.3 factor per registration (SHA-256, like TechLog);
//!   · % remaining = 1 − usage since installation ÷ (life ÷ wear rate);
//!   · ≤ 15 % → degraded (defect), ≤ 0 % → failed, ≤ 3 % at its moment of
//!     stress (start-up, takeoff, gear, flaps, touchdown, reversers) → fails there;
//!   · abuses (exceedances, hard landings) consume life;
//!   · defects with their MEL item (NO-GO / A–D), deferrable within their window;
//!   · DAILY / WEEKLY / A / C checks; overdue → NO-GO.
//! What is done in the Hangar (repair, replace, service, check) is
//! charged in Finances (`maintenance_log`, component `mx:<type>:<detail>`).

use std::collections::HashMap;

use anyhow::{anyhow, Result};
use chrono::{DateTime, Duration as CDur, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};

use super::catalog::{aisle_breaks, catalog, detect_profile, seat_defs, seat_layout, Catalog, CompDef, Family, Profile, SEAT_KEYS};
use super::recorder::{Effect, FlightEvent, FlightRecord, LandingRec, Target};
use crate::airline_economy::normalize_reg;
use crate::techlog::{
    TechLogAircraft, TechLogFlight, TlActionRequest, TlActionResult, TlCheck, TlCondition,
    TlConsumable, TlDefect, TlDispatch, TlFlightEvent, TlFlightWear, TlPart, TlSource, TlStats,
};

/// Deferral window per MEL category (days).
fn defer_days(category: &str) -> Option<i64> {
    match category {
        "A" => Some(3),
        "B" => Some(3),
        "C" => Some(10),
        "D" => Some(120),
        _ => None,
    }
}

fn mel_category(raw: &str) -> String {
    match raw.to_ascii_lowercase().as_str() {
        "nogo" | "no-go" => "NoGo".into(),
        "a" => "A".into(),
        "b" => "B".into(),
        "c" => "C".into(),
        "d" => "D".into(),
        other => other.to_uppercase(),
    }
}

const DEGRADED_AT_PCT: f64 = 15.0;
const STRESS_MARGIN_PCT: f64 = 3.0;

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Counters {
    pub flight_hours: f64,
    pub block_hours: f64,
    pub cycles: f64,
    pub landings: f64,
    pub pax_cycles: f64,
    pub eng_hours: [f64; 2],
    pub eng_cycles: [f64; 2],
    pub eng_starts: [f64; 2],
    pub apu_hours: f64,
    pub apu_starts: f64,
    pub rev_deploys: [f64; 2],
    pub wear_extra: HashMap<String, f64>,
}

fn day_number(now: DateTime<Utc>) -> f64 {
    let epoch = DateTime::parse_from_rfc3339("2000-01-01T00:00:00Z")
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or(now);
    (now - epoch).num_seconds() as f64 / 86_400.0
}

impl Counters {
    /// Same as TechLog's `Counters.WearValue`.
    pub fn wear_value(&self, basis: &str, engine: usize, now: DateTime<Utc>) -> f64 {
        let e = engine.clamp(1, 2) - 1;
        let (v, name) = match basis {
            "flightHours" => (self.flight_hours, "FlightHours"),
            "blockHours" => (self.block_hours, "BlockHours"),
            "cycles" => (self.cycles, "Cycles"),
            "landings" => (self.landings, "Landings"),
            "paxCycles" => (self.pax_cycles, "PaxCycles"),
            "engHours" => (self.eng_hours[e], "EngHours"),
            "engCycles" => (self.eng_cycles[e], "EngCycles"),
            "engStarts" => (self.eng_starts[e], "EngStarts"),
            "apuHours" => (self.apu_hours, "ApuHours"),
            "apuStarts" => (self.apu_starts, "ApuStarts"),
            "revDeploys" => (self.rev_deploys[e], "RevDeploys"),
            "days" => return day_number(now),
            _ => (self.flight_hours, "FlightHours"),
        };
        v + self
            .wear_extra
            .get(&format!("{name}:{}", e + 1))
            .copied()
            .unwrap_or(0.0)
    }
}

/// Deterministic 0..1 factor, same as TechLog's `LifeFactor.Unit`.
fn unit(reg: &str, key: &str, pos: &str, serial: i64, salt: &str) -> f64 {
    let s = format!("{}|{key}|{pos}|{serial}|{salt}", reg.to_uppercase());
    let h = Sha256::digest(s.as_bytes());
    u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as f64 / 4_294_967_296.0
}

fn life_factor(reg: &str, key: &str, pos: &str, serial: i64) -> f64 {
    0.7 + 0.6 * unit(reg, key, pos, serial, "life")
}

fn engine_index(pos: &str) -> usize {
    pos.chars()
        .next()
        .and_then(|c| c.to_digit(10))
        .map(|d| (d as usize).clamp(1, 2))
        .unwrap_or(1)
}

#[derive(Debug, Clone)]
struct Airframe {
    reg: String,
    family: Family,
    variant: String,
    engine: String,
    counters: Counters,
    consumables: HashMap<String, f64>,
    egt: Vec<f64>,
}

impl Airframe {
    fn cat(&self) -> &'static Catalog {
        catalog(self.family)
    }
}

#[derive(Debug, Clone)]
struct Comp {
    id: i64,
    key: String,
    pos: String,
    serial: i64,
    basis_at_install: f64,
    life: f64,
    wear: f64,
    status: String,
    defect_id: Option<i64>,
    repairs: i64,
}

struct Rates {
    life: f64,
    cabin: f64,
}

async fn rates(pool: &SqlitePool) -> Rates {
    let get = |k: &'static str| async move {
        sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?1")
            .bind(k)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten()
            .and_then(|v| v.parse::<f64>().ok())
    };
    Rates {
        life: get("mx_wear_rate").await.unwrap_or(3.0).max(0.05),
        cabin: get("mx_cabin_wear_rate").await.unwrap_or(2.0).max(0.05),
    }
}

fn remaining(c: &Comp, def: &CompDef, a: &Airframe, r: &Rates, now: DateTime<Utc>) -> f64 {
    if matches!(def.kind(), "wear" | "seat") {
        return (100.0 - c.wear).clamp(0.0, 100.0);
    }
    let rate = if def.kind() == "cabin" { r.cabin } else { r.life };
    let span = c.life / rate;
    if span <= 0.0 {
        return 0.0;
    }
    let used = a.counters.wear_value(def.basis(), engine_index(&c.pos), now) - c.basis_at_install;
    (100.0 * (1.0 - used / span)).clamp(0.0, 100.0)
}

/// Sets a part's % remaining (repair) by moving its baseline.
fn set_remaining(c: &mut Comp, def: &CompDef, a: &Airframe, r: &Rates, pct: f64, now: DateTime<Utc>) {
    if matches!(def.kind(), "wear" | "seat") {
        c.wear = 100.0 - pct;
        return;
    }
    let rate = if def.kind() == "cabin" { r.cabin } else { r.life };
    let span = c.life / rate;
    let cur = a.counters.wear_value(def.basis(), engine_index(&c.pos), now);
    c.basis_at_install = cur - (1.0 - pct / 100.0) * span;
}

/// Consumes a fraction of life (abuse).
fn consume(c: &mut Comp, def: &CompDef, r: &Rates, share: f64) {
    if matches!(def.kind(), "wear" | "seat") {
        c.wear = (c.wear + share * 100.0).min(100.0);
    } else {
        let rate = if def.kind() == "cabin" { r.cabin } else { r.life };
        c.basis_at_install -= share * c.life / rate;
    }
}

// ---------------------------------------------------------------------------
// Data access
// ---------------------------------------------------------------------------

async fn load_airframe(pool: &SqlitePool, reg: &str) -> Result<Option<Airframe>> {
    let row = sqlx::query("SELECT * FROM mx_airframe WHERE registration = ?1")
        .bind(reg)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|r| Airframe {
        reg: reg.to_string(),
        family: Family::parse(&r.try_get::<String, _>("family").unwrap_or_default()),
        variant: r.try_get("variant").unwrap_or_default(),
        engine: r.try_get("engine").unwrap_or_default(),
        counters: r
            .try_get::<String, _>("counters")
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default(),
        consumables: r
            .try_get::<String, _>("consumables")
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default(),
        egt: r
            .try_get::<String, _>("egt_margin")
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default(),
    }))
}

async fn save_airframe(pool: &SqlitePool, a: &Airframe) -> Result<()> {
    sqlx::query(
        "UPDATE mx_airframe SET counters = ?2, consumables = ?3, egt_margin = ?4, last_seen_at = ?5 WHERE registration = ?1",
    )
    .bind(&a.reg)
    .bind(serde_json::to_string(&a.counters)?)
    .bind(serde_json::to_string(&a.consumables)?)
    .bind(serde_json::to_string(&a.egt)?)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

/// New aircraft ("all new"): parts with their own life, full consumables
/// and checks just done.
async fn create_airframe(pool: &SqlitePool, reg: &str, p: &Profile, title: Option<&str>) -> Result<Airframe> {
    let now = Utc::now();
    let cat = catalog(p.family);
    let eng = cat.engine(&p.engine);
    let mut consumables = HashMap::new();
    for c in &cat.consumables {
        for pos in c.positions_or_single() {
            let key = if pos.is_empty() { c.key.clone() } else { format!("{}:{pos}", c.key) };
            consumables.insert(key, if c.fills { 0.0 } else { c.capacity(&p.engine) });
        }
    }
    let margin = if eng.egt_margin_new_c > 0.0 { eng.egt_margin_new_c } else { 80.0 };
    let a = Airframe {
        reg: reg.to_string(),
        family: p.family,
        variant: p.variant.clone(),
        engine: p.engine.clone(),
        counters: Counters::default(),
        consumables,
        egt: vec![margin, margin],
    };
    sqlx::query(
        "INSERT OR IGNORE INTO mx_airframe (registration, family, variant, engine, title, created_at, counters, consumables, egt_margin)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
    )
    .bind(reg)
    .bind(p.family.id())
    .bind(&p.variant)
    .bind(&p.engine)
    .bind(title)
    .bind(now.to_rfc3339())
    .bind(serde_json::to_string(&a.counters)?)
    .bind(serde_json::to_string(&a.consumables)?)
    .bind(serde_json::to_string(&a.egt)?)
    .execute(pool)
    .await?;
    for def in cat.components.iter().filter(|d| d.applies_to(&p.variant)) {
        for pos in def.positions_or_single() {
            let life = (def.life * life_factor(reg, &def.key, &pos, 0) * 10.0).round() / 10.0;
            let basis = a.counters.wear_value(def.basis(), engine_index(&pos), now);
            sqlx::query(
                "INSERT OR IGNORE INTO mx_component (registration, key, position, serial, installed_at, basis_at_install, life)
                 VALUES (?1,?2,?3,0,?4,?5,?6)",
            )
            .bind(reg)
            .bind(&def.key)
            .bind(&pos)
            .bind(now.to_rfc3339())
            .bind(basis)
            .bind(life)
            .execute(pool)
            .await?;
        }
    }
    for chk in &cat.limits.checks {
        sqlx::query(
            "INSERT OR IGNORE INTO mx_check (registration, key, last_done_at, last_done_fh, last_done_fc) VALUES (?1,?2,?3,0,0)",
        )
        .bind(reg)
        .bind(&chk.key)
        .bind(now.to_rfc3339())
        .execute(pool)
        .await?;
    }
    tracing::info!(
        target: "mx",
        "new aircraft in SimFleet's Tech Log: {reg} ({} {} {})",
        p.family.id(),
        p.variant,
        p.engine
    );
    Ok(a)
}

/// (16/11) An aircraft registered as generic (without knowing which aircraft it was) that
/// turns out to belong to a family with a catalog moves over to it: its new parts
/// carry the life of everything flown since registration (wear parts,
/// such as tires and brakes, start new); counters, defects, checks and
/// history stay. `true` if it was reclassified.
pub async fn adopt_family(pool: &SqlitePool, reg: &str, title: &str) -> Result<bool> {
    let Some(a) = load_airframe(pool, reg).await? else { return Ok(false) };
    let p = detect_profile(&[Some(title)]);
    if a.family != Family::Generic || p.family == Family::Generic {
        return Ok(false);
    }
    let created: String = sqlx::query_scalar("SELECT created_at FROM mx_airframe WHERE registration = ?1")
        .bind(reg)
        .fetch_one(pool)
        .await?;
    let since = parse_any_utc(&created).unwrap_or_else(Utc::now);
    let cat = catalog(p.family);
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE mx_airframe SET family = ?2, variant = ?3, engine = ?4, title = COALESCE(title, ?5) WHERE registration = ?1")
        .bind(reg)
        .bind(p.family.id())
        .bind(&p.variant)
        .bind(&p.engine)
        .bind(title)
        .execute(&mut *tx)
        .await?;
    let mut added = 0;
    for def in cat.components.iter().filter(|d| d.applies_to(&p.variant)) {
        for pos in def.positions_or_single() {
            let life = (def.life * life_factor(reg, &def.key, &pos, 0) * 10.0).round() / 10.0;
            // Fitted since registration: the aircraft's counters started at 0.
            let basis = if def.basis() == "days" { day_number(since) } else { 0.0 };
            added += sqlx::query(
                "INSERT OR IGNORE INTO mx_component (registration, key, position, serial, installed_at, basis_at_install, life)
                 VALUES (?1,?2,?3,0,?4,?5,?6)",
            )
            .bind(reg)
            .bind(&def.key)
            .bind(&pos)
            .bind(&created)
            .bind(basis)
            .bind(life)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        }
    }
    for chk in &cat.limits.checks {
        sqlx::query(
            "INSERT OR IGNORE INTO mx_check (registration, key, last_done_at, last_done_fh, last_done_fc) VALUES (?1,?2,?3,0,0)",
        )
        .bind(reg)
        .bind(&chk.key)
        .bind(&created)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    tracing::info!(
        target: "mx",
        "{reg}: was generic in the Tech Log and is {} {} {} ({added} parts added)",
        p.family.id(),
        p.variant,
        p.engine
    );
    Ok(true)
}

async fn load_components(pool: &SqlitePool, reg: &str) -> Result<Vec<Comp>> {
    let rows = sqlx::query("SELECT * FROM mx_component WHERE registration = ?1 ORDER BY id")
        .bind(reg)
        .fetch_all(pool)
        .await?;
    Ok(rows
        .iter()
        .map(|r| Comp {
            id: r.try_get("id").unwrap_or(0),
            key: r.try_get("key").unwrap_or_default(),
            pos: r.try_get("position").unwrap_or_default(),
            serial: r.try_get("serial").unwrap_or(0),
            basis_at_install: r.try_get("basis_at_install").unwrap_or(0.0),
            life: r.try_get("life").unwrap_or(0.0),
            wear: r.try_get("wear").unwrap_or(0.0),
            status: r.try_get("status").unwrap_or_else(|_| "Ok".into()),
            defect_id: r.try_get("defect_id").ok().flatten(),
            repairs: r.try_get("repairs").unwrap_or(0),
        })
        .collect())
}

async fn save_component(pool: &SqlitePool, c: &Comp) -> Result<()> {
    sqlx::query(
        "UPDATE mx_component SET serial = ?2, installed_at = COALESCE(?3, installed_at), basis_at_install = ?4, life = ?5, wear = ?6, status = ?7, defect_id = ?8, repairs = ?9 WHERE id = ?1",
    )
    .bind(c.id)
    .bind(c.serial)
    .bind(None::<String>)
    .bind(c.basis_at_install)
    .bind(c.life)
    .bind(c.wear)
    .bind(&c.status)
    .bind(c.defect_id)
    .bind(c.repairs)
    .execute(pool)
    .await?;
    Ok(())
}

/// Registration → profile (from the latest flight with that registration, or a hint).
async fn profile_for(pool: &SqlitePool, reg: &str, hint: Option<&str>) -> (Profile, Option<String>) {
    let rows = sqlx::query(
        "SELECT aircraft_registration, aircraft_title, aircraft_atc_type FROM flight_log
         WHERE aircraft_registration IS NOT NULL ORDER BY started_at DESC LIMIT 500",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    for r in rows {
        let rr: Option<String> = r.try_get("aircraft_registration").ok().flatten();
        if rr.as_deref().map(normalize_reg).as_deref() == Some(reg) {
            let title: Option<String> = r.try_get("aircraft_title").ok().flatten();
            let atc: Option<String> = r.try_get("aircraft_atc_type").ok().flatten();
            return (detect_profile(&[title.as_deref(), atc.as_deref(), hint]), title);
        }
    }
    (detect_profile(&[hint]), hint.map(String::from))
}

async fn ensure_airframe(pool: &SqlitePool, reg: &str, profile: Option<Profile>, hint: Option<&str>) -> Result<Airframe> {
    let a = match load_airframe(pool, reg).await? {
        Some(a) => a,
        None => {
            let (detected, title) = profile_for(pool, reg, hint).await;
            let p = profile.unwrap_or(detected);
            create_airframe(pool, reg, &p, title.as_deref()).await?
        }
    };
    ensure_seats(pool, &a).await?;
    Ok(a)
}

/// (02/11) Stage 5b: the aircraft's passenger seats (own Cabin), once
/// only. They start with some spread-out wear, like an aircraft in service
/// (user's decision): each part of each seat, different and fixed.
async fn ensure_seats(pool: &SqlitePool, a: &Airframe) -> Result<()> {
    let have: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM mx_component WHERE registration = ?1
           AND key IN ('SEAT_RECLINE', 'SEAT_TRAY', 'SEAT_BELT', 'SEAT_LIGHT')",
    )
    .bind(&a.reg)
    .fetch_one(pool)
    .await?;
    if have > 0 {
        return Ok(());
    }
    let title: Option<String> = sqlx::query_scalar("SELECT title FROM mx_airframe WHERE registration = ?1")
        .bind(&a.reg)
        .fetch_optional(pool)
        .await?
        .flatten();
    let p = Profile { family: a.family, variant: a.variant.clone(), engine: a.engine.clone() };
    let Some((rows, letters)) = seat_layout(&p, title.as_deref()) else {
        return Ok(());
    };
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin().await?;
    for row in 1..=rows {
        for l in letters.chars() {
            let pos = format!("{row}{l}");
            for def in seat_defs() {
                let life = (def.life * life_factor(&a.reg, &def.key, &pos, 0) * 10.0).round() / 10.0;
                let wear = (unit(&a.reg, &def.key, &pos, 0, "seat-age") * 990.0).round() / 10.0;
                sqlx::query(
                    "INSERT OR IGNORE INTO mx_component (registration, key, position, serial, installed_at, basis_at_install, life, wear)
                     VALUES (?1,?2,?3,0,?4,0,?5,?6)",
                )
                .bind(&a.reg)
                .bind(&def.key)
                .bind(&pos)
                .bind(&now)
                .bind(life)
                .bind(wear)
                .execute(&mut *tx)
                .await?;
            }
        }
    }
    tx.commit().await?;
    tracing::info!(target: "mx", "{}: cabin of {} rows ({letters}) in the Tech Log", a.reg, rows);
    Ok(())
}

/// (02/11) Seats a flight occupies: its passengers (or 80 % if there is no
/// data) among the unblocked ones, window and aisle first and, among
/// equals, different on each flight.
fn occupy_seats(reg: &str, flight_id: i64, comps: &[Comp], pax: Option<i64>) -> Vec<String> {
    let mut seats: Vec<String> = comps.iter().filter(|c| c.key == "SEAT_RECLINE").map(|c| c.pos.clone()).collect();
    if seats.is_empty() {
        return seats;
    }
    let mut letters: Vec<char> = seats.iter().filter_map(|s| s.chars().last()).collect();
    letters.sort_unstable();
    letters.dedup();
    let breaks = aisle_breaks(letters.len());
    let rank = |seat: &str| -> u8 {
        let l = seat.chars().last().unwrap_or('A');
        let i = letters.iter().position(|x| *x == l).unwrap_or(0);
        if i == 0 || i + 1 == letters.len() {
            0
        } else if breaks.iter().any(|b| i + 1 == *b || i == *b) {
            1
        } else {
            2
        }
    };
    // `None` means unknown; 0 is an empty flight (positioning).
    let want = pax
        .map(|p| p.max(0) as usize)
        .unwrap_or(((seats.len() as f64) * 0.8).round() as usize);
    let blocked: std::collections::HashSet<&str> = comps
        .iter()
        .filter(|c| SEAT_KEYS.contains(&c.key.as_str()) && c.status == "Failed")
        .map(|c| c.pos.as_str())
        .collect();
    seats.retain(|s| !blocked.contains(s.as_str()));
    seats.sort_by_cached_key(|s| (rank(s), (unit(reg, s, "", flight_id, "seat-pick") * 1e9) as u64));
    seats.truncate(want);
    seats
}

/// Opens a defect (unless an identical one is already open/deferred). Returns its id.
#[allow(clippy::too_many_arguments)]
async fn raise(
    pool: &SqlitePool,
    cat: &Catalog,
    reg: &str,
    mel: &str,
    pos: Option<&str>,
    source: &str,
    component_key: Option<&str>,
    detail: &str,
    flight_id: Option<i64>,
) -> Result<Option<i64>> {
    let pos_s = pos.unwrap_or("");
    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM mx_defect WHERE registration = ?1 AND mel_id = ?2 AND IFNULL(position,'') = ?3 AND status IN ('Open','Deferred')",
    )
    .bind(reg)
    .bind(mel)
    .bind(pos_s)
    .fetch_optional(pool)
    .await?;
    if existing.is_some() {
        return Ok(None);
    }
    let (title, ata, category) = match cat.mel_item(mel) {
        Some(m) => (
            m.title.replace("{pos}", pos_s).trim().to_string(),
            m.ata,
            mel_category(&m.category),
        ),
        None => (detail.to_string(), 0, "C".to_string()),
    };
    let id = sqlx::query(
        "INSERT INTO mx_defect (registration, ata, title, detail, source, component_key, position, mel_id, category, status, raised_at, raised_flight_id)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'Open',?10,?11)",
    )
    .bind(reg)
    .bind(ata)
    .bind(&title)
    .bind(detail)
    .bind(source)
    .bind(component_key)
    .bind(pos)
    .bind(mel)
    .bind(&category)
    .bind(Utc::now().to_rfc3339())
    .bind(flight_id)
    .execute(pool)
    .await?
    .last_insert_rowid();
    tracing::info!(target: "mx", "{reg}: defect opened {mel} ({category}) — {title}");
    Ok(Some(id))
}

async fn rectify(pool: &SqlitePool, id: i64, how: &str) -> Result<()> {
    sqlx::query("UPDATE mx_defect SET status = 'Rectified', rectified_at = ?2, rectified_how = ?3 WHERE id = ?1")
        .bind(id)
        .bind(Utc::now().to_rfc3339())
        .bind(how)
        .execute(pool)
        .await?;
    Ok(())
}

/// Charge in Finances at the airline's maintenance level.
async fn charge(pool: &SqlitePool, reg: &str, kind: &str, detail: &str, base: f64) -> Result<f64> {
    if base <= 0.0 {
        return Ok(0.0);
    }
    let mult = crate::aircraft_maintenance::level_mult_for_registration(pool, reg).await;
    let cost = (base * mult).round();
    let now = Utc::now().to_rfc3339();
    sqlx::query("INSERT INTO maintenance_log (registration, component, cost, serviced_at) VALUES (?1,?2,?3,?4)")
        .bind(reg)
        .bind(format!("mx:{kind}:{detail}"))
        .bind(cost)
        .bind(&now)
        .execute(pool)
        .await?;
    sqlx::query("INSERT INTO mx_servicing (registration, at, kind, detail, cost) VALUES (?1,?2,?3,?4,?5)")
        .bind(reg)
        .bind(&now)
        .bind(kind)
        .bind(detail)
        .bind(cost)
        .execute(pool)
        .await?;
    Ok(cost)
}

// ---------------------------------------------------------------------------
// Flight close
// ---------------------------------------------------------------------------

struct WearLog(Vec<TlFlightWear>);
impl WearLog {
    fn add(&mut self, item: String, amount: f64, unit: &str) {
        if amount.abs() < 0.0001 {
            return;
        }
        if let Some(w) = self.0.iter_mut().find(|w| w.item == item && w.unit == unit) {
            w.amount += amount;
        } else {
            self.0.push(TlFlightWear { item, amount, unit: unit.to_string() });
        }
    }
}

/// Damage from a landing (thresholds from TechLog / DamageAssessment).
fn landing_effects(
    l: &LandingRec,
    cat: &Catalog,
    variant: &str,
    events: &mut Vec<FlightEvent>,
) -> Vec<Effect> {
    let lim = cat.variant(variant);
    let c = &cat.limits.common;
    let over = lim.mlw_kg > 0.0 && l.weight_kg > lim.mlw_kg + 100.0;
    let (hard, hard_g) = if over { (360.0, 1.7) } else { (c.hard_landing_fpm, c.hard_landing_g) };
    let (sev, sev_g) = if over { (600.0, 2.6) } else { (c.severe_hard_landing_fpm, c.severe_hard_landing_g) };
    let (ext, ext_g) = if over { (1000.0, 3.0) } else { (c.extreme_landing_fpm, c.extreme_landing_g) };
    let text = format!(
        "{:.0} fpm, {:.2} g{}",
        -l.sink_fpm,
        l.peak_g,
        if over { format!(", {:.0} kg (MLW {:.0})", l.weight_kg, lim.mlw_kg) } else { String::new() }
    );
    let mut fx = Vec::new();
    let mut ev = |kind: &str, sev: &str, t: String| {
        events.push(FlightEvent { phase: "LANDING".into(), kind: kind.into(), severity: sev.into(), text: t });
    };
    let raise = |fx: &mut Vec<Effect>, mel: &'static str, d: &str| fx.push(Effect::Raise { mel, pos: None, detail: d.to_string() });
    if l.sink_fpm >= ext || l.peak_g >= ext_g {
        let t = format!("Landing beyond the gear's strength: {text}. Gear structure damaged, tyres burst.");
        raise(&mut fx, "32-10-01", &t);
        raise(&mut fx, "05-51-02", &t);
        raise(&mut fx, "32-11-01", &t);
        fx.push(Effect::Abuse { target: Target::Gear, pos: None, share: 1.0, why: "extreme landing".into() });
        fx.push(Effect::Tyres { main: true, pct: 100.0, why: "burst on landing".into() });
        ev("LANDING", "Warning", t);
    } else if l.sink_fpm >= sev || l.peak_g >= sev_g {
        let t = format!("Severe hard landing: {text}");
        raise(&mut fx, "05-51-02", &t);
        raise(&mut fx, "32-11-01", &t);
        fx.push(Effect::Abuse { target: Target::Gear, pos: None, share: 0.8, why: "severe hard landing".into() });
        fx.push(Effect::Tyres { main: true, pct: 40.0, why: "severe hard landing".into() });
        ev("LANDING", "Warning", t);
    } else if l.sink_fpm >= hard || l.peak_g >= hard_g {
        let t = format!("Hard landing: {text}. Phase 1 inspection.");
        raise(&mut fx, "05-51-01", &t);
        fx.push(Effect::Abuse { target: Target::Gear, pos: None, share: 0.25, why: "hard landing".into() });
        fx.push(Effect::Tyres { main: true, pct: 12.0, why: "hard landing".into() });
        ev("LANDING", "Warning", t);
    } else if l.sink_fpm >= 400.0 {
        fx.push(Effect::Abuse { target: Target::Gear, pos: None, share: 0.03, why: "firm landing".into() });
        ev("LANDING", "Caution", format!("Firm landing: {text}"));
    } else {
        ev("LANDING", "Info", format!("Landing: {text}"));
    }
    if over {
        let t = format!("Landed above MLW: {:.0} kg (MLW {:.0})", l.weight_kg, lim.mlw_kg);
        raise(&mut fx, "05-51-07", &t);
        ev("OVERWEIGHT", "Warning", t);
    }
    let crab = l.crab_deg.abs();
    if l.gs_kt > 60.0 && crab >= 10.0 {
        let t = format!("Touchdown with {crab:.0}° of crab: side-load inspection");
        raise(&mut fx, "05-51-12", &t);
        fx.push(Effect::Abuse { target: Target::Gear, pos: None, share: 0.25, why: "side load".into() });
        ev("SIDE_LOAD", "Warning", t);
    } else if l.gs_kt > 60.0 && crab >= 5.0 {
        fx.push(Effect::Tyres { main: true, pct: 6.0, why: "scrubbed sideways".into() });
        ev("SIDE_SCRUB", "Caution", format!("Touchdown with {crab:.0}° of crab: tyres scrubbed"));
    }
    if lim.tailstrike_pitch > 0.0 && l.pitch_up_deg >= lim.tailstrike_pitch {
        let t = format!("Tail strike on landing: pitch {:.1}° (limit {:.1}°)", l.pitch_up_deg, lim.tailstrike_pitch);
        raise(&mut fx, "05-51-06", &t);
        ev("TAILSTRIKE", "Warning", t);
    }
    if l.bounces > 0 {
        fx.push(Effect::Abuse { target: Target::Gear, pos: None, share: 0.03 * l.bounces as f64, why: "bounced landing".into() });
        ev("BOUNCE", "Caution", format!("Bounced landing ({})", l.bounces));
    }
    if l.derot_deg_s >= 6.0 {
        let t = format!("Nose gear slammed down at {:.1}°/s", l.derot_deg_s);
        raise(&mut fx, "05-51-13", &t);
        fx.push(Effect::Tyres { main: false, pct: 35.0, why: "nose slam".into() });
        ev("NOSE_SLAM", "Warning", t);
    } else if l.derot_deg_s >= 4.0 {
        fx.push(Effect::Tyres { main: false, pct: 5.0, why: "firm nose touchdown".into() });
    }
    fx
}

fn is_gear_part(def: &CompDef) -> bool {
    def.key.starts_with("GEAR_") || def.key == "LGCIU"
}

fn targets<'a>(t: &Target, pos: &Option<String>, comps: &'a mut [Comp], cat: &Catalog) -> Vec<&'a mut Comp> {
    comps
        .iter_mut()
        .filter(|c| {
            let Some(def) = cat.component(&c.key) else { return false };
            let key_ok = match t {
                Target::Key(k) => c.key == *k,
                Target::Gear => is_gear_part(def),
                Target::HotSection => matches!(c.key.as_str(), "ENG_HPT" | "ENG_NGV" | "ENG_COMBUSTOR"),
            };
            key_ok && pos.as_ref().is_none_or(|p| &c.pos == p)
        })
        .collect()
}

/// Step 1 of the close: the flight's counters, added to the aircraft's.
fn add_counters(c: &mut Counters, rec: &FlightRecord, pax: f64, wear: &mut WearLog) {
    c.block_hours += rec.block_h;
    c.flight_hours += rec.air_h;
    c.cycles += rec.takeoffs as f64;
    c.landings += rec.landings.len() as f64;
    c.pax_cycles += pax * rec.landings.len() as f64;
    for i in 0..2 {
        c.eng_hours[i] += rec.eng_h[i];
        c.eng_starts[i] += rec.eng_starts[i] as f64;
        if rec.eng_ran[i] && rec.takeoffs > 0 {
            c.eng_cycles[i] += 1.0;
        }
        c.rev_deploys[i] += rec.rev_deploys[i] as f64;
        if rec.workload_extra_h[i] > 0.0 {
            *c.wear_extra.entry(format!("EngHours:{}", i + 1)).or_default() += rec.workload_extra_h[i];
            wear.add(format!("Engine {} workload", i + 1), rec.workload_extra_h[i], "h");
        }
    }
    c.apu_hours += rec.apu_h;
    c.apu_starts += rec.apu_starts as f64;
}

/// Step 3: abuses and tire damage. Returns the defects they call for.
fn apply_effects(
    effects: Vec<Effect>,
    comps: &mut [Comp],
    cat: &Catalog,
    r: &Rates,
    wear: &mut WearLog,
) -> Vec<(&'static str, Option<String>, String)> {
    let mut raises = Vec::new();
    for e in effects {
        match e {
            Effect::Raise { mel, pos, detail } => raises.push((mel, pos, detail)),
            Effect::Abuse { target, pos, share, why: _ } => {
                for c in targets(&target, &pos, comps, cat) {
                    if let Some(def) = cat.component(&c.key) {
                        consume(c, def, r, share);
                        wear.add(def.name_for(&c.pos), share * 100.0, "% of life");
                    }
                }
            }
            Effect::Tyres { main, pct, why: _ } => {
                let key = if main { "TYRE_MAIN" } else { "TYRE_NOSE" };
                for c in comps.iter_mut().filter(|c| c.key == key) {
                    c.wear = (c.wear + pct).min(100.0);
                    if let Some(def) = cat.component(key) {
                        wear.add(def.name_for(&c.pos), pct, "% worn");
                    }
                }
            }
        }
    }
    raises
}

/// Step 4: normal wear of tires and brakes per landing and taxi.
fn landing_wear(rec: &FlightRecord, comps: &mut [Comp], cat: &Catalog, r: &Rates, wear: &mut WearLog) {
    for l in &rec.landings {
        let sev = l.brake_energy_mj / 25.0;
        let wet = if l.wet { 1.15 } else { 1.0 };
        for c in comps.iter_mut() {
            let Some(def) = cat.component(&c.key) else { continue };
            let pct = match c.key.as_str() {
                "TYRE_MAIN" | "TYRE_NOSE" => {
                    let nose = c.key == "TYRE_NOSE";
                    let base = if nose { 250.0 } else { 300.0 };
                    let k = 1.0
                        + (l.gs_kt - 135.0).max(0.0) / 40.0
                        + (l.sink_fpm - 300.0).max(0.0) / 600.0
                        + if nose { 0.0 } else { (sev - 1.0).max(0.0) * 0.3 };
                    100.0 / base * k * r.life * wet
                }
                "BRAKE" => 0.05 * (0.4 + 0.6 * sev.clamp(0.0, 4.0)) * r.life * wet,
                _ => continue,
            };
            c.wear = (c.wear + pct).min(100.0);
            wear.add(def.name_for(&c.pos), pct, "% worn");
        }
    }
    if rec.taxi_m > 0.0 {
        let pct = rec.taxi_m / 1000.0 * 0.015 * r.life;
        for c in comps.iter_mut().filter(|c| c.key == "TYRE_MAIN" || c.key == "TYRE_NOSE") {
            c.wear = (c.wear + pct).min(100.0);
        }
    }
}

/// Does this part give out at this stress moment? (≤ 3 % of life).
fn gives_way(c: &Comp, def: &CompDef, moment: &str, engine: Option<usize>, a: &Airframe, r: &Rates, now: DateTime<Utc>) -> bool {
    if c.status == "Failed" || def.stress.as_deref() != Some(moment) {
        return false;
    }
    if let Some(e) = engine {
        if def.basis().starts_with("eng") && engine_index(&c.pos) != e {
            return false;
        }
    }
    remaining(c, def, a, r, now) <= STRESS_MARGIN_PCT
}

/// Step 6: parts that give out at the `stress` stress moments.
fn stress_failures(
    stress: &[(String, Option<usize>)],
    comps: &[Comp],
    a: &Airframe,
    r: &Rates,
    now: DateTime<Utc>,
    failures: &mut Vec<(usize, String)>,
) {
    let cat = a.cat();
    for (moment, engine) in stress {
        for (idx, c) in comps.iter().enumerate() {
            let Some(def) = cat.component(&c.key) else { continue };
            if gives_way(c, def, moment, *engine, a, r, now) && !failures.iter().any(|(i, _)| *i == idx) {
                failures.push((idx, format!("gave way at {moment}")));
            }
        }
    }
}

/// Step 7: parts at the end of their life.
fn life_failures(comps: &[Comp], a: &Airframe, r: &Rates, now: DateTime<Utc>, failures: &mut Vec<(usize, String)>) {
    let cat = a.cat();
    for (idx, c) in comps.iter().enumerate() {
        if c.status == "Failed" || failures.iter().any(|(i, _)| *i == idx) {
            continue;
        }
        let Some(def) = cat.component(&c.key) else { continue };
        if remaining(c, def, a, r, now) <= 0.0 {
            failures.push((idx, if matches!(def.kind(), "wear" | "seat") { "worn to limits".into() } else { "end of its life".into() }));
        }
    }
}

/// % remaining if the (still healthy) part becomes degraded: it has a degraded stage and ≤ 15 % is left.
fn degrades(c: &Comp, def: &CompDef, a: &Airframe, r: &Rates, now: DateTime<Utc>) -> Option<f64> {
    if c.status != "Ok" || (def.degraded_mel.is_none() && def.degraded_symptom.is_none()) {
        return None;
    }
    let rem = remaining(c, def, a, r, now);
    (rem <= DEGRADED_AT_PCT).then_some(rem)
}

/// Defect and text of a failed part: (MEL item, origin, detail).
fn failure_defect<'a>(c: &Comp, def: &'a CompDef, why: &str) -> (&'a str, &'static str, String) {
    let (mel, source) = match c.key.as_str() {
        "TYRE_MAIN" => ("32-41-01", "Wear"),
        "TYRE_NOSE" => ("32-41-02", "Wear"),
        _ => (
            def.mel.as_str(),
            if def.kind() == "wear" {
                "Wear"
            } else if matches!(def.kind(), "cabin" | "seat") {
                "Cabin"
            } else {
                "Life"
            },
        ),
    };
    let detail = format!(
        "{}: {why}.",
        def.symptom.as_deref().map(|s| s.replace("{pos}", &c.pos)).unwrap_or_else(|| def.name_for(&c.pos))
    );
    (mel, source, detail)
}

/// Defect and text of a degraded part: (MEL item, detail).
fn degraded_defect(c: &Comp, def: &CompDef, rem: f64) -> (String, String) {
    let mel = def.degraded_mel.clone().unwrap_or_else(|| def.mel.clone());
    let detail = format!(
        "{}. The part is near the end of its life ({rem:.0}% left); replacing it clears the fault.",
        def.degraded_symptom.as_deref().map(|s| s.replace("{pos}", &c.pos)).unwrap_or_else(|| format!("{} degraded", def.name_for(&c.pos)))
    );
    (mel, detail)
}

/// (16/11) Part replaced in flight, for the flight's undo record.
fn live_part_undo(c: &Comp, status_after: &str, defect_after: Option<i64>) -> PartUndo {
    PartUndo {
        id: c.id,
        key: c.key.clone(),
        pos: c.pos.clone(),
        serial: c.serial,
        basis_before: c.basis_at_install,
        basis_after: c.basis_at_install,
        wear_before: c.wear,
        wear_after: c.wear,
        status_before: c.status.clone(),
        status_after: status_after.into(),
        defect_before: c.defect_id,
        defect_after,
    }
}

/// (16/11) The flight's undo record exists from its first in-flight
/// failure: deleting a still-open flight (or losing its record when restarting
/// SimFleet) also puts the parts back as they were. The close
/// replaces it with the full one.
async fn save_live_undo(pool: &SqlitePool, flight_id: i64, reg: &str, parts: Vec<PartUndo>) -> Result<()> {
    let mut undo = live_undo(pool, flight_id).await.unwrap_or_default();
    for p in parts {
        match undo.parts.iter_mut().find(|u| u.id == p.id) {
            // It changed again (degraded → failed): the pre-flight state is what counts.
            Some(u) => {
                u.status_after = p.status_after;
                u.defect_after = p.defect_after;
            }
            None => undo.parts.push(p),
        }
    }
    sqlx::query(
        "INSERT INTO mx_flight (flight_id, registration, summary, events, wear, dispatch_violation, created_at, undo)
         VALUES (?1, ?2, NULL, '[]', '[]', 0, ?3, ?4)
         ON CONFLICT(flight_id) DO UPDATE SET undo = excluded.undo",
    )
    .bind(flight_id)
    .bind(reg)
    .bind(Utc::now().to_rfc3339())
    .bind(serde_json::to_string(&undo)?)
    .execute(pool)
    .await?;
    Ok(())
}

/// Saved undo record of a flight (the in-flight one, or the one from the close).
async fn live_undo(pool: &SqlitePool, flight_id: i64) -> Option<FlightUndo> {
    sqlx::query_scalar::<_, Option<String>>("SELECT undo FROM mx_flight WHERE flight_id = ?1")
        .bind(flight_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
}

/// (16/11) What an in-flight evaluation decided.
#[derive(Debug, Default)]
pub struct LiveOutcome {
    /// Stress moments already evaluated (the first N of `rec.stress`).
    pub stress_seen: usize,
    pub changes: Vec<super::recorder::LiveChange>,
    pub events: Vec<FlightEvent>,
    /// Intermittent failures starting now: (registration, part, position, failure ID, seconds).
    pub pulses: Vec<(String, String, String, String, f64)>,
}

/// (16/11) In-flight failures: applies to the parts what the flight in progress carries
/// (hours, cycles, abuses, finished landings) with the same rules as
/// the close, without saving the wear (the close saves it). Whatever fails or
/// degrades is saved right away, with its defect, so it reaches the aircraft.
pub async fn live_evaluate(pool: &SqlitePool, rec: &FlightRecord) -> Result<LiveOutcome> {
    let mut out = LiveOutcome { stress_seen: rec.live_stress_seen, ..Default::default() };
    let raw_reg: Option<String> = sqlx::query_scalar("SELECT aircraft_registration FROM flight_log WHERE id = ?1")
        .bind(rec.flight_id)
        .fetch_optional(pool)
        .await?
        .flatten();
    let reg = raw_reg.as_deref().map(normalize_reg).unwrap_or_default();
    if reg.is_empty() || crate::techlog::managed_registrations().await.contains_key(&reg) {
        return Ok(out);
    }
    let Some(mut a) = load_airframe(pool, &reg).await? else { return Ok(out) };
    let cat = a.cat();
    let r = rates(pool).await;
    let now = Utc::now();
    let stored = load_components(pool, &reg).await?;
    let mut comps = stored.clone();
    let mut scratch = WearLog(Vec::new());
    let pax = (cat.seats(&a.variant) * 0.8).round();
    add_counters(&mut a.counters, rec, pax, &mut scratch);
    let mut effects = rec.effects.clone();
    for l in &rec.landings {
        effects.extend(landing_effects(l, cat, &a.variant, &mut Vec::new()));
    }
    apply_effects(effects, &mut comps, cat, &r, &mut scratch);
    landing_wear(rec, &mut comps, cat, &r, &mut scratch);

    let unseen = &rec.stress[rec.live_stress_seen.min(rec.stress.len())..];
    let mut failures: Vec<(usize, String)> = Vec::new();
    stress_failures(unseen, &comps, &a, &r, now, &mut failures);
    life_failures(&comps, &a, &r, now, &mut failures);
    out.stress_seen = rec.stress.len();

    let mut degraded_now: Vec<usize> = Vec::new();
    let mut undo_parts: Vec<PartUndo> = Vec::new();
    for (idx, why) in &failures {
        let c = &stored[*idx];
        let Some(def) = cat.component(&c.key) else { continue };
        let (mel, source, detail) = failure_defect(c, def, why);
        if let Some(prev) = c.defect_id {
            rectify(pool, prev, "superseded by the failure").await?;
        }
        let pos = (!c.pos.is_empty()).then_some(c.pos.as_str());
        let defect = raise(pool, cat, &reg, mel, pos, source, Some(&c.key), &detail, Some(rec.flight_id)).await?;
        sqlx::query("UPDATE mx_component SET status = 'Failed', defect_id = ?2 WHERE id = ?1")
            .bind(c.id)
            .bind(defect)
            .execute(pool)
            .await?;
        if def.kind() == "seat" {
            if let Some(id) = defect {
                defer_defect(pool, &a, id).await?;
            }
        }
        out.changes.push(super::recorder::LiveChange { id: c.id, status_before: c.status.clone(), defect_before: c.defect_id });
        undo_parts.push(live_part_undo(c, "Failed", defect));
        out.events.push(FlightEvent {
            phase: "FLIGHT".into(),
            kind: "DEFECT".into(),
            severity: "Warning".into(),
            text: format!("{} failed: {why}", def.name_for(&c.pos)),
        });
        tracing::info!(target: "mx", "{reg}: in flight, {} failed ({why})", def.name_for(&c.pos));
    }
    for (idx, c) in comps.iter().enumerate() {
        if failures.iter().any(|(i, _)| *i == idx) {
            continue;
        }
        let Some(def) = cat.component(&c.key) else { continue };
        let Some(rem) = degrades(c, def, &a, &r, now) else { continue };
        let (mel, detail) = degraded_defect(c, def, rem);
        let pos = (!c.pos.is_empty()).then_some(c.pos.as_str());
        let defect = raise(pool, cat, &reg, &mel, pos, "Life", Some(&c.key), &detail, Some(rec.flight_id)).await?;
        sqlx::query("UPDATE mx_component SET status = 'Degraded', defect_id = ?2 WHERE id = ?1")
            .bind(c.id)
            .bind(defect)
            .execute(pool)
            .await?;
        out.changes.push(super::recorder::LiveChange { id: c.id, status_before: c.status.clone(), defect_before: c.defect_id });
        undo_parts.push(live_part_undo(&stored[idx], "Degraded", defect));
        degraded_now.push(idx);
        tracing::info!(target: "mx", "{reg}: in flight, {} degraded ({rem:.0} %)", def.name_for(&c.pos));
    }

    if !undo_parts.is_empty() {
        save_live_undo(pool, rec.flight_id, &reg, undo_parts).await?;
    }

    // Degraded with an intermittent failure: they drop out at their stress moment.
    for (moment, engine) in unseen {
        for (idx, c) in stored.iter().enumerate() {
            let degraded = c.status == "Degraded" || degraded_now.contains(&idx);
            if !degraded || failures.iter().any(|(i, _)| *i == idx) {
                continue;
            }
            let Some(def) = cat.component(&c.key) else { continue };
            let (Some(secs), Some(id)) = (def.pulse_sec, def.failure_id(&c.pos)) else { continue };
            if def.stress.as_deref() != Some(moment.as_str()) {
                continue;
            }
            if let Some(e) = engine {
                if def.basis().starts_with("eng") && engine_index(&c.pos) != *e {
                    continue;
                }
            }
            out.pulses.push((reg.clone(), c.key.clone(), c.pos.clone(), id, secs));
            out.events.push(FlightEvent {
                phase: "FLIGHT".into(),
                kind: "DEFECT".into(),
                severity: "Caution".into(),
                text: format!("{} gave out at {moment} for {secs:.0} s and came back", def.name_for(&c.pos)),
            });
        }
    }
    Ok(out)
}

/// Applies a closed flight to the Tech Log. `landing_fpm` = final FPM from the
/// watcher (more precise than the recorder's) for the last landing.
pub async fn commit_flight(pool: &SqlitePool, mut rec: FlightRecord, landing_fpm: Option<i64>) -> Result<()> {
    let row = sqlx::query("SELECT aircraft_registration, aircraft_title, aircraft_atc_type FROM flight_log WHERE id = ?1")
        .bind(rec.flight_id)
        .fetch_optional(pool)
        .await?;
    let Some(row) = row else { return Ok(()) };
    let raw_reg: Option<String> = row.try_get("aircraft_registration").ok().flatten();
    let reg = raw_reg.as_deref().map(normalize_reg).unwrap_or_default();
    if reg.is_empty() {
        tracing::info!(target: "mx", "flight {} has no registration: not recorded in the Tech Log", rec.flight_id);
        return Ok(());
    }
    if crate::techlog::managed_registrations().await.contains_key(&reg) {
        tracing::info!(target: "mx", "{reg}: managed by Fenix/PMDG TechLog (source of truth)");
        return Ok(());
    }
    let title: Option<String> = row.try_get("aircraft_title").ok().flatten();
    let atc: Option<String> = row.try_get("aircraft_atc_type").ok().flatten();
    let profile = rec
        .profile
        .clone()
        .unwrap_or_else(|| detect_profile(&[title.as_deref(), atc.as_deref()]));
    let mut a = ensure_airframe(pool, &reg, Some(profile), title.as_deref()).await?;
    let cat = a.cat();
    let r = rates(pool).await;
    let now = Utc::now();
    let mut comps = load_components(pool, &reg).await?;
    // (24/10) Before snapshot: if the flight is deleted, exactly what
    // changed is subtracted (even if there are later flights).
    let before_af = (a.counters.clone(), a.consumables.clone(), a.egt.clone());
    let mut before_comps = comps.clone();
    // (16/11) Whatever failed or degraded in flight is already saved: its state
    // from before is the pre-flight state (from the undo record saved in
    // flight, which survives a SimFleet restart, and from the recorder).
    if let Some(saved) = live_undo(pool, rec.flight_id).await {
        for p in &saved.parts {
            if let Some(b) = before_comps.iter_mut().find(|b| b.id == p.id) {
                b.status = p.status_before.clone();
                b.defect_id = p.defect_before;
            }
        }
    }
    for ch in &rec.live_changes {
        if let Some(b) = before_comps.iter_mut().find(|b| b.id == ch.id) {
            b.status = ch.status_before.clone();
            b.defect_id = ch.defect_before;
        }
    }
    let mut wear = WearLog(Vec::new());
    let mut events = std::mem::take(&mut rec.events);

    if let (Some(fpm), Some(last)) = (landing_fpm, rec.landings.last_mut()) {
        if fpm < 0 {
            last.sink_fpm = (-fpm) as f64;
        }
    }

    // 1) Counters.
    let seats = cat.seats(&a.variant);
    let pax = (seats * 0.8).round();
    add_counters(&mut a.counters, &rec, pax, &mut wear);

    // 1b) (02/11) Seats: only the occupied ones wear out.
    let flight_pax: Option<i64> = sqlx::query_scalar("SELECT passengers FROM flight_log WHERE id = ?1")
        .bind(rec.flight_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .flatten();
    let occupied = occupy_seats(&reg, rec.flight_id, &comps, flight_pax);
    if !occupied.is_empty() {
        let set: std::collections::HashSet<&str> = occupied.iter().map(String::as_str).collect();
        for c in comps
            .iter_mut()
            .filter(|c| SEAT_KEYS.contains(&c.key.as_str()) && set.contains(c.pos.as_str()))
        {
            if c.status != "Failed" && c.life > 0.0 {
                c.wear = (c.wear + 100.0 * r.cabin / c.life).min(100.0);
            }
        }
        for seat in &occupied {
            *a.counters.wear_extra.entry(format!("SeatCycles:{seat}")).or_default() += 1.0;
        }
        wear.add("Passenger seats occupied".into(), occupied.len() as f64, "seats");
    }

    // 2) EGT margin per takeoff (TOGA wears more than FLEX).
    let flex = rec.takeoffs.saturating_sub(rec.toga_takeoffs) as f64;
    for (i, m) in a.egt.iter_mut().enumerate() {
        if rec.eng_ran.get(i).copied().unwrap_or(false) {
            *m = (*m - 0.2 * rec.toga_takeoffs as f64 - 0.04 * flex).max(0.0);
        }
    }

    // 3) Effects: exceedances + landings.
    let mut effects = std::mem::take(&mut rec.effects);
    for l in &rec.landings {
        effects.extend(landing_effects(l, cat, &a.variant, &mut events));
    }
    let mut raises = apply_effects(effects, &mut comps, cat, &r, &mut wear);

    // 4) Normal tire and brake wear (TechLog's WearRules).
    landing_wear(&rec, &mut comps, cat, &r, &mut wear);

    // 5) Consumables.
    for cdef in &cat.consumables {
        for pos in cdef.positions_or_single() {
            let basis = match cdef.usage_basis.as_deref() {
                Some("engHours") => rec.eng_h[engine_index(&pos) - 1],
                Some("apuHours") => rec.apu_h,
                Some("blockHours") => rec.block_h,
                Some("flightHours") => rec.air_h,
                _ => 0.0,
            };
            let used = cdef.use_per_unit * basis + cdef.use_per_pax_hour * pax * rec.block_h;
            let key = if pos.is_empty() { cdef.key.clone() } else { format!("{}:{pos}", cdef.key) };
            let cap = cdef.capacity(&a.engine);
            let level = a.consumables.get(&key).copied().unwrap_or(if cdef.fills { 0.0 } else { cap });
            if cdef.key == "ENG_OIL" {
                if let Some(crit) = cdef.critical {
                    let i = engine_index(&pos) - 1;
                    if level < crit && rec.eng_h[i] > 0.05 {
                        raises.push(("72-00-06", Some(pos.clone()), format!("Engine {pos} run with {level:.1} qt of oil: bearings failed")));
                    }
                }
            }
            if used <= 0.0 {
                continue;
            }
            let new = if cdef.fills { (level + used).min(cap) } else { (level - used).max(0.0) };
            a.consumables.insert(key, (new * 10.0).round() / 10.0);
            wear.add(cdef.name_for(&pos), if cdef.fills { used } else { -used }, &cdef.unit);
        }
    }

    // 6) Failures under load (≤ 3 %) at the flight's stress moments (the
    //    ones not already evaluated in flight).
    let mut failures: Vec<(usize, String)> = Vec::new();
    let unseen = &rec.stress[rec.live_stress_seen.min(rec.stress.len())..];
    stress_failures(unseen, &comps, &a, &r, now, &mut failures);

    // 7) Life: failure (≤ 0 %) and degradation (≤ 15 %).
    life_failures(&comps, &a, &r, now, &mut failures);
    for (idx, why) in failures {
        let c = &mut comps[idx];
        let Some(def) = cat.component(&c.key) else { continue };
        let (mel, source, detail) = failure_defect(c, def, &why);
        if let Some(prev) = c.defect_id.take() {
            rectify(pool, prev, "superseded by the failure").await?;
        }
        let pos = (!c.pos.is_empty()).then_some(c.pos.as_str());
        c.defect_id = raise(pool, cat, &reg, mel, pos, source, Some(&c.key), &detail, Some(rec.flight_id)).await?;
        c.status = "Failed".into();
        // (02/11) Seat: it gets blocked and its defect is deferred under the MEL
        // (it does not leave the aircraft NO-GO).
        if def.kind() == "seat" {
            if let Some(id) = c.defect_id {
                defer_defect(pool, &a, id).await?;
            }
        }
        events.push(FlightEvent { phase: "FLIGHT".into(), kind: "DEFECT".into(), severity: "Warning".into(), text: format!("{} failed: {why}", def.name_for(&c.pos)) });
    }
    for c in comps.iter_mut() {
        if c.status != "Ok" {
            continue;
        }
        let Some(def) = cat.component(&c.key) else { continue };
        if let Some(rem) = degrades(c, def, &a, &r, now) {
            let (mel, detail) = degraded_defect(c, def, rem);
            let pos = (!c.pos.is_empty()).then_some(c.pos.as_str());
            c.defect_id = raise(pool, cat, &reg, &mel, pos, "Life", Some(&c.key), &detail, Some(rec.flight_id)).await?;
            c.status = "Degraded".into();
        }
    }

    // 8) Defects from exceedances / landings.
    for (mel, pos, detail) in raises {
        let src = if mel.starts_with("05-51") || mel.starts_with("32-1") { "Landing" } else { "Exceedance" };
        raise(pool, cat, &reg, mel, pos.as_deref(), src, None, &detail, Some(rec.flight_id)).await?;
    }
    for (i, m) in a.egt.clone().iter().enumerate() {
        if *m < 10.0 {
            let pos = (i + 1).to_string();
            raise(pool, cat, &reg, "72-00-04", Some(&pos), "Wear", Some("EGT_MARGIN"), &format!("EGT margin {m:.0} °C."), Some(rec.flight_id)).await?;
        }
    }

    // 9) Dispatch violation: took off with open NO-GO items or overdue
    //    checks (like TechLog: flag + "Departed NO-GO: …" event).
    let mut violation = false;
    if rec.takeoffs > 0 {
        let started: Option<String> = sqlx::query_scalar("SELECT started_at FROM flight_log WHERE id = ?1")
            .bind(rec.flight_id)
            .fetch_optional(pool)
            .await?
            .flatten();
        if let Some(start) = started.as_deref().and_then(parse_any_utc) {
            let mut items: Vec<String> = Vec::new();
            for d in sqlx::query("SELECT title, raised_at, rectified_at FROM mx_defect WHERE registration = ?1 AND category = 'NoGo'")
                .bind(&reg)
                .fetch_all(pool)
                .await?
            {
                let raised = d.try_get::<String, _>("raised_at").ok().as_deref().and_then(parse_any_utc);
                let fixed = d.try_get::<Option<String>, _>("rectified_at").ok().flatten().as_deref().and_then(parse_any_utc);
                if raised.is_some_and(|t| t < start) && fixed.is_none_or(|t| t > start) {
                    items.push(d.try_get("title").unwrap_or_default());
                }
            }
            for st in check_states(pool, &a).await? {
                if st.due.is_some_and(|d| d < start) {
                    items.push(format!("{} overdue", st.name));
                }
            }
            items.dedup();
            if !items.is_empty() {
                violation = true;
                let more = if items.len() > 3 { format!(" and {} more", items.len() - 3) } else { String::new() };
                let text = format!("Departed NO-GO: {}{more}", items.iter().take(3).cloned().collect::<Vec<_>>().join(", "));
                events.push(FlightEvent { phase: "TAKEOFF".into(), kind: "DISPATCH_VIOLATION".into(), severity: "Warning".into(), text });
            }
        }
    }

    // 10) Save everything.
    for c in &comps {
        save_component(pool, c).await?;
    }
    save_airframe(pool, &a).await?;
    housekeeping(pool, &a).await?;
    let warnings = events.iter().filter(|e| e.severity == "Warning").count();
    let summary = format!(
        "{:.1} h block, {} landing(s){}",
        rec.block_h,
        rec.landings.len(),
        if warnings > 0 { format!(", {warnings} warning(s)") } else { String::new() }
    );
    let undo = FlightUndo {
        counters_before: before_af.0,
        counters_after: a.counters.clone(),
        consumables_before: before_af.1,
        consumables_after: a.consumables.clone(),
        egt_before: before_af.2,
        egt_after: a.egt.clone(),
        parts: comps
            .iter()
            .filter_map(|c| {
                let b = before_comps.iter().find(|b| b.id == c.id)?;
                // (02/11) A seat only goes here if it failed; its usage goes in `seats`.
                let seat = SEAT_KEYS.contains(&c.key.as_str());
                let changed = (!seat && (b.basis_at_install != c.basis_at_install || b.wear != c.wear))
                    || b.status != c.status
                    || b.defect_id != c.defect_id;
                changed.then(|| PartUndo {
                    id: c.id,
                    key: c.key.clone(),
                    pos: c.pos.clone(),
                    serial: c.serial,
                    basis_before: b.basis_at_install,
                    basis_after: c.basis_at_install,
                    wear_before: b.wear,
                    wear_after: c.wear,
                    status_before: b.status.clone(),
                    status_after: c.status.clone(),
                    defect_before: b.defect_id,
                    defect_after: c.defect_id,
                })
            })
            .collect(),
        seats: SeatUndo { occupied, rate: r.cabin },
    };
    sqlx::query(
        "INSERT OR REPLACE INTO mx_flight (flight_id, registration, summary, events, wear, dispatch_violation, created_at, undo) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
    )
    .bind(rec.flight_id)
    .bind(&reg)
    .bind(&summary)
    .bind(serde_json::to_string(&events)?)
    .bind(serde_json::to_string(&wear.0)?)
    .bind(violation)
    .bind(now.to_rfc3339())
    .bind(serde_json::to_string(&undo)?)
    .execute(pool)
    .await?;
    tracing::info!(target: "mx", "flight {} applied to the Tech Log of {reg}: {summary}", rec.flight_id);
    Ok(())
}

// ---------------------------------------------------------------------------
// (24/10) Deleting a flight reverts what it left in the Tech Log
// ---------------------------------------------------------------------------

/// What a flight changed on the aircraft (before/after), saved in
/// `mx_flight.undo` when it is applied.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct FlightUndo {
    counters_before: Counters,
    counters_after: Counters,
    consumables_before: HashMap<String, f64>,
    consumables_after: HashMap<String, f64>,
    egt_before: Vec<f64>,
    egt_after: Vec<f64>,
    parts: Vec<PartUndo>,
    /// (02/11) Seats the flight occupied and the cabin wear rate at the time.
    seats: SeatUndo,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SeatUndo {
    occupied: Vec<String>,
    rate: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PartUndo {
    id: i64,
    /// Part by key + position + serial: the local `id` changes if the Tech
    /// Log is restored from the cloud on another PC.
    key: String,
    pos: String,
    serial: i64,
    basis_before: f64,
    basis_after: f64,
    wear_before: f64,
    wear_after: f64,
    status_before: String,
    status_after: String,
    defect_before: Option<i64>,
    defect_after: Option<i64>,
}

/// `cur -= (after - before)` field by field (not going below 0).
fn undo_counters(cur: &mut Counters, before: &Counters, after: &Counters) {
    let d = |c: &mut f64, b: f64, a: f64| *c = (*c + b - a).max(0.0);
    d(&mut cur.flight_hours, before.flight_hours, after.flight_hours);
    d(&mut cur.block_hours, before.block_hours, after.block_hours);
    d(&mut cur.cycles, before.cycles, after.cycles);
    d(&mut cur.landings, before.landings, after.landings);
    d(&mut cur.pax_cycles, before.pax_cycles, after.pax_cycles);
    d(&mut cur.apu_hours, before.apu_hours, after.apu_hours);
    d(&mut cur.apu_starts, before.apu_starts, after.apu_starts);
    for i in 0..2 {
        d(&mut cur.eng_hours[i], before.eng_hours[i], after.eng_hours[i]);
        d(&mut cur.eng_cycles[i], before.eng_cycles[i], after.eng_cycles[i]);
        d(&mut cur.eng_starts[i], before.eng_starts[i], after.eng_starts[i]);
        d(&mut cur.rev_deploys[i], before.rev_deploys[i], after.rev_deploys[i]);
    }
    for (k, a) in &after.wear_extra {
        let b = before.wear_extra.get(k).copied().unwrap_or(0.0);
        let c = cur.wear_extra.entry(k.clone()).or_default();
        *c = (*c + b - a).max(0.0);
    }
}

/// Reverts what flight `flight_id` left in SimFleet's Tech Log (the
/// flight was deleted). With its `undo` (flights since v8.3.3) exactly
/// its changes are subtracted (counters, consumables, EGT margin and parts),
/// even if there are later flights; a part replaced since then is no longer touched.
/// Without `undo` (earlier flights) only its record and its open defects are
/// removed. Defects it opened that are still open or deferred are deleted;
/// what was already repaired stays as history. `false` if the flight had no record.
pub async fn revert_flight(pool: &SqlitePool, flight_id: i64) -> Result<bool> {
    let Some(row) = sqlx::query("SELECT registration, undo, created_at FROM mx_flight WHERE flight_id = ?1")
        .bind(flight_id)
        .fetch_optional(pool)
        .await?
    else {
        return Ok(false);
    };
    let reg: String = row.try_get("registration")?;
    let created: String = row.try_get("created_at").unwrap_or_default();
    let undo: Option<FlightUndo> = row
        .try_get::<Option<String>, _>("undo")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok());
    if let Some(u) = &undo {
        if let Some(mut a) = load_airframe(pool, &reg).await? {
            undo_counters(&mut a.counters, &u.counters_before, &u.counters_after);
            for (k, after) in &u.consumables_after {
                let before = u.consumables_before.get(k).copied().unwrap_or(*after);
                let cur = a.consumables.entry(k.clone()).or_insert(*after);
                *cur = (*cur + before - after).max(0.0);
            }
            for (i, cur) in a.egt.iter_mut().enumerate() {
                if let (Some(b), Some(af)) = (u.egt_before.get(i), u.egt_after.get(i)) {
                    *cur += b - af;
                }
            }
            save_airframe(pool, &a).await?;
            let mut comps = load_components(pool, &reg).await?;
            for p in &u.parts {
                let same = |c: &Comp| {
                    c.serial == p.serial && if p.key.is_empty() { c.id == p.id } else { c.key == p.key && c.pos == p.pos }
                };
                let Some(c) = comps.iter_mut().find(|c| same(c)) else {
                    continue;
                };
                c.basis_at_install += p.basis_before - p.basis_after;
                c.wear = (c.wear + p.wear_before - p.wear_after).clamp(0.0, 100.0);
                if c.status == p.status_after {
                    c.status = p.status_before.clone();
                }
                if c.defect_id == p.defect_after {
                    c.defect_id = p.defect_before;
                }
                save_component(pool, c).await?;
            }
            // (02/11) Occupied seats: what the flight wore out (the ones that
            // failed are already restored above; the ones changed later are not touched).
            if !u.seats.occupied.is_empty() && u.seats.rate > 0.0 {
                let in_parts: std::collections::HashSet<(&str, &str)> =
                    u.parts.iter().map(|p| (p.key.as_str(), p.pos.as_str())).collect();
                let replaced: Vec<i64> = sqlx::query_scalar(
                    "SELECT id FROM mx_component WHERE registration = ?1 AND installed_at > ?2
                       AND key IN ('SEAT_RECLINE', 'SEAT_TRAY', 'SEAT_BELT', 'SEAT_LIGHT')",
                )
                .bind(&reg)
                .bind(&created)
                .fetch_all(pool)
                .await?;
                let occupied: std::collections::HashSet<&str> = u.seats.occupied.iter().map(String::as_str).collect();
                for c in comps.iter_mut().filter(|c| SEAT_KEYS.contains(&c.key.as_str()) && occupied.contains(c.pos.as_str())) {
                    if in_parts.contains(&(c.key.as_str(), c.pos.as_str())) || replaced.contains(&c.id) || c.life <= 0.0 {
                        continue;
                    }
                    c.wear = (c.wear - 100.0 * u.seats.rate / c.life).max(0.0);
                    save_component(pool, c).await?;
                }
            }
        }
    }
    let defects = sqlx::query("DELETE FROM mx_defect WHERE raised_flight_id = ?1 AND status IN ('Open', 'Deferred')")
        .bind(flight_id)
        .execute(pool)
        .await?
        .rows_affected();
    // No part points to a defect that no longer exists.
    sqlx::query(
        "UPDATE mx_component SET defect_id = NULL WHERE registration = ?1 AND defect_id IS NOT NULL
           AND defect_id NOT IN (SELECT id FROM mx_defect)",
    )
    .bind(&reg)
    .execute(pool)
    .await?;
    sqlx::query("DELETE FROM mx_flight WHERE flight_id = ?1")
        .bind(flight_id)
        .execute(pool)
        .await?;
    tracing::info!(
        target: "mx",
        "flight {flight_id} deleted: reverted in the Tech Log of {reg} ({}; {defects} defect(s) removed)",
        if undo.is_some() { "exacto" } else { "record only, flight prior to v8.3.3" }
    );
    Ok(true)
}

/// Reverts the Tech Log records of flights that no longer exist.
pub async fn revert_orphans(pool: &SqlitePool) -> Result<u64> {
    let ids: Vec<i64> =
        sqlx::query_scalar("SELECT flight_id FROM mx_flight WHERE flight_id NOT IN (SELECT id FROM flight_log)")
            .fetch_all(pool)
            .await?;
    let mut n = 0;
    for id in ids {
        if revert_flight(pool, id).await? {
            n += 1;
        }
    }
    Ok(n)
}

// ---------------------------------------------------------------------------
// Calendar maintenance: overdue checks and deferred defects that expire
// ---------------------------------------------------------------------------

fn check_mel(key: &str) -> &'static str {
    match key {
        "DAILY" => "05-20-01",
        "WEEKLY" => "05-20-02",
        "A" => "05-20-03",
        _ => "05-20-04",
    }
}

struct CheckState {
    key: String,
    name: String,
    last: Option<DateTime<Utc>>,
    due: Option<DateTime<Utc>>,
    hours_left: Option<f64>,
    overdue: bool,
}

async fn check_states(pool: &SqlitePool, a: &Airframe) -> Result<Vec<CheckState>> {
    let rows = sqlx::query("SELECT * FROM mx_check WHERE registration = ?1")
        .bind(&a.reg)
        .fetch_all(pool)
        .await?;
    let now = Utc::now();
    Ok(a.cat()
        .limits
        .checks
        .iter()
        .map(|def| {
            let row = rows.iter().find(|r| r.try_get::<String, _>("key").ok().as_deref() == Some(def.key.as_str()));
            let last = row
                .and_then(|r| r.try_get::<String, _>("last_done_at").ok())
                .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
                .map(|d| d.with_timezone(&Utc));
            let fh0: f64 = row.and_then(|r| r.try_get("last_done_fh").ok()).unwrap_or(0.0);
            let fc0: f64 = row.and_then(|r| r.try_get("last_done_fc").ok()).unwrap_or(0.0);
            let interval_h = def.days.map(|d| d * 24.0).or(def.hours);
            let due = last.zip(interval_h).map(|(t, h)| t + CDur::minutes((h * 60.0) as i64));
            let mut left = due.map(|d| (d - now).num_minutes() as f64 / 60.0);
            if let Some(fh) = def.flight_hours {
                let l = fh0 + fh - a.counters.flight_hours;
                left = Some(left.map_or(l, |x| x.min(l)));
            }
            let fc_over = def.cycles.is_some_and(|fc| a.counters.cycles >= fc0 + fc);
            CheckState {
                key: def.key.clone(),
                name: def.name.clone(),
                last,
                due,
                hours_left: left,
                overdue: left.is_some_and(|l| l <= 0.0) || fc_over,
            }
        })
        .collect())
}

/// Overdue checks → NO-GO defect; deferred defects reaching their date are
/// fixed by maintenance (and charged), as in TechLog.
async fn housekeeping(pool: &SqlitePool, a: &Airframe) -> Result<()> {
    let managed = crate::techlog::managed_registrations().await;
    if managed.contains_key(&crate::techlog::airframe_reg(&a.reg)) {
        return Ok(());
    }
    let cat = a.cat();
    for st in check_states(pool, a).await? {
        if st.overdue {
            raise(pool, cat, &a.reg, check_mel(&st.key), None, "Check", Some(&format!("CHECK:{}", st.key)), &format!("{} overdue.", st.name), None).await?;
        }
    }
    let today = Utc::now().date_naive();
    let rows = sqlx::query("SELECT id, deferred_until FROM mx_defect WHERE registration = ?1 AND status = 'Deferred'")
        .bind(&a.reg)
        .fetch_all(pool)
        .await?;
    for r in rows {
        let id: i64 = r.try_get("id").unwrap_or(0);
        let until: Option<String> = r.try_get("deferred_until").ok().flatten();
        if until
            .as_deref()
            .and_then(|u| NaiveDate::parse_from_str(u, "%Y-%m-%d").ok())
            .is_some_and(|d| d <= today)
        {
            fix_defect(pool, a, id, "fixed by maintenance as scheduled").await?;
        }
    }
    Ok(())
}

async fn in_flight(pool: &SqlitePool, reg: &str) -> bool {
    let rows = sqlx::query(
        "SELECT aircraft_registration FROM flight_log WHERE ended_at IS NULL AND started_at >= datetime('now', '-1 day')",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    rows.iter().any(|r| {
        r.try_get::<Option<String>, _>("aircraft_registration")
            .ok()
            .flatten()
            .is_some_and(|x| normalize_reg(&x) == reg)
    })
}

// ---------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------

/// (24/10) Real price to replace or repair a part (`maint_prices`): at
/// exchange price, with the labor of the region of the airport
/// where the aircraft is. With no price in the table, the previous per-ATA one.
async fn part_job_cost(pool: &SqlitePool, a: &Airframe, def: &CompDef, repair: bool) -> f64 {
    use crate::maint_prices as mp;
    let fleet = mp::Fleet::from_family(a.family.id());
    let rate = mp::labor_rate(pool, &a.reg).await;
    let priced = if repair {
        mp::repair_cost(&def.key, fleet, rate)
    } else {
        mp::replace_cost(&def.key, fleet, rate)
    };
    priced.unwrap_or_else(|| {
        let cat = a.cat();
        let base = crate::techlog::part_cost_by_ata(Some(def.ata), &cat.spares.common_ata, &cat.spares.rare_ata);
        mp::fallback_part(base, repair, rate)
    })
}

/// (24/10) Recalculates once, with the real prices, the charges already made
/// for the own Tech Log: checks, parts and defects (with the rate of where the aircraft
/// is today and its current maintenance level). Consumable services
/// don't store the amount served: they stay as they were.
pub async fn reprice_history(pool: &SqlitePool) -> Result<usize> {
    use crate::maint_prices as mp;
    let rows = sqlx::query("SELECT id, registration, component, cost, serviced_at FROM maintenance_log WHERE component LIKE 'mx:%'")
        .fetch_all(pool)
        .await?;
    let mut rates: HashMap<String, (f64, f64)> = HashMap::new();
    let mut changed = 0;
    for r in rows {
        let id: i64 = r.try_get("id").unwrap_or(0);
        let reg: String = r.try_get("registration").unwrap_or_default();
        let component: String = r.try_get("component").unwrap_or_default();
        let old: f64 = r.try_get("cost").unwrap_or(0.0);
        let at: String = r.try_get("serviced_at").unwrap_or_default();
        let Some((kind, detail)) = component.strip_prefix("mx:").and_then(|c| c.split_once(':')) else { continue };
        let Some(a) = load_airframe(pool, &reg).await? else { continue };
        let (rate, mult) = match rates.get(&reg) {
            Some(v) => *v,
            None => {
                let v = (
                    mp::labor_rate(pool, &reg).await,
                    crate::aircraft_maintenance::level_mult_for_registration(pool, &reg).await,
                );
                *rates.entry(reg.clone()).or_insert(v)
            }
        };
        let cat = a.cat();
        let fleet = mp::Fleet::from_family(a.family.id());
        let base = match kind {
            "check" => Some(mp::check_cost(detail, fleet, rate)),
            "part_replace" | "part_repair" => cat
                .components
                .iter()
                .find(|d| d.positions_or_single().iter().any(|p| d.name_for(p).eq_ignore_ascii_case(detail)))
                .map(|d| {
                    let repair = kind == "part_repair";
                    let priced = if repair { mp::repair_cost(&d.key, fleet, rate) } else { mp::replace_cost(&d.key, fleet, rate) };
                    priced.unwrap_or_else(|| {
                        let base = crate::techlog::part_cost_by_ata(Some(d.ata), &cat.spares.common_ata, &cat.spares.rare_ata);
                        mp::fallback_part(base, repair, rate)
                    })
                }),
            "defect" => {
                let mel: Option<String> = sqlx::query_scalar("SELECT mel_id FROM mx_defect WHERE registration = ?1 AND title = ?2 ORDER BY id DESC LIMIT 1")
                    .bind(&reg)
                    .bind(detail)
                    .fetch_optional(pool)
                    .await?
                    .flatten();
                let hours = mel.as_deref().and_then(|m| cat.mel_item(m)).and_then(|m| m.fix_hours).unwrap_or(1.0).max(0.5);
                Some(mp::defect_cost(hours, 0.0, rate))
            }
            _ => None,
        };
        let Some(base) = base else { continue };
        let new = (base * mult).round();
        if (new - old).abs() < 0.5 {
            continue;
        }
        sqlx::query("UPDATE maintenance_log SET cost = ?2 WHERE id = ?1").bind(id).bind(new).execute(pool).await?;
        sqlx::query("UPDATE mx_servicing SET cost = ?5 WHERE registration = ?1 AND at = ?2 AND kind = ?3 AND detail = ?4")
            .bind(&reg)
            .bind(&at)
            .bind(kind)
            .bind(detail)
            .bind(new)
            .execute(pool)
            .await?;
        tracing::info!(target: "mx", "{reg} {component}: {old:.0} → {new:.0} USD (real prices)");
        changed += 1;
    }
    Ok(changed)
}

async fn replace_part(pool: &SqlitePool, a: &Airframe, c: &mut Comp, def: &CompDef) -> Result<f64> {
    let now = Utc::now();
    c.serial += 1;
    c.life = (def.life * life_factor(&a.reg, &def.key, &c.pos, c.serial) * 10.0).round() / 10.0;
    c.basis_at_install = a.counters.wear_value(def.basis(), engine_index(&c.pos), now);
    c.wear = 0.0;
    c.repairs = 0;
    c.status = "Ok".into();
    if let Some(d) = c.defect_id.take() {
        rectify(pool, d, "part replaced").await?;
    }
    sqlx::query("UPDATE mx_component SET installed_at = ?2 WHERE id = ?1")
        .bind(c.id)
        .bind(now.to_rfc3339())
        .execute(pool)
        .await?;
    save_component(pool, c).await?;
    let cost = part_job_cost(pool, a, def, false).await;
    charge(pool, &a.reg, "part_replace", &def.name_for(&c.pos), cost).await
}

async fn repair_part(pool: &SqlitePool, a: &Airframe, r: &Rates, c: &mut Comp, def: &CompDef) -> Result<Option<f64>> {
    let steps = &a.cat().limits.common.repair_to_pct;
    if def.kind() == "wear" || c.repairs as usize >= steps.len() {
        return Ok(None);
    }
    let to = steps[c.repairs as usize];
    set_remaining(c, def, a, r, to, Utc::now());
    c.repairs += 1;
    c.status = "Ok".into();
    if let Some(d) = c.defect_id.take() {
        rectify(pool, d, &format!("part repaired to {to:.0}%")).await?;
    }
    save_component(pool, c).await?;
    let cost = part_job_cost(pool, a, def, true).await;
    Ok(Some(charge(pool, &a.reg, "part_repair", &def.name_for(&c.pos), cost).await?))
}

async fn perform_check(pool: &SqlitePool, a: &Airframe, key: &str) -> Result<f64> {
    sqlx::query(
        "INSERT INTO mx_check (registration, key, last_done_at, last_done_fh, last_done_fc) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(registration, key) DO UPDATE SET last_done_at = excluded.last_done_at, last_done_fh = excluded.last_done_fh, last_done_fc = excluded.last_done_fc",
    )
    .bind(&a.reg)
    .bind(key)
    .bind(Utc::now().to_rfc3339())
    .bind(a.counters.flight_hours)
    .bind(a.counters.cycles)
    .execute(pool)
    .await?;
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM mx_defect WHERE registration = ?1 AND component_key = ?2 AND status IN ('Open','Deferred')",
    )
    .bind(&a.reg)
    .bind(format!("CHECK:{key}"))
    .fetch_all(pool)
    .await?;
    for id in ids {
        rectify(pool, id, "check performed").await?;
    }
    let rate = crate::maint_prices::labor_rate(pool, &a.reg).await;
    let fleet = crate::maint_prices::Fleet::from_family(a.family.id());
    charge(pool, &a.reg, "check", key, crate::maint_prices::check_cost(key, fleet, rate)).await
}

/// Rectifies a defect: if it belongs to a part, repairs it (if possible) or
/// replaces it; if it belongs to a check, performs it; otherwise, shop hours.
async fn fix_defect(pool: &SqlitePool, a: &Airframe, id: i64, how: &str) -> Result<f64> {
    let row = sqlx::query("SELECT * FROM mx_defect WHERE id = ?1 AND registration = ?2")
        .bind(id)
        .bind(&a.reg)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| anyhow!("defect not found"))?;
    let comp_key: Option<String> = row.try_get("component_key").ok().flatten();
    let pos: Option<String> = row.try_get("position").ok().flatten();
    let mel: Option<String> = row.try_get("mel_id").ok().flatten();
    let cat = a.cat();
    if let Some(k) = comp_key.as_deref().and_then(|k| k.strip_prefix("CHECK:")) {
        return perform_check(pool, a, k).await;
    }
    if let Some(k) = comp_key.as_deref().filter(|k| cat.component(k).is_some()) {
        let def = cat.component(k).unwrap();
        let mut comps = load_components(pool, &a.reg).await?;
        if let Some(c) = comps.iter_mut().find(|c| c.key == k && Some(c.pos.as_str()) == pos.as_deref().or(Some(""))) {
            let r = rates(pool).await;
            let cost = if c.status == "Failed" || def.kind() == "wear" {
                replace_part(pool, a, c, def).await?
            } else {
                match repair_part(pool, a, &r, c, def).await? {
                    Some(cost) => cost,
                    None => replace_part(pool, a, c, def).await?,
                }
            };
            rectify(pool, id, how).await?;
            return Ok(cost);
        }
    }
    let hours = mel
        .as_deref()
        .and_then(|m| cat.mel_item(m))
        .and_then(|m| m.fix_hours)
        .unwrap_or(1.0)
        .max(0.5);
    let title: String = row.try_get("title").unwrap_or_default();
    rectify(pool, id, how).await?;
    let rate = crate::maint_prices::labor_rate(pool, &a.reg).await;
    charge(pool, &a.reg, "defect", &title, crate::maint_prices::defect_cost(hours, 0.0, rate)).await
}

async fn defer_defect(pool: &SqlitePool, a: &Airframe, id: i64) -> Result<bool> {
    let row = sqlx::query("SELECT category, status FROM mx_defect WHERE id = ?1 AND registration = ?2")
        .bind(id)
        .bind(&a.reg)
        .fetch_optional(pool)
        .await?;
    let Some(row) = row else { return Ok(false) };
    let cat: String = row.try_get("category").unwrap_or_default();
    let status: String = row.try_get("status").unwrap_or_default();
    let Some(days) = defer_days(&cat) else { return Ok(false) };
    if status != "Open" {
        return Ok(false);
    }
    let until = (Utc::now().date_naive() + CDur::days(days)).format("%Y-%m-%d").to_string();
    sqlx::query("UPDATE mx_defect SET status = 'Deferred', deferred_until = ?2 WHERE id = ?1")
        .bind(id)
        .bind(&until)
        .execute(pool)
        .await?;
    Ok(true)
}

async fn service(pool: &SqlitePool, a: &mut Airframe, kind: &str) -> Result<f64> {
    let key = kind.split(':').next().unwrap_or(kind);
    let cdef = a.cat().consumable(key).ok_or_else(|| anyhow!("unknown consumable"))?;
    let cap = cdef.capacity(&a.engine);
    let before = a.consumables.get(kind).copied().unwrap_or(if cdef.fills { 0.0 } else { cap });
    let after = if cdef.fills { 0.0 } else { cap };
    a.consumables.insert(kind.to_string(), after);
    save_airframe(pool, a).await?;
    let rate = crate::maint_prices::labor_rate(pool, &a.reg).await;
    let cost = crate::maint_prices::consumable_cost(key, (after - before).abs(), rate);
    charge(pool, &a.reg, "service", kind, cost).await
}

/// (28/11) GSX did a turnaround service (water, lavatories, catering) on an
/// aircraft of SimFleet's own Tech Log: its level is set as if serviced,
/// without a charge (GSX's receipt is what Finances charges). Aircraft the
/// Tech Log doesn't know yet are not created. `true` when a level changed.
pub async fn serviced_by_gsx(pool: &SqlitePool, registration: &str, key: &str) -> Result<bool> {
    let reg = normalize_reg(registration);
    let Some(mut a) = load_airframe(pool, &reg).await? else { return Ok(false) };
    let Some(cdef) = a.cat().consumable(key) else { return Ok(false) };
    let full = if cdef.fills { 0.0 } else { cdef.capacity(&a.engine) };
    let mut kinds: Vec<String> = a
        .consumables
        .keys()
        .filter(|k| k.as_str() == key || k.starts_with(&format!("{key}:")))
        .cloned()
        .collect();
    if kinds.is_empty() {
        kinds.push(key.to_string());
    }
    let mut changed = false;
    for kind in kinds {
        if a.consumables.insert(kind, full).is_none_or(|before| (before - full).abs() > f64::EPSILON) {
            changed = true;
        }
    }
    if changed {
        // Only the levels: `save_airframe` would also move `last_seen_at`.
        sqlx::query("UPDATE mx_airframe SET consumables = ?2 WHERE registration = ?1")
            .bind(&a.reg)
            .bind(serde_json::to_string(&a.consumables)?)
            .execute(pool)
            .await?;
    }
    Ok(changed)
}

pub async fn action(pool: &SqlitePool, req: TlActionRequest) -> Result<TlActionResult> {
    let reg = normalize_reg(&req.registration);
    if in_flight(pool, &reg).await {
        return Err(anyhow!("in_flight"));
    }
    let mut a = ensure_airframe(pool, &reg, None, None).await?;
    let cat = a.cat();
    let r = rates(pool).await;
    let id = || req.id.ok_or_else(|| anyhow!("missing id"));
    let (ok, message) = match req.action.as_str() {
        "fix" => {
            let cost = fix_defect(pool, &a, id()?, "fixed by the pilot").await?;
            (true, format!("Fixed ({cost:.0} USD)."))
        }
        "defer" => {
            if defer_defect(pool, &a, id()?).await? {
                (true, "Deferred under the MEL.".into())
            } else {
                (false, "This item cannot be deferred.".into())
            }
        }
        "deferAll" => {
            let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM mx_defect WHERE registration = ?1 AND status = 'Open'")
                .bind(&reg)
                .fetch_all(pool)
                .await?;
            let mut n = 0;
            for i in ids {
                if defer_defect(pool, &a, i).await? {
                    n += 1;
                }
            }
            (true, format!("{n} item(s) deferred."))
        }
        "partFix" | "partReplace" => {
            let ids = req.ids.clone().or_else(|| req.id.map(|i| vec![i])).unwrap_or_default();
            let mut comps = load_components(pool, &reg).await?;
            let mut total = 0.0;
            let mut refused = 0;
            for c in comps.iter_mut().filter(|c| ids.contains(&c.id)) {
                let Some(def) = cat.component(&c.key) else { continue };
                if req.action == "partReplace" {
                    total += replace_part(pool, &a, c, def).await?;
                } else {
                    match repair_part(pool, &a, &r, c, def).await? {
                        Some(cost) => total += cost,
                        None => refused += 1,
                    }
                }
            }
            if refused > 0 && total == 0.0 {
                (false, "This part cannot be repaired any more: replace it.".into())
            } else {
                (true, format!("Done ({total:.0} USD)."))
            }
        }
        "service" => {
            let kind = req.key.clone().ok_or_else(|| anyhow!("missing service"))?;
            let cost = service(pool, &mut a, &kind).await?;
            // (8.4.x) If GSX already charged this service on this turnaround, the Tech
            // Log one is refunded immediately (and this is reported).
            let component = format!("mx:service:{kind}");
            let refunded = cost > 0.0
                && crate::service_refunds::svc_of_charge(&component).is_some()
                && match crate::service_refunds::reconcile_from_db(pool).await {
                    Ok(o) => o.refunded.iter().any(|(r, c, _)| r == &a.reg && c == &component),
                    Err(e) => {
                        tracing::warn!(target: "mx", "refund for {component}: {e:#}");
                        false
                    }
                };
            let cost = format!("{cost:.0}");
            if refunded {
                (true, crate::tr!("mx.servicedRefundedGsx", cost = cost))
            } else {
                (true, crate::tr!("mx.serviced", cost = cost))
            }
        }
        "check" => {
            let key = req.key.clone().ok_or_else(|| anyhow!("missing check"))?;
            let cost = perform_check(pool, &a, &key).await?;
            (true, format!("{key} check done ({cost:.0} USD)."))
        }
        "callMaintenance" => {
            let mut total = 0.0;
            let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM mx_defect WHERE registration = ?1 AND status IN ('Open','Deferred')")
                .bind(&reg)
                .fetch_all(pool)
                .await?;
            for i in ids {
                total += fix_defect(pool, &a, i, "fixed by maintenance").await?;
            }
            let kinds: Vec<String> = consumable_views(&a)
                .into_iter()
                .filter(|c| c.status != "ok")
                .map(|c| c.service_kind)
                .collect();
            for k in kinds {
                total += service(pool, &mut a, &k).await?;
            }
            for st in check_states(pool, &a).await? {
                if st.overdue {
                    total += perform_check(pool, &a, &st.key).await?;
                }
            }
            (true, format!("Maintenance done ({total:.0} USD)."))
        }
        other => return Err(anyhow!("unknown action: {other}")),
    };
    tracing::info!(target: "mx", "{reg} {}: ok={ok} {message}", req.action);
    Ok(TlActionResult { ok, message, queued: false })
}

// ---------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------

fn consumable_views(a: &Airframe) -> Vec<TlConsumable> {
    let mut out = Vec::new();
    for c in &a.cat().consumables {
        for p in c.positions_or_single() {
            let ck = if p.is_empty() { c.key.clone() } else { format!("{}:{p}", c.key) };
            let cap = c.capacity(&a.engine);
            let level = a.consumables.get(&ck).copied().unwrap_or(if c.fills { 0.0 } else { cap });
            let (min, low) = (c.min_dispatch(&a.engine), c.low(&a.engine));
            let status = if c.fills {
                if min > 0.0 && level >= min {
                    "below_min"
                } else if low > 0.0 && level >= low {
                    "low"
                } else {
                    "ok"
                }
            } else if level < min {
                "below_min"
            } else if level < low.max(min + (cap - min) * 0.25) {
                "low"
            } else {
                "ok"
            };
            out.push(TlConsumable {
                key: c.key.clone(),
                position: (!p.is_empty()).then(|| p.clone()),
                name: c.name_for(&p),
                unit: c.unit.clone(),
                level: (level * 10.0).round() / 10.0,
                capacity: cap,
                min_dispatch: min,
                low,
                fills: c.fills,
                status: status.into(),
                service_kind: ck,
                service_label: c.service_label.clone().unwrap_or_else(|| if c.fills { "Empty".into() } else { "Fill".into() }),
                follows_sim: false,
            });
        }
    }
    out
}

/// Aircraft state in the own Tech Log. It only creates the airframe if
/// `title_hint` confirms the aircraft exists (the frontend passes it with
/// flight data).
pub async fn aircraft_view(pool: &SqlitePool, registration: &str, title_hint: Option<&str>) -> Result<Option<TechLogAircraft>> {
    let reg = normalize_reg(registration);
    if reg.is_empty() {
        return Ok(None);
    }
    let a = match load_airframe(pool, &reg).await? {
        Some(a) => a,
        None => match title_hint {
            Some(_) => ensure_airframe(pool, &reg, None, title_hint).await?,
            None => return Ok(None),
        },
    };
    housekeeping(pool, &a).await?;
    let cat = a.cat();
    let r = rates(pool).await;
    let now = Utc::now();
    let today = now.date_naive();

    let rows = sqlx::query("SELECT * FROM mx_defect WHERE registration = ?1 AND status IN ('Open','Deferred') ORDER BY raised_at")
        .bind(&reg)
        .fetch_all(pool)
        .await?;
    // (14/11) Failure that SimFleet has set on the aircraft for each part.
    let in_aircraft = super::failures::applied_by_part(pool, &reg).await;
    let defects: Vec<TlDefect> = rows
        .iter()
        .map(|d| {
            let category: String = d.try_get("category").unwrap_or_default();
            let status: String = d.try_get("status").unwrap_or_default();
            let latest = defer_days(&category)
                .filter(|_| status == "Open")
                .map(|days| (today + CDur::days(days)).format("%Y-%m-%d").to_string());
            let position: Option<String> = d.try_get::<Option<String>, _>("position").ok().flatten().filter(|p| !p.is_empty());
            let failure = d
                .try_get::<Option<String>, _>("component_key")
                .ok()
                .flatten()
                .and_then(|k| in_aircraft.get(&(k, position.clone().unwrap_or_default())).cloned());
            TlDefect {
                id: d.try_get("id").unwrap_or(0),
                ata: d.try_get("ata").unwrap_or(0),
                title: d.try_get("title").unwrap_or_default(),
                detail: d.try_get("detail").ok().flatten(),
                can_defer: latest.is_some(),
                category,
                status,
                mel_id: d.try_get("mel_id").ok().flatten(),
                position,
                raised_utc: d.try_get("raised_at").ok(),
                deferred_until: d.try_get("deferred_until").ok().flatten(),
                latest_deferral: latest,
                failure,
                placard: None,
                restrictions: None,
                report: None,
                parts_expected_utc: None,
                label: None,
            }
        })
        .collect();

    let comps = load_components(pool, &reg).await?;
    let worn_below = cat.limits.common.worn_below_pct;
    let mut condition = TlCondition::default();
    let mut all_parts = Vec::new();
    for c in &comps {
        let Some(def) = cat.component(&c.key) else { continue };
        if def.kind() == "seat" {
            continue;
        }
        let rem = remaining(c, def, &a, &r, now);
        condition.count(&c.status, rem < worn_below, rem);
        all_parts.push(TlPart {
            id: c.id,
            key: c.key.clone(),
            name: def.name_for(&c.pos),
            position: (!c.pos.is_empty()).then(|| c.pos.clone()),
            ata: def.ata,
            system: def.system.clone(),
            kind: def.kind().to_string(),
            remaining_pct: (rem * 10.0).round() / 10.0,
            worn: rem < worn_below,
            status: c.status.clone(),
            repairs: c.repairs,
        });
    }
    all_parts.sort_by(|x, y| x.remaining_pct.total_cmp(&y.remaining_pct));
    let parts: Vec<TlPart> = all_parts.iter().filter(|p| p.status != "Ok" || p.worn).cloned().collect();
    let k = &a.counters;
    let stats = TlStats::new(
        k.block_hours,
        k.landings,
        k.apu_hours,
        k.apu_starts,
        &k.eng_hours,
        &k.eng_cycles,
        &k.eng_starts,
    );

    let checks = check_states(pool, &a)
        .await?
        .into_iter()
        .map(|s| TlCheck {
            key: s.key,
            name: s.name,
            last_done_utc: s.last.map(|d| d.to_rfc3339()),
            due_utc: s.due.map(|d| d.to_rfc3339()),
            overdue: s.overdue,
            hours_left: s.hours_left.map(|h| (h * 10.0).round() / 10.0),
            heavy: false,
            work_hours: None,
            interval_fh: None,
            interval_fc: None,
            interval_days: None,
            due_fh: None,
            due_fc: None,
        })
        .collect();

    let dispatch = {
        let mut reasons = Vec::new();
        for d in defects.iter().filter(|d| d.status == "Open" && d.category == "NoGo") {
            reasons.push(format!("NO-GO: {}", d.title));
        }
        for d in defects.iter().filter(|d| d.status == "Open" && d.category != "NoGo") {
            reasons.push(format!("Open, fix or defer: {}", d.title));
        }
        if !reasons.is_empty() {
            TlDispatch { status: "NO_GO".into(), reasons }
        } else {
            let n = defects.iter().filter(|d| d.status == "Deferred").count();
            if n == 0 {
                TlDispatch { status: "GO".into(), reasons }
            } else {
                TlDispatch { status: "GO_MEL".into(), reasons: vec![format!("{n} item(s) deferred under the MEL")] }
            }
        }
    };

    let last_seen: Option<String> = sqlx::query_scalar("SELECT last_seen_at FROM mx_airframe WHERE registration = ?1")
        .bind(&reg)
        .fetch_optional(pool)
        .await?
        .flatten();
    Ok(Some(TechLogAircraft {
        source: TlSource::Simfleet,
        app_name: TlSource::Simfleet.app_name().into(),
        tablet_url: String::new(),
        running: true,
        active: !in_flight(pool, &reg).await,
        airframe_id: 0,
        registration: reg.clone(),
        variant: a.variant.clone(),
        engine: a.engine.clone(),
        maintenance: "standard".into(),
        flight_hours: (a.counters.flight_hours * 10.0).round() / 10.0,
        cycles: a.counters.cycles,
        egt_margin_c: a.egt.clone(),
        dispatch,
        dispatch_pending: None,
        defects,
        parts,
        all_parts,
        stats,
        condition,
        consumables: consumable_views(&a),
        checks,
        last_seen_utc: last_seen,
        order_wait: None,
        pending_work: None,
        extras: None,
    }))
}

/// Maintenance record of a FlightBook flight.
pub async fn flight_view(pool: &SqlitePool, flight_id: i64) -> Result<Option<TechLogFlight>> {
    let row = sqlx::query("SELECT * FROM mx_flight WHERE flight_id = ?1")
        .bind(flight_id)
        .fetch_optional(pool)
        .await?;
    let Some(r) = row else { return Ok(None) };
    let events: Vec<FlightEvent> = r
        .try_get::<String, _>("events")
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<serde_json::Value>>(&s).ok())
        .map(|v| {
            v.into_iter()
                .filter_map(|e| {
                    Some(FlightEvent {
                        phase: e.get("phase")?.as_str()?.to_string(),
                        kind: e.get("kind")?.as_str()?.to_string(),
                        severity: e.get("severity")?.as_str()?.to_string(),
                        text: e.get("text")?.as_str()?.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let wear: Vec<TlFlightWear> = r
        .try_get::<String, _>("wear")
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<serde_json::Value>>(&s).ok())
        .map(|v| {
            v.into_iter()
                .filter_map(|w| {
                    Some(TlFlightWear {
                        item: w.get("item")?.as_str()?.to_string(),
                        amount: w.get("amount")?.as_f64()?,
                        unit: w.get("unit")?.as_str()?.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Some(TechLogFlight {
        source: TlSource::Simfleet,
        app_name: TlSource::Simfleet.app_name().into(),
        flight_id,
        status: "Closed".into(),
        score: None,
        score_notes: Vec::new(),
        summary: r.try_get("summary").ok().flatten(),
        events: events
            .into_iter()
            .map(|e| TlFlightEvent { phase: Some(e.phase), kind: e.kind, severity: e.severity, text: e.text })
            .collect(),
        wear,
        dispatch_violation: r.try_get::<i64, _>("dispatch_violation").unwrap_or(0) != 0,
    }))
}

/// (02/11) Stage 5b: layout of the own Cabin: each seat with its
/// parts (broken ones block it) and the cabin equipment (galleys, lavatories,
/// crew seats, lights…). `None` if the Tech Log does not have the aircraft.
pub async fn cabin_view(pool: &SqlitePool, registration: &str) -> Result<Option<crate::techlog_pages::TlCabinPlan>> {
    use crate::techlog_pages::{TlCabinPlan, TlFitting, TlSeat, TlSeatItem};
    let reg = normalize_reg(registration);
    let Some(a) = load_airframe(pool, &reg).await? else { return Ok(None) };
    ensure_seats(pool, &a).await?;
    let cat = a.cat();
    let r = rates(pool).await;
    let now = Utc::now();
    let steps = &cat.limits.common.repair_to_pct;
    let worn_below = cat.limits.common.worn_below_pct;
    let comps = load_components(pool, &reg).await?;

    let mut seats: std::collections::BTreeMap<(u32, char), TlSeat> = std::collections::BTreeMap::new();
    let mut fittings: Vec<TlFitting> = Vec::new();
    for c in &comps {
        let Some(def) = cat.component(&c.key) else { continue };
        let rem = remaining(c, def, &a, &r, now);
        match def.kind() {
            "seat" => {
                let digits: String = c.pos.chars().take_while(|ch| ch.is_ascii_digit()).collect();
                let (Ok(row), Some(letter)) = (digits.parse::<u32>(), c.pos.chars().last()) else { continue };
                let seat = seats.entry((row, letter)).or_insert_with(|| TlSeat {
                    seat: c.pos.clone(),
                    row: row as i64,
                    letter: letter.to_string(),
                    cycles: a.counters.wear_extra.get(&format!("SeatCycles:{}", c.pos)).copied().unwrap_or(0.0),
                    ..Default::default()
                });
                seat.worst_remaining_pct = Some(seat.worst_remaining_pct.map_or(rem, |w: f64| w.min(rem)));
                if c.status == "Failed" {
                    seat.blocked = true;
                    seat.broken.push(def.name_for(&c.pos));
                    seat.broken_keys.push(c.key.clone());
                }
                seat.items.push(TlSeatItem {
                    id: c.id,
                    key: c.key.clone(),
                    remaining_pct: (rem * 10.0).round() / 10.0,
                    status: c.status.clone(),
                });
            }
            "cabin" => {
                let span = if c.life > 0.0 { c.life / r.cabin } else { 0.0 };
                fittings.push(TlFitting {
                    id: c.id,
                    key: c.key.clone(),
                    name: def.name_for(&c.pos),
                    position: (!c.pos.is_empty()).then(|| c.pos.clone()),
                    ata: def.ata,
                    system: def.system.clone(),
                    kind: "Cabin".into(),
                    basis: def.basis().to_string(),
                    life: (span * 10.0).round() / 10.0,
                    used: ((span * (1.0 - rem / 100.0)) * 10.0).round() / 10.0,
                    remaining_pct: (rem * 10.0).round() / 10.0,
                    status: c.status.clone(),
                    defect_id: c.defect_id,
                    mel: Some(def.mel.clone()).filter(|m| !m.is_empty()),
                    repairs: c.repairs,
                    repairs_left: Some((steps.len() as i64 - c.repairs).max(0)),
                    repair_to_pct: steps.get(c.repairs as usize).copied(),
                    worn: rem < worn_below,
                    work: None,
                });
            }
            _ => {}
        }
    }
    let mut letters: Vec<char> = seats.keys().map(|(_, l)| *l).collect();
    letters.sort_unstable();
    letters.dedup();
    let rows = seats.keys().map(|(r, _)| *r).max().unwrap_or(0);
    let seats: Vec<TlSeat> = seats.into_values().collect();
    let blocked_seats = seats.iter().filter(|s| s.blocked).count() as i64;
    Ok(Some(TlCabinPlan {
        rows: rows as i64,
        letters: letters.into_iter().collect(),
        seats,
        fittings,
        blocked_seats,
    }))
}

/// State of a part for the report: "good" | "low" | "failed".
fn stage_of(status: &str, rem: f64) -> &'static str {
    if status == "Failed" || rem <= 0.0 {
        "failed"
    } else if status == "Degraded" || rem <= DEGRADED_AT_PCT {
        "low"
    } else {
        "good"
    }
}

/// (02/11) Stage 5b: life report of a flight's parts (before and
/// after), like TechLog's. It is rebuilt from its record (`undo`) and the
/// current parts: for old flights with parts replaced later it is an
/// approximation. Seats are not included (they go in Cabin).
pub async fn flight_report(pool: &SqlitePool, flight_id: i64) -> Result<Option<crate::techlog_pages::TlReport>> {
    use crate::techlog_pages::{TlReport, TlReportCounts, TlReportGroup, TlReportItem};
    let Some(row) = sqlx::query("SELECT registration, undo, created_at FROM mx_flight WHERE flight_id = ?1")
        .bind(flight_id)
        .fetch_optional(pool)
        .await?
    else {
        return Ok(None);
    };
    let reg: String = row.try_get("registration").unwrap_or_default();
    let Some(undo) = row
        .try_get::<Option<String>, _>("undo")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<FlightUndo>(&s).ok())
    else {
        return Ok(None);
    };
    let Some(a) = load_airframe(pool, &reg).await? else { return Ok(None) };
    let cat = a.cat();
    let r = rates(pool).await;
    let at = row
        .try_get::<String, _>("created_at")
        .ok()
        .as_deref()
        .and_then(parse_any_utc)
        .unwrap_or_else(Utc::now);
    let mut before_a = a.clone();
    before_a.counters = undo.counters_before.clone();
    let mut after_a = a.clone();
    after_a.counters = undo.counters_after.clone();

    struct Line {
        name: String,
        system: String,
        before: f64,
        after: f64,
        stage_before: &'static str,
        stage_after: &'static str,
    }
    let mut lines: Vec<Line> = Vec::new();
    for c in load_components(pool, &reg).await? {
        let Some(def) = cat.component(&c.key) else { continue };
        if def.kind() == "seat" {
            continue;
        }
        let (mut cb, mut ca) = (c.clone(), c.clone());
        if let Some(u) = undo.parts.iter().find(|p| p.key == c.key && p.pos == c.pos && p.serial == c.serial) {
            cb.basis_at_install = u.basis_before;
            cb.wear = u.wear_before;
            cb.status = u.status_before.clone();
            ca.basis_at_install = u.basis_after;
            ca.wear = u.wear_after;
            ca.status = u.status_after.clone();
        }
        let before = remaining(&cb, def, &before_a, &r, at);
        let after = remaining(&ca, def, &after_a, &r, at);
        lines.push(Line {
            name: def.name_for(&c.pos),
            system: def.system.clone(),
            before,
            after,
            stage_before: stage_of(&cb.status, before),
            stage_after: stage_of(&ca.status, after),
        });
    }
    if lines.is_empty() {
        return Ok(None);
    }
    let count = |pick: fn(&Line) -> &'static str| {
        let mut n = TlReportCounts::default();
        for l in &lines {
            match pick(l) {
                "failed" => n.failed += 1,
                "low" => n.low += 1,
                _ => n.good += 1,
            }
        }
        n
    };
    let avg = |pick: fn(&Line) -> f64| (lines.iter().map(pick).sum::<f64>() / lines.len() as f64 * 10.0).round() / 10.0;
    let used = |l: &Line| (l.before - l.after).max(0.0);
    let mut groups: HashMap<String, (i64, f64, f64)> = HashMap::new();
    for l in &lines {
        let g = groups.entry(l.system.clone()).or_default();
        g.0 += 1;
        g.1 += used(l);
        g.2 = g.2.max(used(l));
    }
    let mut groups: Vec<TlReportGroup> = groups
        .into_iter()
        .map(|(name, (parts, sum, max))| TlReportGroup {
            name,
            parts,
            used_pct: (sum / parts.max(1) as f64 * 1000.0).round() / 1000.0,
            max_used_pct: (max * 1000.0).round() / 1000.0,
        })
        .collect();
    groups.sort_by(|a, b| b.used_pct.total_cmp(&a.used_pct));
    let item = |l: &Line| TlReportItem {
        item: l.name.clone(),
        left_pct: (l.after * 10.0).round() / 10.0,
        used_pct: (used(l) * 1000.0).round() / 1000.0,
        stage: l.stage_after.into(),
    };
    let mut aged: Vec<&Line> = lines.iter().filter(|l| used(l) > 0.0005).collect();
    aged.sort_by(|a, b| used(b).total_cmp(&used(a)));
    let rank = |s: &str| match s {
        "failed" => 2,
        "low" => 1,
        _ => 0,
    };
    Ok(Some(TlReport {
        before: count(|l| l.stage_before),
        after: count(|l| l.stage_after),
        health_before: avg(|l| l.before),
        health_after: avg(|l| l.after),
        groups,
        aged_most: aged.iter().take(6).map(|l| item(l)).collect(),
        crossed: lines
            .iter()
            .filter(|l| rank(l.stage_after) > rank(l.stage_before))
            .map(item)
            .collect(),
    }))
}

/// Date/time in RFC 3339 or in the SQLite format "YYYY-MM-DD HH:MM:SS" (UTC).
fn parse_any_utc(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .ok()
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
                .ok()
                .map(|n| n.and_utc())
        })
}

// ---------------------------------------------------------------------------
// (3B) Wear rate, the airline's overnight maintenance and notices
// ---------------------------------------------------------------------------

pub async fn get_wear_rates(pool: &SqlitePool) -> (f64, f64) {
    let r = rates(pool).await;
    (r.life, r.cabin)
}

/// Changes the wear rate WITHOUT jumps: each part keeps its % remaining
/// (its installation point is rebased, like TechLog's `RebaseWearRates`).
pub async fn set_wear_rates(pool: &SqlitePool, life: f64, cabin: f64) -> Result<()> {
    let old = rates(pool).await;
    let new = Rates { life: life.max(0.05), cabin: cabin.max(0.05) };
    let now = Utc::now();
    let regs: Vec<String> = sqlx::query_scalar("SELECT registration FROM mx_airframe")
        .fetch_all(pool)
        .await?;
    for reg in regs {
        let Some(a) = load_airframe(pool, &reg).await? else { continue };
        let cat = a.cat();
        for mut c in load_components(pool, &reg).await? {
            let Some(def) = cat.component(&c.key) else { continue };
            if matches!(def.kind(), "wear" | "seat") {
                continue;
            }
            let rem = remaining(&c, def, &a, &old, now);
            set_remaining(&mut c, def, &a, &new, rem, now);
            save_component(pool, &c).await?;
        }
    }
    crate::settings_kv::set(pool, "mx_wear_rate", &new.life.to_string()).await?;
    crate::settings_kv::set(pool, "mx_cabin_wear_rate", &new.cabin.to_string()).await?;
    tracing::info!(target: "mx", "wear rate: parts ×{} · cabin ×{}", new.life, new.cabin);
    Ok(())
}

/// The airline's overnight maintenance (premium level): fixes everything
/// pending, renews parts about to fail, restocks consumables and does
/// the checks that are overdue or expire within 24 h. Everything is charged. Returns how many
/// aircraft it handled.
pub async fn nightly(pool: &SqlitePool) -> Result<usize> {
    let regs: Vec<String> = sqlx::query_scalar("SELECT registration FROM mx_airframe")
        .fetch_all(pool)
        .await?;
    let managed = crate::techlog::managed_registrations().await;
    let mut served = 0;
    for reg in regs {
        if managed.contains_key(&crate::techlog::airframe_reg(&reg)) {
            continue;
        }
        let (level, _, _) = crate::aircraft_maintenance::airline_for_registration(pool, &reg).await;
        if level < 2 || in_flight(pool, &reg).await {
            continue;
        }
        let Some(mut a) = load_airframe(pool, &reg).await? else { continue };
        let cat = a.cat();
        let r = rates(pool).await;
        let now = Utc::now();
        let mut total = 0.0;
        let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM mx_defect WHERE registration = ?1 AND status IN ('Open','Deferred')")
            .bind(&reg)
            .fetch_all(pool)
            .await?;
        for id in ids {
            total += fix_defect(pool, &a, id, "fixed overnight by the airline").await?;
        }
        for mut c in load_components(pool, &reg).await? {
            let Some(def) = cat.component(&c.key) else { continue };
            let rem = remaining(&c, def, &a, &r, now);
            let due = c.status != "Ok" || rem <= STRESS_MARGIN_PCT || (def.kind() == "wear" && rem <= 10.0);
            if due {
                total += replace_part(pool, &a, &mut c, def).await?;
            }
        }
        let kinds: Vec<String> = consumable_views(&a)
            .into_iter()
            .filter(|c| c.status != "ok")
            .map(|c| c.service_kind)
            .collect();
        for k in kinds {
            total += service(pool, &mut a, &k).await?;
        }
        for st in check_states(pool, &a).await? {
            if st.overdue || st.hours_left.is_some_and(|h| h <= 24.0) {
                total += perform_check(pool, &a, &st.key).await?;
            }
        }
        if total > 0.0 {
            served += 1;
            tracing::info!(target: "mx", "{reg}: airline overnight maintenance ({total:.0} USD)");
        }
    }
    Ok(served)
}

/// Maintenance notices for the bell: NO-GO (red) and what expires
/// soon (amber): checks in < 24 h, low consumables, degraded parts.
/// Includes the Fenix/PMDG TechLog aircraft with NO-GO.
pub async fn alerts(pool: &SqlitePool) -> Result<Vec<crate::aircraft_maintenance::MaintAlert>> {
    use crate::aircraft_maintenance::MaintAlert;
    let mut out = Vec::new();
    let managed = crate::techlog::managed_registrations().await;
    // Registrations are stored normalized; the bell shows them as in the FlightBook.
    let mut shown: HashMap<String, String> = HashMap::new();
    let raw: Vec<String> = sqlx::query_scalar(
        "SELECT aircraft_registration FROM flight_log WHERE aircraft_registration IS NOT NULL
         GROUP BY aircraft_registration ORDER BY MAX(started_at) DESC",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    for r in raw {
        shown.entry(normalize_reg(&r)).or_insert_with(|| r.trim().to_uppercase());
    }
    let display = |reg: &str| shown.get(&normalize_reg(reg)).cloned().unwrap_or_else(|| reg.to_string());
    let rows = sqlx::query("SELECT registration, title FROM mx_airframe")
        .fetch_all(pool)
        .await?;
    for row in rows {
        let reg: String = row.try_get("registration").unwrap_or_default();
        if managed.contains_key(&reg) {
            continue;
        }
        let title: Option<String> = row.try_get("title").ok().flatten();
        let Some(mut v) = aircraft_view(pool, &reg, title.as_deref()).await? else { continue };
        // (23/10) Bell notices in the app's language.
        crate::tl_i18n::localize_aircraft(&mut v);
        let mut soon: Vec<String> = Vec::new();
        for c in v.checks.iter().filter(|c| !c.overdue && c.hours_left.is_some_and(|h| h <= 24.0)) {
            let h = format!("{:.0}", c.hours_left.unwrap_or(0.0).max(0.0));
            soon.push(crate::tr!("mx.alert.dueIn", name = c.name, h = h));
        }
        for c in v.consumables.iter().filter(|c| c.status != "ok") {
            let key = if c.status == "below_min" { "mx.alert.belowMin" } else { "mx.alert.low" };
            soon.push(crate::tr!(key, name = c.name));
        }
        for p in v.parts.iter().filter(|p| p.status != "Ok") {
            let key = match p.status.as_str() {
                "Failed" => "mx.alert.partFailed",
                "Worn" => "mx.alert.partWorn",
                _ => "mx.alert.partDegraded",
            };
            soon.push(crate::tr!(key, name = p.name));
        }
        let (severity, label, count) = if v.dispatch.status == "NO_GO" {
            let n = v.dispatch.reasons.len();
            ("due", v.dispatch.reasons.first().cloned().unwrap_or_default(), n)
        } else if !soon.is_empty() {
            ("soon", soon[0].clone(), soon.len())
        } else {
            continue;
        };
        let (_, airline_key, airline_name) = crate::aircraft_maintenance::airline_for_registration(pool, &reg).await;
        out.push(MaintAlert {
            registration: display(&reg),
            model: title.or(Some(v.variant.clone())),
            airline_key,
            airline_name,
            component: "techlog".into(),
            wear_pct: if severity == "due" { 100.0 } else { 80.0 } + 5.0 * count as f64,
            severity: severity.into(),
            due_count: count as i64,
            label: Some(format!("{} · {label}", v.app_name)),
        });
    }
    for (reg, _) in managed {
        let Ok(Some(mut v)) = crate::techlog::aircraft(&reg).await else { continue };
        if v.dispatch.status != "NO_GO" {
            continue;
        }
        crate::tl_i18n::localize_aircraft(&mut v);
        let n = v.dispatch.reasons.len();
        let (_, airline_key, airline_name) = crate::aircraft_maintenance::airline_for_registration(pool, &reg).await;
        out.push(MaintAlert {
            registration: display(&v.registration),
            model: Some(v.variant.clone()),
            airline_key,
            airline_name,
            component: "techlog".into(),
            wear_pct: 100.0 + 5.0 * n as f64,
            severity: "due".into(),
            due_count: n as i64,
            label: Some(format!("{} · {}", v.app_name, v.dispatch.reasons.first().cloned().unwrap_or_default())),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn life_factor_matches_techlog_range_and_is_stable() {
        let a = life_factor("N321US", "ELEV_SERVO", "L", 0);
        let b = life_factor("N321US", "ELEV_SERVO", "L", 0);
        assert_eq!(a, b);
        assert!((0.7..=1.3).contains(&a));
        assert_ne!(a, life_factor("N321US", "ELEV_SERVO", "L", 1));
    }

    /// (28/11) A GSX service fills water / empties waste without a charge, and
    /// an aircraft the Tech Log doesn't know is not created.
    #[tokio::test]
    async fn gsx_services_set_levels_without_charging() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        for stmt in include_str!("../../migrations/065_mx_techlog.sql").split(';') {
            if stmt.lines().any(|l| !l.trim().is_empty() && !l.trim_start().starts_with("--")) {
                sqlx::query(stmt).execute(&pool).await.unwrap();
            }
        }
        for sql in [
            "ALTER TABLE mx_flight ADD COLUMN undo TEXT",
            "CREATE TABLE flight_log (id INTEGER PRIMARY KEY, aircraft_registration TEXT, aircraft_title TEXT, aircraft_atc_type TEXT, started_at TEXT, ended_at TEXT)",
            "CREATE TABLE maintenance_log (id INTEGER PRIMARY KEY, registration TEXT, component TEXT, cost REAL, serviced_at TEXT)",
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at TEXT NOT NULL DEFAULT (datetime('now')))",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        assert!(!serviced_by_gsx(&pool, "EC-NEW", "WATER").await.unwrap(), "unknown aircraft");
        let known: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mx_airframe").fetch_one(&pool).await.unwrap();
        assert_eq!(known, 0, "not created");

        let mut a = ensure_airframe(&pool, "ECTST", None, Some("B38M")).await.unwrap();
        a.consumables.insert("WATER".into(), 5.0);
        a.consumables.insert("WASTE".into(), 40.0);
        save_airframe(&pool, &a).await.unwrap();
        assert!(serviced_by_gsx(&pool, "EC-TST", "WATER").await.unwrap());
        assert!(serviced_by_gsx(&pool, "EC-TST", "WASTE").await.unwrap());
        assert!(!serviced_by_gsx(&pool, "EC-TST", "WATER").await.unwrap(), "already full");
        let a = load_airframe(&pool, "ECTST").await.unwrap().unwrap();
        let water = a.cat().consumable("WATER").unwrap().capacity(&a.engine);
        assert_eq!(a.consumables.get("WATER"), Some(&water));
        assert_eq!(a.consumables.get("WASTE"), Some(&0.0));
        let charges: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM maintenance_log").fetch_one(&pool).await.unwrap();
        assert_eq!(charges, 0, "GSX's receipt is what Finances charges");
    }

    /// Full cycle without a simulator: flight with a hard landing and overspeed →
    /// aircraft registered, NO-GO defects, wear; repairing from the Hangar
    /// charges in Finances.
    #[tokio::test]
    async fn deleting_a_flight_reverts_exactly_its_changes() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        for stmt in include_str!("../../migrations/065_mx_techlog.sql").split(';') {
            if stmt.lines().any(|l| !l.trim().is_empty() && !l.trim_start().starts_with("--")) {
                sqlx::query(stmt).execute(&pool).await.unwrap();
            }
        }
        for sql in [
            "ALTER TABLE mx_flight ADD COLUMN undo TEXT",
            "CREATE TABLE flight_log (id INTEGER PRIMARY KEY, aircraft_registration TEXT, aircraft_title TEXT, aircraft_atc_type TEXT, started_at TEXT, ended_at TEXT)",
            "CREATE TABLE maintenance_log (id INTEGER PRIMARY KEY, registration TEXT, component TEXT, cost REAL, serviced_at TEXT)",
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at TEXT NOT NULL DEFAULT (datetime('now')))",
            "INSERT INTO flight_log VALUES (1, 'EC-TST', 'iFly 737-MAX8 Test', 'B38M', '2026-10-19T10:00:00Z', '2026-10-19T12:00:00Z')",
            "INSERT INTO flight_log VALUES (2, 'EC-TST', 'iFly 737-MAX8 Test', 'B38M', '2026-10-19T14:00:00Z', '2026-10-19T15:00:00Z')",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        let wears = |pool: SqlitePool| async move {
            let rows: Vec<(i64, f64, f64, String)> = sqlx::query_as(
                "SELECT id, wear, basis_at_install, status FROM mx_component
                 WHERE key NOT IN ('SEAT_RECLINE', 'SEAT_TRAY', 'SEAT_BELT', 'SEAT_LIGHT') ORDER BY id",
            )
            .fetch_all(&pool)
            .await
            .unwrap();
            rows
        };
        // (02/11) Seats start with spread-out wear: they are checked separately.
        let seat_wears = |pool: SqlitePool| async move {
            let rows: Vec<(i64, f64)> = sqlx::query_as(
                "SELECT id, wear FROM mx_component
                 WHERE key IN ('SEAT_RECLINE', 'SEAT_TRAY', 'SEAT_BELT', 'SEAT_LIGHT') ORDER BY id",
            )
            .fetch_all(&pool)
            .await
            .unwrap();
            rows
        };
        aircraft_view(&pool, "EC-TST", Some("Boeing 737-8")).await.unwrap();
        let seats0 = seat_wears(pool.clone()).await;
        assert!(seats0.len() > 700, "737-8 cabin: {} seat parts", seats0.len());
        // Flight 1: hard landing + VMO (NO-GO defects, heavy wear).
        commit_flight(
            &pool,
            FlightRecord {
                flight_id: 1,
                block_h: 2.0,
                air_h: 1.6,
                eng_h: [2.0, 2.0],
                eng_starts: [1, 1],
                eng_ran: [true, true],
                takeoffs: 1,
                toga_takeoffs: 1,
                landings: vec![LandingRec { sink_fpm: 700.0, peak_g: 1.5, weight_kg: 60_000.0, gs_kt: 135.0, brake_energy_mj: 20.0, ..Default::default() }],
                effects: vec![Effect::Raise { mel: "05-51-03", pos: None, detail: "VMO exceeded: 362 kt (limit 340)".into() }],
                ..Default::default()
            },
            Some(-700),
        )
        .await
        .unwrap();
        let after1 = wears(pool.clone()).await;
        // Flight 2: normal.
        commit_flight(
            &pool,
            FlightRecord {
                flight_id: 2,
                block_h: 1.0,
                air_h: 0.8,
                eng_h: [1.0, 1.0],
                eng_starts: [1, 1],
                eng_ran: [true, true],
                takeoffs: 1,
                landings: vec![LandingRec { sink_fpm: 150.0, peak_g: 1.2, weight_kg: 55_000.0, gs_kt: 130.0, ..Default::default() }],
                ..Default::default()
            },
            Some(-150),
        )
        .await
        .unwrap();
        let after2 = wears(pool.clone()).await;
        let seats2 = seat_wears(pool.clone()).await;

        // Flight 1 (the middle one) is deleted: ONLY its share is subtracted.
        sqlx::query("DELETE FROM flight_log WHERE id = 1").execute(&pool).await.unwrap();
        assert_eq!(revert_orphans(&pool).await.unwrap(), 1);
        let v = aircraft_view(&pool, "EC-TST", None).await.unwrap().unwrap();
        assert!((v.flight_hours - 0.8).abs() < 1e-9, "flight 2 hours remain: {}", v.flight_hours);
        assert_eq!(v.cycles, 1.0);
        let raised_by_1: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mx_defect WHERE raised_flight_id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(raised_by_1, 0, "the deleted flight's defects go away");
        assert!(flight_view(&pool, 1).await.unwrap().is_none());
        let reverted = wears(pool.clone()).await;
        for ((r, a1), a2) in reverted.iter().zip(&after1).zip(&after2) {
            // final wear = flight 2's alone (fresh → +flight 2).
            let expected = (a2.1 - a1.1).max(0.0);
            assert!((r.1 - expected).abs() < 1e-6, "part {}: {} vs {}", r.0, r.1, expected);
            assert_eq!(r.3, "Ok", "part {} is still {}", r.0, r.3);
        }
        // Seats: their initial wear plus flight 2's remains.
        let seats1 = seat_wears(pool.clone()).await;
        let (mut used1, mut used2) = (0, 0);
        for ((s0, s2), sr) in seats0.iter().zip(&seats2).zip(&seats1) {
            assert!(sr.1 <= s2.1 + 1e-9 && sr.1 >= s0.1 - 1e-9, "seat {}: {} outside [{}, {}]", sr.0, sr.1, s0.1, s2.1);
            used1 += (s2.1 - sr.1 > 1e-9) as i32;
            used2 += (sr.1 - s0.1 > 1e-9) as i32;
        }
        assert!(used1 > 0 && used2 > 0, "flight 1 and 2 occupied seats ({used1}, {used2})");

        // And by also deleting flight 2 the aircraft is back to new.
        sqlx::query("DELETE FROM flight_log WHERE id = 2").execute(&pool).await.unwrap();
        assert_eq!(revert_orphans(&pool).await.unwrap(), 1);
        let v = aircraft_view(&pool, "EC-TST", None).await.unwrap().unwrap();
        assert!(v.flight_hours.abs() < 1e-9 && v.cycles == 0.0);
        assert!(v.defects.iter().all(|d| d.mel_id.as_deref().is_some_and(|m| m.starts_with("05-20"))), "{:?}", v.defects);
        assert!(wears(pool.clone()).await.iter().all(|r| r.1.abs() < 1e-6 && r.3 == "Ok"));
        // And the seats, exactly as they started.
        for (s0, s) in seats0.iter().zip(seat_wears(pool.clone()).await.iter()) {
            assert!((s0.1 - s.1).abs() < 1e-6, "seat {}: {} vs {}", s.0, s.1, s0.1);
        }
    }

    #[tokio::test]
    async fn full_cycle_flight_fix_and_charge() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        for stmt in include_str!("../../migrations/065_mx_techlog.sql").split(';') {
            if stmt.lines().any(|l| !l.trim().is_empty() && !l.trim_start().starts_with("--")) {
                sqlx::query(stmt).execute(&pool).await.unwrap();
            }
        }
        for sql in [
            "ALTER TABLE mx_flight ADD COLUMN undo TEXT",
            "CREATE TABLE flight_log (id INTEGER PRIMARY KEY, aircraft_registration TEXT, aircraft_title TEXT, aircraft_atc_type TEXT, started_at TEXT, ended_at TEXT)",
            "CREATE TABLE maintenance_log (id INTEGER PRIMARY KEY, registration TEXT, component TEXT, cost REAL, serviced_at TEXT)",
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at TEXT NOT NULL DEFAULT (datetime('now')))",
            "INSERT INTO flight_log VALUES (1, 'EC-TST', 'iFly 737-MAX8 Test', 'B38M', '2026-10-19T10:00:00Z', '2026-10-19T12:00:00Z')",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        let rec = FlightRecord {
            flight_id: 1,
            profile: None,
            block_h: 2.0,
            air_h: 1.6,
            eng_h: [2.0, 2.0],
            eng_starts: [1, 1],
            eng_ran: [true, true],
            takeoffs: 1,
            toga_takeoffs: 1,
            landings: vec![LandingRec { sink_fpm: 700.0, peak_g: 1.5, weight_kg: 60_000.0, gs_kt: 135.0, brake_energy_mj: 20.0, ..Default::default() }],
            effects: vec![Effect::Raise { mel: "05-51-03", pos: None, detail: "VMO exceeded: 362 kt (limit 340)".into() }],
            ..Default::default()
        };
        commit_flight(&pool, rec, Some(-700)).await.unwrap();

        let v = aircraft_view(&pool, "EC-TST", None).await.unwrap().unwrap();
        assert_eq!(v.variant, "737-8");
        assert_eq!(v.engine, "LEAP-1B");
        assert_eq!(v.flight_hours, 1.6);
        assert_eq!(v.dispatch.status, "NO_GO");
        let mels: Vec<String> = v.defects.iter().filter_map(|d| d.mel_id.clone()).collect();
        assert!(mels.contains(&"05-51-01".to_string()), "{mels:?}");
        assert!(mels.contains(&"05-51-03".to_string()), "{mels:?}");
        assert!(v.defects.iter().all(|d| d.category == "NoGo"));
        let oil = v.consumables.iter().find(|c| c.service_kind == "ENG_OIL:1").unwrap();
        assert!(oil.level < oil.capacity, "the oil must go down");
        let tyre_wear: f64 = sqlx::query_scalar("SELECT MAX(wear) FROM mx_component WHERE key = 'TYRE_MAIN'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(tyre_wear > 12.0, "tyres: {tyre_wear}");
        let flight = flight_view(&pool, 1).await.unwrap().unwrap();
        assert!(flight.events.iter().any(|e| e.text.starts_with("Hard landing")));
        assert!(!flight.dispatch_violation);

        // (3B) Second flight with the NO-GO items still open → dispatch violation.
        let later = (Utc::now() + CDur::minutes(5)).to_rfc3339();
        sqlx::query("INSERT INTO flight_log VALUES (2, 'EC-TST', 'iFly 737-MAX8 Test', 'B38M', ?1, ?1)")
            .bind(&later)
            .execute(&pool)
            .await
            .unwrap();
        let rec2 = FlightRecord {
            flight_id: 2,
            block_h: 1.0,
            air_h: 0.8,
            eng_h: [1.0, 1.0],
            eng_ran: [true, true],
            takeoffs: 1,
            landings: vec![LandingRec { sink_fpm: 150.0, peak_g: 1.2, weight_kg: 55_000.0, gs_kt: 130.0, ..Default::default() }],
            ..Default::default()
        };
        commit_flight(&pool, rec2, Some(-150)).await.unwrap();
        let f2 = flight_view(&pool, 2).await.unwrap().unwrap();
        assert!(f2.dispatch_violation, "must flag a violation");
        assert!(f2.events.iter().any(|e| e.kind == "DISPATCH_VIOLATION" && e.text.starts_with("Departed NO-GO")));

        // (3B) Changing the wear rate does not make the % remaining jump.
        let before = aircraft_view(&pool, "EC-TST", None).await.unwrap().unwrap();
        let comps_before = load_components(&pool, "ECTST").await.unwrap();
        let a0 = load_airframe(&pool, "ECTST").await.unwrap().unwrap();
        let r0 = rates(&pool).await;
        let probe = comps_before.iter().find(|c| c.key == "THS_ACTUATOR").unwrap().clone();
        let def = catalog(Family::B737).component("THS_ACTUATOR").cloned();
        set_wear_rates(&pool, 5.0, 3.0).await.unwrap();
        assert_eq!(get_wear_rates(&pool).await, (5.0, 3.0));
        if let Some(def) = def {
            let r1 = rates(&pool).await;
            let after = load_components(&pool, "ECTST").await.unwrap();
            let probe_after = after.iter().find(|c| c.id == probe.id).unwrap();
            let rem0 = remaining(&probe, &def, &a0, &r0, Utc::now());
            let rem1 = remaining(probe_after, &def, &a0, &r1, Utc::now());
            assert!((rem0 - rem1).abs() < 0.01, "{rem0} vs {rem1}");
        }
        drop(before);

        // Repairing the hard-landing inspection from the Hangar → charge.
        let id = v.defects.iter().find(|d| d.mel_id.as_deref() == Some("05-51-01")).unwrap().id;
        let r = action(&pool, TlActionRequest {
            registration: "EC-TST".into(),
            action: "fix".into(),
            id: Some(id),
            ids: None,
            until: None,
            key: None,
            label: None,
        })
        .await
        .unwrap();
        assert!(r.ok, "{}", r.message);
        let r = action(&pool, TlActionRequest {
            registration: "EC-TST".into(),
            action: "check".into(),
            id: None,
            ids: None,
            until: None,
            key: Some("DAILY".into()),
            label: None,
        })
        .await
        .unwrap();
        assert!(r.ok);
        let rows: Vec<(String, f64)> = sqlx::query_as("SELECT component, cost FROM maintenance_log ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows[0].0.starts_with("mx:defect:") && rows[0].1 > 0.0, "{rows:?}");
        assert_eq!(rows[1], ("mx:check:DAILY".to_string(), 374.0), "2,5 h × 110 USD/h × 1,36");
        let v = aircraft_view(&pool, "EC-TST", None).await.unwrap().unwrap();
        assert_eq!(v.defects.len(), 1, "the overspeed remains");
    }

    /// Base of an open flight (id 1) with a PMDG 737 with registration `reg` in the Tech Log.
    async fn open_flight_db(reg: &str) -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        for stmt in include_str!("../../migrations/065_mx_techlog.sql").split(';') {
            if stmt.lines().any(|l| !l.trim().is_empty() && !l.trim_start().starts_with("--")) {
                sqlx::query(stmt).execute(&pool).await.unwrap();
            }
        }
        for sql in [
            "ALTER TABLE mx_flight ADD COLUMN undo TEXT",
            "CREATE TABLE flight_log (id INTEGER PRIMARY KEY, aircraft_registration TEXT, aircraft_title TEXT, aircraft_atc_type TEXT, started_at TEXT, ended_at TEXT, passengers INTEGER)",
            "CREATE TABLE maintenance_log (id INTEGER PRIMARY KEY, registration TEXT, component TEXT, cost REAL, serviced_at TEXT)",
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at TEXT NOT NULL DEFAULT (datetime('now')))",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        sqlx::query("INSERT INTO flight_log VALUES (1, ?1, 'PMDG 737-800 Test', 'B738', '2026-11-16T10:00:00Z', NULL, NULL)")
            .bind(reg)
            .execute(&pool)
            .await
            .unwrap();
        aircraft_view(&pool, reg, Some("PMDG 737-800 Test")).await.unwrap().unwrap();
        pool
    }

    /// Leaves the part with `pct` % of life (wear rate ×3, counters at 0).
    async fn set_life(pool: &SqlitePool, reg: &str, key: &str, pos: &str, pct: f64) {
        sqlx::query("UPDATE mx_component SET basis_at_install = -(life / 3.0) * (1.0 - ?4 / 100.0) WHERE registration = ?1 AND key = ?2 AND position = ?3")
            .bind(normalize_reg(reg))
            .bind(key)
            .bind(pos)
            .bind(pct)
            .execute(pool)
            .await
            .unwrap();
    }

    async fn part_state(pool: &SqlitePool, reg: &str, key: &str, pos: &str) -> (String, Option<i64>) {
        sqlx::query_as("SELECT status, defect_id FROM mx_component WHERE registration = ?1 AND key = ?2 AND position = ?3")
            .bind(normalize_reg(reg))
            .bind(key)
            .bind(pos)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    /// (16/11) A part at 2 % gives out when takeoff thrust is set, in
    /// flight; the close does not count it twice and deleting the flight undoes it.
    #[tokio::test]
    async fn a_part_gives_way_in_flight_once_and_deleting_the_flight_undoes_it() {
        let pool = open_flight_db("EC-LIV").await;
        set_life(&pool, "EC-LIV", "PACK_REG", "1", 2.0).await;
        let mut rec = FlightRecord {
            flight_id: 1,
            block_h: 0.1,
            eng_h: [0.1, 0.1],
            eng_starts: [1, 1],
            eng_ran: [true, true],
            stress: vec![("start".into(), Some(1)), ("start".into(), Some(2)), ("takeoff".into(), None)],
            ..Default::default()
        };
        let o = live_evaluate(&pool, &rec).await.unwrap();
        assert_eq!(o.stress_seen, 3);
        assert_eq!(o.changes.len(), 1, "{:?}", o.changes);
        assert_eq!(o.changes[0].status_before, "Ok");
        let (status, defect) = part_state(&pool, "EC-LIV", "PACK_REG", "1").await;
        assert_eq!(status, "Failed");
        let raised_by: Option<i64> = sqlx::query_scalar("SELECT raised_flight_id FROM mx_defect WHERE id = ?1")
            .bind(defect.unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(raised_by, Some(1));
        assert!(o.events.iter().any(|e| e.text.ends_with("failed: gave way at takeoff")), "{:?}", o.events);

        // What the recorder saves (`note_live`) and a second pass: nothing new.
        rec.live_stress_seen = o.stress_seen;
        rec.live_changes = o.changes.clone();
        rec.events.extend(o.events);
        let again = live_evaluate(&pool, &rec).await.unwrap();
        assert!(again.changes.is_empty() && again.events.is_empty());

        // Flight close: no repeated defect or event.
        rec.block_h = 1.5;
        rec.air_h = 1.2;
        rec.eng_h = [1.5, 1.5];
        rec.takeoffs = 1;
        rec.landings = vec![LandingRec { sink_fpm: 150.0, peak_g: 1.2, weight_kg: 60_000.0, gs_kt: 130.0, ..Default::default() }];
        commit_flight(&pool, rec, Some(-150)).await.unwrap();
        let open: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM mx_defect WHERE registration = 'ECLIV' AND component_key = 'PACK_REG' AND status IN ('Open','Deferred')",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(open, 1);
        let f = flight_view(&pool, 1).await.unwrap().unwrap();
        assert_eq!(f.events.iter().filter(|e| e.text.contains("gave way at takeoff")).count(), 1);
        assert_eq!(part_state(&pool, "EC-LIV", "PACK_REG", "1").await.0, "Failed");

        // Deleting the flight returns the part as it was before takeoff.
        sqlx::query("DELETE FROM flight_log WHERE id = 1").execute(&pool).await.unwrap();
        assert_eq!(revert_orphans(&pool).await.unwrap(), 1);
        assert_eq!(part_state(&pool, "EC-LIV", "PACK_REG", "1").await, ("Ok".to_string(), None));
    }

    /// (16/11) Deleting a still-open flight undoes what failed in it.
    #[tokio::test]
    async fn deleting_an_open_flight_undoes_its_in_flight_failures() {
        let pool = open_flight_db("EC-OPN").await;
        set_life(&pool, "EC-OPN", "PACK_REG", "1", 2.0).await;
        let rec = FlightRecord { flight_id: 1, block_h: 0.1, stress: vec![("takeoff".into(), None)], ..Default::default() };
        live_evaluate(&pool, &rec).await.unwrap();
        assert_eq!(part_state(&pool, "EC-OPN", "PACK_REG", "1").await.0, "Failed");

        sqlx::query("DELETE FROM flight_log WHERE id = 1").execute(&pool).await.unwrap();
        assert_eq!(revert_orphans(&pool).await.unwrap(), 1);
        assert_eq!(part_state(&pool, "EC-OPN", "PACK_REG", "1").await, ("Ok".to_string(), None));
        let defects: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mx_defect WHERE raised_flight_id = 1").fetch_one(&pool).await.unwrap();
        assert_eq!(defects, 0);
    }

    /// (16/11) If SimFleet restarts in flight and the recorder starts
    /// over, the close still knows what state the part was in before the flight.
    #[tokio::test]
    async fn a_restart_in_flight_still_lets_the_flight_be_undone() {
        let pool = open_flight_db("EC-RST").await;
        set_life(&pool, "EC-RST", "PACK_REG", "1", 2.0).await;
        let rec = FlightRecord { flight_id: 1, block_h: 0.1, stress: vec![("takeoff".into(), None)], ..Default::default() };
        live_evaluate(&pool, &rec).await.unwrap();
        // New recorder after the restart: it knows nothing about what came before.
        let after_restart = FlightRecord {
            flight_id: 1,
            block_h: 1.0,
            air_h: 0.9,
            landings: vec![LandingRec { sink_fpm: 150.0, peak_g: 1.2, weight_kg: 60_000.0, gs_kt: 130.0, ..Default::default() }],
            ..Default::default()
        };
        commit_flight(&pool, after_restart, Some(-150)).await.unwrap();
        assert_eq!(part_state(&pool, "EC-RST", "PACK_REG", "1").await.0, "Failed");
        sqlx::query("DELETE FROM flight_log WHERE id = 1").execute(&pool).await.unwrap();
        assert_eq!(revert_orphans(&pool).await.unwrap(), 1);
        assert_eq!(part_state(&pool, "EC-RST", "PACK_REG", "1").await, ("Ok".to_string(), None));
    }

    /// (16/11) An abuse wears life right away: the part fails in flight.
    #[tokio::test]
    async fn an_abuse_makes_a_part_fail_in_flight() {
        let pool = open_flight_db("EC-ABU").await;
        set_life(&pool, "EC-ABU", "THS_ACTUATOR", "", 30.0).await;
        let rec = FlightRecord {
            flight_id: 1,
            block_h: 0.5,
            air_h: 0.4,
            takeoffs: 1,
            effects: vec![Effect::Abuse { target: Target::Key("THS_ACTUATOR"), pos: None, share: 0.5, why: "overspeed".into() }],
            ..Default::default()
        };
        let o = live_evaluate(&pool, &rec).await.unwrap();
        assert_eq!(o.changes.len(), 1);
        assert_eq!(part_state(&pool, "EC-ABU", "THS_ACTUATOR", "").await.0, "Failed");
        // The abuse is not saved in flight (the close saves it): the life stays the same.
        let basis: f64 = sqlx::query_scalar("SELECT basis_at_install FROM mx_component WHERE registration = 'ECABU' AND key = 'THS_ACTUATOR'")
            .fetch_one(&pool)
            .await
            .unwrap();
        let life: f64 = sqlx::query_scalar("SELECT life FROM mx_component WHERE registration = 'ECABU' AND key = 'THS_ACTUATOR'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!((basis + life / 3.0 * 0.7).abs() < 1e-6);
    }

    /// (16/11) A degraded part with an intermittent failure drops out at takeoff
    /// and only while it lasts; it does not fail completely nor open another defect.
    #[tokio::test]
    async fn a_degraded_pack_gives_out_at_takeoff_for_a_while() {
        let pool = open_flight_db("EC-PUL").await;
        set_life(&pool, "EC-PUL", "PACK_REG", "2", 10.0).await;
        sqlx::query("UPDATE mx_component SET status = 'Degraded' WHERE registration = 'ECPUL' AND key = 'PACK_REG' AND position = '2'")
            .execute(&pool)
            .await
            .unwrap();
        let rec = FlightRecord {
            flight_id: 1,
            block_h: 0.1,
            stress: vec![("takeoff".into(), None)],
            ..Default::default()
        };
        let o = live_evaluate(&pool, &rec).await.unwrap();
        assert!(o.changes.is_empty(), "{:?}", o.changes);
        assert_eq!(
            o.pulses,
            vec![("ECPUL".to_string(), "PACK_REG".to_string(), "2".to_string(), "PNEUMATIC|ENG2 BLEED OVER TEMP".to_string(), 120.0)]
        );
        assert_eq!(part_state(&pool, "EC-PUL", "PACK_REG", "2").await.0, "Degraded");

        // While it lasts, the failure engine asks for it; when it ends, it no longer does.
        use super::super::failures::{wanted, Target as Aircraft};
        super::super::live::add_pulse("ECPUL", "PACK_REG", "2", "PNEUMATIC|ENG2 BLEED OVER TEMP", 1.0);
        let w = wanted(&pool, "ECPUL", Aircraft::Pmdg737).await.unwrap();
        assert!(w.iter().any(|w| w.failure_id == "PNEUMATIC|ENG2 BLEED OVER TEMP" && w.level == "Pulse"), "{w:?}");
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        let w = wanted(&pool, "ECPUL", Aircraft::Pmdg737).await.unwrap();
        assert!(!w.iter().any(|w| w.level == "Pulse"), "{w:?}");
    }

    /// (16/11) A Fenix registered as generic becomes an A320 once recognized,
    /// with parts that already carry what was flown, and keeps everything else.
    #[tokio::test]
    async fn a_generic_airframe_is_adopted_by_its_real_family() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        for stmt in include_str!("../../migrations/065_mx_techlog.sql").split(';') {
            if stmt.lines().any(|l| !l.trim().is_empty() && !l.trim_start().starts_with("--")) {
                sqlx::query(stmt).execute(&pool).await.unwrap();
            }
        }
        for sql in [
            "CREATE TABLE flight_log (id INTEGER PRIMARY KEY, aircraft_registration TEXT, aircraft_title TEXT, aircraft_atc_type TEXT, started_at TEXT, ended_at TEXT)",
            "CREATE TABLE maintenance_log (id INTEGER PRIMARY KEY, registration TEXT, component TEXT, cost REAL, serviced_at TEXT)",
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at TEXT NOT NULL DEFAULT (datetime('now')))",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        // Registered without knowing which aircraft it was.
        aircraft_view(&pool, "N538AV", Some("N538AV")).await.unwrap().unwrap();
        let fam: String = sqlx::query_scalar("SELECT family FROM mx_airframe WHERE registration = 'N538AV'").fetch_one(&pool).await.unwrap();
        assert_eq!(fam, "generic");
        // It has already flown 1100 block hours and has an open defect.
        sqlx::query(r#"UPDATE mx_airframe SET counters = '{"flightHours":1000,"blockHours":1100,"cycles":500,"landings":500}' WHERE registration = 'N538AV'"#)
            .execute(&pool)
            .await
            .unwrap();
        let cat = catalog(Family::Generic);
        raise(&pool, cat, "N538AV", "05-51-01", None, "Landing", None, "Hard landing", None).await.unwrap();

        assert!(adopt_family(&pool, "N538AV", "FenixA320 CFM WF").await.unwrap());
        let v = aircraft_view(&pool, "N538AV", None).await.unwrap().unwrap();
        assert_eq!((v.variant.as_str(), v.engine.as_str()), ("A320", "CFM"));
        assert_eq!(v.flight_hours, 1000.0, "keeps its hours");
        assert!(v.defects.iter().any(|d| d.mel_id.as_deref() == Some("05-51-01")), "keeps its defects");
        let pack = v.all_parts.iter().find(|p| p.key == "PACK_REG").unwrap();
        assert!(pack.remaining_pct < 100.0 && pack.remaining_pct > 0.0, "carries what was flown: {}", pack.remaining_pct);
        let checks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mx_check WHERE registration = 'N538AV'").fetch_one(&pool).await.unwrap();
        assert_eq!(checks as usize, catalog(Family::A320).limits.checks.len().max(cat.limits.checks.len()));

        // It is no longer generic: not touched again.
        assert!(!adopt_family(&pool, "N538AV", "FenixA320 CFM WF").await.unwrap());
        // A title that doesn't say which aircraft it is doesn't reclassify it either.
        aircraft_view(&pool, "XXTEST", Some("XXTEST")).await.unwrap();
        assert!(!adopt_family(&pool, "XXTEST", "Mystery plane").await.unwrap());
        assert!(!adopt_family(&pool, "NOEXISTE", "FenixA320 CFM WF").await.unwrap());
    }

    #[test]
    fn landing_grades() {
        let cat = catalog(Family::A320);
        let mut ev = Vec::new();
        let hard = LandingRec { sink_fpm: 650.0, peak_g: 1.6, weight_kg: 60_000.0, gs_kt: 130.0, ..Default::default() };
        let fx = landing_effects(&hard, cat, "A320", &mut ev);
        assert!(fx.iter().any(|e| matches!(e, Effect::Raise { mel: "05-51-01", .. })));
        let soft = LandingRec { sink_fpm: 180.0, peak_g: 1.2, weight_kg: 60_000.0, gs_kt: 130.0, ..Default::default() };
        let fx = landing_effects(&soft, cat, "A320", &mut ev);
        assert!(!fx.iter().any(|e| matches!(e, Effect::Raise { .. })));
        // Above the MLW: lower hard-landing threshold (360 fpm).
        let heavy = LandingRec { sink_fpm: 400.0, peak_g: 1.3, weight_kg: 70_000.0, gs_kt: 140.0, ..Default::default() };
        let fx = landing_effects(&heavy, cat, "A320", &mut ev);
        assert!(fx.iter().any(|e| matches!(e, Effect::Raise { mel: "05-51-07", .. })));
        assert!(fx.iter().any(|e| matches!(e, Effect::Raise { mel: "05-51-01", .. })));
    }
}
