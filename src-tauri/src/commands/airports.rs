use crate::airports::{self, AirportBrief};
use crate::AppState;
use tauri::Manager;

/// (06/11) METAR of the pointed pin. `None`: that airport does not publish METAR.
#[tauri::command]
pub async fn airport_metar(
    icao: String,
    state: tauri::State<'_, AppState>,
) -> Result<Option<crate::metar::AirportMetar>, String> {
    crate::metar::fetch(&state.http, &icao).await.map_err(|e| e.to_string())
}

/// (24/10) FlightBook airport card (click on the map).
/// (26/10) `flight_ids`: the flights of the airline filtered in the FlightBook
/// (the filter is resolved in the frontend, with the same key as the list).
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

/// (26/10) Runways and heliports of the airport (OurAirports). If the list
/// has not been downloaded yet (first startup), it is downloaded now.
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

/// (v4.11.0) Resolves name/city/country of one or several ICAOs. Used by the
/// FlightBook to show the airport under the origin/destination code.
#[tauri::command]
pub async fn lookup_airports(
    icaos: Vec<String>,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<AirportBrief>, String> {
    airports::lookup_airports(&state.db, &icaos)
        .await
        .map_err(|e| e.to_string())
}

