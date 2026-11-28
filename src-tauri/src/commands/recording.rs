//! (v6 #2b) Tauri commands for "Best Landings" recording
//! (engine: windows-record).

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

/// Current recording config (with defaults inherited from LandingToast).
#[tauri::command]
pub async fn recording_config(
    state: tauri::State<'_, AppState>,
) -> Result<RecordingConfig, String> {
    Ok(landing_recorder::load_config(&state.db, &state.data_dir).await)
}

/// Recording engine state (windows-record, built in — no downloads).
#[tauri::command]
pub async fn recording_engine_status() -> Result<EngineStatus, String> {
    Ok(landing_recorder::engine_status())
}

/// (v6 #2b) Emits a TEST OSD event (without flying) to validate the overlay.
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
    cmd_log!("osd_test", "test OSD emitted");
    Ok(())
}

/// (v6 #2b) Log from the OSD window (diagnostics — confirms what its JS does).
#[tauri::command]
pub fn osd_debug(msg: String) {
    tracing::info!(target: "rec", "[osd-js] {msg}");
}

/// (v6.2.5) Shows the OSD and FORCES it to the absolute top of the z-order without stealing
/// focus. Tauri's `setAlwaysOnTop`/`show()` were not enough: if the sim was already
/// on top (focus / borderless that auto-sets itself topmost), the OSD ended up behind and
/// "did not show". `SetWindowPos(HWND_TOPMOST, SWP_NOACTIVATE)` reinserts the OSD
/// above the sim keeping the focus on the sim. The frontend calls it on every
/// touchdown (and a couple of times with a delay to win the z-order race).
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
    // We rebuild the HWND with the version of `windows` that we link (robust
    // against version differences with the HWND that Tauri returns).
    let raw = win.hwnd().map_err(|e| e.to_string())?;
    let hwnd = HWND(raw.0 as *mut core::ffi::c_void);
    // SAFETY: Win32 API; the HWND is valid (live window) and runs on the UI thread.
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

/// Clips older than the repair at save time may start with a partial audio
/// packet the webview can't play (`clip_repair`): each file is checked once
/// per session, off the async runtime.
async fn repair_once(clips: &[LandingClip], data_dir: &std::path::Path) {
    use std::collections::HashSet;
    use std::sync::Mutex;
    static CHECKED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let todo: Vec<String> = {
        let mut seen = CHECKED.lock().unwrap();
        let seen = seen.get_or_insert_with(HashSet::new);
        clips.iter().map(|c| c.path.clone()).filter(|p| seen.insert(p.clone())).collect()
    };
    if todo.is_empty() {
        return;
    }
    let backups = data_dir.join(landing_recorder::CLIP_REPAIR_DIR);
    let _ = tokio::task::spawn_blocking(move || {
        for path in todo {
            match crate::clip_repair::check_and_repair(std::path::Path::new(&path), &backups) {
                Ok(crate::clip_repair::Check::Repaired) => {
                    tracing::info!(target: "rec", "landing clip repaired (partial first audio packet): {path}")
                }
                Ok(crate::clip_repair::Check::NoVideo) => {
                    tracing::warn!(target: "rec", "landing clip has no video frames: {path}")
                }
                Ok(crate::clip_repair::Check::Fine) => {}
                Err(e) => tracing::warn!(target: "rec", "landing clip check failed ({path}): {e:#}"),
            }
        }
    })
    .await;
}

/// Lists the saved clips (those that still exist on disk).
#[tauri::command]
pub async fn list_landing_clips(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<LandingClip>, String> {
    let cfg = landing_recorder::load_config(&state.db, &state.data_dir).await;
    let mut clips = landing_recorder::load_clips(&clips_index(&state.data_dir, &cfg));
    repair_once(&clips, &state.data_dir).await;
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

/// Folder of the clip thumbnails, inside SimFleet's data.
const THUMBS_DIR: &str = "clip-thumbs";

/// (16/11) Thumbnail of a clip (the image Windows gives) as a `data:` URL.
/// `None` if the clip no longer exists or Windows gives no image.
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
                tracing::warn!(target: "recorder", "no thumbnail: {e:#}");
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
