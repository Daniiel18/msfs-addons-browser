//! Comandos Tauri para el sistema de scoring (Epic E Phase H).
//!
//! - `score_flight` — recomputa y persiste el score del vuelo.
//! - `score_get_report` — devuelve el score persistido SIN recomputar
//!   (rápido para abrir el ChecklistWidget). Si nunca se computó,
//!   ejecuta `score_flight`.
//! - `list_airlines` — lista de aerolíneas únicas con vuelos completados,
//!   para alimentar los chips del AirlineTagFilter.
//! - `airline_kpis` — agregados (pax, cargo, fuel, distance, etc.) para
//!   una aerolínea seleccionada.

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
        // (21/10) Si las reglas del Tech Log quedaron sin registro (TechLog lo
        // guarda al terminar el vuelo, a veces después del puntaje), se
        // recalcula: si ya existe, entran; si no, todo sigue igual.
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

/// (21/10) ¿El vuelo terminó en las últimas 48 h? (sólo entonces merece la
/// pena volver a buscar su registro del Tech Log).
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

/// Una aerolínea identificada en el historial de vuelos del usuario.
/// La UI muestra un chip por cada entrada de este Vec.
///
/// Agrupación: PRIMERO por `airline_icao` (más robusto, 3-letter code).
/// Para vuelos donde `airline_icao` es NULL pero hay `aircraft_airline`,
/// agregamos un chip por `aircraft_airline` (con `icao=None`). El
/// usuario decidió (Q7=a con fallback b) que es una mezcla aceptable.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AirlineTag {
    /// ICAO code (3 letras) — preferred. Si vino vía fallback de
    /// aircraft_airline, queda `None`.
    pub icao: Option<String>,
    /// Nombre legible — `aircraft_airline` para vuelos VAS, o
    /// extraído del livery cuando no hay otra cosa.
    pub name: String,
    /// Cantidad de vuelos completados de esta aerolínea.
    pub flight_count: i64,
}

#[tauri::command]
pub async fn list_airlines(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<AirlineTag>, String> {
    let pool = &state.db;
    // Primero: agrupación por airline_icao (canónica).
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

    // Segundo: fallback por aircraft_airline cuando airline_icao es NULL.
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
        // Si por casualidad otra fila ya tiene esta name como ICAO
        // (improbable pero defensivo), skip.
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

/// Agregados consolidados para una aerolínea (Epic D — KPIs dinámicos).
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
    /// Promedio de landing FPM entre vuelos que lo capturaron.
    pub avg_landing_fpm: Option<i64>,
}

