use crate::airports::{self, AddonOnMap, AirportBrief};
use crate::AppState;
use tauri::Manager;

/// (06/11) METAR del pin señalado. `None`: ese aeropuerto no publica METAR.
#[tauri::command]
pub async fn airport_metar(
    icao: String,
    state: tauri::State<'_, AppState>,
) -> Result<Option<crate::metar::AirportMetar>, String> {
    crate::metar::fetch(&state.http, &icao).await.map_err(|e| e.to_string())
}

/// (24/10) Tarjeta de aeropuerto del FlightBook (clic en el mapa).
/// (26/10) `flight_ids`: los vuelos de la aerolínea filtrada en el FlightBook
/// (el filtro se resuelve en el frontend, con la misma clave que la lista).
#[tauri::command]
pub async fn airport_card(
    icao: String,
    flight_ids: Option<Vec<i64>>,
    state: tauri::State<'_, AppState>,
) -> Result<crate::airport_card::AirportCard, String> {
    let only: Option<std::collections::HashSet<i64>> = flight_ids.map(|v| v.into_iter().collect());
    crate::airport_card::card(&state.db, &icao, only.as_ref())
        .await
        .map_err(|e| e.to_string())
}

/// Airport photo (Wikipedia, cached): the file's path, or `None` without a
/// photo. The cache lives in SimFleet's data folder, which is also the test
/// environment's own.
#[tauri::command]
pub async fn airport_photo(
    icao: String,
    name: Option<String>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Option<String>, String> {
    let base = state.data_dir.clone();
    forget_os_photo_cache(&app, &base);
    // (26/10) v2: filtered photos (no logos, maps or charts). The old cache
    // could hold some of those; it is deleted once.
    let old = base.join("airport-photos");
    if old.is_dir() {
        let _ = std::fs::remove_dir_all(&old);
    }
    let dir = base.join("airport-photos-v2");
    // The ICAO alone often lands on a disambiguation page ("KJFK"): without a
    // name (the map's preload) the airports database gives one.
    let name = match name.filter(|n| !n.trim().is_empty()) {
        Some(n) => Some(n),
        None => airports::lookup_airports(&state.db, std::slice::from_ref(&icao))
            .await
            .ok()
            .and_then(|v| v.into_iter().next())
            .map(|a| a.name),
    };
    let photo = crate::airport_card::photo(&state.http, &dir, &icao, name.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    // The webview may only read files it was granted.
    if let Some(path) = &photo {
        let _ = app.asset_protocol_scope().allow_file(path);
    }
    Ok(photo.map(|p| p.to_string_lossy().into_owned()))
}

/// Before 9.2 the photo cache lived in the OS app-data folder, outside the
/// portable data folder: that copy is dropped once per run. The test
/// environment shares that OS folder with the installed app and leaves it.
fn forget_os_photo_cache(app: &tauri::AppHandle, base: &std::path::Path) {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        if crate::test_env::is_active() {
            return;
        }
        let Ok(os) = app.path().app_local_data_dir() else { return };
        let old: Vec<_> = ["airport-photos", "airport-photos-v2"]
            .iter()
            .map(|name| (os.join(name), base.join(name)))
            .filter(|(old, new)| old != new && old.is_dir())
            .map(|(old, _)| old)
            .collect();
        if !old.is_empty() {
            std::thread::spawn(move || {
                for dir in old {
                    let _ = std::fs::remove_dir_all(dir);
                }
            });
        }
    });
}

/// (26/10) Pistas y helipuertos del aeropuerto (OurAirports). Si el listado
/// aún no se bajó (primer arranque), se baja ahora.
#[tauri::command]
pub async fn airport_runways(
    icao: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<crate::runways::Runway>, String> {
    if let Err(e) = crate::runways::ensure_dataset(&state.db, &state.http).await {
        tracing::warn!("runways: {e:#}");
    }
    crate::runways::of_airport(&state.db, &icao)
        .await
        .map_err(|e| e.to_string())
}

/// (v4.11.0) Resuelve nombre/ciudad/país de uno o varios ICAO. Lo usa el
/// FlightBook para mostrar el aeropuerto bajo el código de origen/destino.
#[tauri::command]
pub async fn lookup_airports(
    icaos: Vec<String>,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<AirportBrief>, String> {
    airports::lookup_airports(&state.db, &icaos)
        .await
        .map_err(|e| e.to_string())
}

/// Devuelve los addons del catálogo local que tienen ICAO con coords
/// resolvibles. Es lo que pinta el mapa.
///
/// Si la tabla `airports` está vacía (primer arranque, descarga aún
/// en curso) este comando devuelve `[]` — la UI muestra "cargando
/// dataset" hasta que el background fetch termine.
#[tauri::command]
pub async fn list_addons_on_map(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<AddonOnMap>, String> {
    airports::list_addons_on_map(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// Fuerza una recarga del dataset de aeropuertos. Pensado para botón
/// «refrescar mapa» en la UI o para tests; en el flujo normal el
/// dataset se sincroniza solo al arrancar (con TTL de 30 días).
#[tauri::command]
pub async fn refresh_airports_dataset(
    state: tauri::State<'_, AppState>,
) -> Result<usize, String> {
    airports::ensure_dataset(&state.db, &state.http)
        .await
        .map_err(|e| e.to_string())?;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM airports")
        .fetch_one(&state.db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(count as usize)
}
