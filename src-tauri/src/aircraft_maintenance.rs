//! (v6.1) Per-aircraft maintenance — SINGLE source shared by the Hangar
//! (silhouette with wear zones) and by Finanzas (EFB-style service panel).
//!
//! The wear of each component is derived from the FLIGHTS of that registration
//! since the last service (PMDG EFB style, but uniform for 737/777/
//! A320 and any other): each flight wears; landing wears tires and
//! brakes; a HARD landing wears more; hours wear oil/EGT. Performing a
//! service (changing tires, oil refill, EGT reset…) stores a row in
//! `maintenance_log`: it resets that component and its cost enters the airline's
//! economy (see `airline_economy::recompute`).

use crate::airline_economy::{self, normalize_reg};
use crate::flight_log::{self, FlightLogEntry};
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;

/// Specification of a component: how much it wears and what it costs to service.
struct CompSpec {
    id: &'static str,
    /// Wear (%) per flight, per extra hard landing and per flight hour.
    per_flight: f64,
    hard_extra: f64,
    per_hour: f64,
    /// Coste del servicio (USD).
    cost: f64,
    /// Silhouette zone it lights up (engines/gears/fuselage/nose/tail).
    zone: &'static str,
}

/// Maintainable components (ids aligned with PMDG's EFB). The frontend
/// provides the labels (i18n) and the silhouette zone.
const COMPONENTS: &[CompSpec] = &[
    CompSpec { id: "tires",        per_flight: 6.0, hard_extra: 8.0,  per_hour: 0.0, cost: 8_000.0,  zone: "gears" },
    CompSpec { id: "brakes",       per_flight: 5.0, hard_extra: 10.0, per_hour: 0.0, cost: 12_000.0, zone: "gears" },
    CompSpec { id: "engine_oil",   per_flight: 1.5, hard_extra: 0.0,  per_hour: 1.2, cost: 1_500.0,  zone: "engines" },
    CompSpec { id: "hydraulics",   per_flight: 1.0, hard_extra: 1.0,  per_hour: 0.8, cost: 2_500.0,  zone: "fuselage" },
    CompSpec { id: "fire_bottles", per_flight: 0.3, hard_extra: 0.0,  per_hour: 0.1, cost: 4_000.0,  zone: "engines" },
    CompSpec { id: "oxygen",       per_flight: 0.5, hard_extra: 0.0,  per_hour: 0.2, cost: 1_200.0,  zone: "fuselage" },
    CompSpec { id: "egt",          per_flight: 2.0, hard_extra: 0.0,  per_hour: 1.5, cost: 3_000.0,  zone: "engines" },
    CompSpec { id: "idg",          per_flight: 1.2, hard_extra: 0.0,  per_hour: 0.6, cost: 2_000.0,  zone: "engines" },
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaintComponent {
    pub id: String,
    pub zone: String,
    /// Desgaste 0-100.
    pub wear_pct: f64,
    /// "ok" (<50) / "watch" (50-80) / "due" (>=80).
    pub status: String,
    pub action_cost: f64,
}

/// (v6.1 — real data) REAL sim telemetry aggregated per aircraft: peaks
/// captured by SimConnect (EGT, oil, brakes) + landing hardness,
/// hours and cycles. It is tangible proof that wear comes from flight
/// data, not from a synthetic model. Universal: any addon that publishes
/// these SimVars (PMDG, Fenix, iniBuilds, iFly, default) feeds it.
#[derive(Serialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RealTelemetry {
    /// Number of flights of this registration that contributed real engine telemetry.
    pub flights_with_data: i64,
    /// Ciclos (despegues/aterrizajes ≈ vuelos contados).
    pub cycles: i64,
    /// Accumulated flight hours.
    pub hours: f64,
    /// EGT peak (°C) recorded on any engine/flight.
    pub peak_egt_c: Option<f64>,
    /// Oil temperature peak (°C).
    pub peak_oil_temp_c: Option<f64>,
    /// Brake temperature peak (°C) — only if the addon publishes the LVar.
    pub peak_brake_temp_c: Option<f64>,
    /// (v6.1 Layer 2) Maximum real tire wear (%) — only if the addon
    /// publishes it (iniBuilds). It is the source of tire wear when it exists.
    pub peak_tire_wear_pct: Option<f64>,
    /// Hardest landing (FPM, negative).
    pub worst_landing_fpm: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AircraftMaint {
    pub registration: String,
    pub model: Option<String>,
    pub flights: i64,
    /// Worst component — to sort the fleet and paint the red zone.
    pub overall_wear: f64,
    pub components: Vec<MaintComponent>,
    /// (v6.1) Real sim telemetry backing the wear above.
    pub telemetry: RealTelemetry,
}

fn parse_dt(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

/// Last service per (registration, component).
async fn last_services(pool: &SqlitePool) -> Result<HashMap<(String, String), DateTime<Utc>>> {
    let rows = sqlx::query(
        r#"SELECT registration, component, MAX(serviced_at) AS last
             FROM maintenance_log GROUP BY registration, component"#,
    )
    .fetch_all(pool)
    .await?;
    let mut map = HashMap::new();
    for r in rows {
        let reg: String = r.get("registration");
        let comp: String = r.get("component");
        let last: String = r.get("last");
        if let Some(dt) = parse_dt(&last) {
            map.insert((reg, comp), dt);
        }
    }
    Ok(map)
}

/// REAL telemetry peaks of a flight (from `flight_log_track`). `None`/0 when
/// the flight had no samples (old flights, VAS imports, sim disconnected): the
/// model falls back gracefully to wear by flight/hour count.
#[derive(Default, Clone, Copy)]
struct FlightStress {
    peak_egt_c: f64,
    peak_oil_temp_c: f64,
}

/// Aggregates, per `flight_id`, the real EGT and oil temperature peaks that
/// the watcher persisted sample by sample in `flight_log_track`. A single
/// query for the whole DB; the rest of the calculation is in memory.
async fn flight_stress(pool: &SqlitePool) -> Result<HashMap<i64, FlightStress>> {
    let rows = sqlx::query(
        r#"SELECT flight_id,
                  MAX(MAX(COALESCE(eng_egt_1,0), COALESCE(eng_egt_2,0),
                          COALESCE(eng_egt_3,0), COALESCE(eng_egt_4,0))) AS peak_egt,
                  MAX(MAX(COALESCE(eng_oil_temp_1,0), COALESCE(eng_oil_temp_2,0),
                          COALESCE(eng_oil_temp_3,0), COALESCE(eng_oil_temp_4,0))) AS peak_oil
             FROM flight_log_track
            GROUP BY flight_id"#,
    )
    .fetch_all(pool)
    .await?;
    let mut map = HashMap::with_capacity(rows.len());
    for r in rows {
        let id: i64 = r.get("flight_id");
        let peak_egt: f64 = r.try_get("peak_egt").unwrap_or(0.0);
        let peak_oil: f64 = r.try_get("peak_oil").unwrap_or(0.0);
        map.insert(
            id,
            FlightStress {
                peak_egt_c: peak_egt,
                peak_oil_temp_c: peak_oil,
            },
        );
    }
    Ok(map)
}

/// Landing hardness 0..2 derived from the real touchdown FPM: soft
/// (≤150 fpm)→0, ~300→1, ≥450→2. Replaces the binary "hard" with something continuous.
fn landing_firmness(fpm: Option<i64>) -> f64 {
    let abs = fpm.unwrap_or(0).unsigned_abs() as f64;
    ((abs - 150.0) / 150.0).clamp(0.0, 2.0)
}

/// Computes the wear of a component for a registration since its last
/// service (or since forever if it was never serviced). Wear SCALES with
/// the sim's real telemetry when it exists: a hard landing wears tires more,
/// hot braking wears brakes more, high EGT/oil wears the engine/oil more.
/// Without telemetry, it falls back to the count model (identical for old flights).
fn wear_for(
    spec: &CompSpec,
    reg_flights: &[&FlightLogEntry],
    last_service: Option<&DateTime<Utc>>,
    telemetry: &HashMap<i64, FlightStress>,
) -> f64 {
    // (v6.1 Layer 2) Tires: if the addon published its OWN real wear
    // (iniBuilds `INI_TIREx_WEAR`), use it directly — it is an absolute
    // 0-100 value, not incremental. We take the worst of the flights after the last
    // service. Without real data, it falls back to the synthetic model below.
    if spec.id == "tires" {
        let mut real_max: Option<f64> = None;
        for f in reg_flights {
            if let Some(svc) = last_service {
                if let Some(started) = parse_dt(&f.started_at) {
                    if started <= *svc {
                        continue;
                    }
                }
            }
            if let Some(w) = f.max_tire_wear_pct {
                if w > 0.0 {
                    real_max = Some(real_max.map_or(w, |m| m.max(w)));
                }
            }
        }
        if let Some(w) = real_max {
            return w.clamp(0.0, 100.0);
        }
    }
    let mut wear = 0.0_f64;
    for f in reg_flights {
        if let Some(svc) = last_service {
            if let Some(started) = parse_dt(&f.started_at) {
                if started <= *svc {
                    continue; // anterior al servicio → no cuenta
                }
            }
        }
        let hours = f
            .flight_time_s
            .map(|s| (s as f64 / 3600.0).max(0.0))
            .unwrap_or(0.0);
        let firmness = landing_firmness(f.landing_fpm);
        let st = telemetry.get(&f.id).copied().unwrap_or_default();

        wear += match spec.id {
            // Tires: one set per landing, multiplied by the real hardness.
            "tires" => spec.per_flight * (1.0 + firmness),
            // Brakes: per landing + braking energy (hardness) + real temperature.
            "brakes" => {
                let bt = f.max_brake_temp_c.unwrap_or(0.0);
                let bt_factor = if bt > 0.0 {
                    ((bt - 200.0) / 300.0).clamp(0.0, 1.5)
                } else {
                    0.0
                };
                spec.per_flight * (1.0 + firmness * 0.5 + bt_factor)
            }
            // EGT: per hour, aggravated when the real peak exceeds the redline.
            "egt" => {
                let f2 = if st.peak_egt_c > 0.0 {
                    ((st.peak_egt_c - 750.0) / 150.0).clamp(0.0, 1.5)
                } else {
                    0.0
                };
                spec.per_flight + spec.per_hour * hours * (1.0 + f2)
            }
            // Oil: per hour, aggravated by high real oil temperature.
            "engine_oil" => {
                let f2 = if st.peak_oil_temp_c > 0.0 {
                    ((st.peak_oil_temp_c - 120.0) / 60.0).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                spec.per_flight + spec.per_hour * hours * (1.0 + f2)
            }
            // The rest (hydraulics, IDG, bottles, oxygen): count/hours model
            // + extra for hard landings (they will receive dedicated LVars in Layer 2).
            _ => {
                let hard = if f.landing_fpm.map(|v| v < -600).unwrap_or(false) {
                    spec.hard_extra
                } else {
                    0.0
                };
                spec.per_flight + spec.per_hour * hours + hard
            }
        };
    }
    wear.clamp(0.0, 100.0)
}

/// Aggregates the real telemetry of a registration to show it in the EFB panel
/// (proof that the wear comes from sim data).
fn real_telemetry(
    reg_flights: &[&FlightLogEntry],
    telemetry: &HashMap<i64, FlightStress>,
) -> RealTelemetry {
    let mut tel = RealTelemetry {
        cycles: reg_flights.len() as i64,
        ..Default::default()
    };
    let mut peak_egt = 0.0_f64;
    let mut peak_oil = 0.0_f64;
    let mut peak_brake = 0.0_f64;
    let mut peak_tire = 0.0_f64;
    let mut worst_fpm = 0_i64;
    for f in reg_flights {
        if let Some(s) = f.flight_time_s {
            tel.hours += (s as f64 / 3600.0).max(0.0);
        }
        if let Some(fpm) = f.landing_fpm {
            if fpm < worst_fpm {
                worst_fpm = fpm;
            }
        }
        if let Some(bt) = f.max_brake_temp_c {
            if bt > peak_brake {
                peak_brake = bt;
            }
        }
        if let Some(tw) = f.max_tire_wear_pct {
            if tw > peak_tire {
                peak_tire = tw;
            }
        }
        if let Some(st) = telemetry.get(&f.id) {
            if st.peak_egt_c > 0.0 || st.peak_oil_temp_c > 0.0 {
                tel.flights_with_data += 1;
            }
            peak_egt = peak_egt.max(st.peak_egt_c);
            peak_oil = peak_oil.max(st.peak_oil_temp_c);
        }
    }
    if peak_egt > 0.0 {
        tel.peak_egt_c = Some(peak_egt);
    }
    if peak_oil > 0.0 {
        tel.peak_oil_temp_c = Some(peak_oil);
    }
    if peak_brake > 0.0 {
        tel.peak_brake_temp_c = Some(peak_brake);
    }
    if peak_tire > 0.0 {
        tel.peak_tire_wear_pct = Some(peak_tire);
    }
    if worst_fpm < 0 {
        tel.worst_landing_fpm = Some(worst_fpm);
    }
    tel
}

fn status_of(wear: f64) -> &'static str {
    if wear >= 80.0 {
        "due"
    } else if wear >= 50.0 {
        "watch"
    } else {
        "ok"
    }
}

/// Multiplier of the service COST according to the airline's maintenance
/// level: premium uses better parts/shops (more expensive), basic is
/// cheaper. This way premium ≠ standard ≠ basic, as the user asked.
/// (19/10) Cost multiplier of the maintenance level of the airline
/// that operates a registration (premium/standard/basic). The TechLog sync uses
/// it to charge its maintenance at that airline's price.
pub(crate) async fn level_mult_for_registration(pool: &SqlitePool, registration: &str) -> f64 {
    level_cost_mult(airline_for_registration(pool, registration).await.0)
}

/// (19/10) Maintenance level (0 basic, 1 standard, 2 premium) and
/// airline (key, name) that operates a registration, from its flights.
pub(crate) async fn airline_for_registration(
    pool: &SqlitePool,
    registration: &str,
) -> (i64, Option<String>, Option<String>) {
    let reg = normalize_reg(registration);
    let Ok(flights) = flight_log::list_entries(pool).await else {
        return (1, None, None);
    };
    let learned = airline_economy::learn_airline_icaos(&flights);
    let canon = flights
        .iter()
        .filter(|f| f.aircraft_registration.as_deref().map(normalize_reg).as_deref() == Some(reg.as_str()))
        .find_map(|f| {
            airline_economy::canonical_airline(
                f.airline_icao.as_deref(),
                f.callsign.as_deref(),
                f.aircraft_airline.as_deref(),
                f.aircraft_title.as_deref(),
                &learned,
            )
        });
    match canon {
        Some(c) => {
            let level = airline_economy::get_policy(pool, &c.key)
                .await
                .map(|p| p.maintenance_level)
                .unwrap_or(1);
            (level, Some(c.key.clone()), Some(c.name.clone()))
        }
        None => (1, None, None),
    }
}

fn level_cost_mult(level: i64) -> f64 {
    match level {
        0 => 0.75,
        2 => 1.45,
        _ => 1.0,
    }
}

/// Computes the components (wear + cost) of a registration. `mult` scales
/// the service cost by the maintenance level.
fn components_for(
    reg: &str,
    reg_flights: &[&FlightLogEntry],
    services: &HashMap<(String, String), DateTime<Utc>>,
    telemetry: &HashMap<i64, FlightStress>,
    mult: f64,
) -> (Vec<MaintComponent>, f64) {
    let mut comps = Vec::with_capacity(COMPONENTS.len());
    let mut overall = 0.0_f64;
    for spec in COMPONENTS {
        let last = services.get(&(reg.to_string(), spec.id.to_string()));
        let wear = wear_for(spec, reg_flights, last, telemetry);
        overall = overall.max(wear);
        comps.push(MaintComponent {
            id: spec.id.to_string(),
            zone: spec.zone.to_string(),
            wear_pct: wear,
            status: status_of(wear).to_string(),
            action_cost: spec.cost * mult,
        });
    }
    (comps, overall)
}

/// Maintenance of an airline's WHOLE fleet (registrations it has flown).
pub async fn fleet_maintenance(pool: &SqlitePool, airline_key: &str) -> Result<Vec<AircraftMaint>> {
    let flights = flight_log::list_entries(pool).await?;
    let learned = airline_economy::learn_airline_icaos(&flights);
    let services = last_services(pool).await?;
    let telemetry = flight_stress(pool).await?;
    // The airline's maintenance level scales the service cost.
    let mult = level_cost_mult(
        airline_economy::get_policy(pool, airline_key)
            .await
            .map(|p| p.maintenance_level)
            .unwrap_or(1),
    );

    // Groups THIS airline's flights by registration.
    let mut by_reg: HashMap<String, Vec<&FlightLogEntry>> = HashMap::new();
    let mut model_of: HashMap<String, Option<String>> = HashMap::new();
    // ORIGINAL registration (with hyphen) for display — the match is by normalized.
    let mut orig_of: HashMap<String, String> = HashMap::new();
    for f in &flights {
        let Some(canon) = airline_economy::canonical_airline(
            f.airline_icao.as_deref(),
            f.callsign.as_deref(),
            f.aircraft_airline.as_deref(),
            f.aircraft_title.as_deref(),
            &learned,
        ) else {
            continue;
        };
        if canon.key != airline_key {
            continue;
        }
        let Some(reg_raw) = f.aircraft_registration.as_deref() else {
            continue;
        };
        let reg = normalize_reg(reg_raw);
        if reg.is_empty() {
            continue;
        }
        by_reg.entry(reg.clone()).or_default().push(f);
        orig_of.entry(reg.clone()).or_insert_with(|| reg_raw.trim().to_string());
        model_of.entry(reg).or_insert_with(|| {
            f.aircraft_model
                .as_deref()
                .or(f.aircraft_atc_type.as_deref())
                .map(flight_log::normalize_model)
        });
    }

    let mut out = Vec::with_capacity(by_reg.len());
    for (reg, reg_flights) in by_reg {
        let (comps, overall) = components_for(&reg, &reg_flights, &services, &telemetry, mult);
        out.push(AircraftMaint {
            registration: orig_of.get(&reg).cloned().unwrap_or_else(|| reg.clone()),
            model: model_of.get(&reg).cloned().flatten(),
            flights: reg_flights.len() as i64,
            overall_wear: overall,
            components: comps,
            telemetry: real_telemetry(&reg_flights, &telemetry),
        });
    }
    // Worst wear first (those needing attention on top).
    out.sort_by(|a, b| b.overall_wear.partial_cmp(&a.overall_wear).unwrap_or(std::cmp::Ordering::Equal));
    Ok(out)
}

/// (v6.2.19) Maintenance alert for the bell: a registration with a
/// component near service (>=75%) or overdue (>=80%).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaintAlert {
    pub registration: String,
    pub model: Option<String>,
    /// Airline it is attributed to (for the deep link to Finanzas).
    pub airline_key: Option<String>,
    pub airline_name: Option<String>,
    /// Worst component and its wear — what is shown on the card.
    pub component: String,
    pub wear_pct: f64,
    /// "due" (>=80) o "soon" (75-80).
    pub severity: String,
    /// Number of components in the "due" state for this registration.
    pub due_count: i64,
    /// (19/10) Ready-made text (Tech Log warnings). `None` for those of the
    /// old system, which are labeled with `component`.
    pub label: Option<String>,
}

/// (v6.2.19) Scans ALL flown registrations and returns those with
/// components close to maintenance (>=75%). One alert per registration,
/// with its worst component. Feeds the notifications bell.
pub async fn maintenance_alerts(pool: &SqlitePool) -> Result<Vec<MaintAlert>> {
    // (19/10) Stage 3: the old system is retired; warnings come from
    // SimFleet's Tech Log and from Fenix/PMDG TechLog.
    if !crate::mx::LEGACY_WEAR_ENABLED {
        return crate::mx::store::alerts(pool).await;
    }
    const SOON_AT: f64 = 75.0;
    let flights = flight_log::list_entries(pool).await?;
    let learned = airline_economy::learn_airline_icaos(&flights);
    let services = last_services(pool).await?;
    let telemetry = flight_stress(pool).await?;

    // Groups by registration (all airlines) and remembers the most recent
    // airline that flew each aircraft (for the deep link).
    let mut by_reg: HashMap<String, Vec<&FlightLogEntry>> = HashMap::new();
    let mut orig_of: HashMap<String, String> = HashMap::new();
    let mut model_of: HashMap<String, Option<String>> = HashMap::new();
    let mut airline_of: HashMap<String, (String, String)> = HashMap::new();
    for f in &flights {
        let Some(reg_raw) = f.aircraft_registration.as_deref() else {
            continue;
        };
        let reg = normalize_reg(reg_raw);
        if reg.is_empty() {
            continue;
        }
        by_reg.entry(reg.clone()).or_default().push(f);
        orig_of
            .entry(reg.clone())
            .or_insert_with(|| reg_raw.trim().to_string());
        model_of.entry(reg.clone()).or_insert_with(|| {
            f.aircraft_model
                .as_deref()
                .or(f.aircraft_atc_type.as_deref())
                .map(flight_log::normalize_model)
        });
        // list_entries comes sorted DESC by date → the first is the most recent.
        if !airline_of.contains_key(&reg) {
            if let Some(canon) = airline_economy::canonical_airline(
                f.airline_icao.as_deref(),
                f.callsign.as_deref(),
                f.aircraft_airline.as_deref(),
                f.aircraft_title.as_deref(),
                &learned,
            ) {
                airline_of.insert(reg.clone(), (canon.key.clone(), canon.name.clone()));
            }
        }
    }

    let mut out = Vec::new();
    for (reg, reg_flights) in by_reg {
        let (comps, _) = components_for(&reg, &reg_flights, &services, &telemetry, 1.0);
        let mut worst: Option<&MaintComponent> = None;
        let mut due_count = 0i64;
        for c in &comps {
            if c.wear_pct >= 80.0 {
                due_count += 1;
            }
            if c.wear_pct >= SOON_AT
                && worst.map_or(true, |w| c.wear_pct > w.wear_pct)
            {
                worst = Some(c);
            }
        }
        if let Some(w) = worst {
            let (akey, aname) = airline_of
                .get(&reg)
                .cloned()
                .map(|(k, n)| (Some(k), Some(n)))
                .unwrap_or((None, None));
            let model = model_of.get(&reg).cloned().flatten();
            out.push(MaintAlert {
                registration: orig_of.get(&reg).cloned().unwrap_or(reg),
                model,
                airline_key: akey,
                airline_name: aname,
                component: w.id.clone(),
                wear_pct: w.wear_pct,
                severity: if w.wear_pct >= 80.0 { "due" } else { "soon" }.to_string(),
                due_count,
                label: None,
            });
        }
    }
    // Peor primero.
    out.sort_by(|a, b| {
        b.wear_pct
            .partial_cmp(&a.wear_pct)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(out)
}

/// (v6.2.19) AUTO-MAINTENANCE — self-sustaining economy: as in real
/// life, a component at 100% cannot keep flying. When wear
/// reaches 100, the airline performs the service AUTOMATICALLY: it is inserted into
/// `maintenance_log` (resets the wear) and its cost — at the rate of that
/// airline's maintenance level — enters Finanzas' accounts.
/// Runs at the start of each `recompute()` (every time Finanzas is opened).
pub async fn auto_service_worn(pool: &SqlitePool) -> Result<u64> {
    // (19/10) Stage 3: the old auto-service no longer charges; maintenance
    // is handled by SimFleet's Tech Log (`mx`) and Fenix/PMDG TechLog.
    if !crate::mx::LEGACY_WEAR_ENABLED {
        return Ok(0);
    }
    let flights = flight_log::list_entries(pool).await?;
    let learned = airline_economy::learn_airline_icaos(&flights);
    let services = last_services(pool).await?;
    let telemetry = flight_stress(pool).await?;

    let mut by_reg: HashMap<String, Vec<&FlightLogEntry>> = HashMap::new();
    let mut airline_of: HashMap<String, String> = HashMap::new();
    for f in &flights {
        let Some(reg_raw) = f.aircraft_registration.as_deref() else {
            continue;
        };
        let reg = normalize_reg(reg_raw);
        if reg.is_empty() {
            continue;
        }
        by_reg.entry(reg.clone()).or_default().push(f);
        if !airline_of.contains_key(&reg) {
            if let Some(canon) = airline_economy::canonical_airline(
                f.airline_icao.as_deref(),
                f.callsign.as_deref(),
                f.aircraft_airline.as_deref(),
                f.aircraft_title.as_deref(),
                &learned,
            ) {
                airline_of.insert(reg.clone(), canon.key);
            }
        }
    }

    // (19/10) Aircraft with TechLog are maintained by TechLog (source of
    // truth): no SimFleet auto-service for them.
    let managed = crate::techlog::managed_registrations().await;
    by_reg.retain(|reg, _| !managed.contains_key(reg));
    // Cost multiplier per airline (cached — one query per airline).
    let mut mult_of: HashMap<String, f64> = HashMap::new();
    let mut count = 0u64;
    let now = Utc::now().to_rfc3339();
    for (reg, reg_flights) in by_reg {
        let (comps, _) = components_for(&reg, &reg_flights, &services, &telemetry, 1.0);
        for c in comps.iter().filter(|c| c.wear_pct >= 100.0) {
            let mult = match airline_of.get(&reg) {
                Some(key) => {
                    if let Some(m) = mult_of.get(key) {
                        *m
                    } else {
                        let m = level_cost_mult(
                            airline_economy::get_policy(pool, key)
                                .await
                                .map(|p| p.maintenance_level)
                                .unwrap_or(1),
                        );
                        mult_of.insert(key.clone(), m);
                        m
                    }
                }
                None => 1.0,
            };
            let cost = COMPONENTS
                .iter()
                .find(|s| s.id == c.id)
                .map(|s| s.cost * mult)
                .unwrap_or(0.0);
            sqlx::query(
                r#"INSERT INTO maintenance_log (registration, component, cost, serviced_at)
                   VALUES (?,?,?,?)"#,
            )
            .bind(&reg)
            .bind(&c.id)
            .bind(cost)
            .bind(&now)
            .execute(pool)
            .await?;
            count += 1;
            tracing::info!(
                target: "economy",
                "auto-mantenimiento: {reg} {} al {:.0}% → servicio automático ({} USD)",
                c.id, c.wear_pct, cost as i64
            );
        }
    }
    Ok(count)
}

/// An entry of the maintenance history (services done by the player).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaintRecord {
    pub component: String,
    pub cost: f64,
    pub serviced_at: String,
}

/// REAL maintenance history of a registration (what was done in
/// Finanzas) — so that the Hangar (Maintenance/History/Documents) shows
/// the same. Most recent first.
pub async fn maintenance_history(pool: &SqlitePool, registration: &str) -> Result<Vec<MaintRecord>> {
    let reg = normalize_reg(registration);
    let rows = sqlx::query(
        r#"SELECT component, cost, serviced_at
             FROM maintenance_log
            WHERE registration = ?
            ORDER BY serviced_at DESC"#,
    )
    .bind(&reg)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| MaintRecord {
            component: r.get("component"),
            cost: r.get("cost"),
            serviced_at: r.get("serviced_at"),
        })
        .collect())
}

/// Accumulated maintenance cost per registration — the economy uses it to
/// add what was spent on services to the corresponding airline.
pub async fn maintenance_cost_by_reg(pool: &SqlitePool) -> Result<HashMap<String, f64>> {
    let rows = sqlx::query(
        r#"SELECT registration, SUM(cost) AS total
             FROM maintenance_log GROUP BY registration"#,
    )
    .fetch_all(pool)
    .await?;
    let mut map = HashMap::new();
    for r in rows {
        let reg: String = r.get("registration");
        let total: f64 = r.get("total");
        map.insert(reg, total);
    }
    Ok(map)
}
