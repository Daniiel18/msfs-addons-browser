//! Tauri commands for universal drag-and-drop (v2.1.0).
//!
//! They map directly to functions of `crate::drop_install`. The
//! session + tempdir lives in `AppState::drop_sessions` (Mutex).

use std::path::PathBuf;

use crate::community;
use crate::drop_install::{self, DropCommitReport, DropInspection, SavedExternal};
use crate::logger::CmdTimer;
use crate::{cmd_log, AppState};

#[tauri::command]
pub async fn drop_inspect(
    archive_path: String,
    password: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<DropInspection, String> {
    let _t = CmdTimer::start("drop_inspect");
    cmd_log!("drop_inspect", "archive={} pw={}", archive_path, password.is_some());
    let path = PathBuf::from(archive_path);
    let sessions: &drop_install::DropSessions = &state.drop_sessions;
    // `inspect` is sync (extracts to a tempdir); we run it inline.
    drop_install::inspect(&path, password.as_deref(), sessions).map_err(|e| e.to_string())
}

/// (v8.3) Saves an `external_content` / `external_rest` item (apps,
/// installers, navdata, whatever doesn't go to MSFS) to the folder the
/// user chose. Extracting/copying may take a while with large files → separate thread.
/// The session stays alive (the front cancels it or commits the rest afterwards).
#[tauri::command]
pub async fn drop_save_external(
    session_id: String,
    source_path: String,
    dest_folder: String,
    name: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<SavedExternal, String> {
    let _t = CmdTimer::start("drop_save_external");
    cmd_log!("drop_save_external", "session={} dest={}", session_id, dest_folder);
    let job = drop_install::external_job(&session_id, &source_path, &state.drop_sessions)
        .map_err(|e| e.to_string())?;
    tokio::task::spawn_blocking(move || {
        drop_install::save_external(&job, &PathBuf::from(dest_folder), name.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| {
        tracing::error!(target: "drop", "drop_save_external falló: {e:#}");
        e.to_string()
    })
}

#[tauri::command]
pub async fn drop_commit(
    app: tauri::AppHandle,
    session_id: String,
    selected_paths: Vec<String>,
    community_path: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<DropCommitReport, String> {
    let _t = CmdTimer::start("drop_commit");
    cmd_log!(
        "drop_commit",
        "session={} selected={}",
        session_id,
        selected_paths.len()
    );
    // (v6.2.60) We capture the original file's path BEFORE the commit (which
    // consumes the session). If it came from an embedded download, we use it below
    // to register the flightsim.to update tracking.
    let archive_path: Option<String> = state
        .drop_sessions
        .0
        .lock()
        .ok()
        .and_then(|m| m.get(&session_id).map(|s| s.archive_path.clone()));
    let community = match community_path {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(
            community::detect_community_folder()
                .map_err(|e| e.to_string())?
                .ok_or_else(|| crate::tr!("dropCmd.communityNotDetected"))?
                .path,
        ),
    };
    // (v6.1) Preferred MSFS version → state folder (work) where the iFly/PMDG
    // aircraft configs go. It is DIFFERENT per version (2020 `Packages`, 2024
    // `WASM\MSFS2020`) and is NOT the Community folder.
    let prefer_2024 = sqlx::query_scalar::<_, String>(
        "SELECT value FROM settings WHERE key = 'pref_sim_version'",
    )
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()
    .map(|v| v.contains("2024"))
    .unwrap_or(false);
    let report = drop_install::commit(
        &session_id,
        &selected_paths,
        &community,
        prefer_2024,
        &state.drop_sessions,
    )
    .map_err(|e| e.to_string())?;

    // (v6.1 #37) 2020/2024 cross-link also for drag&drop: if at least one
    // Community package was installed and the user has both sims, we offer to
    // link it to the other Community (same UX as the download).
    if !report.installed_packages.is_empty() {
        if let Some(offer) = crate::cross_link::build_offer_for_paths(&report.installed_packages) {
            use tauri::Emitter;
            let _ = app.emit("cross-link://offer", &offer);
        }
    }

    // (v6.2.60) flightsim.to update tracking: if this installation came from a
    // download of the embedded one associated with a file (file_id), we register
    // each installed folder with its current version/updatedAt (baseline).
    if let Some(ap) = archive_path {
        let file_id = state
            .livery_downloads
            .lock()
            .ok()
            .and_then(|mut m| m.remove(&ap));
        if let Some(file_id) = file_id {
            // `installed_packages` + `installed_livery_packages` carry full paths;
            // the tracking is indexed by folder NAME
            // (= `CommunityPackage.folderName`) to match the badge in Addons.
            // (v7.2.0) Liveries installed by SimFleet are their OWN Community
            // package (`pmdg-livery-*` / `ifly-livery-*`, doguer27 addon linker),
            // so they are tracked like any other package — with their
            // flightsim.to file_id (reliable, only embedded downloads).
            let folders: Vec<String> = report
                .installed_packages
                .iter()
                .chain(report.installed_livery_packages.iter())
                .filter_map(|p| {
                    std::path::Path::new(p)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .map(str::to_string)
                })
                .collect();
            if !folders.is_empty() {
                // In the background: does a GET to flightsim.to to read version/date;
                // it must not delay the install's response.
                let db = state.db.clone();
                let http = state.http.clone();
                tokio::spawn(async move {
                    crate::flightsim_track::record_tracked(&db, &http, &file_id, &folders).await;
                });
            }
        }
    }

    Ok(report)
}

#[tauri::command]
pub async fn drop_cancel(
    session_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    drop_install::cancel(&session_id, &state.drop_sessions);
    Ok(())
}

/// (v4.7.0) Deletes the ORIGINAL compressed file the user dragged
/// (.zip/.rar/.7z), after a successful installation and ONLY if the user
/// confirms in the modal. Deletes at any system path (Downloads,
/// etc.). For inspection/extraction we only READ the file and the handle
/// is already closed by this point; even so we retry a couple of times in
/// case an antivirus/indexer holds it with a transient I/O lock.
#[tauri::command]
pub async fn delete_dropped_archive(archive_path: String) -> Result<(), String> {
    let _t = CmdTimer::start("delete_dropped_archive");
    cmd_log!("delete_dropped_archive", "archive={}", archive_path);
    let path = PathBuf::from(&archive_path);
    if !path.exists() {
        return Ok(()); // it's gone — nothing to delete
    }
    let mut last_err: Option<std::io::Error> = None;
    for attempt in 0..4u64 {
        match std::fs::remove_file(&path) {
            Ok(()) => {
                tracing::info!(target: "drop", "archivo original borrado: {}", archive_path);
                remove_hoster_job_dir(&path);
                return Ok(());
            }
            Err(e) => {
                last_err = Some(e);
                tokio::time::sleep(std::time::Duration::from_millis(150 * (attempt + 1)))
                    .await;
            }
        }
    }
    let msg = crate::tr!(
        "dropCmd.deleteFailed",
        path = archive_path,
        e = last_err
            .map(|e| e.to_string())
            .unwrap_or_else(|| crate::tr!("dropCmd.unknown"))
    );
    tracing::warn!(target: "drop", "{}", msg);
    Err(msg)
}

/// (v8.3) If the file came from a hoster download (`…\simfleet-mirror-dl\
/// hoster-dl-<job>\file`), its folder is also deleted: it may hold the
/// other parts of a multi-volume RAR. Only that exact path shape — never
/// a user folder.
fn remove_hoster_job_dir(file: &std::path::Path) {
    let Some(dir) = file.parent() else { return };
    let is_job_dir = dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("hoster-dl-"));
    let in_mirror = dir
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == "simfleet-mirror-dl");
    if is_job_dir && in_mirror {
        match std::fs::remove_dir_all(dir) {
            Ok(()) => tracing::info!(target: "drop", "carpeta de la descarga borrada: {}", dir.display()),
            Err(e) => tracing::warn!(target: "drop", "no se pudo borrar {}: {e}", dir.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::remove_hoster_job_dir;

    #[test]
    fn only_the_hoster_job_folder_is_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let job = tmp.path().join("simfleet-mirror-dl").join("hoster-dl-abc");
        std::fs::create_dir_all(&job).unwrap();
        std::fs::write(job.join("simfleet-addon.part2.rar"), b"x").unwrap();
        remove_hoster_job_dir(&job.join("simfleet-addon.part1.rar"));
        assert!(!job.exists(), "carpeta del job (con las otras partes) borrada");

        // A user folder with the same file name: untouched.
        let user = tmp.path().join("Downloads").join("hoster-dl-abc");
        std::fs::create_dir_all(&user).unwrap();
        remove_hoster_job_dir(&user.join("addon.zip"));
        assert!(user.exists());
    }
}
