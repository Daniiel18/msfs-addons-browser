//! Comandos Tauri para `flight_log`.
//!
//! Expuestos al frontend para listar el historial, leer la traza
//! de un vuelo, borrar entradas y poblar con datos demo para
//! validación de UI sin necesidad de MSFS corriendo.

use crate::flight_log::{
    self, FlightLogEntry, FlightTrackPoint, UpdateEntryInput,
};
use crate::vas_acars::{self, VasImportReport};
use crate::simconnect_watcher::FlightStatus;
use crate::AppState;
use serde::Deserialize;
use tauri::Manager;

#[tauri::command]
pub async fn list_flight_log(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<FlightLogEntry>, String> {
    flight_log::list_entries(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (v6 #2a) Analítica del Hangar — top aviones por matrícula, aeropuertos
/// más frecuentados, millas/tiempo acumulados y salud por desgaste (FPM).
#[tauri::command]
pub async fn hangar_analytics(
    state: tauri::State<'_, AppState>,
) -> Result<flight_log::HangarAnalytics, String> {
    flight_log::hangar_analytics(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (26/10) Ficha de un tipo de avión, una aerolínea o unos destinos de los
/// paneles del Hangar.
#[tauri::command]
pub async fn hangar_insight(
    filter: flight_log::InsightFilter,
    state: tauri::State<'_, AppState>,
) -> Result<flight_log::HangarInsight, String> {
    flight_log::hangar_insight(&state.db, &filter)
        .await
        .map_err(|e| e.to_string())
}

/// (v6 #2a) Perfil del piloto + nivel/XP (identidad por correo, XP por puntos).
#[tauri::command]
pub async fn pilot_profile(
    state: tauri::State<'_, AppState>,
) -> Result<flight_log::PilotProfile, String> {
    flight_log::pilot_profile(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (v4.23.0) Vuelos INTERRUMPIDOS (status='partial', sin revisar) — el
/// frontend muestra un modal por cada uno al abrir la app preguntando
/// si mantenerlo o eliminarlo.
#[tauri::command]
pub async fn list_incomplete_flights(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<FlightLogEntry>, String> {
    flight_log::list_unacked_partial(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (v4.23.0) "Mantener" un vuelo incompleto: pasa a completed (visible
/// en el FlightBook con su track parcial) y no vuelve a preguntar.
#[tauri::command]
pub async fn keep_partial_flight(
    id: i64,
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<(), String> {
    use tauri::Emitter;
    flight_log::keep_partial_flight(&state.db, id)
        .await
        .map_err(|e| e.to_string())?;
    let _ = app.emit("flightlog://changed", ());
    Ok(())
}

/// Devuelve la polyline real (lista de track points cada ~10s)
/// para el vuelo indicado. La UI lo invoca al clicar un vuelo en
/// la lista de FlightBook para mostrar la ruta real en el mapa
/// en lugar de la great-circle aproximada.
#[tauri::command]
pub async fn get_flight_track(
    flight_id: i64,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<FlightTrackPoint>, String> {
    flight_log::list_track_for_flight(&state.db, flight_id)
        .await
        .map_err(|e| e.to_string())
}

// (v6.2.18) `get_flight_weather` ELIMINADO: el botón/modal de Weather del
// FlightBook se quitó en v6.2.7 y el frontend nunca volvió a llamarlo. Con él
// se van `flight_log::WeatherSample`, `list_weather_for_flight` y el módulo
// `openmeteo` (reconstrucción del clima histórico), que quedaron muertos.

/// (v3.26.0 — P7.10) Analiza la traza del vuelo y devuelve el veredicto
/// de daños (LIMPIO / FORZADO / DAÑADO) según sobrevelocidad, pérdida,
/// presión de aceite y fuerza-G. "no_data" para vuelos viejos / VAS que
/// no capturaron estos simvars.
#[tauri::command]
pub async fn analyze_flight_damage(
    flight_id: i64,
    state: tauri::State<'_, AppState>,
) -> Result<crate::damage::DamageReport, String> {
    crate::damage::analyze(&state.db, flight_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_flight_log_entry(
    id: i64,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    flight_log::delete_entry(&state.db, id)
        .await
        .map_err(|e| e.to_string())?;
    // (v6.2.18) Notifica a las vistas (FlightBook, dashboard) — antes solo
    // force_close emitía el evento y el resto quedaba desactualizado.
    use tauri::Emitter;
    let _ = app.emit("flightlog://changed", ());
    Ok(())
}

/// Input para `update_flight_log_entry` desde el frontend. Cada
/// campo es opcional — `None` significa "no tocar". El frontend
/// envía sólo los campos que el usuario realmente editó.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateEntryDto {
    pub flight_time_s: Option<i64>,
    pub passengers: Option<i64>,
    pub cargo_kg: Option<i64>,
    pub fuel_used_kg: Option<i64>,
    pub departure_gate: Option<String>,
    pub arrival_gate: Option<String>,
    pub aircraft_registration: Option<String>,
    /// (v4.0.0 — P6.2) Origen y destino editables — el watcher a
    /// veces detecta mal el ICAO de spawn o el vuelo VAS importa
    /// con ICAOs anómalos. El usuario los corrige aquí.
    pub origin_icao: Option<String>,
    pub destination_icao: Option<String>,
    /// (19/10) Nº de vuelo y callsign editables (a veces se teclean mal en
    /// SimBrief). Cadena vacía = borrar.
    pub flight_number: Option<String>,
    pub callsign: Option<String>,
}

/// Edita campos manualmente — usado por el botón "Editar" del panel
/// de detalle del vuelo. Permite al usuario corregir lo que el
/// watcher detectó mal (gate equivocado, block time inflado por
/// pausa no detectada en versiones viejas, pasajeros sin GSX).
#[tauri::command]
pub async fn update_flight_log_entry(
    app: tauri::AppHandle,
    id: i64,
    input: UpdateEntryDto,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    use tauri::Emitter;
    let mapped = UpdateEntryInput {
        flight_time_s: input.flight_time_s,
        passengers: input.passengers,
        cargo_kg: input.cargo_kg,
        fuel_used_kg: input.fuel_used_kg,
        departure_gate: input.departure_gate,
        arrival_gate: input.arrival_gate,
        aircraft_registration: input.aircraft_registration,
        origin_icao: input.origin_icao,
        destination_icao: input.destination_icao,
        flight_number: input.flight_number,
        callsign: input.callsign,
    };
    flight_log::update_entry(&state.db, id, &mapped)
        .await
        .map_err(|e| e.to_string())?;
    if mapped.passengers.is_some()
        || mapped.cargo_kg.is_some()
        || mapped.fuel_used_kg.is_some()
        || mapped.origin_icao.is_some()
        || mapped.destination_icao.is_some()
        || mapped.callsign.is_some()
    {
        let pool = state.db.clone();
        tokio::spawn(async move {
            if let Err(e) = crate::airline_economy::recompute(&pool).await {
                tracing::warn!(target: "economy", "recompute tras editar vuelo: {e:#}");
            }
        });
    }
    let _ = app.emit("flightlog://changed", ());
    Ok(())
}

/// Devuelve el estado actual del watcher: ¿MSFS corriendo? ¿qué
/// vuelo cuadra como "activo"? El watcher emite eventos cuando
/// cambia, pero el frontend también necesita un getter para el
/// montaje inicial.
#[tauri::command]
pub async fn get_flight_status(app: tauri::AppHandle) -> Result<FlightStatus, String> {
    let state = app
        .try_state::<crate::simconnect_watcher::SharedState>()
        .ok_or_else(|| "watcher state no inicializado".to_string())?;
    let guard = state.lock().await;
    Ok(guard.status.clone())
}

// =============================================================================
// (v3.5.0 + F2) VAS-ACARS import — fallback when user has no MSFS logbook
// =============================================================================

/// Borra TODOS los vuelos de una fuente específica (`source` field).
/// Usado por el botón "Borrar todos los vuelos importados" en Settings
/// para limpiar imports erróneos en fase de prueba y error sin tocar
/// los SimConnect captures (source='simconnect').
///
/// Devuelve `(flights_deleted, tracks_deleted)` para feedback al UI.
/// Tracks se borran por CASCADE en el esquema — los contamos antes
/// para mostrar el total.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteBySourceReport {
    pub flights_deleted: u64,
    pub tracks_deleted: u64,
}

#[tauri::command]
pub async fn delete_flights_by_source(
    source: String,
    state: tauri::State<'_, AppState>,
) -> Result<DeleteBySourceReport, String> {
    tracing::warn!(
        target: "flight_log",
        "delete_flights_by_source invoked: source={}",
        source
    );
    let (flights, tracks) = flight_log::delete_by_source(&state.db, &source)
        .await
        .map_err(|e| {
            tracing::error!(target: "flight_log", "delete_by_source failed: {}", e);
            e.to_string()
        })?;
    tracing::info!(
        target: "flight_log",
        "deleted {} flights ({} tracks) from source={}",
        flights, tracks, source
    );
    Ok(DeleteBySourceReport {
        flights_deleted: flights,
        tracks_deleted: tracks,
    })
}

/// Importa todos los `.bin` de VAS-ACARS al `flight_log`. Deduplica por
/// `external_id` (UUID = filename), así que re-pulsar no genera dupes.
///
/// V1 limitations:
///   · Solo extraemos **origen** (resuelto via nearest-airport sobre
///     la posición de spawn). El destino queda NULL — los ICAOs no
///     viven en el `.bin` (ver doc del módulo `vas_acars`).
///   · El aircraft se reconoce por patrones en el `aircraft.CFG` path
///     (Fenix, PMDG, iniBuilds, FBW, Aerosoft, Headwind). Si no hay
///     match, fallback al livery name.
#[tauri::command]
pub async fn vas_acars_import(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<VasImportReport, String> {
    use tauri::Emitter;
    tracing::info!(target: "vas_acars", "import invoked");
    let report = vas_acars::import_all(&state.db, Some(&app))
        .await
        .map_err(|e| {
            tracing::error!(target: "vas_acars", "import failed: {}", e);
            e.to_string()
        })?;

    // (v3.6.5 fix L1) Emit `flightlog://changed` para que el store del
    // frontend refresque entries Y airlines. Sin esto, los chips de
    // aerolínea no aparecían tras re-importar (el usuario lo reportó:
    // "cuando vuelvo a importar no me vuelven a aparecer los tags").
    // El watcher de SimConnect emite este evento al finish_flight, pero
    // el path de import VAS lo omitía — la suscripción universal en
    // useFlightLogStore.bootstrap llama tanto reload() como
    // reloadAirlines() al recibirlo.
    let _ = app.emit("flightlog://changed", ());

    // (v3.6.1 fix I5) Auto-upload al cloud después del batch — si el
    // usuario está conectado a Google Drive. Esto es lo que pidió:
    // "el score se sincroniza en la nube automáticamente". Lo hacemos
    // UNA vez al final del batch (no por vuelo) para no spam-eat la
    // API. Errores se loguean + emiten como evento `score:upload:error`
    // pero NO abortan el import (los datos ya están persistidos local).
    if report.imported_count > 0 || report.updated_count > 0 {
        let pool_c = state.db.clone();
        let http_c = state.http.clone();
        let app_c = app.clone();
        tokio::spawn(async move {
            let _ = app_c.emit(
                "score:upload:started",
                &serde_json::json!({ "source": "vas-acars-batch" }),
            );
            match crate::cloud_sync::upload_all(&pool_c, &http_c, None).await {
                Ok(rep) => {
                    tracing::info!(
                        target: "vas_acars",
                        "auto-upload after VAS import OK: {:?}", rep
                    );
                    let _ = app_c.emit("score:upload:success", &rep);
                }
                Err(e) => {
                    tracing::warn!(
                        target: "vas_acars",
                        "auto-upload after VAS import failed (probably not connected to cloud — ignoring): {:#}",
                        e
                    );
                    // No emitimos error si el usuario no está conectado
                    // — sería ruido. Sólo si está conectado y el upload falló.
                }
            }
        });
    }

    Ok(report)
}

/// (v7) Progreso de todos los logros, calculado del historial de vuelos.
#[tauri::command]
pub async fn list_achievements(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<crate::achievements::AchievementProgress>, String> {
    crate::achievements::compute_achievements(&state.db)
        .await
        .map_err(|e| e.to_string())
}
