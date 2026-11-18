//! (v6 #2b) Comandos Tauri para la grabación de "Best Landings"
//! (motor: windows-record).

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::Manager;

use crate::landing_recorder::{self, EngineStatus, LandingClip, RecordingConfig};
use crate::{cmd_log, AppState};

fn app_data_dir(app: &tauri::AppHandle) -> PathBuf {
    app.path()
        .app_data_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
}

/// (8.4.0) Datos de SimFleet — los mismos que usa el grabador automático
/// (`lib.rs`): ahí vive el índice de clips. Antes de leerlo se le pasan los
/// manifiestos viejos que hubiera junto a los vídeos.
fn clips_index(app: &tauri::AppHandle, cfg: &RecordingConfig) -> PathBuf {
    let data = crate::resolve_portable_data_dir().unwrap_or_else(|_| app_data_dir(app));
    landing_recorder::migrate_legacy_manifests(&data, &landing_recorder::clip_dirs(&cfg.output_path));
    data
}

/// Config actual de grabación (con defaults heredados de LandingToast).
#[tauri::command]
pub async fn recording_config(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<RecordingConfig, String> {
    Ok(landing_recorder::load_config(&state.db, &app_data_dir(&app)).await)
}

/// Estado del motor de grabación (windows-record, integrado — sin descargas).
#[tauri::command]
pub async fn recording_engine_status() -> Result<EngineStatus, String> {
    Ok(landing_recorder::engine_status())
}

/// (v6 #2b) Emite un evento OSD de PRUEBA (sin volar) para validar el overlay.
#[tauri::command]
pub async fn osd_test(app: tauri::AppHandle) -> Result<(), String> {
    use tauri::Emitter;
    let payload = serde_json::json!({
        "fpm": -142,
        "grade": "butter",
        "gForce": 1.18,
        "pitch": 4.2,
        "roll": -1.5,
        "windDir": 250.0,
        "windKt": 8.0,
        "headingDeg": 270.0,
        "test": true,
    });
    app.emit("landing://osd", payload).map_err(|e| e.to_string())?;
    cmd_log!("osd_test", "OSD de prueba emitido");
    Ok(())
}

/// (v6 #2b) Log desde la ventana OSD (diagnóstico — confirma qué hace su JS).
#[tauri::command]
pub fn osd_debug(msg: String) {
    tracing::info!(target: "rec", "[osd-js] {msg}");
}

/// (v6.2.5) Muestra el OSD y lo FUERZA al tope absoluto del z-order sin robar
/// el foco. `setAlwaysOnTop`/`show()` de Tauri no bastaban: si el sim ya estaba
/// arriba (foco / borderless que se auto-pone topmost), el OSD quedaba detrás y
/// "no salía". `SetWindowPos(HWND_TOPMOST, SWP_NOACTIVATE)` reinserta el OSD por
/// encima del sim manteniendo el foco en el sim. El frontend lo llama en cada
/// touchdown (y un par de veces con retardo para ganar la carrera de z-order).
#[cfg(target_os = "windows")]
#[tauri::command]
pub fn osd_show_topmost(app: tauri::AppHandle) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_SHOWWINDOW,
    };
    let win = app
        .get_webview_window("osd")
        .ok_or_else(|| crate::tr!("recording.osdWindowNotFound"))?;
    win.show().map_err(|e| e.to_string())?;
    // Reconstruimos el HWND con la versión de `windows` que linkeamos (robusto
    // ante diferencias de versión con el HWND que devuelve Tauri).
    let raw = win.hwnd().map_err(|e| e.to_string())?;
    let hwnd = HWND(raw.0 as *mut core::ffi::c_void);
    // SAFETY: API Win32; el HWND es válido (ventana viva) y corre en UI thread.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
#[tauri::command]
pub fn osd_show_topmost(app: tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;
    if let Some(win) = app.get_webview_window("osd") {
        win.show().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Graba un clip de PRUEBA de `duration_s` s. Targetea la ventana de la propia
/// app ("SimFleet") para verificar vídeo+audio SIN necesitar el sim abierto.
#[tauri::command]
pub async fn recording_test_clip(
    duration_s: i64,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<LandingClip, String> {
    cmd_log!("recording_test_clip", "dur={duration_s}");
    let data = app_data_dir(&app);
    let cfg = landing_recorder::load_config(&state.db, &data).await;

    // (v6 #2b fix) Serializa: si el auto-disparo ya está grabando (replay buffer
    // armado en aproximación), una 2ª captura del mismo monitor se desconecta.
    if !landing_recorder::try_acquire_recording() {
        return Err(crate::tr!("recording.landingInProgress"));
    }

    // (v8.3.2) Misma carpeta que el auto-disparo (la configurada o la de
    // respaldo en Vídeos), así la prueba refleja lo que pasará al aterrizar.
    let (output_dir, _notice) = landing_recorder::resolve_output_dir(&cfg.output_path, &data)
        .inspect_err(|_| landing_recorder::release_recording())?;
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let file = output_dir.join(format!("simfleet_test_{millis}.mp4"));

    let dur = duration_s.clamp(3, 30);
    // (v6 #2b fix) SIN micrófono: windows-record 0.1.0 crashea el proceso al
    // mezclar audio del sistema + un micrófono virtual (p.ej. SteelSeries
    // Sonar). Solo necesitamos el audio del sistema (sonido del sim).
    let (w, h) = landing_recorder::target_monitor_size(&app, true);
    let fps = cfg.fps.clamp(24, 120) as u32;
    let file_c = file.clone();
    let rec_result = tokio::task::spawn_blocking(move || {
        landing_recorder::record_window_clip(
            landing_recorder::SELF_WINDOW,
            &file_c,
            dur,
            false,
            w,
            h,
            fps,
        )
    })
    .await;
    // Liberamos la reserva pase lo que pase con la grabación.
    landing_recorder::release_recording();
    rec_result
        .map_err(|e| crate::tr!("recording.taskFailed", e = e))?
        .map_err(|e| e.to_string())?;

    let recorded_at: (String,) = sqlx::query_as("SELECT datetime('now')")
        .fetch_one(&state.db)
        .await
        .map_err(|e| e.to_string())?;

    let clip = LandingClip {
        id: uuid::Uuid::new_v4().to_string(),
        path: file.to_string_lossy().into_owned(),
        recorded_at: recorded_at.0,
        fpm: None,
        grade: None,
        airport_icao: None,
        airport_name: None,
        model: None,
        registration: None,
        favorite: false,
        duration_s: dur,
        is_test: true,
        flight_id: None,
    };
    landing_recorder::add_clip(&clips_index(&app, &cfg), clip.clone(), cfg.max_clips)
        .map_err(|e| e.to_string())?;
    let _ = app.asset_protocol_scope().allow_file(std::path::Path::new(&clip.path));
    Ok(clip)
}

/// Lista los clips guardados (los que aún existen en disco).
#[tauri::command]
pub async fn list_landing_clips(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<LandingClip>, String> {
    let cfg = landing_recorder::load_config(&state.db, &app_data_dir(&app)).await;
    let mut clips = landing_recorder::load_clips(&clips_index(&app, &cfg));
    let scope = app.asset_protocol_scope();
    for c in &clips {
        let _ = scope.allow_file(std::path::Path::new(&c.path));
    }
    clips.sort_by(|a, b| match (b.fpm, a.fpm) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (None, None) => b.recorded_at.cmp(&a.recorded_at),
    });
    Ok(clips)
}

#[tauri::command]
pub async fn set_landing_favorite(
    id: String,
    favorite: bool,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let cfg = landing_recorder::load_config(&state.db, &app_data_dir(&app)).await;
    landing_recorder::set_favorite(&clips_index(&app, &cfg), &id, favorite).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_landing_clip(
    id: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let cfg = landing_recorder::load_config(&state.db, &app_data_dir(&app)).await;
    let data = clips_index(&app, &cfg);
    #[cfg(windows)]
    crate::clip_thumb::forget(&data.join(THUMBS_DIR), &id);
    landing_recorder::delete_clip(&data, &id).map_err(|e| e.to_string())
}

/// Carpeta de las miniaturas de los clips, dentro de los datos de SimFleet.
const THUMBS_DIR: &str = "clip-thumbs";

/// (16/11) Miniatura de un clip (la imagen que da Windows) como `data:` URL.
/// `None` si el clip ya no existe o Windows no da una imagen.
#[tauri::command]
pub async fn landing_clip_thumbnail(
    id: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Option<String>, String> {
    let cfg = landing_recorder::load_config(&state.db, &app_data_dir(&app)).await;
    let data = clips_index(&app, &cfg);
    let Some(clip) = landing_recorder::load_clips(&data).into_iter().find(|c| c.id == id) else {
        return Ok(None);
    };
    #[cfg(windows)]
    {
        let dir = data.join(THUMBS_DIR);
        let made = tokio::task::spawn_blocking(move || crate::clip_thumb::data_url(&dir, &clip.id, std::path::Path::new(&clip.path)))
            .await
            .map_err(|e| e.to_string())?;
        match made {
            Ok(url) => Ok(Some(url)),
            Err(e) => {
                tracing::warn!(target: "recorder", "sin miniatura: {e:#}");
                Ok(None)
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = clip;
        Ok(None)
    }
}
