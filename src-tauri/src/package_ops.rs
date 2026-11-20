//! Operations on packages already installed in Community.
//!
//! The two primitives the user invokes from the detail modal
//! are:
//!   · **Uninstall** — deletes the package's folder in Community.
//!   · **Open folder** — handled by the frontend via `openShell`.
//!
//! # Total uninstall (v0.1.19)
//!
//! Before: we only deleted `Community/<folder>/` from the path stored in
//! `community_packages`. That works if the user has a single
//! MSFS version — but if Steam + MS Store coexist, or MSFS 2020
//! + MSFS 2024, the package could remain duplicated in the other
//! Community and "resurrect" on the next scan.
//!
//! Now: we detect **all** the available Community folders
//! (4 variants on Windows — MSFS 2020/2024 × Steam/MS Store) and
//! delete the folder in each one where it exists. We also look at the
//! "extra" locations that some .exe installers use:
//!   · `Documents\MSFS Sceneries\<folder>` (Aerosoft, Drzewiecki…)
//!   · `Documents\MSFS 2024 Sceneries\<folder>`
//!
//! We do not touch the rolling cache: MSFS regenerates it at startup, and
//! parsing it properly means understanding the proprietary binary format.
//!
//! We do several sanity checks before deleting to avoid
//! disasters if the `install_path` comes corrupt or if a registry
//! entry points to an unexpected folder (see `sanity_check`).

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::community;
use crate::db::repo;

/// The module's own errors. Keeping them typed lets us
/// return specific messages to the user ("invalid path", "does not
/// exist", "outside Community"…) instead of an opaque string.
#[derive(Debug, thiserror::Error)]
pub enum PackageOpError {
    #[error("paquete '{0}' no encontrado en la base de datos")]
    UnknownPackage(String),
    #[error("no se encontró ninguna ubicación instalada para '{0}'")]
    NothingToRemove(String),
    #[error(transparent)]
    Db(#[from] anyhow::Error),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
}

impl PackageOpError {
    /// Localized message for the end user. `thiserror` still gives the
    /// `Display` in Spanish for the logs; this is what is used at the
    /// command boundary for what the frontend sees.
    pub fn localized(&self) -> String {
        match self {
            PackageOpError::UnknownPackage(name) => {
                crate::tr!("packageOps.unknownPackage", name = name)
            }
            PackageOpError::NothingToRemove(name) => {
                crate::tr!("packageOps.nothingToRemove", name = name)
            }
            // Transparent: they forward the underlying error's message.
            PackageOpError::Db(e) => e.to_string(),
            PackageOpError::Sqlx(e) => e.to_string(),
        }
    }
}

/// Report of the work done — which paths were deleted successfully,
/// which failed, and how many DB rows were cleaned. The frontend
/// uses this to tell the user "deleted from N locations" instead of
/// the previous void, which left doubts about whether the operation
/// had really been total.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UninstallReport {
    /// Folder name of the package (the same one that came in as a parameter).
    pub folder_name: String,
    /// Paths that were deleted successfully. Each entry is the
    /// absolute path that was removed (`Community/<folder>` or
    /// `Documents\MSFS Sceneries\<folder>`, etc.).
    pub removed_paths: Vec<String>,
    /// Paths that were attempted to be deleted but failed. Each entry is
    /// `(path, error)` — the frontend shows them so the user
    /// can intervene manually if MSFS is running and blocks
    /// the delete through open handles.
    pub failed_paths: Vec<RemovalFailure>,
    /// (05/11) Real folders of the removed links, which stay on disk.
    pub kept_targets: Vec<String>,
    /// How many rows were deleted in `community_packages` +
    /// `installed_addons`.
    pub db_rows_cleared: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovalFailure {
    pub path: String,
    pub error: String,
}

/// Deletes the folder of an installed package in **all** the
/// locations where it appears + cleans the DB. Idempotent: running it
/// twice is not an error (the second time it will find nothing).
///
/// The folder name comes from `community_packages` (the row scanned
/// from the FS) or, if that row does not exist, it is deleted using the folder name
/// as is — useful for "ghosts" where the DB got out of sync.
///
/// (05/11) If the package is a link, deleting it removes only the link. With
/// `delete_target` the real folder is deleted as well, unless it belongs to an
/// installer; whatever stays is counted in `kept_targets`.
pub async fn uninstall_by_folder(
    pool: &sqlx::SqlitePool,
    folder_name: &str,
    delete_target: bool,
) -> Result<UninstallReport, PackageOpError> {
    let mut report = UninstallReport {
        folder_name: folder_name.to_string(),
        ..Default::default()
    };

    // Candidate 1: the exact `install_path` from the DB. It is the most
    // reliable because it is the one we scanned — if the user configured
    // a Community on a disk that `detect_all_community_folders`
    // does not discover (rare but possible), we can still delete it.
    let pkgs = repo::list_community_packages(pool).await?;
    let db_target = pkgs.iter().find(|p| p.folder_name == folder_name);

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(t) = db_target {
        candidates.push(PathBuf::from(&t.install_path));
    }

    // Candidates 2-N: one entry for each automatically detected
    // Community. This covers the case of the user who has
    // Steam + MS Store or MSFS 2020 + 2024 — the package may live
    // in several and we want to remove it from all of them.
    match community::detect_all_community_folders() {
        Ok(folders) => {
            for folder in folders {
                if !folder.exists {
                    continue;
                }
                let candidate = PathBuf::from(&folder.path).join(folder_name);
                if !already_listed(&candidates, &candidate) {
                    candidates.push(candidate);
                }
            }
        }
        Err(e) => {
            tracing::warn!(
                target: "install",
                "uninstall: detect_all_community_folders failed ({:#}); continuing with DB candidates",
                e
            );
        }
    }

    // (05/11) Community2024 de MSFS 2024.
    for folder in community::secondary_community_folders() {
        let candidate = folder.join(folder_name);
        if !already_listed(&candidates, &candidate) {
            candidates.push(candidate);
        }
    }

    // Extra candidates: `Documents\MSFS Sceneries\<folder>` and
    // `Documents\MSFS 2024 Sceneries\<folder>`. Some .exe
    // installers put the assets there — if they are there, they must be deleted too.
    for (label, base) in community::extra_install_locations() {
        let candidate = base.join(folder_name);
        if !already_listed(&candidates, &candidate) {
            tracing::debug!(
                target: "install",
                "uninstall: adding extra candidate ({}): {}",
                label,
                candidate.display()
            );
            candidates.push(candidate);
        }
    }

    // Detect whether the main entry (DB) is a link. If it is,
    // do NOT delete real folders from other Communities — they could be the
    // link's source or another independent installation.
    let primary_is_link = db_target
        .map(|t| {
            std::fs::symlink_metadata(Path::new(&t.install_path))
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
        })
        .unwrap_or(false);

    // Try to delete each candidate. Sanity check before each
    // delete — a malformed path in the DB must not be able to delete `/`
    // or `Community/`. Those that do not exist are silently skipped
    // (which is what we want for idempotence).
    let primary_path = db_target.map(|t| PathBuf::from(&t.install_path));
    for candidate in &candidates {
        // The name `display` clashes with a token reserved by
        // `tracing`'s macros (it interprets it as a formatter helper
        // instead of a local variable), which is why we use `path_str`.
        let path_str = candidate.to_string_lossy().to_string();
        // (fix) `exists()` FOLLOWS the reparse point of a cross-link junction to its
        // target; if the target has already been deleted (the REAL folder goes first), it gives
        // false and the junction was left ORPHANED. `symlink_metadata` does not follow it →
        // it detects the dangling junction so it can be deleted.
        let Ok(link_meta) = std::fs::symlink_metadata(candidate) else {
            continue;
        };
        let is_junction = link_meta.file_type().is_symlink();
        // (audit) If the primary entry is a link, do not delete real folders
        // from other Communities: they could be the target or another installation.
        let is_primary = primary_path.as_ref().is_some_and(|p| paths_equal(p, candidate));
        if primary_is_link && !is_junction && !is_primary {
            tracing::info!(
                target: "install",
                "uninstall: skipped {} (real folder in another Community; the primary is a link)",
                candidate.display()
            );
            continue;
        }
        if let Err(reason) = sanity_check(candidate, folder_name) {
            tracing::warn!(
                target: "install",
                path = %path_str,
                reason = %reason,
                "uninstall: sanity_check rejected path"
            );
            report.failed_paths.push(RemovalFailure {
                path: path_str.clone(),
                error: reason,
            });
            continue;
        }
        let link = crate::folder_link::read(candidate).filter(|link| !link.broken);
        // A junction/symlink is deleted with remove_dir (removes ONLY the reparse
        // point, never its target); a real folder with remove_dir_all.
        let removal = if is_junction {
            std::fs::remove_dir(candidate).or_else(|_| std::fs::remove_file(candidate))
        } else {
            std::fs::remove_dir_all(candidate)
        };
        match removal {
            Ok(()) => {
                tracing::info!(
                    target: "install",
                    path = %path_str,
                    "uninstall: borrado"
                );
                report.removed_paths.push(path_str);
                if let Some(link) = link {
                    let target = link.target.to_string_lossy().into_owned();
                    if delete_target && !link.managed {
                        match remove_link_target(&link.target, folder_name) {
                            Ok(()) => report.removed_paths.push(target),
                            Err(e) => report.failed_paths.push(RemovalFailure {
                                path: target,
                                error: e.to_string(),
                            }),
                        }
                    } else {
                        report.kept_targets.push(target);
                    }
                }
            }
            Err(e) => {
                tracing::warn!(
                    target: "install",
                    path = %path_str,
                    error = %e,
                    "uninstall: failure deleting"
                );
                report.failed_paths.push(RemovalFailure {
                    path: path_str,
                    error: e.to_string(),
                });
            }
        }
    }

    // Another Community may have had the real folder: then it no longer stays.
    let removed = report.removed_paths.clone();
    report
        .kept_targets
        .retain(|kept| !removed.iter().any(|r| paths_equal(Path::new(r), Path::new(kept))));

    // We clean the DB whenever something was deleted, OR when nothing
    // existed on disk but there were rows in the DB (ghost). If
    // everything failed, we leave the rows so the user can
    // retry after closing MSFS.
    let any_success = !report.removed_paths.is_empty();
    let all_missing = report.removed_paths.is_empty() && report.failed_paths.is_empty();
    if any_success || all_missing {
        report.db_rows_cleared = cleanup_db(pool, folder_name).await?;
    }

    if report.removed_paths.is_empty() && report.failed_paths.is_empty() && db_target.is_none() {
        return Err(PackageOpError::NothingToRemove(folder_name.to_string()));
    }

    Ok(report)
}

/// (05/11) Deletes a link's real folder. Only if it keeps the package's
/// name and is a real folder, so as not to take anything that is not the addon.
fn remove_link_target(target: &Path, folder_name: &str) -> std::io::Result<()> {
    let invalid = || std::io::Error::other(crate::tr!("packageOps.linkTargetInvalid"));
    let same_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case(folder_name));
    if !same_name || target.components().count() < 3 {
        return Err(invalid());
    }
    if std::fs::symlink_metadata(target)?.file_type().is_symlink() {
        return Err(invalid());
    }
    // With a test Community, nothing outside its folder is touched.
    if let Some(root) = crate::test_env::community_override() {
        if !target.starts_with(root.parent().unwrap_or(&root)) {
            return Err(invalid());
        }
    }
    std::fs::remove_dir_all(target)
}

/// (04/11) Which folder has to be removed after installing what replaces
/// `replaces`. If the new one arrived in that same folder, the installation
/// already replaced it; if no package was installed (an .exe installer, a GSX
/// profile), what was there stays. `installed`: folder names or paths.
pub fn folder_to_remove<'a>(replaces: Option<&'a str>, installed: &[String]) -> Option<&'a str> {
    let old = replaces?.trim();
    if old.is_empty() || installed.is_empty() {
        return None;
    }
    let same_folder = installed.iter().any(|p| {
        let name = Path::new(p).file_name().and_then(|n| n.to_str()).unwrap_or(p);
        // Windows does not distinguish case: it would delete what was just installed.
        name.eq_ignore_ascii_case(old)
    });
    (!same_folder).then_some(old)
}

fn already_listed(list: &[PathBuf], candidate: &Path) -> bool {
    list.iter().any(|p| paths_equal(p, candidate))
}

/// Case-insensitive path comparison on Windows (where the same
/// file can be written as `C:\Foo` or `c:\foo`). On the other
/// platforms we do a literal comparison — we do not apply
/// canonicalize because that requires the path to physically exist and
/// can fail for valid candidates that are not installed.
fn paths_equal(a: &Path, b: &Path) -> bool {
    let sa = a.to_string_lossy().to_lowercase();
    let sb = b.to_string_lossy().to_lowercase();
    sa.trim_end_matches(['/', '\\']) == sb.trim_end_matches(['/', '\\'])
}

/// Verifies that the path to delete is reasonable. Returns `Err(reason)`
/// with a human-readable message for logs if it rejects the path.
///
/// Rules:
///   · The name of the last component must match
///     `expected_folder` (case-insensitive). This blocks any
///     manipulation that tries to delete the Community folder itself
///     or a parent directory.
///   · The path must contain "community" or "sceneries" somewhere
///     (case-insensitive). Defensive filter against corrupt
///     values in the DB that point to `C:\Windows` or the like.
fn sanity_check(path: &Path, expected_folder: &str) -> Result<(), String> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if !name.eq_ignore_ascii_case(expected_folder) {
        return Err(crate::tr!(
            "packageOps.sanityNameMismatch",
            name = name,
            expected = expected_folder
        ));
    }
    let lower = path.to_string_lossy().to_lowercase();
    if !(lower.contains("community") || lower.contains("sceneries")) {
        return Err(crate::tr!("packageOps.sanityNotCommunity"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// (v4.25.0) Enable / Disable of packages + cascade through the Link Map
// ---------------------------------------------------------------------------

/// Toggle report. `changed` lists the folders whose state changed
/// (including those reached by cascade) so the UI animates the
/// switches in a chain; `failed` those that could not be touched (e.g.
/// locked file) with their error.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ToggleReport {
    pub enabled: bool,
    pub changed: Vec<String>,
    pub failed: Vec<RemovalFailure>,
}

/// Renames `layout.json` ⇄ `layout.json.disabled` inside the package.
/// MSFS only loads packages with `layout.json` present, so this
/// turns them off/on without moving the folder (instant even with addons
/// of several GB, 100% reversible). Returns `true` if the FS changed.
fn toggle_layout_file(install_path: &Path, enabled: bool) -> std::io::Result<bool> {
    // With a test Community, nothing outside it is touched.
    if let Some(root) = crate::test_env::community_override() {
        let inside = install_path.starts_with(&root)
            || community::secondary_community_folders().iter().any(|r| install_path.starts_with(r));
        if !inside {
            return Err(std::io::Error::other("fuera de la Community de pruebas"));
        }
    }
    let is_link = std::fs::symlink_metadata(install_path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false);
    if is_link {
        return toggle_junction(install_path, enabled);
    }
    // (04/11) Renaming moves the folder's date, and that date says «the addon
    // changed»: it decides whether the size is recalculated and whether a hotfix was already installed.
    // Turning on and off does not change the addon, so it is left as it was.
    let folder_time = std::fs::metadata(install_path).and_then(|m| m.modified()).ok();
    let changed = rename_layout(install_path, enabled)?;
    if let (true, Some(time)) = (changed, folder_time) {
        if let Err(e) = set_folder_time(install_path, time) {
            tracing::debug!(target: "install", "toggle: date of {}: {e}", install_path.display());
        }
    }
    Ok(changed)
}

#[cfg(windows)]
fn set_folder_time(dir: &Path, time: std::time::SystemTime) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
    // Without this permission Windows does not let you open a folder.
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    std::fs::OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(dir)?
        .set_modified(time)
}

#[cfg(not(windows))]
fn set_folder_time(_dir: &Path, _time: std::time::SystemTime) -> std::io::Result<()> {
    Ok(())
}

fn toggle_junction(install_path: &Path, enabled: bool) -> std::io::Result<bool> {
    let disabled = install_path.with_extension("disabled");
    if enabled {
        if install_path.exists() || std::fs::symlink_metadata(install_path).is_ok() {
            return Ok(false);
        }
        if std::fs::symlink_metadata(&disabled).is_ok() {
            std::fs::rename(&disabled, install_path)?;
            return Ok(true);
        }
        Ok(false)
    } else {
        if std::fs::symlink_metadata(install_path).is_err() {
            return Ok(false);
        }
        if std::fs::symlink_metadata(&disabled).is_ok() {
            let _ = std::fs::remove_dir(&disabled);
        }
        std::fs::rename(install_path, &disabled)?;
        Ok(true)
    }
}

fn rename_layout(install_path: &Path, enabled: bool) -> std::io::Result<bool> {
    let on = install_path.join("layout.json");
    let off = install_path.join("layout.json.disabled");
    if enabled {
        if on.exists() {
            return Ok(false); // already active
        }
        if off.exists() {
            std::fs::rename(&off, &on)?;
            return Ok(true);
        }
        Ok(false) // package without a layout — nothing to restore
    } else {
        if on.exists() {
            // If an orphan .disabled was left from a previous toggle, we
            // overwrite it: rename fails on Windows if the destination exists.
            if off.exists() {
                std::fs::remove_file(&off)?;
            }
            std::fs::rename(&on, &off)?;
            return Ok(true);
        }
        Ok(false) // already inactive (or without a layout)
    }
}

/// Computes the transitive closure DOWNWARDS of the links graph
/// (source → target) starting from `root`. BFS with a visited set —
/// cycle-safe by construction (a node is never enqueued twice) and
/// asymmetric (we only follow outgoing edges: turning on a livery
/// does NOT turn on its aircraft; turning on the aircraft DOES turn on its
/// liveries/sounds at any depth).
fn transitive_targets(
    root: &str,
    links: &[(String, String)],
) -> Vec<String> {
    use std::collections::{HashSet, VecDeque};
    let mut visited: HashSet<String> = HashSet::new();
    let mut order: Vec<String> = Vec::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    visited.insert(root.to_lowercase());
    queue.push_back(root.to_string());
    while let Some(current) = queue.pop_front() {
        order.push(current.clone());
        for (source, target) in links {
            if source.eq_ignore_ascii_case(&current)
                && visited.insert(target.to_lowercase())
            {
                queue.push_back(target.clone());
            }
        }
    }
    order
}

/// Links a switch follows. Those with a condition belong to a flight,
/// and here there is no flight.
fn cascade_links(links: Vec<repo::AddonLinkRow>) -> Vec<(String, String)> {
    links
        .into_iter()
        .filter(|l| l.conditions.is_none())
        .map(|l| (l.source_folder, l.target_folder))
        .collect()
}

/// Turns a package on/off and, with `cascade`, all its linked
/// dependents (transitive, cycle-safe). Updates the FS first and the
/// `enabled` column afterwards — the DB is a mirror, the FS rules.
pub async fn set_package_enabled(
    pool: &sqlx::SqlitePool,
    folder_name: &str,
    enabled: bool,
    cascade: bool,
) -> Result<ToggleReport, PackageOpError> {
    let pkgs = repo::list_community_packages(pool).await?;
    let by_folder: std::collections::HashMap<String, &repo::CommunityPackageRow> = pkgs
        .iter()
        .map(|p| (p.folder_name.to_lowercase(), p))
        .collect();
    if !by_folder.contains_key(&folder_name.to_lowercase()) {
        return Err(PackageOpError::UnknownPackage(folder_name.to_string()));
    }

    let affected: Vec<String> = if cascade {
        transitive_targets(folder_name, &cascade_links(repo::list_addon_links(pool).await?))
    } else {
        vec![folder_name.to_string()]
    };

    let mut report = ToggleReport {
        enabled,
        ..Default::default()
    };
    let extra_folders = community::detect_all_community_folders().unwrap_or_default();
    for folder in &affected {
        let Some(pkg) = by_folder.get(&folder.to_lowercase()) else {
            continue;
        };
        match toggle_layout_file(Path::new(&pkg.install_path), enabled) {
            Ok(_) => {
                sqlx::query("UPDATE community_packages SET enabled = ?1 WHERE folder_name = ?2")
                    .bind(enabled)
                    .bind(&pkg.folder_name)
                    .execute(pool)
                    .await?;
                report.changed.push(pkg.folder_name.clone());
                tracing::info!(
                    target: "install",
                    "toggle: '{}' → {}",
                    pkg.folder_name,
                    if enabled { "enabled" } else { "disabled" }
                );
            }
            Err(e) => {
                tracing::warn!(
                    target: "install",
                    "toggle: '{}' failed: {}",
                    pkg.folder_name,
                    e
                );
                report.failed.push(RemovalFailure {
                    path: pkg.install_path.clone(),
                    error: e.to_string(),
                });
            }
        }
        for cf in &extra_folders {
            if !cf.exists { continue; }
            let extra = PathBuf::from(&cf.path).join(&pkg.folder_name);
            if extra == Path::new(&pkg.install_path) { continue; }
            if std::fs::symlink_metadata(&extra).is_ok() {
                let _ = toggle_layout_file(&extra, enabled);
            }
        }
    }
    Ok(report)
}

/// Mass toggle (Enable All / Disable All). The frontend passes the explicit list
/// of folders in scope (e.g. only the visible non-scenery
/// addons) — the backend does not decide the scope. No cascade: the list
/// is already exhaustive.
pub async fn set_packages_enabled(
    pool: &sqlx::SqlitePool,
    folder_names: &[String],
    enabled: bool,
) -> Result<ToggleReport, PackageOpError> {
    let pkgs = repo::list_community_packages(pool).await?;
    let by_folder: std::collections::HashMap<String, &repo::CommunityPackageRow> = pkgs
        .iter()
        .map(|p| (p.folder_name.to_lowercase(), p))
        .collect();
    let mut report = ToggleReport {
        enabled,
        ..Default::default()
    };
    for folder in folder_names {
        let Some(pkg) = by_folder.get(&folder.to_lowercase()) else {
            continue;
        };
        match toggle_layout_file(Path::new(&pkg.install_path), enabled) {
            Ok(_) => {
                sqlx::query("UPDATE community_packages SET enabled = ?1 WHERE folder_name = ?2")
                    .bind(enabled)
                    .bind(&pkg.folder_name)
                    .execute(pool)
                    .await?;
                report.changed.push(pkg.folder_name.clone());
            }
            Err(e) => {
                report.failed.push(RemovalFailure {
                    path: pkg.install_path.clone(),
                    error: e.to_string(),
                });
            }
        }
    }
    tracing::info!(
        target: "install",
        "toggle masivo → {}: {} cambiados, {} fallaron",
        if enabled { "enabled" } else { "disabled" },
        report.changed.len(),
        report.failed.len()
    );
    Ok(report)
}

async fn cleanup_db(pool: &sqlx::SqlitePool, folder_name: &str) -> Result<u64, PackageOpError> {
    // Remove from community_packages — the next scan would confirm it
    // anyway, but doing it here keeps the UI consistent
    // without waiting for the refresh.
    let r1 = sqlx::query("DELETE FROM community_packages WHERE folder_name = ?1")
        .bind(folder_name)
        .execute(pool)
        .await?;
    // Remove from installed_addons — we search by name. Manual ones
    // have `name = folder` or the file, so a reasonable LIKE.
    // (fix) Before: `install_path LIKE '%folder%'` — it deleted rows of OTHER
    // addons whose path CONTAINED this folder as a substring, and `_`/`%` (very
    // common in MSFS names: FNX_320) acted as unescaped LIKE wildcards.
    // Now: we escape the wildcards and anchor to the final path SEPARATOR
    // (`\folder`), so only the exact package matches, not `FNX_320_liveries`.
    let esc = folder_name
        .replace('!', "!!")
        .replace('%', "!%")
        .replace('_', "!_");
    let r2 = sqlx::query(
        r#"
        DELETE FROM installed_addons
        WHERE name = ?1 OR install_path LIKE ?2 ESCAPE '!'
        "#,
    )
    .bind(folder_name)
    .bind(format!("%\\{}", esc))
    .execute(pool)
    .await?;
    // (v6.2.63) Remove the flightsim.to update tracking for this folder:
    // if the user uninstalled the addon, they must NOT get updates for something
    // they no longer have installed (neither in the badge nor in the bell).
    let r3 = sqlx::query("DELETE FROM flightsim_tracked_files WHERE folder_name = ?1")
        .bind(folder_name)
        .execute(pool)
        .await?;
    let r4 = sqlx::query("DELETE FROM catalog_installs WHERE folder_name = ?1")
        .bind(folder_name)
        .execute(pool)
        .await?;
    Ok(r1.rows_affected() + r2.rows_affected() + r3.rows_affected() + r4.rows_affected())
}

#[cfg(all(test, windows))]
mod link_tests {
    use super::*;
    use crate::folder_link::tests::junction;

    async fn pool_with(folder: &str, install_path: &Path) -> sqlx::SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        sqlx::query("INSERT INTO community_packages (folder_name, install_path, title) VALUES (?1, ?2, ?1)")
            .bind(folder)
            .bind(install_path.to_string_lossy().into_owned())
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    /// Community with a link to the addon in a separate folder.
    fn linked(tmp: &Path, folder: &str, real: &Path) -> PathBuf {
        let community = tmp.join("Community");
        std::fs::create_dir_all(&community).unwrap();
        std::fs::create_dir_all(real).unwrap();
        std::fs::write(real.join("manifest.json"), "{}").unwrap();
        let link = community.join(folder);
        junction(&link, real);
        link
    }

    #[tokio::test]
    async fn a_condition_stops_the_cascade_and_only_manual_links_can_have_one() {
        let pool = pool_with("a", Path::new("C:/no-existe/a")).await;
        for (source, target) in [("a", "b"), ("b", "c"), ("a", "d")] {
            repo::add_addon_link(&pool, source, target).await.unwrap();
        }
        sqlx::query("INSERT INTO addon_links (source_folder, target_folder, origin) VALUES ('a', 'e', 'auto')")
            .execute(&pool)
            .await
            .unwrap();
        let brazil = crate::link_conditions::LinkConditions { country: vec!["BR".into()], ..Default::default() };

        assert!(repo::set_addon_link_conditions(&pool, "a", "b", Some(&brazil)).await.unwrap());
        assert!(!repo::set_addon_link_conditions(&pool, "a", "e", Some(&brazil)).await.unwrap(), "automatic");

        let links = repo::list_addon_links(&pool).await.unwrap();
        let conditional = links.iter().find(|l| l.target_folder == "b").unwrap();
        assert_eq!(conditional.conditions.as_ref(), Some(&brazil));
        assert_eq!(transitive_targets("a", &cascade_links(links)), ["a", "d", "e"], "b and whatever hangs off b stay out");

        assert!(repo::set_addon_link_conditions(&pool, "a", "b", None).await.unwrap());
        let links = repo::list_addon_links(&pool).await.unwrap();
        assert!(links.iter().all(|l| l.conditions.is_none()));
        assert!(transitive_targets("a", &cascade_links(links)).contains(&"c".to_string()));
    }

    #[tokio::test]
    async fn by_default_only_the_link_goes_and_the_report_says_where_the_files_are() {
        let folder = "simfleet-test-enlace-solo";
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("Addons").join(folder);
        let link = linked(tmp.path(), folder, &real);
        let pool = pool_with(folder, &link).await;

        let report = uninstall_by_folder(&pool, folder, false).await.unwrap();

        assert!(std::fs::symlink_metadata(&link).is_err(), "the link is gone");
        assert!(real.join("manifest.json").is_file(), "the files remain");
        assert_eq!(report.kept_targets.len(), 1);
        assert!(report.kept_targets[0].ends_with(folder));
        assert!(report.failed_paths.is_empty());
    }

    #[tokio::test]
    async fn the_real_folder_goes_too_when_asked() {
        let folder = "simfleet-test-enlace-todo";
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("Addons").join(folder);
        let link = linked(tmp.path(), folder, &real);
        let pool = pool_with(folder, &link).await;

        let report = uninstall_by_folder(&pool, folder, true).await.unwrap();

        assert!(std::fs::symlink_metadata(&link).is_err());
        assert!(!real.exists(), "the real folder was deleted");
        assert!(report.kept_targets.is_empty());
        assert_eq!(report.removed_paths.len(), 2);
    }

    #[tokio::test]
    async fn an_installers_folder_is_never_deleted() {
        let folder = "simfleet-test-enlace-instalador";
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("App").join("efb");
        let link = linked(tmp.path(), folder, &real);
        let pool = pool_with(folder, &link).await;

        let report = uninstall_by_folder(&pool, folder, true).await.unwrap();

        assert!(std::fs::symlink_metadata(&link).is_err());
        assert!(real.join("manifest.json").is_file(), "belongs to the installer");
        assert_eq!(report.kept_targets.len(), 1);
    }

    #[test]
    fn a_folder_that_is_not_the_addons_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let other = tmp.path().join("Addons").join("otra-cosa");
        std::fs::create_dir_all(&other).unwrap();

        assert!(remove_link_target(&other, "acme-airport").is_err());
        assert!(other.is_dir());
    }
}

#[cfg(test)]
mod replace_tests {
    use super::folder_to_remove;

    fn folders(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_same_folder_is_never_removed() {
        let installed = folders(&[r"B:\Community\acme-airport"]);
        assert_eq!(folder_to_remove(Some("acme-airport"), &installed), None);
        assert_eq!(folder_to_remove(Some("Acme-Airport"), &installed), None, "uppercase");
        let names = folders(&["otro", "acme-airport"]);
        assert_eq!(folder_to_remove(Some("acme-airport"), &names), None, "archive with several");
    }

    #[test]
    fn a_new_folder_removes_the_old_one() {
        let installed = folders(&[r"B:\Community\acme-airport-2024"]);
        assert_eq!(folder_to_remove(Some("acme-airport"), &installed), Some("acme-airport"));
    }

    #[test]
    fn without_a_new_package_nothing_is_removed() {
        assert_eq!(folder_to_remove(Some("acme-airport"), &[]), None);
        assert_eq!(folder_to_remove(None, &folders(&["otro"])), None);
        assert_eq!(folder_to_remove(Some("  "), &folders(&["otro"])), None);
    }
}

#[cfg(test)]
mod toggle_tests {
    use super::*;

    /// (04/11) Focus must not look like an update of every addon.
    #[test]
    fn toggling_keeps_the_folder_date() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("addon");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("layout.json"), "{}").unwrap();
        let date = |d: &Path| std::fs::metadata(d).unwrap().modified().unwrap();
        let before = date(&dir);
        std::thread::sleep(std::time::Duration::from_millis(50));

        assert!(toggle_layout_file(&dir, false).unwrap());
        assert!(dir.join("layout.json.disabled").is_file());
        assert_eq!(date(&dir), before);
        assert!(toggle_layout_file(&dir, true).unwrap());
        assert!(dir.join("layout.json").is_file());
        assert_eq!(date(&dir), before);
        // Without changes nothing is touched.
        assert!(!toggle_layout_file(&dir, true).unwrap());
    }
}
