//! (v6 #2b) Comandos Tauri para la grabación de "Best Landings"
//! (motor: windows-record).

use std::path::{Path, PathBuf};

use tauri::Manager;

use crate::landing_recorder::{self, EngineStatus, LandingClip, RecordingConfig};
use crate::{cmd_log, AppState};

/// SimFleet's data folder (`AppState.data_dir`, the one the automatic
/// recorder uses): the clip index lives there. Old manifests found next to
/// the videos move into it first.
fn clips_index(data: &Path, cfg: &RecordingConfig) -> PathBuf {
    landing_recorder::migrate_legacy_manifests(data, &landing_recorder::clip_dirs(&cfg.output_path));
    data.to_path_buf()
}

/// Config actual de grabación (con defaults heredados de LandingToast).
#[tauri::command]
pub async fn recording_config(
    state: tauri::State<'_, AppState>,
) -> Result<RecordingConfig, String> {
    Ok(landing_recorder::load_config(&state.db, &state.data_dir).await)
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

/// Lista los clips guardados (los que aún existen en disco).
#[tauri::command]
pub async fn list_landing_clips(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<LandingClip>, String> {
    let cfg = landing_recorder::load_config(&state.db, &state.data_dir).await;
    let mut clips = landing_recorder::load_clips(&clips_index(&state.data_dir, &cfg));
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
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let cfg = landing_recorder::load_config(&state.db, &state.data_dir).await;
    landing_recorder::set_favorite(&clips_index(&state.data_dir, &cfg), &id, favorite).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_landing_clip(
    id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let cfg = landing_recorder::load_config(&state.db, &state.data_dir).await;
    let data = clips_index(&state.data_dir, &cfg);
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
    state: tauri::State<'_, AppState>,
) -> Result<Option<String>, String> {
    let cfg = landing_recorder::load_config(&state.db, &state.data_dir).await;
    let data = clips_index(&state.data_dir, &cfg);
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
