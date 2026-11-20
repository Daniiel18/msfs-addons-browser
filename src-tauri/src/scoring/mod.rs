//! Virtual Airline-style flight scoring system.
//!
//! Each flight (SimConnect or imported VAS-ACARS) can be evaluated against
//! a **rubric** of rules grouped by phase. Each rule:
//!   · Has a fixed `points_max` (the rule's weight).
//!   · Reads the raw material: the `flight_log` row + the samples of
//!     `flight_log_track` filtered by the relevant phase + the
//!     transitions of `flight_log_phase`.
//!   · Produces a `ScoreItem` with `points_earned` (0..=points_max),
//!     `passed` (bool), `severity` (info/warn/fail) and `evidence`
//!     (JSON with the numbers that triggered the verdict).
//!
//! The total is persisted as columns `score_total/score_max/score_grade`
//! in `flight_log` (cheap read for sidebar badges), and the
//! rule-by-rule breakdowns go to `flight_log_score_item`.
//!
//! Auto-trigger: `finish_flight` calls `score_flight(flight_id)` for
//! every flight that ends, and the result is uploaded to the cloud
//! automatically (decision Q15 of the Phase H kickoff).

use serde::Serialize;
use sqlx::SqlitePool;

pub mod rubric;

pub use rubric::{phase_order, rule_applies_to, rule_index, Category, Phase, Rule, RULES};

/// Scoring result for a flight — ready to be returned to the
/// frontend as the response of the `score_flight` command.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScoreReport {
    pub flight_id: i64,
    pub total: i64,
    pub max: i64,
    pub percentage: f32,
    pub grade: String,
    pub items: Vec<ScoreItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScoreItem {
    pub phase: String,
    pub rule_id: String,
    pub label: String,
    pub points_earned: i64,
    pub points_max: i64,
    pub passed: bool,
    pub severity: String,
    /// (v4.1.0) State of the item in the pure checklist model:
    ///   · "done"   — fulfilled (green ✓)
    ///   · "missed" — not fulfilled / partial (red ✗)
    ///   · "na"     — not applicable / no data (gray —). Does NOT penalize the %.
    /// Derived from `passed` + `severity` (severity == "skipped" → na).
    pub status: String,
    pub evidence: serde_json::Value,
}

/// Flight context loaded from the DB — everything the rubric needs
/// in a single immutable structure.
#[derive(Debug, Clone)]
pub struct FlightContext {
    pub flight_id: i64,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub origin_icao: Option<String>,
    pub origin_lat: f64,
    pub origin_lon: f64,
    pub destination_icao: Option<String>,
    pub destination_lat: Option<f64>,
    pub destination_lon: Option<f64>,
    pub distance_nm: Option<f64>,
    pub flight_time_s: Option<i64>,
    pub max_altitude_ft: Option<i64>,
    pub landing_fpm: Option<i64>,
    pub max_ground_speed_kt: Option<i64>,
    pub max_true_airspeed_kt: Option<i64>,
    pub flight_number: Option<String>,
    pub callsign: Option<String>,
    pub airline_icao: Option<String>,
    pub status: String,
    pub arrival_gate: Option<String>,
    /// (v4.1.0) Aircraft title/type — used by
    /// `aircraft_category()` to decide which checklist items apply.
    pub aircraft_title: Option<String>,
    pub aircraft_atc_type: Option<String>,
    /// (21/10) Registration, touchdown bounce and the flight's Tech Log record
    /// (Fenix/PMDG TechLog or SimFleet's own) for the new rules.
    pub aircraft_registration: Option<String>,
    pub bounced: Option<bool>,
    pub techlog: Option<crate::techlog::TechLogFlight>,
    pub track: Vec<TrackSample>,
    pub phases: Vec<PhaseRange>,
}

#[derive(Debug, Clone, Default)]
pub struct TrackSample {
    pub ts: String, // ISO-8601 UTC
    pub lat: f64,
    pub lon: f64,
    pub alt_ft: Option<i64>,
    pub gs_kt: Option<i64>,
    // (v3.7.0 — Phase O) VAS-aligned simvars. They come NULL for
    // flights imported from VAS-ACARS; populated only for flights
    // captured by the SimConnect watcher.
    pub ias_kt: Option<i64>,
    pub vs_fpm: Option<i64>,
    pub pitch_deg: Option<f64>,
    pub bank_deg: Option<f64>,
    pub g_force: Option<f64>,
    pub flaps_pct: Option<i64>,
    pub gear_down: Option<bool>,
    pub spoilers_pct: Option<i64>,
    pub light_nav: Option<bool>,
    pub light_beacon: Option<bool>,
    pub light_taxi: Option<bool>,
    pub light_landing: Option<bool>,
    pub light_strobe: Option<bool>,
    pub parking_brake: Option<bool>,
    pub transponder_code: Option<i64>,
    /// (v4.0.0 P7.8c) Scoring phase assigned to this sample by the
    /// watcher (or the VAS importer). The evaluator filters by THIS field
    /// instead of the flight_log_phase time window. This is what
    /// keeps the short phases (initial_climb, final_approach) from
    /// being lost.
    pub scoring_phase: Option<String>,
    /// (v3.21.0) Maximum N1 among the 4 engines in this sample (%). Used
    /// by the "engines off" rules (pre-departure / pushback): N1 < 5%
    /// ≈ engines off. None for flights without engine data.
    pub eng_n1_max: Option<f64>,
    /// (v3.21.0) The sim's STALL WARNING (bool). None if it was not captured.
    pub stall_warning: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct PhaseRange {
    pub phase: String,
    pub entered_at: String,
    pub exited_at: Option<String>,
}

impl FlightContext {
    /// (v3.21.0) True if AT LEAST one sample has `scoring_phase`
    /// populated — i.e. it is a flight captured by the watcher (or a VAS
    /// import that already derived per-sample phases). The rubric's helpers use it
    /// to choose between the canonical path (filter by scoring_phase
    /// with names `initial_climb` / `final_approach` / …) and the
    /// legacy path (old badge labels + AGL band) for old flights.
    pub fn has_scoring_phase(&self) -> bool {
        self.track.iter().any(|s| s.scoring_phase.is_some())
    }

    /// Returns the track samples that fell within the phase's
    /// time window. If the phase is not registered,
    /// returns an empty slice — the rule decides how to handle it (e.g.
    /// the `general` rules do not need a phase).
    pub fn samples_in_phase(&self, phase: &str) -> Vec<&TrackSample> {
        // (v4.0.0 P7.8c) Primary strategy: filter by the
        // `scoring_phase` column of EACH sample. This is what ACARS does
        // and it eliminates the "No data to evaluate" of short phases. If AT
        // LEAST one sample has scoring_phase populated, we use this path.
        let any_tagged = self.track.iter().any(|s| s.scoring_phase.is_some());
        if any_tagged {
            return self
                .track
                .iter()
                .filter(|s| s.scoring_phase.as_deref() == Some(phase))
                .collect();
        }

        // Legacy fallback (pre-P7.8c flights without the column populated):
        // time window of flight_log_phase. Fragile for short
        // phases but it is all we have for old flights.
        let Some(range) = self.phases.iter().find(|p| p.phase == phase) else {
            return Vec::new();
        };
        let exit = range.exited_at.as_deref().unwrap_or("9999-12-31T23:59:59Z");
        self.track
            .iter()
            .filter(|s| s.ts.as_str() >= range.entered_at.as_str() && s.ts.as_str() <= exit)
            .collect()
    }

}

/// (v3.7.0 Phase O) Row helper for the track with all the
/// VAS-aligned simvars. Same reasons as `FlightRow` for using a struct instead
/// of a tuple (sqlx FromRow limit = 16 elements).
#[derive(sqlx::FromRow)]
struct TrackRow {
    ts: String,
    lat: f64,
    lon: f64,
    alt_ft: Option<i64>,
    gs_kt: Option<i64>,
    ias_kt: Option<i64>,
    vs_fpm: Option<i64>,
    pitch_deg: Option<f64>,
    bank_deg: Option<f64>,
    g_force: Option<f64>,
    flaps_pct: Option<i64>,
    gear_down: Option<i64>,
    spoilers_pct: Option<i64>,
    light_nav: Option<i64>,
    light_beacon: Option<i64>,
    light_taxi: Option<i64>,
    light_landing: Option<i64>,
    light_strobe: Option<i64>,
    parking_brake: Option<i64>,
    transponder_code: Option<i64>,
    scoring_phase: Option<String>,
    eng_n1_1: Option<f64>,
    eng_n1_2: Option<f64>,
    eng_n1_3: Option<f64>,
    eng_n1_4: Option<f64>,
    stall_warning: Option<i64>,
}

/// Row helper for `sqlx::query_as` — sqlx does not implement FromRow for
/// tuples of >16 elements, so we use a dedicated struct.
#[derive(sqlx::FromRow)]
struct FlightRow {
    started_at: String,
    ended_at: Option<String>,
    origin_icao: Option<String>,
    origin_lat: f64,
    origin_lon: f64,
    destination_icao: Option<String>,
    destination_lat: Option<f64>,
    destination_lon: Option<f64>,
    distance_nm: Option<f64>,
    flight_time_s: Option<i64>,
    max_altitude_ft: Option<i64>,
    landing_fpm: Option<i64>,
    max_ground_speed_kt: Option<i64>,
    max_true_airspeed_kt: Option<i64>,
    flight_number: Option<String>,
    callsign: Option<String>,
    airline_icao: Option<String>,
    status: String,
    arrival_gate: Option<String>,
    aircraft_title: Option<String>,
    aircraft_atc_type: Option<String>,
    aircraft_registration: Option<String>,
    bounced: Option<i64>,
}

/// (21/10) The flight's Tech Log record: that of Fenix/PMDG TechLog if the
/// aircraft has it, otherwise that of SimFleet's Tech Log. `None` if there is none.
async fn load_techlog_record(
    pool: &SqlitePool,
    flight_id: i64,
    registration: Option<&str>,
    started_at: &str,
    ended_at: Option<&str>,
) -> Option<crate::techlog::TechLogFlight> {
    if let Some(reg) = registration {
        let managed = crate::techlog::managed_registrations().await;
        if managed.contains_key(&crate::techlog::airframe_reg(reg)) {
            return crate::techlog::flight_for(reg, started_at, ended_at).await.ok().flatten();
        }
    }
    crate::mx::store::flight_view(pool, flight_id).await.ok().flatten()
}

/// Load the FlightContext from the DB for a given flight.
pub async fn load_context(pool: &SqlitePool, flight_id: i64) -> anyhow::Result<FlightContext> {
    let row: FlightRow = sqlx::query_as(
        r#"
        SELECT started_at, ended_at, origin_icao, origin_lat, origin_lon,
               destination_icao, destination_lat, destination_lon,
               distance_nm, flight_time_s,
               max_altitude_ft, landing_fpm,
               max_ground_speed_kt, max_true_airspeed_kt,
               flight_number, callsign, airline_icao, status,
               arrival_gate, aircraft_title, aircraft_atc_type,
               aircraft_registration, bounced
        FROM flight_log
        WHERE id = ?1
        "#,
    )
    .bind(flight_id)
    .fetch_one(pool)
    .await?;

    // (v3.7.0 Phase O) Loads all the extended fields via a dedicated
    // struct — sqlx does not implement FromRow for tuples >16 elements.
    // Booleans come as Option<i64> (SQLite has INTEGER 0/1)
    // and we normalize them to bool when building the TrackSample.
    let track: Vec<TrackRow> = sqlx::query_as(
        r#"
        SELECT ts, lat, lon, alt_ft, gs_kt,
               ias_kt, vs_fpm, pitch_deg, bank_deg, g_force,
               flaps_pct, gear_down, spoilers_pct,
               light_nav, light_beacon, light_taxi, light_landing, light_strobe,
               parking_brake, transponder_code, scoring_phase,
               eng_n1_1, eng_n1_2, eng_n1_3, eng_n1_4, stall_warning
        FROM flight_log_track
        WHERE flight_id = ?1
        ORDER BY ts
        "#,
    )
    .bind(flight_id)
    .fetch_all(pool)
    .await?;

    let phases: Vec<(String, String, Option<String>)> = sqlx::query_as(
        r#"
        SELECT phase, entered_at, exited_at
        FROM flight_log_phase
        WHERE flight_id = ?1
        ORDER BY entered_at
        "#,
    )
    .bind(flight_id)
    .fetch_all(pool)
    .await?;

    let techlog = load_techlog_record(
        pool,
        flight_id,
        row.aircraft_registration.as_deref(),
        &row.started_at,
        row.ended_at.as_deref(),
    )
    .await;

    Ok(FlightContext {
        flight_id,
        started_at: row.started_at,
        ended_at: row.ended_at,
        origin_icao: row.origin_icao,
        origin_lat: row.origin_lat,
        origin_lon: row.origin_lon,
        destination_icao: row.destination_icao,
        destination_lat: row.destination_lat,
        destination_lon: row.destination_lon,
        distance_nm: row.distance_nm,
        flight_time_s: row.flight_time_s,
        max_altitude_ft: row.max_altitude_ft,
        landing_fpm: row.landing_fpm,
        max_ground_speed_kt: row.max_ground_speed_kt,
        max_true_airspeed_kt: row.max_true_airspeed_kt,
        flight_number: row.flight_number,
        callsign: row.callsign,
        airline_icao: row.airline_icao,
        status: row.status,
        arrival_gate: row.arrival_gate,
        aircraft_title: row.aircraft_title,
        aircraft_atc_type: row.aircraft_atc_type,
        aircraft_registration: row.aircraft_registration,
        bounced: row.bounced.map(|b| b != 0),
        techlog,
        track: track
            .into_iter()
            .map(|r| {
                let b = |o: Option<i64>| o.map(|v| v != 0);
                TrackSample {
                    ts: r.ts,
                    lat: r.lat,
                    lon: r.lon,
                    alt_ft: r.alt_ft,
                    gs_kt: r.gs_kt,
                    ias_kt: r.ias_kt,
                    vs_fpm: r.vs_fpm,
                    pitch_deg: r.pitch_deg,
                    bank_deg: r.bank_deg,
                    g_force: r.g_force,
                    flaps_pct: r.flaps_pct,
                    gear_down: b(r.gear_down),
                    spoilers_pct: r.spoilers_pct,
                    light_nav: b(r.light_nav),
                    light_beacon: b(r.light_beacon),
                    light_taxi: b(r.light_taxi),
                    light_landing: b(r.light_landing),
                    light_strobe: b(r.light_strobe),
                    parking_brake: b(r.parking_brake),
                    transponder_code: r.transponder_code,
                    scoring_phase: r.scoring_phase,
                    eng_n1_max: [r.eng_n1_1, r.eng_n1_2, r.eng_n1_3, r.eng_n1_4]
                        .into_iter()
                        .flatten()
                        .fold(None, |acc, v| Some(acc.map_or(v, |a: f64| a.max(v)))),
                    stall_warning: b(r.stall_warning),
                }
            })
            .collect(),
        phases: phases
            .into_iter()
            .map(|(phase, entered_at, exited_at)| PhaseRange {
                phase,
                entered_at,
                exited_at,
            })
            .collect(),
    })
}

/// (v4.1.0) Classifies the aircraft into a broad category to decide
/// which checklist items apply. Heuristic by keywords in the
/// title + ATC type. Fallback = `Airliner` (the app is airliner-first).
/// It does not aim to be exhaustive — only to separate the GA/turboprop case from the
/// airliner so as not to penalize items that do not apply.
pub fn aircraft_category(title: Option<&str>, atc_type: Option<&str>) -> Category {
    let hay = format!(
        "{} {}",
        title.unwrap_or("").to_lowercase(),
        atc_type.unwrap_or("").to_lowercase()
    );
    const TURBOPROP: &[&str] = &[
        "tbm", "king air", "kingair", "c208", "caravan", "pc-12", "pc12",
        "pilatus", "atr ", "atr-", "dash 8", "dhc-6", "dhc-8", "twin otter",
        "saab 340", "1900", "do228", "dornier 228", "mu-2", "kodiak",
    ];
    const GA: &[&str] = &[
        "cessna 152", "c152", "cessna 172", "c172", "skyhawk", "cessna 182",
        "c182", "skylane", "cirrus", "sr22", "sr20", "diamond", "da40",
        "da42", "da62", "piper", "pa-28", "pa28", "cherokee", "archer",
        "arrow", "bonanza", "baron", "mooney", "robin", "extra ", "icon a5",
        "savage", "xcub", "super cub", "cub ", "vans", "rv-", "duchess",
        "warrior", "seminole", "g36", "g58", "172 ", "152 ",
    ];
    if TURBOPROP.iter().any(|k| hay.contains(k)) {
        return Category::Turboprop;
    }
    if GA.iter().any(|k| hay.contains(k)) {
        return Category::Ga;
    }
    Category::Airliner
}

/// Evaluates **all** the rubric's rules on the FlightContext and
/// produces a `ScoreReport`. Persists the items in
/// `flight_log_score_item` (upsert by (flight_id, phase, rule_id))
/// and updates the summary columns `score_total/score_max/score_grade`
/// in `flight_log`.
pub async fn score_flight(pool: &SqlitePool, flight_id: i64) -> anyhow::Result<ScoreReport> {
    let ctx = load_context(pool, flight_id).await?;

    // (v4.1.0) Aircraft category — decides which checklist items apply.
    let category =
        aircraft_category(ctx.aircraft_title.as_deref(), ctx.aircraft_atc_type.as_deref());

    let mut items: Vec<ScoreItem> = Vec::new();
    for rule in RULES.iter() {
        let mut item = (rule.evaluator)(&ctx, rule);
        // (v4.1.0) Filter by category: if the rule does not apply to this
        // aircraft (e.g. IFR transponder on a Cessna), we mark it "na" → it does not
        // penalize the checklist % (shown as "—").
        if !rule_applies_to(rule.id, category) {
            item.passed = true;
            item.severity = "skipped".to_string();
            item.status = "na".to_string();
            item.points_earned = 0;
            item.points_max = 0;
            item.evidence = serde_json::json!({ "reason": "not_applicable_category" });
        }
        items.push(item);
    }

    // (v4.1.0) CHRONOLOGICAL order of the checklist (real phase, then the rule's
    // order within the phase). Before, it came out alphabetical when persisting.
    items.sort_by_key(|i| {
        (
            phase_order(&i.phase),
            rule_index(&i.rule_id).unwrap_or(usize::MAX),
        )
    });

    // (v4.1.0) Pure checklist model: the grade = % of items FULFILLED
    // over the APPLICABLE ones ("na" ones do not count). We reuse the summary
    // columns: total = number fulfilled, max = number applicable.
    let total = items.iter().filter(|i| i.status == "done").count() as i64;
    let max = items.iter().filter(|i| i.status != "na").count() as i64;
    let percentage = if max > 0 {
        (total as f32 / max as f32) * 100.0
    } else {
        0.0
    };
    let grade = grade_for_percentage(percentage);

    // Idempotent persistence: UPSERT each item, then update
    // the summary columns. (21/10) First the flight's old ones are deleted: a rule
    // that was retired or changed phase left stale rows on recalculation.
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM flight_log_score_item WHERE flight_id = ?1")
        .bind(flight_id)
        .execute(&mut *tx)
        .await?;
    for item in &items {
        sqlx::query(
            r#"
            INSERT INTO flight_log_score_item
                (flight_id, phase, rule_id, label, points_earned, points_max,
                 passed, severity, evidence, ts)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(flight_id, phase, rule_id) DO UPDATE SET
                label         = excluded.label,
                points_earned = excluded.points_earned,
                points_max    = excluded.points_max,
                passed        = excluded.passed,
                severity      = excluded.severity,
                evidence      = excluded.evidence,
                ts            = excluded.ts
            "#,
        )
        .bind(flight_id)
        .bind(&item.phase)
        .bind(&item.rule_id)
        .bind(&item.label)
        .bind(item.points_earned)
        .bind(item.points_max)
        .bind(if item.passed { 1 } else { 0 })
        .bind(&item.severity)
        .bind(item.evidence.to_string())
        .bind(chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        r#"
        UPDATE flight_log
        SET score_total = ?1,
            score_max   = ?2,
            score_grade = ?3
        WHERE id = ?4
        "#,
    )
    .bind(total)
    .bind(max)
    .bind(&grade)
    .bind(flight_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(ScoreReport {
        flight_id,
        total,
        max,
        percentage,
        grade,
        items,
    })
}

/// (21/10) Did any Tech Log rule end up "without a record"? (to recalculate
/// when the flight's record arrives after the score).
pub fn techlog_record_pending(rep: &ScoreReport) -> bool {
    rep.items.iter().any(|i| {
        matches!(i.rule_id.as_str(), "general_techlog_exceedances" | "predep_dispatch_ok")
            && i.evidence.get("reason").and_then(|r| r.as_str()) == Some("no_techlog_record")
    })
}

/// (21/10) Rubric version. When it changes, the already-scored flights are
/// recalculated once at startup (`rescore_all_if_needed`).
pub const RUBRIC_VERSION: &str = "2026-10-21";
const RUBRIC_VERSION_KEY: &str = "score_rubric_version";

/// (21/10) Recalculates once, with the current rubric, all the flights that
/// already had a score. Returns how many were recalculated.
pub async fn rescore_all_if_needed(pool: &SqlitePool) -> anyhow::Result<usize> {
    let current: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?1")
        .bind(RUBRIC_VERSION_KEY)
        .fetch_optional(pool)
        .await?;
    if current.as_deref() == Some(RUBRIC_VERSION) {
        return Ok(0);
    }
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT flight_id FROM flight_log_score_item ORDER BY flight_id",
    )
    .fetch_all(pool)
    .await?;
    let mut done = 0usize;
    for id in &ids {
        match score_flight(pool, *id).await {
            Ok(_) => done += 1,
            Err(e) => tracing::warn!(target: "scoring", "recalculate flight {id}: {e:#}"),
        }
    }
    crate::settings_kv::set(pool, RUBRIC_VERSION_KEY, RUBRIC_VERSION).await?;
    tracing::info!(target: "scoring", "rubric {RUBRIC_VERSION}: {done}/{} flights recalculated", ids.len());
    Ok(done)
}

/// Loads the ScoreReport **without recomputing** (if there are already
/// persisted items). If the table is empty for the flight, returns `None`
/// — the caller decides whether to fire `score_flight` or show "not
/// scored yet".
pub async fn load_persisted_report(
    pool: &SqlitePool,
    flight_id: i64,
) -> anyhow::Result<Option<ScoreReport>> {
    let summary: Option<(Option<i64>, Option<i64>, Option<String>)> = sqlx::query_as(
        "SELECT score_total, score_max, score_grade FROM flight_log WHERE id = ?1",
    )
    .bind(flight_id)
    .fetch_optional(pool)
    .await?;
    // (v4.1.0) We only need it as a guard for "is it already scored?" — the
    // totals/grade are RECOMPUTED below from the item states
    // (checklist model), so we do not bind them.
    let Some((Some(_), Some(_), _)) = summary else {
        return Ok(None);
    };
    let items_raw: Vec<(
        String,
        String,
        String,
        i64,
        i64,
        i64,
        Option<String>,
        Option<String>,
    )> = sqlx::query_as(
        r#"
        SELECT phase, rule_id, label, points_earned, points_max,
               passed, severity, evidence
        FROM flight_log_score_item
        WHERE flight_id = ?1
        ORDER BY phase, rule_id
        "#,
    )
    .bind(flight_id)
    .fetch_all(pool)
    .await?;
    let mut items: Vec<ScoreItem> = items_raw
        .into_iter()
        .map(|(phase, rule_id, label, earned, max_p, passed, sev, ev)| {
            let passed = passed != 0;
            let severity = sev.unwrap_or_else(|| "info".to_string());
            // (v4.1.0) Checklist state derived from passed + severity.
            let status = if severity == "skipped" {
                "na"
            } else if passed {
                "done"
            } else {
                "missed"
            }
            .to_string();
            ScoreItem {
                phase,
                rule_id,
                label,
                points_earned: earned,
                points_max: max_p,
                passed,
                severity,
                status,
                evidence: ev
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or(serde_json::Value::Null),
            }
        })
        .collect();

    // (v4.1.0) Chronological order + compliance % recomputed from the
    // states. This makes even old persisted flights (with
    // the weighted-points model) show the correct order and the correct
    // checklist %, with no need to re-evaluate.
    items.sort_by_key(|i| {
        (
            phase_order(&i.phase),
            rule_index(&i.rule_id).unwrap_or(usize::MAX),
        )
    });
    let total = items.iter().filter(|i| i.status == "done").count() as i64;
    let max = items.iter().filter(|i| i.status != "na").count() as i64;
    let percentage = if max > 0 {
        (total as f32 / max as f32) * 100.0
    } else {
        0.0
    };
    Ok(Some(ScoreReport {
        flight_id,
        total,
        max,
        percentage,
        grade: grade_for_percentage(percentage),
        items,
    }))
}

/// (v3.6.0 Phase H — H13) Hook called by the watcher after `finish_flight`.
/// Runs scoring + auto-upload to the cloud, emitting events so that
/// the UI shows progress/result:
///
///   · `score:done`           — Payload `ScoreReport`. Score ready.
///   · `score:upload:started` — Payload `{ flightId }`. Upload started.
///   · `score:upload:success` — Payload `UploadReport`. Upload OK.
///   · `score:upload:error`   — Payload `{ flightId, error }`. Upload failed.
///
/// The function does NOT return an error — all failures are emitted as
/// events. The watcher continues its normal loop no matter what.
/// (v4.16.1 #5b) Captures and persists the real departure/arrival METAR from the SimBrief
/// OFP for a finished flight, for historical lookup in the
/// FlightBook. Best-effort: if there is no linked OFP, no Pilot ID, or the
/// briefing does not match origin/destination, it does nothing. It does not re-capture if
/// a METAR is already stored. It does NOT touch the FPM/touchdown — only reads/writes text.
async fn capture_metar_for_flight(
    pool: &sqlx::SqlitePool,
    http: &reqwest::Client,
    flight_id: i64,
) -> anyhow::Result<()> {
    let row: Option<(Option<String>, Option<String>, Option<String>, Option<String>)> =
        sqlx::query_as(
            "SELECT origin_icao, destination_icao, simbrief_ofp_id, metar_origin \
             FROM flight_log WHERE id = ?1",
        )
        .bind(flight_id)
        .fetch_optional(pool)
        .await?;
    let Some((Some(origin), dest, Some(ofp_id), existing_metar)) = row else {
        return Ok(());
    };
    if ofp_id.is_empty() || existing_metar.is_some() {
        return Ok(()); // no OFP, or already captured
    }
    let Some(pilot_id) = crate::simbrief::get_pilot_id(pool).await? else {
        return Ok(());
    };
    let briefing = crate::simbrief::fetch_briefing(http, &pilot_id).await?;
    let norm = |s: &str| s.trim().to_ascii_uppercase();
    // The briefing is from the MOST RECENT OFP — we only use it if it matches
    // the origin (and destination, if any) of this flight.
    let b_orig = briefing.origin_icao.as_deref().map(norm).unwrap_or_default();
    if b_orig != norm(&origin) {
        return Ok(());
    }
    if let Some(d) = dest.as_deref().filter(|d| !d.is_empty()) {
        let b_dest = briefing
            .destination_icao
            .as_deref()
            .map(norm)
            .unwrap_or_default();
        if b_dest != norm(d) {
            return Ok(());
        }
    }
    if briefing.orig_metar.is_none() && briefing.dest_metar.is_none() {
        return Ok(());
    }
    sqlx::query(
        "UPDATE flight_log \
         SET metar_origin = COALESCE(metar_origin, ?2), \
             metar_dest   = COALESCE(metar_dest, ?3) \
         WHERE id = ?1",
    )
    .bind(flight_id)
    .bind(briefing.orig_metar.as_deref())
    .bind(briefing.dest_metar.as_deref())
    .execute(pool)
    .await?;
    tracing::info!(
        target: "scoring",
        "real METAR captured and persisted for flight {}",
        flight_id
    );
    Ok(())
}

pub async fn finalize_after_finish(
    pool: &sqlx::SqlitePool,
    app: &tauri::AppHandle,
    flight_id: i64,
) {
    use tauri::Emitter;

    let report = match score_flight(pool, flight_id).await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(
                target: "scoring",
                "finalize_after_finish: score_flight({}) failed: {:#}",
                flight_id, e
            );
            let _ = app.emit(
                "score:error",
                &serde_json::json!({ "flightId": flight_id, "error": e.to_string() }),
            );
            return;
        }
    };

    tracing::info!(
        target: "scoring",
        "flight {} scored: {}/{} ({:.0}%) grade={}",
        flight_id, report.total, report.max, report.percentage, report.grade
    );
    let _ = app.emit("score:done", &report);
    // (v3.31.0 #9) The A/B/C grade has just been persisted in flight_log.
    // We emit `flightlog://changed` so the FlightBook store
    // reloads the list and the grade appears INSTANTLY in the sidebar,
    // without having to switch screens and come back (reported bug).
    let _ = app.emit("flightlog://changed", ());

    // (v4.19.0) PER-FLIGHT log: an `ORIG-DEST-CALLSIGN.log` file in
    // <data>/logs/flights with the complete track (lights, flaps, gear,
    // speeds, phases) + the evaluation result — to
    // audit whether the Flight Evaluation does its job well. Best-effort:
    // it never blocks closing the flight.
    match crate::resolve_portable_data_dir() {
        Ok(data_dir) => {
            match crate::flight_report::write_flight_report(pool, flight_id, &report, &data_dir)
                .await
            {
                Ok(p) => tracing::info!(
                    target: "scoring",
                    "flight report escrito: {}",
                    p.display()
                ),
                Err(e) => tracing::warn!(
                    target: "scoring",
                    "flight report({}) failed: {:#}",
                    flight_id, e
                ),
            }
        }
        Err(e) => tracing::warn!(
            target: "scoring",
            "flight report: data dir no resuelto: {:#}", e
        ),
    }

    // Auto-upload to cloud (non-blocking — spawn detached). Takes the
    // reqwest::Client from the shared AppState (Manager::state).
    let pool_c = pool.clone();
    let app_c = app.clone();
    tokio::spawn(async move {
        use tauri::Manager;
        let state = app_c.state::<crate::AppState>();
        // (v4.16.1 #5b) Best-effort capture of the real METAR (SimBrief OFP)
        // BEFORE the upload, so that it is persisted and synced to the cloud.
        if let Err(e) = capture_metar_for_flight(&pool_c, &state.http, flight_id).await {
            tracing::debug!(
                target: "scoring",
                "capture_metar({}) skipped: {:#}", flight_id, e
            );
        }
        // (v7.4.2) Without a Drive session (never connected, disconnected or expired
        // session) there is nothing to upload: before, it was attempted anyway and EVERY
        // flight ended in an error toast. The expired session is reported
        // only once (on the attempt that detects it) and in Settings → Cloud.
        match crate::cloud_sync::get_config(&pool_c).await {
            Ok(cfg) if cfg.connected => {}
            _ => {
                tracing::debug!(
                    target: "scoring",
                    "auto-upload skipped: Google Drive not connected"
                );
                return;
            }
        }
        let _ = app_c.emit(
            "score:upload:started",
            &serde_json::json!({ "flightId": flight_id }),
        );
        match crate::cloud_sync::upload_all(&pool_c, &state.http, None).await {
            Ok(rep) => {
                tracing::info!(
                    target: "scoring",
                    "auto-upload after scoring OK: {:?}", rep
                );
                let _ = app_c.emit("score:upload:success", &rep);
            }
            Err(e) => {
                tracing::warn!(
                    target: "scoring",
                    "auto-upload after scoring failed: {:#}", e
                );
                let _ = app_c.emit(
                    "score:upload:error",
                    &serde_json::json!({
                        "flightId": flight_id,
                        "error": e.to_string()
                    }),
                );
            }
        }
    });
}

fn grade_for_percentage(p: f32) -> String {
    match p.round() as i32 {
        95..=100 => "A",
        85..=94 => "B",
        70..=84 => "C",
        50..=69 => "D",
        _ => "F",
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Recalculates with the current rubric a COPY of a real database and summarizes the
    /// result. Never the installed app's database:
    /// `SCORE_DB=<copy.db> cargo test --lib rescore_db_copy -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn rescore_db_copy() {
        let path = std::env::var("SCORE_DB").expect("SCORE_DB = path to a COPY of the database");
        let lower = path.to_lowercase();
        assert!(
            !lower.contains("program files") && !lower.contains("simfleet-pruebas"),
            "only on copies: {path}"
        );
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect(&format!("sqlite:{path}"))
            .await
            .unwrap();
        sqlx::query("DELETE FROM settings WHERE key = ?1")
            .bind(RUBRIC_VERSION_KEY)
            .execute(&pool)
            .await
            .unwrap();
        let n = rescore_all_if_needed(&pool).await.unwrap();
        println!("recalculated: {n}");
    }
}