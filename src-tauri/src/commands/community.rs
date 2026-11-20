use std::path::PathBuf;

use crate::community::{self, CommunityInfo};
use crate::community_scanner::{self, ScanReport};
use crate::db::repo::{self, CommunityPackageRow};
use crate::logger::CmdTimer;
use crate::package_ops;
use crate::pmdg_liveries::{self, PmdgLivery};
use crate::updates::{self, AvailableUpdate, RefreshSummary};
use crate::{cmd_log, AppState};

/// (v5.3.4) MSFS versions installed on the system. The splash uses it
/// to ask for the version ONLY when both 2020 AND 2024 are installed.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledSims {
    pub has2020: bool,
    pub has2024: bool,
}

#[tauri::command]
pub async fn get_installed_sims() -> Result<InstalledSims, String> {
    let (has2020, has2024) = community::detect_installed_sims();
    Ok(InstalledSims { has2020, has2024 })
}

/// (v6.2.74) Community destinations per MSFS version + the active version, to
/// decide where to install an addon according to its 2020/2024 compatibility.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommunityTargets {
    pub current_is2024: bool,
    pub has2020: bool,
    pub has2024: bool,
    pub folder2020: Option<String>,
    pub folder2024: Option<String>,
}

/// (05/11) Airports that the simulator itself brings.
#[tauri::command]
pub async fn sim_airports(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<crate::sim_content::SimAirport>, String> {
    crate::sim_content::list(&state.db).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn community_targets() -> Result<CommunityTargets, String> {
    let (has2020, has2024) = community::detect_installed_sims();
    let current_is2024 = crate::sim::is_2024();
    let mut folder2020 = None;
    let mut folder2024 = None;
    if let Ok(folders) = community::detect_all_community_folders() {
        for f in folders {
            if !f.exists {
                continue;
            }
            if f.variant.contains("2024") {
                folder2024.get_or_insert(f.path);
            } else if f.variant.contains("2020") {
                folder2020.get_or_insert(f.path);
            }
        }
    }
    Ok(CommunityTargets {
        current_is2024,
        has2020,
        has2024,
        folder2020,
        folder2024,
    })
}

/// (04/11) Manuals, guides and notes of the installed addons.
#[tauri::command]
pub async fn addon_docs(state: tauri::State<'_, AppState>) -> Result<Vec<crate::addon_docs::AddonDoc>, String> {
    crate::addon_docs::all(&state.db).await.map_err(|e| e.to_string())
}

/// (07/11) Stage F: how a document looks inside SimFleet.
#[tauri::command]
pub async fn addon_doc_preview(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    path: String,
) -> Result<crate::addon_docs::DocPreview, String> {
    crate::addon_docs::preview(&app, &state.db, &path).await.map_err(|e| e.to_string())
}

/// (04/11) Stars of an addon (`None` removes them).
#[tauri::command]
pub async fn addon_set_rating(
    state: tauri::State<'_, AppState>,
    folder: String,
    stars: Option<i64>,
) -> Result<(), String> {
    repo::set_addon_rating(&state.db, &folder, stars).await.map_err(|e| e.to_string())
}

/// (v6.1) Lists the liveries of a pack (parses its aircraft.cfg). Used by the
/// liverypack modal in Addons and Link Map.
#[tauri::command]
pub async fn pack_liveries(
    install_path: String,
) -> Result<Vec<community_scanner::PackLivery>, String> {
    Ok(
        tokio::task::spawn_blocking(move || community_scanner::list_pack_liveries(&install_path))
            .await
            .map_err(|e| e.to_string())?,
    )
}

/// (v6 · v7.4.2) `true` if the app is the TEST ENVIRONMENT instance
/// (see `test_env`). The frontend shows a banner so it is not confused with the
/// main instance.
#[tauri::command]
pub fn is_safe_mode() -> bool {
    crate::test_env::is_active()
}

/// (v6 · v7.4.2) `true` if the SimConnect watcher is active. In the test environment
/// it runs by default; `SIMFLEET_DISABLE_WATCHER=1` turns it off, and the banner
/// reflects it so as not to confuse the user.
#[tauri::command]
pub fn is_watcher_active() -> bool {
    crate::test_env::watcher_enabled()
}

/// (v7.4.2) Data dir of the test environment, to show it in the banner.
/// `None` in the main instance.
#[tauri::command]
pub fn test_env_data_dir() -> Option<String> {
    if !crate::test_env::is_active() {
        return None;
    }
    crate::test_env::data_dir()
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

/// (v6 #1) Creates NTFS junctions of the newly installed packages in the
/// Community of the OTHER MSFS version (2020 ↔ 2024 cross-link). Invoked
/// by the post-install modal when the user accepts linking.
#[tauri::command]
pub fn cross_link_create(
    other_community: String,
    packages: Vec<crate::cross_link::CrossLinkPkg>,
) -> Result<crate::cross_link::CrossLinkResult, String> {
    cmd_log!(
        "cross_link_create",
        "dest={} n={}",
        other_community,
        packages.len()
    );
    Ok(crate::cross_link::create_junctions(
        &other_community,
        &packages,
    ))
}

/// Scans Community and persists the packages found. It accepts
/// an optional path; if not given, automatic detection is attempted.
#[tauri::command]
pub async fn scan_community(
    community_path: Option<String>,
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<ScanReport, String> {
    cmd_log!("scan_community", "path={:?}", community_path);
    let _t = CmdTimer::start("scan_community");
    // (05/11) Without a specific path, also Community2024 if it is MSFS 2024.
    let extras = if community_path.is_none() && crate::sim::is_2024() {
        community::secondary_community_folders()
    } else {
        Vec::new()
    };
    let path = resolve_path(community_path).await?;
    tracing::info!(target: "scan", "scan_community: using path {} + {} more", path.display(), extras.len());
    let path_for_task = path.clone();
    // (v6.2.25) Incremental startup: we load the size cache from the
    // previous scan to skip the recursive walk of the folders
    // that did not change since last time.
    let size_cache = community_scanner::load_size_cache(&state.db).await;
    let report = tokio::task::spawn_blocking(move || {
        let mut report = community_scanner::scan(&path_for_task, &size_cache)?;
        for extra in &extras {
            match community_scanner::scan(extra, &size_cache) {
                Ok(found) => report = community_scanner::merge(report, found),
                Err(e) => tracing::warn!(target: "scan", "{}: {e:#}", extra.display()),
            }
        }
        Ok::<_, anyhow::Error>(report)
    })
    .await
        .map_err(|e| {
            tracing::error!(target: "scan", "scan_community: tarea panic: {e}");
            crate::tr!("community.scanTaskFailed", e = e)
        })?
        .map_err(|e| {
            tracing::error!(target: "scan", "scan_community: scan error: {e:#}");
            e.to_string()
        })?;
    tracing::info!(
        target: "scan",
        "scan_community: {} packages, {} skipped without manifest, {} skipped invalid manifest",
        report.packages.len(),
        report.skipped_no_manifest,
        report.skipped_invalid_manifest
    );
    community_scanner::sync_to_db(&state.db, &report)
        .await
        .map_err(|e| {
            tracing::error!(target: "scan", "scan_community: sync_to_db error: {e:#}");
            e.to_string()
        })?;
    crate::dispatch::invalidate_liveries();
    crate::addon_docs::invalidate();
    crate::my_fleet::invalidate();

    // (v4.26.0) Best-effort in the background: download from Wikipedia the
    // images of airports without a thumbnail (or with the SDK's
    // placeholder) and save them in the package. It does not block the scan; when it
    // finishes it emits thumbs://updated and the frontend refreshes.
    {
        let pool = state.db.clone();
        let http = state.http.clone();
        let app2 = app.clone();
        tauri::async_runtime::spawn(async move {
            match crate::airport_thumbs::fetch_missing(&pool, &http, &app2).await {
                Ok(n) if n > 0 => {
                    tracing::info!(target: "scan", "thumbs: {} images downloaded from Wikipedia", n);
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(target: "scan", "thumbs: fetch_missing failed: {e:#}");
                }
            }
        });
    }
    Ok(report)
}

/// Lists the packages in Community as they are in the DB. It does not
/// trigger a scan; the frontend uses this to paint the map's
/// sidebar instantly.
#[tauri::command]
pub async fn list_community_packages(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<CommunityPackageRow>, String> {
    repo::list_community_packages(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// Returns the updates detected from the cache
/// (it does not touch the network). Combined with `refresh_updates_for_installed`
/// it enables the UX "open the panel and see the ones we already know;
/// press refresh to go look for more".
#[tauri::command]
pub async fn list_available_updates(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<AvailableUpdate>, String> {
    updates::compute_available(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// Does an active sweep: for each installed ICAO with a version,
/// it asks each source what it has. The results are cached in
/// `addons` and can then be detected via `list_available_updates`.
#[tauri::command]
pub async fn refresh_updates_for_installed(
    state: tauri::State<'_, AppState>,
) -> Result<RefreshSummary, String> {
    cmd_log!("refresh_updates_for_installed");
    let _t = CmdTimer::start("refresh_updates_for_installed");
    let result = updates::refresh_for_installed(&state.db, &state.sources)
        .await
        .map_err(|e| {
            tracing::error!(target: "updates", "refresh_for_installed error: {e:#}");
            e.to_string()
        })?;
    tracing::info!(
        target: "updates",
        "refresh_for_installed: {} ICAOs/keywords, {} queries run, {} skipped (cache), {} failed, {} addons vistos en {}ms",
        result.icaos_checked,
        result.queries_run,
        result.queries_skipped_cached,
        result.queries_failed,
        result.addons_seen,
        result.elapsed_ms
    );
    Ok(result)
}

/// Uninstalls a package by folder name.
///
/// Since v0.1.19 uninstalling is **total**: it deletes the folder in
/// EVERY detected Community (Steam 2020, MS Store 2020, Steam 2024,
/// MS Store 2024) and in the extra folders
/// (`Documents\MSFS Sceneries\<folder>`,
/// `Documents\MSFS 2024 Sceneries\<folder>`). It returns an
/// `UninstallReport` with the deleted paths + the ones that failed so
/// the frontend can show the user what was done and where
/// residue remains that requires manual intervention (typically, MSFS
/// is running and holds the directory handle).
#[tauri::command]
pub async fn uninstall_community_package(
    folder_name: String,
    delete_target: Option<bool>,
    state: tauri::State<'_, AppState>,
) -> Result<package_ops::UninstallReport, String> {
    cmd_log!("uninstall_community_package", "folder={} delete_target={:?}", folder_name, delete_target);
    let _t = CmdTimer::start("uninstall_community_package");
    // With the sim open its Community files are locked: the package would be
    // left half deleted, which can stop the sim from loading next time.
    if crate::launch_flow::sim_running_now().await {
        return Err(crate::tr!("packageOps.simRunning"));
    }
    match package_ops::uninstall_by_folder(&state.db, &folder_name, delete_target.unwrap_or(false)).await {
        Ok(report) => {
            tracing::info!(
                target: "install",
                "uninstall '{}' OK — {} paths borrados, {} fallaron, {} filas DB",
                folder_name,
                report.removed_paths.len(),
                report.failed_paths.len(),
                report.db_rows_cleared
            );
            Ok(report)
        }
        Err(e) => {
            tracing::error!(
                target: "install",
                "uninstall '{}' failed: {e:#}",
                folder_name
            );
            Err(e.localized())
        }
    }
}

/// (v4.25.0) Turns a package on/off in the sim by renaming its
/// `layout.json` ⇄ `layout.json.disabled`. With `cascade=true` it propagates
/// the state to all the addons linked in the Link Map (transitive,
/// asymmetric, only toward the dependents, and cycle-safe via BFS
/// with a visited set).
#[tauri::command]
pub async fn set_package_enabled(
    folder_name: String,
    enabled: bool,
    cascade: bool,
    state: tauri::State<'_, AppState>,
) -> Result<package_ops::ToggleReport, String> {
    cmd_log!(
        "set_package_enabled",
        "folder={} enabled={} cascade={}",
        folder_name,
        enabled,
        cascade
    );
    package_ops::set_package_enabled(&state.db, &folder_name, enabled, cascade)
        .await
        .map_err(|e| e.localized())
}

/// (v4.25.0) Bulk toggle: Enable All / Disable All of the Addons
/// dashboard. The frontend sends the explicit list of folders in scope.
#[tauri::command]
pub async fn set_packages_enabled(
    folder_names: Vec<String>,
    enabled: bool,
    state: tauri::State<'_, AppState>,
) -> Result<package_ops::ToggleReport, String> {
    cmd_log!(
        "set_packages_enabled",
        "n={} enabled={}",
        folder_names.len(),
        enabled
    );
    let _t = CmdTimer::start("set_packages_enabled");
    package_ops::set_packages_enabled(&state.db, &folder_names, enabled)
        .await
        .map_err(|e| e.localized())
}

/// (v4.25.0) Link Map edges ('auto' from the manifest + 'manual').
#[tauri::command]
pub async fn list_addon_links(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<repo::AddonLinkRow>, String> {
    repo::list_addon_links(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (v4.25.0) Creates a manual edge source → target in the Link Map.
#[tauri::command]
pub async fn add_addon_link(
    source_folder: String,
    target_folder: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    if source_folder.eq_ignore_ascii_case(&target_folder) {
        return Err(crate::tr!("community.linkSelf"));
    }
    cmd_log!("add_addon_link", "{} -> {}", source_folder, target_folder);
    repo::add_addon_link(&state.db, &source_folder, &target_folder)
        .await
        .map_err(|e| e.to_string())
}

/// (v4.25.0) Removes an edge from the Link Map (auto or manual).
#[tauri::command]
pub async fn remove_addon_link(
    source_folder: String,
    target_folder: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    cmd_log!("remove_addon_link", "{} -> {}", source_folder, target_folder);
    repo::remove_addon_link(&state.db, &source_folder, &target_folder)
        .await
        .map_err(|e| e.to_string())
}

/// (05/11) Sets or removes the condition of a manual Link Map link.
#[tauri::command]
pub async fn set_addon_link_conditions(
    source_folder: String,
    target_folder: String,
    conditions: Option<crate::link_conditions::LinkConditions>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let clean = match conditions {
        Some(c) => c.normalized().map_err(|value| crate::tr!("community.linkConditionInvalid", value = value))?,
        None => None,
    };
    cmd_log!("set_addon_link_conditions", "{} -> {} ({})", source_folder, target_folder, clean.is_some());
    let saved = repo::set_addon_link_conditions(&state.db, &source_folder, &target_folder, clean.as_ref())
        .await
        .map_err(|e| e.to_string())?;
    if saved {
        Ok(())
    } else {
        Err(crate::tr!("community.linkConditionAuto"))
    }
}

/// (06/11) Type of some addons. `None` goes back to the one SimFleet detects.
#[tauri::command]
pub async fn set_addons_user_type(
    folders: Vec<String>,
    user_type: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    cmd_log!("set_addons_user_type", "n={} tipo={:?}", folders.len(), user_type);
    crate::addon_meta::set_type(&state.db, &folders, user_type.as_deref()).await.map_err(|e| e.to_string())
}

/// (06/11) Adds and removes tags on a set of addons.
#[tauri::command]
pub async fn edit_addons_tags(
    folders: Vec<String>,
    add: Vec<String>,
    remove: Vec<String>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    cmd_log!("edit_addons_tags", "n={} +{} -{}", folders.len(), add.len(), remove.len());
    crate::addon_meta::edit_tags(&state.db, &folders, &add, &remove).await.map_err(|e| e.to_string())
}

/// (v4.25.0) Persisted positions of the Link Map nodes.
#[tauri::command]
pub async fn list_addon_node_positions(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<repo::AddonNodePosition>, String> {
    repo::list_addon_node_positions(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// (v4.25.0) Saves node positions after a drag in the Link Map.
#[tauri::command]
pub async fn save_addon_node_positions(
    positions: Vec<repo::AddonNodePosition>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    repo::save_addon_node_positions(&state.db, &positions)
        .await
        .map_err(|e| e.to_string())
}

/// Marks an update as seen: it disappears from the panel until the user
/// presses "Reload", installs the package, or a NEWER version than
/// the dismissed one comes out (v6.2.22).
#[tauri::command]
pub async fn dismiss_update(
    folder_name: String,
    latest_version: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    // If the frontend does not send the version (old calls), we resolve it
    // from the current computation so as not to go back to "eternal" dismissal.
    let version = match latest_version {
        Some(v) if !v.is_empty() => v,
        _ => updates::compute_available(&state.db)
            .await
            .ok()
            .and_then(|list| {
                list.into_iter()
                    .find(|u| u.folder_name == folder_name)
                    .map(|u| u.latest_version)
            })
            .unwrap_or_default(),
    };
    repo::dismiss_update(&state.db, &folder_name, &version)
        .await
        .map_err(|e| e.to_string())
}

/// Marks all the pending updates as seen. The next
/// press of "Reload" brings them back if they are still
/// valid.
#[tauri::command]
pub async fn dismiss_all_updates(
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let updates = updates::compute_available(&state.db)
        .await
        .map_err(|e| e.to_string())?;
    for u in updates {
        if let Err(e) =
            repo::dismiss_update(&state.db, &u.folder_name, &u.latest_version).await
        {
            tracing::warn!("dismiss_all_updates: failed for {}: {e:#}", u.folder_name);
        }
    }
    Ok(())
}

/// Clears all the dismissed ones. Invoked by the "Reload" button
/// of the notifications panel to guarantee that the pending ones
/// are always seen.
#[tauri::command]
pub async fn clear_dismissed_updates(
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    repo::clear_dismissed_updates(&state.db)
        .await
        .map_err(|e| e.to_string())
}

/// Looks for a thumbnail inside an installed package's folder and
/// returns it as a **base64 data URL**.
///
/// Why base64 instead of a path: in Tauri 2 the asset protocol
/// requires every path to be inside a `scope` declared in
/// `tauri.conf.json`. The Community folder lives on any of the
/// user's disks, so a static scope does not cover it. Before
/// we returned a path and `convertFileSrc()` built it into a
/// `https://asset.localhost/...` URL, but most paths fell
/// outside the scope and MSEdge silenced the load. Result:
/// cards without an image even though the file existed.
///
/// Definitive solution: read the file in Rust and return
/// `data:image/<ext>;base64,...`. The image travels over the IPC channel
/// (the same as any other command) and the `<img>` shows it
/// directly: no scope, no custom protocol, no surprises.
///
/// Cost: 33% extra from base64 vs raw binary. For typical
/// thumbnails (50-300 KB) that is 70-400 KB of string, which is cheap.
///
/// `find_thumbnail` does a BFS to depth 6 looking first for known
/// names (thumbnail/preview/icon) and then any image >= 8 KB.
#[tauri::command]
pub async fn package_thumbnail(
    folder_name: String,
    state: tauri::State<'_, AppState>,
) -> Result<Option<String>, String> {
    // (v4.29.0) Direct lookup of `thumbnail_path` (resolved during the
    // scan). O(1): no I/O recursion at runtime. If the cached path
    // no longer exists (package updated outside SimFleet), we fall back to
    // a one-off, bounded find_thumbnail (depth 8) as a safety
    // net; it does not happen on every render because most packages
    // do have the cache populated.
    let row = sqlx::query_as::<_, (Option<String>, String)>(
        "SELECT thumbnail_path, install_path FROM community_packages WHERE folder_name = ?1",
    )
    .bind(&folder_name)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    let Some((cached, install_path)) = row else {
        return Err(crate::tr!("community.unknownPackage", folder = folder_name));
    };
    let folder_clone = folder_name.clone();
    let result = tokio::task::spawn_blocking(move || -> Option<String> {
        if let Some(path) = cached.as_deref() {
            let p = std::path::Path::new(path);
            if p.is_file() {
                return encode_image_as_data_url(p).ok();
            }
        }
        // One-off fallback (package updated outside the scan).
        let path_str = find_thumbnail(std::path::Path::new(&install_path), 0)?;
        encode_image_as_data_url(std::path::Path::new(&path_str))
            .inspect_err(|e| {
                tracing::debug!("thumbnail encode failed for {folder_clone}: {e:#}");
            })
            .ok()
    })
    .await
    .map_err(|e| format!("thumbnail task join error: {e}"))?;
    Ok(result)
}

/// Reads an image file and returns `data:image/<mime>;base64,...`.
/// Returns an error if the file does not exist or cannot be read; that
/// error is swallowed by the caller (better to show the card without an
/// image than to break the render over a broken image).
fn encode_image_as_data_url(path: &std::path::Path) -> anyhow::Result<String> {
    use base64::Engine;
    let bytes = std::fs::read(path)?;
    // Defensive limit: a 5 MB thumbnail would slow down rendering
    // without adding anything visually. If it exceeds that, we discard it and the
    // card falls back to the placeholder.
    if bytes.len() > 5 * 1024 * 1024 {
        anyhow::bail!("thumbnail demasiado grande ({} bytes)", bytes.len());
    }
    let mime = match path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        // jpg / jpeg / unknown → assume jpeg (MSFS thumbnails
        // are almost always JPEG).
        _ => "image/jpeg",
    };
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!("data:{mime};base64,{b64}"))
}

/// Three passes:
///   0. (v4.26.0) `simfleet-thumbnail.{jpg,png}` at the root: the
///      image WE downloaded from Wikipedia (airport_thumbs).
///      It always wins: it is the cure for packs with the SDK's
///      "PLACEHOLDER" art.
///   1. Images with a known keyword (thumbnail/preview/icon/...).
///   2. Any `.jpg`/`.png`/`.webp` >= 8 KB (skip tiny
///      icons that look ugly as a banner).
///
/// Covers the case of Aerosoft, Drzewiecki, FSDreamTeam: they distribute
/// previews with arbitrary names that the strict filter rejected.
/// `pub(crate)` because airport_thumbs uses it to decide whether a
/// package needs an image.
pub(crate) fn find_thumbnail(dir: &std::path::Path, _depth: usize) -> Option<String> {
    for ext in ["jpg", "jpeg", "png", "webp"] {
        let custom = dir.join(format!("simfleet-thumbnail.{ext}"));
        if custom.is_file() {
            return Some(custom.to_string_lossy().into_owned());
        }
    }
    if let Some(p) = find_image_named(dir, 0) {
        return Some(p);
    }
    find_any_image(dir, 0)
}

fn is_image_ext(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "png" | "webp")
}

fn looks_like_thumbnail(name: &str) -> bool {
    let lower = name.to_lowercase();
    // (v4.26.0) Files named *placeholder* are the SDK's gray art:
    // showing them is worse than showing nothing (the card falls back
    // to the frontend's typed art or to the Wikipedia photo).
    if lower.contains("placeholder") {
        return false;
    }
    [
        "thumbnail",
        "preview",
        "icon",
        "marketing",
        "screenshot",
        "splash",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn find_image_named(dir: &std::path::Path, depth: usize) -> Option<String> {
    // Depth 6 covers: <pkg>/SimObjects/Airplanes/<plane>/texture.<code>/thumbnail.jpg
    // (5 levels below the root). PMDG, Fenix and similar put the
    // thumbnail there. The previous depth of 4 left them out.
    if depth > 8 || !dir.is_dir() {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_file() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if is_image_ext(&ext) && looks_like_thumbnail(&name_str) {
                return Some(path.to_string_lossy().into_owned());
            }
        } else if ft.is_dir() {
            subdirs.push(path);
        }
    }
    for sub in subdirs {
        if let Some(found) = find_image_named(&sub, depth + 1) {
            return Some(found);
        }
    }
    None
}

fn find_any_image(dir: &std::path::Path, depth: usize) -> Option<String> {
    // Depth 6 covers: <pkg>/SimObjects/Airplanes/<plane>/texture.<code>/thumbnail.jpg
    // (5 levels below the root). PMDG, Fenix and similar put the
    // thumbnail there. The previous depth of 4 left them out.
    if depth > 8 || !dir.is_dir() {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_file() {
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            // (v4.26.0) Same veto as in looks_like_thumbnail: the SDK's
            // *placeholder* art does not count as an image.
            let is_placeholder = path
                .file_name()
                .and_then(|s| s.to_str())
                .map(|n| n.to_lowercase().contains("placeholder"))
                .unwrap_or(false);
            if is_image_ext(&ext) && !is_placeholder {
                if let Ok(meta) = std::fs::metadata(&path) {
                    if meta.len() >= 8 * 1024 {
                        return Some(path.to_string_lossy().into_owned());
                    }
                }
            }
        } else if ft.is_dir() {
            subdirs.push(path);
        }
    }
    for sub in subdirs {
        if let Some(found) = find_any_image(&sub, depth + 1) {
            return Some(found);
        }
    }
    None
}

/// (v3.0.0) Scans PMDG liveries in the Community folder.
/// Detects packages with the prefix `pmdg-aircraft-*-liveries`, parses
/// each one's `aircraft.cfg` and returns the list of variants
/// with tail number, airline, texture and thumbnail (if it exists).
///
/// It is a command independent of the general scan because PMDG does not
/// expose metadata in `manifest.json`: the detail lives in the
/// aircraft.cfg inside SimObjects/Airplanes/.
#[tauri::command]
pub async fn list_pmdg_liveries(
    community_path: Option<String>,
) -> Result<Vec<PmdgLivery>, String> {
    cmd_log!("list_pmdg_liveries", "path={:?}", community_path);
    let _t = CmdTimer::start("list_pmdg_liveries");
    let path = resolve_path(community_path).await?;
    let path_for_task = path.clone();
    let liveries = tokio::task::spawn_blocking(move || {
        pmdg_liveries::scan_pmdg_liveries(&path_for_task)
    })
    .await
    .map_err(|e| crate::tr!("community.pmdgScanTaskFailed", e = e))?
    .map_err(|e| e.to_string())?;
    Ok(liveries)
}

async fn resolve_path(community_path: Option<String>) -> Result<PathBuf, String> {
    if let Some(p) = community_path {
        return Ok(PathBuf::from(p));
    }
    let detected: Option<CommunityInfo> =
        community::detect_community_folder().map_err(|e| e.to_string())?;
    let info = detected.ok_or_else(|| crate::tr!("community.folderNotDetected"))?;
    if !info.exists {
        return Err(crate::tr!("community.folderNotExist", path = info.path));
    }
    Ok(PathBuf::from(info.path))
}
