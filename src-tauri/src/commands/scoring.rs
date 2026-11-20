//! Tauri commands for the scoring system (Epic E Phase H).
//!
//! - `score_flight` — recomputes and persists the flight's score.
//! - `score_get_report` — returns the persisted score WITHOUT recomputing
//!   (fast to open the ChecklistWidget). If it was never computed,
//!   it runs `score_flight`.
//! - `list_airlines` — list of unique airlines with completed flights,
//!   to feed the AirlineTagFilter chips.
//! - `airline_kpis` — aggregates (pax, cargo, fuel, distance, etc.) for
//!   a selected airline.

use serde::Serialize;

use crate::scoring::{self, ScoreReport};
use crate::AppState;

#[tauri::command]
pub async fn score_get_report(
    flight_id: i64,
    state: tauri::State<'_, AppState>,
) -> Result<ScoreReport, String> {
    match scoring::load_persisted_report(&state.db, flight_id)
        .await
        .map_err(|e| e.to_string())?
    {
        // (21/10) If the Tech Log rules were left without a record (TechLog
        // saves it when the flight ends, sometimes after the score), it is
        // recalculated: if it now exists, they come in; if not, everything stays the same.
        Some(rep) if scoring::techlog_record_pending(&rep) && ended_recently(&state.db, flight_id).await => {
            scoring::score_flight(&state.db, flight_id)
                .await
                .map_err(|e| e.to_string())
        }
        Some(rep) => Ok(rep),
        None => scoring::score_flight(&state.db, flight_id)
            .await
            .map_err(|e| e.to_string()),
    }
}

/// (21/10) Did the flight end in the last 48 h? (only then is it worth
/// looking again for its Tech Log record).
async fn ended_recently(pool: &sqlx::SqlitePool, flight_id: i64) -> bool {
    let ended: Option<String> = sqlx::query_scalar("SELECT ended_at FROM flight_log WHERE id = ?1")
        .bind(flight_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();
    ended
        .and_then(|e| chrono::DateTime::parse_from_rfc3339(&e).ok())
        .is_some_and(|e| chrono::Utc::now().signed_duration_since(e) < chrono::Duration::hours(48))
}

/// An airline identified in the user's flight history.
/// The UI shows one chip for each entry of this Vec.
///
/// Grouping: FIRST by `airline_icao` (more robust, 3-letter code).
/// For flights where `airline_icao` is NULL but there is `aircraft_airline`,
/// we add a chip per `aircraft_airline` (with `icao=None`). The
/// user decided (Q7=a with fallback b) that it is an acceptable mix.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AirlineTag {
    /// ICAO code (3 letters) — preferred. If it came via the aircraft_airline
    /// fallback, it stays `None`.
    pub icao: Option<String>,
    /// Readable name — `aircraft_airline` for VAS flights, or
    /// extracted from the livery when there is nothing else.
    pub name: String,
    /// Number of completed flights of this airline.
    pub flight_count: i64,
}

#[tauri::command]
pub async fn list_airlines(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<AirlineTag>, String> {
    let pool = &state.db;
    // First: grouping by airline_icao (canonical).
    let by_icao: Vec<(String, Option<String>, i64)> = sqlx::query_as(
        r#"
        SELECT airline_icao,
               MAX(aircraft_airline) AS sample_name,
               COUNT(*) AS cnt
        FROM flight_log
        WHERE status = 'completed'
          AND airline_icao IS NOT NULL
        GROUP BY airline_icao
        ORDER BY cnt DESC
        "#,
    )
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;

    let icao_set: std::collections::HashSet<String> =
        by_icao.iter().map(|(i, _, _)| i.clone()).collect();

    // Second: fallback by aircraft_airline when airline_icao is NULL.
    let by_name: Vec<(String, i64)> = sqlx::query_as(
        r#"
        SELECT aircraft_airline,
               COUNT(*) AS cnt
        FROM flight_log
        WHERE status = 'completed'
          AND airline_icao IS NULL
          AND aircraft_airline IS NOT NULL
          AND TRIM(aircraft_airline) <> ''
        GROUP BY aircraft_airline
        ORDER BY cnt DESC
        "#,
    )
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;

    let mut tags: Vec<AirlineTag> = Vec::with_capacity(by_icao.len() + by_name.len());
    for (icao, name, cnt) in by_icao {
        tags.push(AirlineTag {
            icao: Some(icao.clone()),
            name: name.unwrap_or(icao),
            flight_count: cnt,
        });
    }
    for (name, cnt) in by_name {
        // If by chance another row already has this name as ICAO
        // (unlikely but defensive), skip.
        if icao_set.contains(&name) {
            continue;
        }
        tags.push(AirlineTag {
            icao: None,
            name,
            flight_count: cnt,
        });
    }
    Ok(tags)
}

/// Consolidated aggregates for an airline (Epic D — dynamic KPIs).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AirlineKpis {
    pub airline_icao: Option<String>,
    pub airline_name: Option<String>,
    pub flight_count: i64,
    pub total_passengers: i64,
    pub total_cargo_kg: i64,
    pub total_fuel_kg: i64,
    pub total_distance_nm: f64,
    pub total_block_seconds: i64,
    /// Average landing FPM among flights that captured it.
    pub avg_landing_fpm: Option<i64>,
}

