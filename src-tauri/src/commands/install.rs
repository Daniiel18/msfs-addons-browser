use std::path::PathBuf;

use crate::community::{self, CommunityInfo};
use crate::db::repo;
use crate::install::{self, InstallResult};
use crate::logger::CmdTimer;
use crate::{cmd_log, AppState};

#[tauri::command]
pub async fn community_folder() -> Result<Option<CommunityInfo>, String> {
    // Pure sync I/O — safe to call from async without spawn_blocking
    // because it's a handful of file-existence checks + a regex.
    community::detect_community_folder().map_err(|e| e.to_string())
}

/// Extract an archive and install the contained MSFS packages into the
/// Community folder. `community_path` is optional — if omitted, we use
/// [`community::detect_community_folder`].
///
/// Runs on a blocking thread since [`zip::ZipArchive`] and
/// [`std::fs`] are synchronous.
///
/// After a successful installation, it registers each package in
/// `installed_addons` so that it appears in the «Installed» tab
/// even if it does not come from a torrent (manual installation from a
/// local file chosen by the user).
#[tauri::command]
pub async fn install_archive(
    archive_path: String,
    community_path: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<InstallResult, String> {
    cmd_log!(
        "install_archive",
        "archive={} community_path={:?}",
        archive_path,
        community_path
    );
    let _t = CmdTimer::start("install_archive");
    let community = match community_path {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(
            community::detect_community_folder()
                .map_err(|e| {
                    tracing::error!(target: "install", "detect_community_folder error: {e:#}");
                    e.to_string()
                })?
                .ok_or_else(|| {
                    tracing::error!(target: "install", "Community folder no detectada");
                    crate::tr!("installCmd.communityNotDetected")
                })?
                .path,
        ),
    };
    tracing::info!(target: "install", "destino Community: {}", community.display());

    let archive = PathBuf::from(&archive_path);
    let archive_for_task = archive.clone();
    let community_for_task = community.clone();

    let result = tokio::task::spawn_blocking(move || {
        install::install_archive(&archive_for_task, &community_for_task)
    })
    .await
    .map_err(|e| {
        tracing::error!(target: "install", "tarea de instalación panic: {e}");
        crate::tr!("installCmd.taskFailed", e = e)
    })?
    .map_err(|e| {
        tracing::error!(target: "install", "install_archive error: {e:#}");
        e.to_string()
    })?;
    tracing::info!(
        target: "install",
        "install_archive: {} paquetes, {} bytes, installer={}",
        result.packages.len(),
        result.total_bytes,
        result.installer_payload.is_some()
    );

    // "Human" title derived from the file name when it is a manual
    // installation: the user will see this in the installed list,
    // so `bravoairspace-mdsd.rar` is preferable to the absolute
    // path.
    let archive_title = archive
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| archive_path.clone());

    for pkg in &result.packages {
        let rec = repo::InstallRecord {
            id: uuid::Uuid::new_v4().to_string(),
            // No `addon_id`: this package does not come from the catalog
            // — migration 002 made this field optional precisely for
            // this case.
            addon_id: None,
            source: None,
            title: archive_title.clone(),
            name: Some(pkg.name.clone()),
            developer: None,
            version: None,
            install_path: pkg.install_path.clone(),
            size_bytes: Some(pkg.size_bytes as i64),
        };
        if let Err(e) = repo::record_install(&state.db, &rec).await {
            tracing::warn!(
                "no se pudo registrar instalación manual en DB ({}): {e:#}",
                pkg.name
            );
        }
    }

    Ok(result)
}

/// Removes a row from the installation history. It deletes nothing from
/// disk — the user can clean up the package folder
/// separately if they really want to uninstall it.
#[tauri::command]
pub async fn forget_install(
    id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    repo::forget_install(&state.db, &id)
        .await
        .map_err(|e| e.to_string())
}
