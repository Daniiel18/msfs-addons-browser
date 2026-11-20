use crate::simbrief::{self, SimBriefFlight, SimBriefRefreshResult};
use crate::AppState;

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

