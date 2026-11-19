use crate::simbrief::{self, RouteFix, SimBriefBriefing, SimBriefFlight, SimBriefRefreshResult};
use crate::AppState;

/// (v4.12.0) Devuelve la ruta planificada (navlog) PEGADA a un vuelo.
/// Lee `flight_log.route_fixes`; si está vacío pero el vuelo está enlazado
/// a un OFP que sigue en `simbrief_flights`, lo resuelve por el link.
#[tauri::command]
pub async fn flight_route_fixes(
    flight_id: i64,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<RouteFix>, String> {
    // (v4.17.0) Cadena de fallbacks para que la ruta SIEMPRE se dibuje si
    // existe un plan compatible (el mapa de Weather la traza encima de las
    // capas meteo):
    //   1. route_fixes pegado al vuelo (NULLIF '[]' para no cortar la
    //      cadena con un JSON vacío).
    //   2. route_fixes del OFP linkeado (simbrief_ofp_id).
    //   3. OFP MÁS RECIENTE del caché cuyo origen+destino coinciden con el
    //      vuelo — cubre los vuelos sin link (cuenta SimBrief compartida)
    //      sin inventar nada: el plan es del mismo par de aeropuertos.
    let json: Option<String> = sqlx::query_scalar(
        r#"
        SELECT COALESCE(
            NULLIF(fl.route_fixes, '[]'),
            NULLIF((SELECT sf.route_fixes FROM simbrief_flights sf
                    WHERE sf.ofp_id = fl.simbrief_ofp_id), '[]'),
            (SELECT sf2.route_fixes FROM simbrief_flights sf2
             WHERE UPPER(sf2.origin_icao) = UPPER(COALESCE(fl.origin_icao, ''))
               AND UPPER(sf2.destination_icao) = UPPER(COALESCE(fl.destination_icao, ''))
               AND sf2.route_fixes IS NOT NULL
               AND sf2.route_fixes <> '[]'
             ORDER BY CAST(sf2.generated_at AS INTEGER) DESC
             LIMIT 1)
        )
        FROM flight_log fl
        WHERE fl.id = ?1
        "#,
    )
    .bind(flight_id)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| e.to_string())?
    .flatten();

    match json {
        Some(s) if !s.trim().is_empty() => {
            serde_json::from_str::<Vec<RouteFix>>(&s).map_err(|e| e.to_string())
        }
        _ => Ok(Vec::new()),
    }
}

#[tauri::command]
pub async fn get_simbrief_pilot_id(
    state: tauri::State<'_, AppState>,
) -> Result<Option<String>, String> {
    simbrief::get_pilot_id(&state.db).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_simbrief_pilot_id(
    pilot_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let trimmed = pilot_id.trim();
    if trimmed.is_empty() {
        return Err(crate::tr!("simbrief.pilotIdEmpty"));
    }
    simbrief::set_pilot_id(&state.db, trimmed)
        .await
        .map_err(|e| e.to_string())
}

/// Descarga el último OFP de SimBrief y lo persiste si es nuevo.
/// Si no hay `simbrief_pilot_id` configurado en settings, devuelve
/// error para que la UI pida al usuario que lo configure.
#[tauri::command]
pub async fn refresh_simbrief(
    state: tauri::State<'_, AppState>,
) -> Result<SimBriefRefreshResult, String> {
    let pilot_id = simbrief::get_pilot_id(&state.db)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| crate::tr!("simbrief.configurePilotIdRefresh"))?;
    simbrief::refresh_latest(&state.db, &state.http, &pilot_id)
        .await
        .map_err(|e| e.to_string())
}

/// (v3.32.0 #4/#6) Briefing on-demand del OFP más reciente: METAR/TAF de
/// origen/destino/alterno + NOTAMs. La UI lo pide al abrir Weather/NOTAMs
/// y sólo lo muestra si el OFP matchea origen+destino del vuelo. No
/// persiste nada (clima de la vida real al momento del OFP).
#[tauri::command]
pub async fn simbrief_briefing(
    state: tauri::State<'_, AppState>,
) -> Result<SimBriefBriefing, String> {
    let pilot_id = simbrief::get_pilot_id(&state.db)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| crate::tr!("simbrief.configurePilotIdBriefing"))?;
    simbrief::fetch_briefing(&state.http, &pilot_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_simbrief_flights(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<SimBriefFlight>, String> {
    let mut rows = simbrief::list_flights(&state.db)
        .await
        .map_err(|e| e.to_string())?;
    // (19/10) La UI (lista de OFP, Inicio, mapa, pre-vuelo) sólo ve MIS OFP:
    // misma regla de propiedad que el enlace + los marcados "No es mío".
    let owner = simbrief::ownership_filter(&state.db).await;
    rows.retain(|r| simbrief::ofp_is_mine(r, &owner));
    Ok(rows)
}

/// (19/10) Lista SIN filtrar (cuenta SimBrief compartida). Sólo para
/// localizar el plan del RIVAL en el panel de Crew VS; el resto de la UI usa
/// `list_simbrief_flights` (sólo mis OFP).
#[tauri::command]
pub async fn list_simbrief_flights_all(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<SimBriefFlight>, String> {
    simbrief::list_flights(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (19/10) Botón "No es mío": excluye el OFP para siempre (y lo desenlaza
/// del vuelo en curso si estaba enlazado).
#[tauri::command]
pub async fn simbrief_exclude_ofp(
    ofp_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    simbrief::exclude_ofp(&state.db, &ofp_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_simbrief_flight(
    ofp_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    simbrief::delete_flight(&state.db, &ofp_id)
        .await
        .map_err(|e| e.to_string())
}

