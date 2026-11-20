//! Universal Drag & Drop (v2.1.0).
//!
//! Replaces the previous `install_archive`-only flow with one that
//! supports:
//!
//!   · **GSX profiles** (loose `.ini` / `.py` or inside `.zip`/`.rar`).
//!   · **Community packages** (folders with `manifest.json` inside
//!     `.zip`/`.rar` or `.7z`).
//!   · **Mixed** — one file can have GSX profiles + sceneries.
//!
//! Flow:
//!
//!   1. **Inspect** — the frontend calls `drop_inspect(path)`. We extract
//!      to a persistent tempdir (it lives in `AppState::drop_sessions`) and
//!      classify each item. We return `DropInspection` with the
//!      list of items + `session_id` to reference the tempdir.
//!   2. **Commit** — the frontend shows a selection modal if there is
//!      >1 item. Then it calls `drop_commit(session_id, selected_ids)`
//!      which copies each item to its real destination (GSX folder / Community
//!      folder).
//!   3. **Cleanup** — when the modal closes the frontend calls
//!      `drop_cancel(session_id)` to release the tempdir.
//!      Auto-cleanup after 10 min without a commit as a safety net.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use tempfile::TempDir;

/// Pending drop session. We keep the `TempDir` alive until
/// commit/cancel — when the TempDir is dropped, its files are deleted.
pub struct DropSession {
    pub _tempdir: Option<TempDir>,
    pub archive_path: String,
    pub items: Vec<DropItem>,
    pub created_at: std::time::Instant,
    /// (v8.3) Password with which extraction succeeded (the one received or one of the
    /// known ones). `save_external` re-extracts the original with it.
    pub password: Option<String>,
}

/// Holder in AppState. Sync Mutex because it is only touched from sync tauri
/// commands (short ones), no I/O is done inside the lock.
#[derive(Default)]
pub struct DropSessions(pub Mutex<HashMap<String, DropSession>>);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DropItem {
    /// "gsx_profile" | "community_package" | "pmdg_livery" | "ifly_livery" |
    /// "pmdg_config" | "ifly_config" | (v8.3) "external_content" (nothing goes to
    /// MSFS: everything is saved in the folder the user chooses) |
    /// "external_rest" (what is left over alongside MSFS content: exe, readme…).
    pub kind: String,
    /// Texto humano enriquecido: "EDDF · Aerosoft (VDGS · python handler)".
    pub label: String,
    /// Detected ICAO (only for gsx_profile and community_package).
    pub icao: Option<String>,
    /// (v2.1.1) Detected variants: ["vdgs", "novdgs", "handler",
    /// "es", "v2", ...]. It lets the UI show differentiated chips
    /// when a .zip brings several copies of the same profile.
    pub variants: Vec<String>,
    /// Absolute path of the extracted file (or the original if it
    /// was not extracted). The commit uses it.
    pub source_path: String,
    /// Relative path inside the original archive — to show to the
    /// user, not to open.
    pub relative_path: String,
    /// Size in bytes — to show to the user.
    pub size_bytes: u64,
    /// (v2.1.1) First relevant lines of the .ini (comments,
    /// sections) — useful to tell apart variants that only differ
    /// in content but share a name.
    pub description: Option<String>,
    /// (v8.3) Checked by default in the modal. Everything yes, except an
    /// `external_rest` without executables (e.g. only a readme).
    pub preselect: bool,
}

/// (v8.3) Result of saving external content in the user's folder.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedExternal {
    /// Folder created (or file copied, if `is_file`).
    pub path: String,
    pub is_file: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DropInspection {
    pub session_id: String,
    /// Original path of the dropped file.
    pub archive_path: String,
    /// List of detected items. Empty → the file is not valid.
    pub items: Vec<DropItem>,
    /// True if the file was a loose .ini/.py. The frontend can
    /// skip the modal and install directly.
    pub is_single: bool,
    /// (v5.2.0) True if what was dropped was a FOLDER (not a file). The
    /// frontend does NOT offer "delete the original" in this case.
    #[serde(default)]
    pub is_folder: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DropCommitReport {
    pub installed_gsx: Vec<String>,
    pub installed_packages: Vec<String>,
    /// (v6.1) Aircraft configs (iFly/PMDG) installed in their `work` folder.
    #[serde(default)]
    pub installed_configs: Vec<String>,
    /// (v6.2.45) Liveries PMDG/iFly instaladas en Community (formato abierto).
    #[serde(default)]
    pub installed_liveries: Vec<String>,
    /// (v7.2.0) Absolute paths of the Community PACKAGES created for the
    /// liveries (`pmdg-livery-*` / `ifly-livery-*`), one per touched package.
    /// Unlike `installed_liveries` (human labels), this carries the real
    /// folder → the flightsim.to update tracking uses it to
    /// register each livery by its `folder_name` (same as installed_packages).
    #[serde(default)]
    pub installed_livery_packages: Vec<String>,
    pub errors: Vec<String>,
}

/// Inspects the dropped file and returns the list of installable items
/// inside. It creates a session that keeps the tempdir.
pub fn inspect(
    archive_path: &Path,
    password: Option<&str>,
    sessions: &DropSessions,
) -> anyhow::Result<DropInspection> {
    tracing::info!(target: "drop", "inspect: path={}", archive_path.display());
    cleanup_stale(sessions);
    if !archive_path.exists() {
        anyhow::bail!("{}", crate::tr!("dropInstall.pathNotExist", path = archive_path.display()));
    }

    let session_id = uuid::Uuid::new_v4().to_string();
    let archive_str = archive_path.to_string_lossy().into_owned();

    // (v5.2.0) Dragged FOLDER: we scan it directly (without
    // extracting) and route its packages to Community and/or profiles to GSX.
    // Same for MSFS 2020 and 2024.
    if archive_path.is_dir() {
        let mut items = scan_extracted(archive_path)?;
        if items.is_empty() {
            anyhow::bail!("{}", crate::tr!("dropInstall.folderNoContent"));
        }
        label_external(&mut items, archive_path);
        let is_single = items.len() == 1;
        let session = DropSession {
            _tempdir: None,
            archive_path: archive_str.clone(),
            items: items.clone(),
            created_at: std::time::Instant::now(),
            password: None,
        };
        sessions
            .0
            .lock()
            .map_err(|e| anyhow::anyhow!("{}", crate::tr!("dropInstall.mutexPoisoned", e = e)))?
            .insert(session_id.clone(), session);
        tracing::info!(
            target: "drop",
            "session {} created from FOLDER with {} items",
            session_id, items.len()
        );
        return Ok(DropInspection {
            session_id,
            archive_path: archive_str,
            items,
            is_single,
            is_folder: true,
        });
    }

    let ext = archive_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    tracing::info!(target: "drop", "extension detectada: .{}", ext);

    // Loose .ini / .py → a single item, without extraction.
    if ext == "ini" || ext == "py" {
        // For loose files there is no real extract_root — we use the
        // file's parent as a reference to compute relative.
        let root = archive_path.parent().unwrap_or(Path::new(""));
        let item = classify_gsx_file(archive_path, root)?;
        let session = DropSession {
            _tempdir: None,
            archive_path: archive_str.clone(),
            items: vec![item.clone()],
            created_at: std::time::Instant::now(),
            password: None,
        };
        sessions
            .0
            .lock()
            .map_err(|e| anyhow::anyhow!("{}", crate::tr!("dropInstall.mutexPoisoned", e = e)))?
            .insert(session_id.clone(), session);
        tracing::info!(
            target: "drop",
            "session {} created with 1 item (standalone GSX): {}",
            session_id, item.label
        );
        return Ok(DropInspection {
            session_id,
            archive_path: archive_str,
            items: vec![item],
            is_single: true,
            is_folder: false,
        });
    }

    // (v6.2.56) LOOSE app / installer (.exe/.msi/...) → does NOT go to Community; the
    // front end will ask for a folder. A single item, without extraction.
    if is_executable(archive_path) {
        let item = external_file_item(archive_path);
        let session = DropSession {
            _tempdir: None,
            archive_path: archive_str.clone(),
            items: vec![item.clone()],
            created_at: std::time::Instant::now(),
            password: None,
        };
        sessions
            .0
            .lock()
            .map_err(|e| anyhow::anyhow!("{}", crate::tr!("dropInstall.mutexPoisoned", e = e)))?
            .insert(session_id.clone(), session);
        return Ok(DropInspection {
            session_id,
            archive_path: archive_str,
            items: vec![item],
            is_single: true,
            is_folder: false,
        });
    }

    // .zip / .rar / .7z → extraer y enumerar.
    if !matches!(ext.as_str(), "zip" | "rar" | "7z") {
        anyhow::bail!("{}", crate::tr!("dropInstall.unsupportedExt", ext = ext));
    }

    let tempdir = tempfile::tempdir()
        .map_err(|e| anyhow::anyhow!("{}", crate::tr!("dropInstall.tempdirFailed", e = e)))?;
    let temp_path = tempdir.path().to_path_buf();
    tracing::info!(
        target: "drop",
        "extrayendo .{} a {}",
        ext, temp_path.display()
    );

    // (v7) Disk SPACE check BEFORE extracting. A high-fidelity addon
    // can weigh >12 GB uncompressed (e.g. the TFDi MD-11); if it does not
    // fit, extraction dies halfway with a cryptic "rar extract: Write
    // error". We estimate the real size (uncompressed sum, only reads headers)
    // and, if there is not enough space, we warn clearly with a sentinel that the frontend
    // formats as GB. Only RAR/ZIP are estimated cheaply; .7z skips the proactive check.
    if let Some(needed) = estimate_uncompressed(archive_path, &ext, password) {
        if let Some(free) = free_disk_bytes(&temp_path) {
            let margin: u64 = 1024 * 1024 * 1024; // 1 GB cushion (FS + copy to Community)
            if free < needed.saturating_add(margin) {
                tracing::warn!(
                    target: "drop",
                    "not enough space to extract: needs {} bytes, {} free",
                    needed, free
                );
                anyhow::bail!("NO_SPACE:{needed}:{free}");
            }
            tracing::info!(
                target: "drop",
                "espacio OK: necesita {} bytes, libres {}",
                needed, free
            );
        }
    }

    let do_extract = |pw: Option<&str>| match ext.as_str() {
        "zip" => extract_zip(archive_path, &temp_path, pw),
        "rar" => extract_rar(archive_path, &temp_path, pw),
        "7z" => extract_7z(archive_path, &temp_path, pw),
        _ => unreachable!(),
    };
    let mut extract_result = do_extract(password);
    // (v8.3) The key that worked (the one received or a known one) stays in the
    // session: `save_external` re-extracts the original with it.
    let mut used_password = password.map(str::to_string);
    // (v6.2.42 / v7) If it failed because of a password, we AUTOMATICALLY try the known
    // passwords (e.g. Skybound's, "https://skybound.cx") before asking
    // for it. Now it also runs when a `password` already came (the one
    // Skybound reads from the entry): if that fails, the known list is the fallback
    // — so a download from the embedded browser installs without asking for a key.
    if extract_result.is_err() {
        for pw in crate::install::known_archive_passwords() {
            // Do not retry the SAME key that already failed.
            if password == Some(pw) {
                continue;
            }
            // Clean up what was half-extracted before retrying.
            if let Ok(rd) = std::fs::read_dir(&temp_path) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        let _ = std::fs::remove_dir_all(&p);
                    } else {
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
            let r = do_extract(Some(pw));
            if r.is_ok() {
                tracing::info!(target: "drop", "extraction OK with known password");
                extract_result = r;
                used_password = Some(pw.to_string());
                break;
            }
        }
    }
    if let Err(e) = extract_result {
        let msg = e.to_string().to_lowercase();
        // (v7) Write failure midway through extraction → backstop of the proactive
        // check (which skips .7z or when it could not list, like the MD-11). It covers
        // unrar ("Write error"), and Windows' StorageFull io that zip/7z emit
        // ("not enough space" / "os error 112"). KEY: we only call it "disk
        // full" if the free space NOW is really insufficient — so a
        // write failure from ANOTHER cause (antivirus blocking a freshly
        // written file, permission, transient IO) with plenty of disk is NOT
        // reported as lack of space (avoids the contradictory message
        // "needs 3 GB and you have 200 GB"). When the disk fills up, `free` ≈ 0 at
        // the moment of failure, so the gate tells them apart reliably.
        let looks_write = msg.contains("write error")
            || msg.contains("write failed")
            || msg.contains("no space")
            || msg.contains("not enough space")
            || msg.contains("storagefull")
            || msg.contains("disk full")
            || msg.contains("os error 112"); // ERROR_DISK_FULL (Windows)
        if looks_write {
            let free = free_disk_bytes(&temp_path);
            let needed = estimate_uncompressed(archive_path, &ext, password);
            let margin: u64 = 1024 * 1024 * 1024; // 1 GB
            // Confirm disk full: free < needed+margin. With needed=None
            // (could not be estimated) it collapses to free < 1 GB, which only holds
            // when the disk is truly full. If we could not read the disk
            // (free=None) we do NOT claim "no space".
            let is_full = free.map_or(false, |f| f < needed.unwrap_or(0).saturating_add(margin));
            if is_full {
                tracing::warn!(target: "drop", "extraction failed due to full disk: {}", msg);
                anyhow::bail!("NO_SPACE:{}:{}", needed.unwrap_or(0), free.unwrap_or(0));
            }
        }
        // (v5.2.0) If the failure is due to a password, we return a sentinel
        // that the frontend recognizes to ask for it (or warn that it is wrong).
        let pw_related = msg.contains("password")
            || msg.contains("encrypted")
            || msg.contains("decrypt")
            || msg.contains("wrong");
        if pw_related {
            if password.is_some() {
                anyhow::bail!("WRONG_PASSWORD");
            }
            anyhow::bail!("NEEDS_PASSWORD");
        }
        return Err(e);
    }
    tracing::info!(target: "drop", "extraction completed");

    // (v6.2.46) Flatten nested archives (zip-of-zips): flightsim.to
    // livery packs come as a container .zip with one .zip per registration.
    // Only on the TEMP (never on user folders).
    flatten_nested_archives(&temp_path);

    let mut items = scan_extracted(&temp_path)?;
    label_external(&mut items, archive_path);
    tracing::info!(
        target: "drop",
        "scan: {} items detectados ({} GSX + {} Community + {} otros)",
        items.len(),
        items.iter().filter(|i| i.kind == "gsx_profile").count(),
        items.iter().filter(|i| i.kind == "community_package").count(),
        items
            .iter()
            .filter(|i| !matches!(i.kind.as_str(), "gsx_profile" | "community_package"))
            .count(),
    );

    let session = DropSession {
        _tempdir: Some(tempdir),
        archive_path: archive_str.clone(),
        items: items.clone(),
        created_at: std::time::Instant::now(),
        password: used_password,
    };
    sessions
        .0
        .lock()
        .map_err(|e| anyhow::anyhow!("{}", crate::tr!("dropInstall.mutexPoisoned", e = e)))?
        .insert(session_id.clone(), session);

    Ok(DropInspection {
        session_id,
        archive_path: archive_str,
        items,
        is_single: false,
        is_folder: false,
    })
}

/// Installs the selected items. `selected_paths` must contain
/// the (absolute) `source_path`s of the items to install.
///
/// (v2.2.0) When finished (with or without errors), it DELETES the session and its
/// associated tempdir. Before, the tempdir hung around until the
/// 10-min timeout or an explicit drop_cancel, which did not always
/// happen if the UI did something unexpected.
pub fn commit(
    session_id: &str,
    selected_paths: &[String],
    community_path: &Path,
    // (v6.1) User's active MSFS version (`pref_sim_version` contains
    // "2024"). It decides the `work` state folder of the iFly/PMDG configs.
    prefer_2024: bool,
    sessions: &DropSessions,
) -> anyhow::Result<DropCommitReport> {
    tracing::info!(
        target: "drop",
        "commit: session={} ({} items seleccionados)",
        session_id, selected_paths.len()
    );

    let items = {
        let map = sessions
            .0
            .lock()
            .map_err(|e| anyhow::anyhow!("{}", crate::tr!("dropInstall.mutexPoisoned", e = e)))?;
        match map.get(session_id) {
            Some(s) => s.items.clone(),
            None => anyhow::bail!("{}", crate::tr!("dropInstall.sessionMissing", id = session_id)),
        }
    };

    let mut report = DropCommitReport {
        installed_gsx: Vec::new(),
        installed_packages: Vec::new(),
        installed_configs: Vec::new(),
        installed_liveries: Vec::new(),
        installed_livery_packages: Vec::new(),
        errors: Vec::new(),
    };

    // (v6.2.45) Livery manager packages touched in this commit → at the
    // end we regenerate their `layout.json` ONCE (even if
    // several liveries are installed in the same package).
    let mut livery_pkgs_to_relayout: Vec<PathBuf> = Vec::new();

    for path_str in selected_paths {
        let Some(item) = items.iter().find(|i| i.source_path == *path_str) else {
            report
                .errors
                .push(crate::tr!("dropInstall.itemNotInSession", path = path_str));
            tracing::warn!(target: "drop", "item not in session: {}", path_str);
            continue;
        };
        match item.kind.as_str() {
            "gsx_profile" => match install_gsx(&PathBuf::from(&item.source_path)) {
                Ok(dest) => {
                    tracing::info!(
                        target: "drop",
                        "GSX instalado: {} → {}",
                        item.label, dest
                    );
                    report.installed_gsx.push(dest);
                }
                Err(e) => {
                    tracing::error!(target: "drop", "GSX failed ({}): {}", item.label, e);
                    report.errors.push(format!("{}: {}", item.label, e));
                }
            },
            "ifly_config" | "pmdg_config" => {
                match install_addon_config(
                    &PathBuf::from(&item.source_path),
                    &item.kind,
                    prefer_2024,
                ) {
                    Ok(dest) => {
                        tracing::info!(
                            target: "drop",
                            "aircraft config installed: {} → {}",
                            item.label, dest
                        );
                        report.installed_configs.push(dest);
                    }
                    Err(e) => {
                        tracing::error!(target: "drop", "config failed ({}): {}", item.label, e);
                        report.errors.push(format!("{}: {}", item.label, e));
                    }
                }
            }
            "pmdg_livery" | "ifly_livery" => {
                let src_dir = PathBuf::from(&item.source_path);
                match crate::pmdg_install::install_livery(&src_dir, community_path) {
                    Ok(manager) => {
                        tracing::info!(
                            target: "drop",
                            "livery instalada: {} → {}",
                            item.label, manager.display()
                        );
                        report.installed_liveries.push(item.label.clone());
                        if !livery_pkgs_to_relayout.contains(&manager) {
                            livery_pkgs_to_relayout.push(manager);
                        }
                    }
                    Err(e) => {
                        tracing::error!(target: "drop", "livery failed ({}): {}", item.label, e);
                        report.errors.push(format!("{}: {}", item.label, e));
                    }
                }
            }
            "community_package" => {
                let src_dir = PathBuf::from(&item.source_path);
                match install_community_package(&src_dir, community_path) {
                    Ok(dest) => {
                        tracing::info!(
                            target: "drop",
                            "Community instalado: {} → {}",
                            item.label, dest
                        );
                        report.installed_packages.push(dest);
                    }
                    Err(e) => {
                        tracing::error!(
                            target: "drop",
                            "Community failed ({}): {}",
                            item.label, e
                        );
                        report.errors.push(format!("{}: {}", item.label, e));
                    }
                }
            }
            other => {
                tracing::warn!(target: "drop", "tipo no instalable: {}", other);
                report
                    .errors
                    .push(crate::tr!("dropInstall.notInstallableType", kind = item.kind));
            }
        }
    }

    // (v6.2.45) Regenerate the layout.json of each touched manager package, once,
    // after copying all the selected liveries.
    for pkg in &livery_pkgs_to_relayout {
        if let Err(e) = crate::pmdg_install::regenerate_layout(pkg) {
            tracing::error!(target: "drop", "layout.json failed ({}): {}", pkg.display(), e);
            report
                .errors
                .push(format!("layout.json {}: {}", pkg.display(), e));
        }
    }

    // (v7.2.0) We expose the liveries' package folders (already
    // deduplicated in `livery_pkgs_to_relayout`) so the flightsim.to update
    // tracking registers them by `folder_name`.
    report.installed_livery_packages = livery_pkgs_to_relayout
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();

    // (v2.2.0) Explicit cleanup of the tempdir + session after commit.
    // The TempDir is removed from the filesystem when we drop() it
    // (it comes from `tempfile::TempDir`). Removing it from the HashMap frees
    // memory + triggers the cascading cleanup.
    if let Ok(mut map) = sessions.0.lock() {
        if let Some(removed) = map.remove(session_id) {
            tracing::info!(
                target: "drop",
                "cleanup: tempdir + session {} removed ({} extracted files freed)",
                session_id, removed.items.len()
            );
        }
    }

    Ok(report)
}

pub fn cancel(session_id: &str, sessions: &DropSessions) {
    tracing::info!(target: "drop", "cancel: session={}", session_id);
    if let Ok(mut map) = sessions.0.lock() {
        map.remove(session_id);
    }
}

/// Cleans up sessions that have gone > 10 min without commit/cancel. Called
/// periodically from a timer in lib.rs (best-effort, not critical).
#[allow(dead_code)]
pub fn cleanup_stale(sessions: &DropSessions) {
    if let Ok(mut map) = sessions.0.lock() {
        let now = std::time::Instant::now();
        map.retain(|_, s| now.duration_since(s.created_at).as_secs() < 600);
    }
}

// =============================================================================
// Extraction
// =============================================================================

fn extract_zip(src: &Path, dest: &Path, password: Option<&str>) -> anyhow::Result<()> {
    let file = std::fs::File::open(src)?;
    let mut archive = zip::ZipArchive::new(file)?;
    match password {
        None => archive
            .extract(dest)
            .map_err(|e| anyhow::anyhow!("zip extract: {e}"))?,
        Some(pw) => {
            // Manual extraction with per-entry decryption (ZipCrypto/AES).
            for i in 0..archive.len() {
                let mut entry = archive
                    .by_index_decrypt(i, pw.as_bytes())
                    .map_err(|e| anyhow::anyhow!("zip decrypt: {e}"))?;
                let Some(rel) = entry.enclosed_name() else { continue };
                let out = dest.join(rel);
                if entry.is_dir() {
                    std::fs::create_dir_all(&out)?;
                } else {
                    if let Some(parent) = out.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    let mut sink = std::fs::File::create(&out)?;
                    std::io::copy(&mut entry, &mut sink)?;
                }
            }
        }
    }
    Ok(())
}

/// Free bytes on the volume where `path` lives. The path may not exist yet
/// (we go up to the existing ancestor — what matters is the volume). `None` if
/// it could not be queried (we do not block extraction for that).
#[cfg(windows)]
fn free_disk_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut dir = path.to_path_buf();
    while !dir.exists() {
        if !dir.pop() {
            return None;
        }
    }
    let wide: Vec<u16> = dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free_avail: u64 = 0;
    // SAFETY: `wide` is NUL-terminated and lives for the duration of the call; `free_avail`
    // is a valid u64 on the stack.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free_avail), None, None).ok()? };
    Some(free_avail)
}
#[cfg(not(windows))]
fn free_disk_bytes(_path: &Path) -> Option<u64> {
    None
}

/// TOTAL uncompressed size of the archive (to check space before
/// extracting). RAR and ZIP are listed cheaply (headers only, no decompression); .7z
/// does not easily expose the sum → `None` (the proactive check is skipped, but
/// the reactive backstop on "Write error" still covers a full disk).
fn estimate_uncompressed(archive: &Path, ext: &str, password: Option<&str>) -> Option<u64> {
    match ext {
        "rar" => {
            let opened = match password {
                Some(pw) => unrar::Archive::with_password(archive, pw).open_for_listing(),
                None => unrar::Archive::new(archive).open_for_listing(),
            }
            .ok()?;
            let mut total: u64 = 0;
            for e in opened {
                match e {
                    Ok(h) => total = total.saturating_add(h.unpacked_size),
                    // An unreadable header stops the count; we return what was summed
                    // (better a partial estimate than none).
                    Err(_) => break,
                }
            }
            Some(total)
        }
        "zip" => {
            let f = std::fs::File::open(archive).ok()?;
            let mut z = zip::ZipArchive::new(f).ok()?;
            let mut total: u64 = 0;
            for i in 0..z.len() {
                if let Ok(e) = z.by_index(i) {
                    total = total.saturating_add(e.size());
                }
            }
            Some(total)
        }
        _ => None,
    }
}

pub(crate) fn rar_entry_path_is_unsafe(p: &Path) -> bool {
    use std::path::Component;
    if p.is_absolute() {
        return true;
    }
    for c in p.components() {
        match c {
            Component::ParentDir => return true,
            Component::Prefix(_) => return true,
            Component::Normal(s) => {
                if let Some(s) = s.to_str() {
                    if s.contains(':') {
                        return true;
                    }
                }
            }
            _ => {}
        }
    }
    false
}

fn extract_rar(src: &Path, dest: &Path, password: Option<&str>) -> anyhow::Result<()> {
    let mut iter = match password {
        Some(pw) => unrar::Archive::with_password(src, pw)
            .open_for_processing()
            .map_err(|e| anyhow::anyhow!("rar open: {e}"))?,
        None => unrar::Archive::new(src)
            .open_for_processing()
            .map_err(|e| anyhow::anyhow!("rar open: {e}"))?,
    };
    loop {
        let header = match iter.read_header() {
            Ok(Some(h)) => h,
            Ok(None) => break,
            Err(e) => anyhow::bail!("rar read header: {e}"),
        };
        if rar_entry_path_is_unsafe(&header.entry().filename) {
            tracing::warn!(
                target: "drop",
                "entrada RAR con ruta insegura omitida: {}",
                header.entry().filename.display()
            );
            iter = header
                .skip()
                .map_err(|e| anyhow::anyhow!("rar skip: {e}"))?;
            continue;
        }
        iter = header
            .extract_with_base(dest)
            .map_err(|e| anyhow::anyhow!("rar extract: {e}"))?;
    }
    Ok(())
}

fn extract_7z(src: &Path, dest: &Path, password: Option<&str>) -> anyhow::Result<()> {
    // (v7) Uses the shared anti-"7z-slip" guard (rejects `..`/absolute/
    // drive entries) — the crate's default extractor does not validate paths.
    match password {
        Some(pw) => {
            let file = std::fs::File::open(src).map_err(|e| anyhow::anyhow!("7z open: {e}"))?;
            sevenz_rust2::decompress_with_extract_fn_and_password(
                file,
                dest,
                sevenz_rust2::Password::from(pw),
                crate::install::safe_7z_entry,
            )
            .map_err(|e| anyhow::anyhow!("7z extract: {e}"))?;
        }
        None => sevenz_rust2::decompress_file_with_extract_fn(src, dest, crate::install::safe_7z_entry)
            .map_err(|e| anyhow::anyhow!("7z extract: {e}"))?,
    }
    Ok(())
}

// =============================================================================
// Aplanado de archivos anidados (zip-of-zips)
// =============================================================================

fn is_archive_ext(p: &Path) -> bool {
    matches!(
        p.extension()
            .and_then(|s| s.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("zip") | Some("rar") | Some("7z")
    )
}

fn extract_any(src: &Path, dest: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dest)?;
    match src
        .extension()
        .and_then(|s| s.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("zip") => extract_zip(src, dest, None),
        Some("rar") => extract_rar(src, dest, None),
        Some("7z") => extract_7z(src, dest, None),
        _ => anyhow::bail!("{}", crate::tr!("drop.unsupportedExtension")),
    }
}

/// Directories that contain `manifest.json` (Community packages). Their
/// internal files are NOT flattened (they could be package assets).
fn collect_manifest_dirs(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in walkdir::WalkDir::new(root).into_iter().flatten() {
        if entry.file_type().is_file() && entry.file_name() == "manifest.json" {
            if let Some(p) = entry.path().parent() {
                out.push(p.to_path_buf());
            }
        }
    }
    out
}

/// (v6.2.46) Extracts in place every nested `.zip/.rar/.7z` that is NOT inside
/// a Community package, and iterates until none are left (safety cap).
/// It must only be called on a TEMPORARY directory — never on the
/// user's folders, because it deletes the compressed files after extracting them.
fn flatten_nested_archives(root: &Path) {
    let mut failed: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    for _ in 0..128 {
        let manifest_dirs = collect_manifest_dirs(root);
        let next = walkdir::WalkDir::new(root)
            .into_iter()
            .flatten()
            .map(|e| e.path().to_path_buf())
            .find(|p| {
                p.is_file()
                    && !failed.contains(p)
                    && is_archive_ext(p)
                    && !manifest_dirs.iter().any(|d| p.starts_with(d))
            });
        let Some(arc) = next else { break };
        let parent = arc.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| root.to_path_buf());
        let stem = arc
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("nested")
            .to_string();
        let mut dest = parent.join(&stem);
        let mut n = 1;
        while dest.exists() {
            dest = parent.join(format!("{stem}_{n}"));
            n += 1;
        }
        match extract_any(&arc, &dest) {
            Ok(()) => {
                let _ = std::fs::remove_file(&arc);
                tracing::info!(
                    target: "drop",
                    "nested archive extracted: {} → {}",
                    arc.display(), dest.display()
                );
            }
            Err(e) => {
                tracing::warn!(
                    target: "drop",
                    "no pude extraer anidado {}: {} (se ignora)",
                    arc.display(), e
                );
                failed.insert(arc);
            }
        }
    }
}

// =============================================================================
// Scan + classify
// =============================================================================

fn scan_extracted(root: &Path) -> anyhow::Result<Vec<DropItem>> {
    let mut items = Vec::new();
    // Step 1 — find ALL the Community manifest.json files.
    let mut community_dirs: Vec<PathBuf> = Vec::new();
    for entry in walkdir::WalkDir::new(root) {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        if !entry.file_type().is_file() {
            continue;
        }
        if entry.file_name() != "manifest.json" {
            continue;
        }
        if let Some(parent) = entry.path().parent() {
            community_dirs.push(parent.to_path_buf());
        }
    }
    tracing::debug!(
        target: "drop",
        "scan: {} manifest.json encontrados",
        community_dirs.len()
    );

    for dir in &community_dirs {
        match classify_community_dir(dir, root) {
            Ok(item) => items.push(item),
            Err(e) => {
                tracing::warn!(
                    target: "drop",
                    "invalid manifest in {}: {}",
                    dir.display(), e
                );
            }
        }
    }

    // (v6.2.48) PMDG/iFly liveries detected BEFORE the `.ini` scan — so
    // their internal `.ini` files can be excluded. We exclude those that live inside a
    // Community package (with a manifest): they are installed with it.
    let liveries: Vec<crate::pmdg_install::LiveryInfo> =
        crate::pmdg_install::find_liveries(root)
            .into_iter()
            .filter(|liv| !community_dirs.iter().any(|d| liv.path.starts_with(d)))
            .collect();
    let livery_dirs: Vec<PathBuf> = liveries.iter().map(|l| l.path.clone()).collect();

    // Step 2 — GSX .ini/.py. We exclude those INSIDE a
    // community_dir or a livery.
    for entry in walkdir::WalkDir::new(root) {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let ext = entry
            .path()
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext != "ini" && ext != "py" {
            continue;
        }
        // (v6.2.48) An `.ini` INSIDE a livery (e.g. `options.ini`) is NOT a
        // `work` config: it is part of the livery and is installed WITH it into
        // Community (PMDG reads it from there). The `.ini` that goes to `work\Aircraft` is
        // the one named with the REGISTRATION, which comes LOOSE (outside the livery).
        if livery_dirs.iter().any(|d| entry.path().starts_with(d)) {
            continue;
        }
        if community_dirs.iter().any(|d| entry.path().starts_with(d)) {
            // (v6.1) .ini files INSIDE a package normally go with it to
            // Community. EXCEPTION: iFly/PMDG aircraft configs (by content
            // signature) — those we DO separate and route to the addon's
            // `work` folder. This is the case for livery packs that bring the iFly
            // .ini inside: the texturing goes to Community and the config to `work`.
            if ext == "ini" {
                let owner = detect_ini_owner(entry.path());
                if owner == "ifly_config" || owner == "pmdg_config" {
                    if let Ok(item) = classify_gsx_file(entry.path(), root) {
                        items.push(item);
                    }
                }
            }
            continue;
        }
        if let Ok(item) = classify_gsx_file(entry.path(), root) {
            items.push(item);
        }
    }

    // Step 3 (v6.2.45) — PMDG/iFly liveries in open format (one per item).
    for liv in &liveries {
        items.push(livery_to_item(liv, root));
    }

    // Step 4 (v8.3) — what does NOT go to MSFS (apps, installers, navdata,
    // readmes…). With no MSFS content → ONE `external_content` item: the whole file
    // is saved in the folder the user chooses. With MSFS content → one
    // `external_rest` item with what is left over, checked by default only if it brings
    // executables (a loose readme does not deserve asking for a folder).
    let has_msfs_content = !items.is_empty();
    let claimed: Vec<PathBuf> = items.iter().map(|i| PathBuf::from(&i.source_path)).collect();
    let leftovers = leftover_files(root, &claimed);
    if !leftovers.is_empty() {
        items.push(external_item(root, &leftovers, has_msfs_content));
    }

    // A06: variants with the same destination → only preselect the first one.
    {
        let mut seen_folders = std::collections::HashSet::new();
        for item in items.iter_mut() {
            if item.kind != "community_package" { continue; }
            let dest = PathBuf::from(&item.source_path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !seen_folders.insert(dest) {
                item.preselect = false;
            }
        }
    }

    // (v2.1.1) Sort items by relative_path so the variants
    // of the same profile are visually grouped.
    items.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

    Ok(items)
}

// =============================================================================
// (v8.3) Content that does not go to MSFS → user's folder
// =============================================================================

/// Windows executable / installer (by extension).
fn is_executable(p: &Path) -> bool {
    matches!(
        p.extension()
            .and_then(|s| s.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("exe" | "msi" | "msix" | "msixbundle" | "appx" | "bat" | "cmd")
    )
}

/// Files that contribute nothing (Windows/macOS metadata, web shortcuts):
/// they neither count as "rest" nor get copied.
fn is_junk(p: &Path) -> bool {
    if p.components().any(|c| c.as_os_str().eq_ignore_ascii_case("__MACOSX")) {
        return true;
    }
    let name = p
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(name.as_str(), "thumbs.db" | "desktop.ini" | ".ds_store")
        || name.ends_with(".url")
        || name.ends_with(".lnk")
}

/// Files in `root` that belong to no MSFS item (`claimed` are
/// their `source_path`s: package/livery folders or .ini/.py files).
fn leftover_files(root: &Path, claimed: &[PathBuf]) -> Vec<PathBuf> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| !is_junk(p.strip_prefix(root).unwrap_or(p)))
        .filter(|p| !claimed.iter().any(|c| p.starts_with(c)))
        .collect()
}

/// `external_content` / `external_rest` item for the leftover files.
/// `source_path` is the root (unique key in the session); the final label
/// of `external_content` is set by `label_external` with the file's name.
fn external_item(root: &Path, files: &[PathBuf], is_rest: bool) -> DropItem {
    let rel = |p: &Path| p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/");
    let mut exes: Vec<&PathBuf> = files.iter().filter(|p| is_executable(p)).collect();
    // First those with the least depth and those that look like installers.
    exes.sort_by_key(|p| {
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        let installer = name.contains("setup") || name.contains("install");
        (p.components().count(), !installer, name)
    });
    let mut variants: Vec<String> = exes
        .iter()
        .take(3)
        .filter_map(|p| p.file_name().and_then(|s| s.to_str()).map(String::from))
        .collect();
    if exes.len() > 3 {
        variants.push(format!("+{}", exes.len() - 3));
    }
    variants.push(crate::tr!("dropInstall.notForCommunity"));

    let mut listing: Vec<String> = files.iter().map(|p| rel(p)).collect();
    listing.sort();
    const PREVIEW: usize = 15;
    let mut description = listing.iter().take(PREVIEW).cloned().collect::<Vec<_>>().join("\n");
    if listing.len() > PREVIEW {
        description.push_str(&format!("\n… (+{})", listing.len() - PREVIEW));
    }
    let size_bytes = files
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .sum();
    DropItem {
        kind: if is_rest { "external_rest" } else { "external_content" }.to_string(),
        label: if is_rest {
            crate::tr!("dropInstall.restLabel")
        } else {
            root.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string()
        },
        icao: None,
        variants,
        source_path: root.to_string_lossy().into_owned(),
        relative_path: crate::tr!("dropInstall.filesCount", n = files.len()),
        size_bytes,
        description: Some(description),
        preselect: !is_rest || !exes.is_empty(),
    }
}

/// `external_content` of a loose executable (.exe/.msi/…): it is copied as is.
fn external_file_item(file: &Path) -> DropItem {
    let file_name = file.file_name().and_then(|s| s.to_str()).unwrap_or("app.exe").to_string();
    DropItem {
        kind: "external_content".to_string(),
        label: file_name.clone(),
        icao: None,
        variants: vec![file_name, crate::tr!("dropInstall.notForCommunity")],
        source_path: file.to_string_lossy().into_owned(),
        relative_path: crate::tr!("dropInstall.filesCount", n = 1),
        size_bytes: std::fs::metadata(file).map(|m| m.len()).unwrap_or(0),
        description: None,
        preselect: true,
    }
}

/// The `external_content` of a file/folder is named after it (without extension).
fn label_external(items: &mut [DropItem], original: &Path) {
    let stem = if original.is_dir() {
        original.file_name()
    } else {
        original.file_stem()
    }
    .and_then(|s| s.to_str())
    .unwrap_or("")
    .to_string();
    for it in items.iter_mut().filter(|i| i.kind == "external_content") {
        if !stem.is_empty() {
            it.label = stem.clone();
        }
    }
}

/// What `save_external` needs from the session, copied to release the lock
/// and work on a separate thread (extracting/copying can take a while with GBs).
pub struct ExternalJob {
    archive_path: PathBuf,
    password: Option<String>,
    root: PathBuf,
    item: DropItem,
    /// `source_path` of the other items (the MSFS ones) — outside the "rest".
    claimed: Vec<PathBuf>,
}

pub fn external_job(
    session_id: &str,
    source_path: &str,
    sessions: &DropSessions,
) -> anyhow::Result<ExternalJob> {
    let map = sessions
        .0
        .lock()
        .map_err(|e| anyhow::anyhow!("{}", crate::tr!("dropInstall.mutexPoisoned", e = e)))?;
    let s = map
        .get(session_id)
        .ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("dropInstall.sessionMissing", id = session_id)))?;
    let item = s
        .items
        .iter()
        .find(|i| i.source_path == source_path)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("dropInstall.itemNotInSession", path = source_path)))?;
    if !matches!(item.kind.as_str(), "external_content" | "external_rest") {
        anyhow::bail!("{}", crate::tr!("dropInstall.notInstallableType", kind = item.kind));
    }
    let archive_path = PathBuf::from(&s.archive_path);
    let root = match &s._tempdir {
        Some(t) => t.path().to_path_buf(),
        None if archive_path.is_dir() => archive_path.clone(),
        None => archive_path.parent().map(Path::to_path_buf).unwrap_or_default(),
    };
    let claimed = s
        .items
        .iter()
        .filter(|i| i.source_path != source_path)
        .map(|i| PathBuf::from(&i.source_path))
        .collect();
    Ok(ExternalJob { archive_path, password: s.password.clone(), root, item, claimed })
}

/// Saves the external content to `dest_folder` WITHOUT touching Community:
///   · loose executable → copied as is (`is_file`);
///   · compressed archive → the original is RE-EXTRACTED (without opening the .zip files
///     inside: Fenix's navdata, e.g., must stay as a .zip);
///   · dragged folder → copied;
///   · `external_rest` → the leftovers of the extraction are copied.
/// It works in a temporary folder inside the destination and at the end it is given a
/// name: if the archive brings ONE folder, its own is used (avoids
/// "Addon/Addon/…"); otherwise (and always for the "rest"), `name` (or the label).
/// It never overwrites: if the name exists, "Name (2)" is used.
pub fn save_external(
    job: &ExternalJob,
    dest_folder: &Path,
    name: Option<&str>,
) -> anyhow::Result<SavedExternal> {
    std::fs::create_dir_all(dest_folder)?;
    let src = &job.archive_path;
    let is_content = job.item.kind == "external_content";

    if is_content && src.is_file() && !is_archive_ext(src) {
        check_free_space(dest_folder, job.item.size_bytes)?;
        let file_name = src
            .file_name()
            .ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("dropInstall.fileNoName")))?;
        let target = unique_path(&dest_folder.join(file_name));
        std::fs::copy(src, &target)?;
        tracing::info!(target: "drop", "externo copiado: {} → {}", src.display(), target.display());
        return Ok(SavedExternal { path: target.to_string_lossy().into_owned(), is_file: true });
    }

    check_free_space(dest_folder, job.item.size_bytes)?;
    let staging = dest_folder.join(format!(".simfleet-guardando-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&staging)?;
    let filled = if !is_content {
        copy_filtered(&job.root, &staging, &job.claimed)
    } else if src.is_dir() {
        copy_filtered(src, &staging, &[])
    } else {
        extract_original(src, &staging, job.password.as_deref())
    };
    if let Err(e) = filled {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }

    let entries: Vec<PathBuf> = std::fs::read_dir(&staging)?
        .flatten()
        .map(|e| e.path())
        .collect();
    if entries.is_empty() {
        let _ = std::fs::remove_dir_all(&staging);
        anyhow::bail!("{}", crate::tr!("dropInstall.externalEmpty"));
    }
    // The "rest" always carries the addon's name: its only folder is usually
    // generic ("Crack", "Tools").
    let (from, base) = if is_content && entries.len() == 1 && entries[0].is_dir() {
        let n = entries[0].file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        (entries[0].clone(), sanitize_folder_name(&n))
    } else {
        (staging.clone(), sanitize_folder_name(name.unwrap_or(&job.item.label)))
    };
    let target = unique_path(&dest_folder.join(base));
    std::fs::rename(&from, &target)?;
    if from != staging {
        let _ = std::fs::remove_dir_all(&staging);
    }
    tracing::info!(
        target: "drop",
        "externo guardado ({}): {} → {}",
        job.item.kind, src.display(), target.display()
    );
    Ok(SavedExternal { path: target.to_string_lossy().into_owned(), is_file: false })
}

/// Re-extracts the original archive as is (with the session's key and, if
/// it fails, the known ones). Without flattening nested archives.
fn extract_original(src: &Path, dest: &Path, password: Option<&str>) -> anyhow::Result<()> {
    let ext = src
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let run = |pw: Option<&str>| match ext.as_str() {
        "zip" => extract_zip(src, dest, pw),
        "rar" => extract_rar(src, dest, pw),
        "7z" => extract_7z(src, dest, pw),
        other => anyhow::bail!("{}", crate::tr!("dropInstall.unsupportedExt", ext = other)),
    };
    let mut result = run(password);
    if result.is_err() {
        for pw in crate::install::known_archive_passwords() {
            if password == Some(*pw) {
                continue;
            }
            if let Ok(rd) = std::fs::read_dir(dest) {
                for e in rd.flatten() {
                    let p = e.path();
                    let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
                }
            }
            result = run(Some(pw));
            if result.is_ok() {
                break;
            }
        }
    }
    result
}

/// Copies the tree `src` → `dest` skipping junk and whatever hangs off `skip`.
fn copy_filtered(src: &Path, dest: &Path, skip: &[PathBuf]) -> anyhow::Result<()> {
    for path in leftover_files(src, skip) {
        let rel = path.strip_prefix(src).unwrap_or(&path);
        let target = dest.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&path, &target)?;
    }
    Ok(())
}

/// Fails with the sentinel `NO_SPACE:<needed>:<free>` (the frontend
/// formats it) if the destination has no room for `needed` + 256 MB.
fn check_free_space(dest: &Path, needed: u64) -> anyhow::Result<()> {
    const MARGIN: u64 = 256 * 1024 * 1024;
    if let Some(free) = free_disk_bytes(dest) {
        if free < needed.saturating_add(MARGIN) {
            anyhow::bail!("NO_SPACE:{needed}:{free}");
        }
    }
    Ok(())
}

/// `p` if it does not exist; otherwise, "name (2)", "name (3)"… (keeps the extension
/// of files).
fn unique_path(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    let parent = p.parent().unwrap_or(Path::new(""));
    let is_file_like = p.is_file();
    let stem = if is_file_like { p.file_stem() } else { p.file_name() }
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = if is_file_like {
        p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default()
    } else {
        String::new()
    };
    (2..)
        .map(|n| parent.join(format!("{stem} ({n}){ext}")))
        .find(|c| !c.exists())
        .expect("rango infinito")
}

/// Valid folder name on Windows.
fn sanitize_folder_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed: String = collapsed.trim_end_matches(['.', ' ']).chars().take(100).collect();
    let trimmed = trimmed.trim().to_string();
    if trimmed.is_empty() { "SimFleet".to_string() } else { trimmed }
}

/// (v6.2.45) Converts a detected livery into a selectable `DropItem`.
fn livery_to_item(liv: &crate::pmdg_install::LiveryInfo, root: &Path) -> DropItem {
    use crate::pmdg_install::AcType;
    let kind = match liv.ac_type {
        AcType::Pmdg => "pmdg_livery",
        AcType::Ifly => "ifly_livery",
    };
    let relative_path = liv
        .path
        .strip_prefix(root)
        .unwrap_or(&liv.path)
        .to_string_lossy()
        .into_owned();
    let size_bytes = dir_size(&liv.path);
    // Chips: aircraft + variant. The airline (if any) goes in the label.
    let mut variants = vec![liv.ac_key.clone()];
    if let Some(v) = &liv.variant_label {
        variants.push(v.clone());
    }
    let label = match &liv.airline {
        Some(a) => format!("{} · {}", a, liv.ac_key),
        None => format!("{} · {}", liv.name, liv.ac_key),
    };
    DropItem {
        kind: kind.to_string(),
        label,
        icao: None,
        variants,
        source_path: liv.path.to_string_lossy().into_owned(),
        relative_path,
        size_bytes,
        description: None,
        preselect: true,
    }
}

/// Total size (bytes) of a directory, best-effort.
fn dir_size(dir: &Path) -> u64 {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

/// (v2.1.1) Builds a detailed label for a GSX file.
/// Detects variants (VDGS / noVDGS / handler / locale) from:
///   1. Filename suffixes (`-vdgs`, `_novdgs`, `_handler`, `-es`, etc.)
///   2. Subfolder (`novdgs/EDDF.ini` → variant "noVDGS folder")
///   3. Comments at the start of the .ini (`; Variant: VDGS`, etc.)
/// (v6.1) Real owner of a loose `.ini`/`.py`. Before, the app assumed that EVERY
/// `.ini` was a GSX profile and put it in `%APPDATA%\Virtuali\GSX\MSFS` —
/// but sometimes they are aircraft CONFIGS (iFly, PMDG) that go to the package's
/// `work` folder. We detect the owner by the content SIGNATURE (keys/sections
/// specific to each addon), not by the name.
///
///   · iFly: `[CabinAnno]`, `JoystickSensitivity`, `IRU_Alignment`,
///     `IntelligentCruise…`, `Engine_Type=` → `<pkg ifly>/work/`.
///   · PMDG: `[Displays]` + `PFD_…`/`Glass_…`, `LastPosValid` → per-registration
///     to `<pkg pmdg>/work/Aircraft/`.
///   · The rest → GSX profile (original behavior).
fn detect_ini_owner(file_path: &Path) -> &'static str {
    // .py is always a GSX script.
    if file_path.extension().and_then(|s| s.to_str()).map(|e| e.eq_ignore_ascii_case("py")).unwrap_or(false) {
        return "gsx_profile";
    }
    let content = match std::fs::read_to_string(file_path) {
        Ok(s) => s,
        // Algunos .ini de PMDG/iFly traen bytes no-UTF8: leemos lossy.
        Err(_) => match std::fs::read(file_path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(_) => return "unknown_ini",
        },
    };
    let c = content.to_ascii_lowercase();
    // iFly — secciones/claves inconfundibles.
    if c.contains("[cabinanno")
        || c.contains("joysticksensitivity")
        || c.contains("iru_alignment")
        || c.contains("intelligentcruise")
        || c.contains("engine_type=")
        || c.contains("acarsweather")
        || c.contains("soundvolumecockpit")
    {
        return "ifly_config";
    }
    // PMDG — displays/opciones del FMC.
    if c.contains("pfd_")
        || c.contains("glass_pfd")
        || c.contains("lastposvalid")
        || c.contains("[displays]")
        || c.contains("[wxr]")
        || c.contains("[cdu]")
    {
        return "pmdg_config";
    }
    // GSX — typical sections of an airport profile.
    if c.contains("[departure]")
        || c.contains("[arrival]")
        || c.contains("[refueling]")
        || c.contains("[deboarding]")
        || c.contains("[boarding]")
        || c.contains("pushbacktype")
        || c.contains("latitude=")
    {
        return "gsx_profile";
    }
    "unknown_ini"
}

fn classify_gsx_file(file_path: &Path, extract_root: &Path) -> anyhow::Result<DropItem> {
    let file_name = file_path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| crate::tr!("drop.fallbackFile"));
    let stem = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&file_name)
        .to_string();
    let ext = file_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let icao = leading_icao_from_filename(&stem);
    let size = std::fs::metadata(file_path).map(|m| m.len()).unwrap_or(0);

    // (v2.1.1) relative_path bug FIX — before it did strip_prefix
    // on `archive_path.parent()` which is in another directory (Downloads
    // vs Temp), and always failed → fallback to file_name alone. Now
    // strip_prefix on the extract_root (where the file really lives)
    // and we return the FULL path inside the archive (e.g.
    // "novdgs/EDDF-Aerosoft.ini").
    let rel_path: PathBuf = file_path
        .strip_prefix(extract_root)
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|_| PathBuf::from(&file_name));
    let rel = rel_path.to_string_lossy().replace('\\', "/");

    // ─── Variant detection ──────────────────────────────────────────
    let mut variants: Vec<String> = Vec::new();
    let stem_lower = stem.to_ascii_lowercase();

    // By extension.
    if ext == "py" {
        if stem_lower.contains("handler") {
            variants.push("python handler".to_string());
        } else {
            variants.push("python script".to_string());
        }
    }

    // Por filename suffix.
    if stem_lower.contains("novdgs") || stem_lower.contains("no_vdgs") || stem_lower.contains("no-vdgs") {
        variants.push(crate::tr!("dropInstall.withoutVdgs"));
    } else if stem_lower.contains("vdgs") {
        variants.push(crate::tr!("dropInstall.withVdgs"));
    }
    if stem_lower.contains("safedock") {
        variants.push("Safedock".to_string());
    }
    // Locale codes: -es, -en, -de, -fr, -it, -pt
    let locale_re = ["-es", "_es", "-en", "_en", "-de", "_de", "-fr", "_fr"];
    for suffix in locale_re {
        if stem_lower.ends_with(suffix) || stem_lower.contains(&format!("{}-", suffix)) {
            let code = suffix.trim_start_matches(['-', '_']);
            variants.push(crate::tr!("dropInstall.language", code = code.to_ascii_uppercase()));
            break;
        }
    }
    // Inline version: -v1, _v2, etc.
    if let Some(cap) = regex::Regex::new(r"[-_]v(\d+(?:\.\d+)*)")
        .ok()
        .and_then(|r| r.captures(&stem_lower))
    {
        if let Some(v) = cap.get(1) {
            variants.push(format!("v{}", v.as_str()));
        }
    }

    // By subfolder in the archive.
    if let Some(parent_rel) = rel_path.parent() {
        let parent_str = parent_rel.to_string_lossy().to_ascii_lowercase();
        if !parent_str.is_empty() && parent_str != "/" && parent_str != "." {
            // If the subfolder contains VDGS/noVDGS/etc, we already added it
            // above via the filename — we avoid duplicating.
            let normalized_parent = parent_str.replace(['/', '_'], "-");
            if !variants.iter().any(|v| normalized_parent.contains(&v.to_ascii_lowercase())) {
                // We show the subfolder as a variant if it has useful info.
                if normalized_parent.contains("vdgs")
                    || normalized_parent.contains("novdgs")
                    || normalized_parent.contains("safedock")
                    || normalized_parent.contains("aerosoft")
                    || normalized_parent.contains("mkstudios")
                    || normalized_parent.contains("flytampa")
                    || normalized_parent.len() <= 30
                {
                    variants.push(crate::tr!("dropInstall.folder", name = parent_str));
                }
            }
        }
    }

    // ─── Inspect file content (only .ini, first ~2KB) ────────────
    let description = if ext == "ini" {
        read_ini_header(file_path)
    } else {
        None
    };

    // If the content provides "Variant: X" we add it as a variant.
    if let Some(ref desc) = description {
        for line in desc.lines() {
            let lower = line.to_ascii_lowercase();
            if let Some(rest) = lower.strip_prefix(";").and_then(|s| s.trim_start().strip_prefix("variant")).or_else(|| {
                lower.strip_prefix("#").and_then(|s| s.trim_start().strip_prefix("variant"))
            }) {
                let cleaned: String = rest
                    .trim_start_matches([':', '=', ' '])
                    .chars()
                    .take(40)
                    .collect();
                if !cleaned.is_empty() {
                    variants.push(format!("variant: {}", cleaned));
                }
            }
        }
    }

    // Deduplicate.
    variants.dedup();

    // (v6.1) Detects the .ini's real owner (GSX / iFly / PMDG).
    let kind = detect_ini_owner(file_path);

    // ─── Build label ─────────────────────────────────────────────────
    // For aircraft configs the registration/airport ICAO does not apply; the
    // prefix makes clear that it is NOT a GSX profile.
    let prefix = match kind {
        "ifly_config" => Some("iFly"),
        "pmdg_config" => Some("PMDG"),
        _ => None,
    };
    let base_label = match (prefix, &icao) {
        (Some(p), _) => format!("{} · {}", p, file_name),
        (None, Some(i)) => format!("{} · {}", i, file_name),
        (None, None) => file_name.clone(),
    };
    let label = if variants.is_empty() {
        base_label
    } else {
        format!("{}  —  {}", base_label, variants.join(" · "))
    };

    Ok(DropItem {
        kind: kind.to_string(),
        label,
        // The airport ICAO only applies to GSX profiles.
        icao: if kind == "gsx_profile" { icao } else { None },
        variants,
        source_path: file_path.to_string_lossy().into_owned(),
        relative_path: rel,
        size_bytes: size,
        description,
        preselect: true,
    })
}

/// Reads the first bytes of the .ini and returns up to 8 non-empty lines
/// as a description to show to the user.
fn read_ini_header(path: &Path) -> Option<String> {
    use std::io::{BufRead, BufReader};
    let file = std::fs::File::open(path).ok()?;
    let reader = BufReader::new(file);
    let mut lines = Vec::new();
    for line in reader.lines().take(40) {
        let line = line.ok()?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        lines.push(trimmed.to_string());
        if lines.len() >= 8 {
            break;
        }
    }
    if lines.is_empty() {
        return None;
    }
    Some(lines.join("\n"))
}

fn classify_community_dir(dir: &Path, root: &Path) -> anyhow::Result<DropItem> {
    let folder_name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| crate::tr!("drop.fallbackPackage"));
    let manifest_path = dir.join("manifest.json");
    let manifest_text = std::fs::read_to_string(&manifest_path)?;
    let manifest: serde_json::Value = serde_json::from_str(&manifest_text)?;
    let title = manifest
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or(&folder_name)
        .to_string();
    let content_type = manifest
        .get("content_type")
        .and_then(|v| v.as_str())
        .map(String::from);
    let icao = extract_icao(&folder_name).or_else(|| extract_icao(&title));
    let size = directory_size(dir).unwrap_or(0);
    let rel = dir
        .strip_prefix(root)
        .ok()
        .and_then(|p| p.to_str())
        .map(String::from)
        .unwrap_or_else(|| folder_name.to_string());
    let ct = content_type
        .as_deref()
        .map(|s| s.to_string())
        .unwrap_or_else(|| crate::tr!("dropInstall.package"));
    let label = format!("{} ({})", title, ct);
    Ok(DropItem {
        kind: "community_package".to_string(),
        label,
        icao,
        variants: Vec::new(),
        source_path: dir.to_string_lossy().into_owned(),
        relative_path: rel,
        size_bytes: size,
        description: None,
        preselect: true,
    })
}

// =============================================================================
// Install actions
// =============================================================================

fn install_gsx(src: &Path) -> anyhow::Result<String> {
    let folder = gsx_profiles_folder().ok_or_else(|| {
        anyhow::anyhow!("{}", crate::tr!("dropInstall.gsxPathUnresolved"))
    })?;
    std::fs::create_dir_all(&folder)?;
    let file_name = src
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("dropInstall.fileNoName")))?;
    let dest = folder.join(file_name);
    tracing::info!(
        target: "drop",
        "copiando GSX {} → {}",
        src.display(), dest.display()
    );
    crate::user_backup::copy_over(src, &dest, "gsx-profiles")?;
    Ok(dest.to_string_lossy().into_owned())
}

/// (v6.1, extended v6.2.45) Installs an aircraft config (iFly/PMDG) into the
/// `work` folder of its package, inside MSFS's STATE PROFILE (NOT in
/// Community):
///   · iFly  → `<root>/ifly-aircraft-*/work/<file>`
///   · PMDG  → `<root>/pmdg-aircraft-*/work/Aircraft/<registration>.ini`
///     (we name it by the `atc_id` of the adjacent `livery.cfg`, like doguer27's
///     app; with several PMDG variants we prefer the one that already has the registration).
///
/// (v6.2.45) We NO longer assume a single root: we look for the package in ALL the
/// candidate roots (`community::addon_work_roots_all` — `Packages`,
/// `WASM\MSFS2024`, `WASM\MSFS2020`) and install where the addon actually created it.
/// `prefer_2024` only prioritizes the search order.
fn install_addon_config(
    src: &Path,
    kind: &str,
    prefer_2024: bool,
) -> anyhow::Result<String> {
    let file_name = src
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("dropInstall.fileNoName")))?;

    let (prefix, sub): (&str, &[&str]) = match kind {
        "ifly_config" => ("ifly-aircraft", &["work"]),
        "pmdg_config" => ("pmdg-aircraft", &["work", "Aircraft"]),
        other => anyhow::bail!("{}", crate::tr!("dropInstall.unknownConfigKind", kind = other)),
    };

    // (v6.2.46) PMDG with an adjacent `livery.cfg` → DETERMINISTIC path, same as
    // doguer27's app: the aircraft comes from `required_tags`, and the file goes to
    // `<profile2024>\WASM\MSFS2024\{wasm}\work\Aircraft\{atc_id}.ini`. This way we do not
    // depend on which folders exist or on which root another registration landed in.
    if kind == "pmdg_config" {
        if let Some(wasm) = src
            .parent()
            .and_then(crate::pmdg_install::pmdg_wasm_from_dir)
        {
            if let Some(root2024) = crate::community::pmdg_2024_work_root() {
                let dest_dir = root2024.join(wasm).join("work").join("Aircraft");
                std::fs::create_dir_all(&dest_dir)?;
                let dest_name = src
                    .parent()
                    .and_then(crate::pmdg_install::atc_id_in_dir)
                    .filter(|id| !id.is_empty())
                    .map(|id| format!("{id}.ini"))
                    .unwrap_or_else(|| file_name.to_string_lossy().into_owned());
                let dest = dest_dir.join(&dest_name);
                crate::user_backup::copy_over(src, &dest, "aircraft-configs")?;
                tracing::info!(
                    target: "drop",
                    "config PMDG (determinista, {wasm}) {} → {}",
                    src.display(), dest.display()
                );
                return Ok(dest.to_string_lossy().into_owned());
            }
        }
    }

    // (v6.2.54) iFly: the `work` folder depends on the ACTIVE MSFS VERSION:
    //   · 2024 → `<profile 2024>\WASM\MSFS2020\ifly-aircraft-*\work`
    //   · 2020 → `<profile 2020>\Packages\ifly-aircraft-*\work`
    // (Previous BUG: on 2024 it landed in the 2020 profile's `Packages`.) We resolve the
    // root by version with `addon_work_root(prefer_2024)`, take the iFly folder's
    // name from wherever it exists (it is the same in both versions) and create
    // the folder if it is not there yet.
    if kind == "ifly_config" {
        if let Some(vroot) = crate::community::addon_work_root(prefer_2024) {
            let ifly_name = crate::community::addon_work_roots_all()
                .iter()
                .filter_map(|r| std::fs::read_dir(r).ok())
                .flatten()
                .flatten()
                .find_map(|e| {
                    let n = e.file_name();
                    let is_ifly = n
                        .to_str()
                        .map(|s| s.to_ascii_lowercase().starts_with("ifly-aircraft"))
                        .unwrap_or(false);
                    if is_ifly {
                        Some(n)
                    } else {
                        None
                    }
                });
            if let Some(ifly_name) = ifly_name {
                let dest_dir = vroot.join(&ifly_name).join("work");
                std::fs::create_dir_all(&dest_dir)?;
                let dest = dest_dir.join(file_name);
                crate::user_backup::copy_over(src, &dest, "aircraft-configs")?;
                tracing::info!(
                    target: "drop",
                    "config iFly ({}) {} → {}",
                    if prefer_2024 { "2024" } else { "2020" },
                    src.display(), dest.display()
                );
                return Ok(dest.to_string_lossy().into_owned());
            }
        }
    }

    // (v6.2.45) Fallback: we look for the `{prefix}-*` package in ALL the candidate
    // roots (2020 `Packages`, 2024 `WASM\MSFS2024` —where PMDG 2024 writes,
    // like doguer27's app— and 2024 `WASM\MSFS2020` —where iFly leaves its work—),
    // and install where the addon REALLY created its folder. This way we do not depend on
    // a single path assumption. `prefer_2024` only prioritizes the order.
    let mut roots = crate::community::addon_work_roots_all();
    if kind == "pmdg_config" {
        // PMDG (loose config, without livery.cfg): we ALWAYS prioritize `WASM\MSFS2024`
        // (where PMDG 2024 writes) over `Packages` — avoids the bug of two
        // registrations of the same pack landing in different roots.
        roots.sort_by_key(|p| {
            let s = p.to_string_lossy().to_ascii_lowercase();
            u8::from(!s.contains("msfs2024"))
        });
    } else if !prefer_2024 {
        // iFly with a user on 2020: we prioritize the `Packages` roots.
        roots.sort_by_key(|p| {
            let s = p.to_string_lossy().to_ascii_lowercase();
            u8::from(s.contains("wasm"))
        });
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    for root in &roots {
        if let Ok(rd) = std::fs::read_dir(root) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir()
                    && p.file_name()
                        .and_then(|s| s.to_str())
                        .map(|n| n.to_ascii_lowercase().starts_with(prefix))
                        .unwrap_or(false)
                {
                    candidates.push(p);
                }
            }
        }
    }
    if candidates.is_empty() {
        anyhow::bail!("{}", crate::tr!("dropInstall.packageNotFound", prefix = prefix));
    }

    // PMDG: if there are several variants, prefer the one that already has this registration.
    if kind == "pmdg_config" && candidates.len() > 1 {
        if let Some(owner) = candidates.iter().find(|p| {
            let mut t = (*p).clone();
            for s in sub {
                t = t.join(s);
            }
            t.join(file_name).exists()
        }) {
            candidates = vec![owner.clone()];
        }
    }

    let pkg = &candidates[0];
    let mut dest_dir = pkg.clone();
    for s in sub {
        dest_dir = dest_dir.join(s);
    }
    std::fs::create_dir_all(&dest_dir)?;
    // (v6.2.45) PMDG: if the .ini comes ALONGSIDE a `livery.cfg` with `atc_id`,
    // we install it as `{atc_id}.ini` (as doguer27's app does) so that
    // PMDG associates it with that registration. Otherwise, we keep the original name.
    let dest_name: PathBuf = if kind == "pmdg_config" {
        src.parent()
            .and_then(crate::pmdg_install::atc_id_in_dir)
            .filter(|id| !id.is_empty())
            .map(|id| PathBuf::from(format!("{id}.ini")))
            .unwrap_or_else(|| PathBuf::from(file_name))
    } else {
        PathBuf::from(file_name)
    };
    let dest = dest_dir.join(&dest_name);
    tracing::info!(
        target: "drop",
        "copiando config {} → {}",
        src.display(), dest.display()
    );
    crate::user_backup::copy_over(src, &dest, "aircraft-configs")?;
    Ok(dest.to_string_lossy().into_owned())
}

fn install_community_package(src_dir: &Path, community_path: &Path) -> anyhow::Result<String> {
    let raw_name = src_dir
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("dropInstall.folderNoName")))?
        .to_string();

    // A05: when the package is at the archive's root, src_dir is the
    // tempdir itself and file_name() returns a random name like
    // ".tmpXYZ". We derive a name from the manifest's title.
    let folder_name = if raw_name.starts_with(".tmp") || raw_name.starts_with("tmp") {
        let manifest = src_dir.join("manifest.json");
        if manifest.exists() {
            let text = std::fs::read_to_string(&manifest).unwrap_or_default();
            serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| v.get("title").and_then(|t| t.as_str()).map(String::from))
                .map(|t| sanitize_folder_name(&t))
                .filter(|s| !s.is_empty())
                .unwrap_or(raw_name)
        } else {
            raw_name
        }
    } else {
        raw_name
    };
    let dest = community_path.join(&folder_name);
    // (v7) "src == dest" guard: if they drag a folder that ALREADY lives in Community
    // (or the Community folder itself), `src_dir` and `dest` resolve to the SAME
    // directory: copying it over itself makes no sense. No-op in that case.
    if let (Ok(cs), Ok(cd)) = (
        std::fs::canonicalize(src_dir),
        std::fs::canonicalize(&dest),
    ) {
        if cs == cd {
            tracing::info!(
                target: "drop",
                "Community package is already at destination (src==dest) — no-op: {}",
                dest.display()
            );
            return Ok(dest.to_string_lossy().into_owned());
        }
    }
    tracing::info!(
        target: "drop",
        "copiando Community {} → {}",
        src_dir.display(), dest.display()
    );
    crate::install::place_package(src_dir, community_path, &folder_name)?;
    Ok(dest.to_string_lossy().into_owned())
}

fn directory_size(path: &Path) -> std::io::Result<u64> {
    let mut total = 0u64;
    for entry in walkdir::WalkDir::new(path).into_iter().flatten() {
        if entry.file_type().is_file() {
            if let Ok(m) = entry.metadata() {
                total = total.saturating_add(m.len());
            }
        }
    }
    Ok(total)
}

// =============================================================================
// Helpers
// =============================================================================

pub fn gsx_profiles_folder() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("Virtuali").join("GSX").join("MSFS"))
}

fn leading_icao_from_filename(stem: &str) -> Option<String> {
    let bytes = stem.as_bytes();
    if bytes.len() < 5 {
        return None;
    }
    if !bytes[..4].iter().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    if !matches!(bytes[4], b'-' | b'_' | b' ' | b'.') {
        return None;
    }
    Some(stem[..4].to_ascii_uppercase())
}

fn extract_icao(text: &str) -> Option<String> {
    let upper = text.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    if bytes.len() < 4 {
        return None;
    }
    let mut candidates: Vec<(usize, String)> = Vec::new();
    for i in 0..=bytes.len() - 4 {
        let cand = &bytes[i..i + 4];
        if !cand.iter().all(|b| b.is_ascii_alphabetic()) {
            continue;
        }
        let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        let after_ok = i + 4 == bytes.len() || !bytes[i + 4].is_ascii_alphanumeric();
        if before_ok && after_ok {
            if let Ok(s) = String::from_utf8(cand.to_vec()) {
                candidates.push((i, s));
            }
        }
    }
    if candidates.is_empty() {
        return None;
    }
    // Prefer matches preceded by "AIRPORT-".
    for (i, c) in &candidates {
        if *i >= 8 {
            let prefix = &bytes[i - 8..*i];
            if prefix.starts_with(b"AIRPORT") && matches!(prefix[7], b'-' | b'_' | b' ') {
                return Some(c.clone());
            }
        }
    }
    candidates.into_iter().next().map(|(_, c)| c)
}

#[cfg(test)]
mod external_tests {
    use super::*;
    use std::io::Write;

    /// Zip with `(path, content)`; a `None` content creates a nested .zip.
    fn make_zip(path: &Path, entries: &[(&str, Option<&[u8]>)]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            zw.start_file(*name, opts).unwrap();
            match data {
                Some(d) => zw.write_all(d).unwrap(),
                None => {
                    // nested .zip with a file inside.
                    let mut inner = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
                    inner.start_file("cycle.s3db", opts).unwrap();
                    inner.write_all(b"navdata").unwrap();
                    zw.write_all(&inner.finish().unwrap().into_inner()).unwrap();
                }
            }
        }
        zw.finish().unwrap();
    }

    #[test]
    fn external_archive_is_reextracted_without_opening_nested_zips() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("fenix-navdata.zip");
        make_zip(
            &archive,
            &[("Navdata/Setup.exe", Some(b"MZ")), ("Navdata/2610-r001.zip", None)],
        );
        let sessions = DropSessions::default();
        let insp = inspect(&archive, None, &sessions).unwrap();
        assert_eq!(insp.items.len(), 1);
        let item = &insp.items[0];
        assert_eq!(item.kind, "external_content");
        assert_eq!(item.label, "fenix-navdata");
        assert!(item.preselect);
        assert!(item.variants.iter().any(|v| v == "Setup.exe"));

        let dest = tmp.path().join("Destino");
        let job = external_job(&insp.session_id, &item.source_path, &sessions).unwrap();
        let saved = save_external(&job, &dest, Some("Fenix Navdata")).unwrap();
        // A single folder at the root → its own is used.
        assert_eq!(PathBuf::from(&saved.path), dest.join("Navdata"));
        assert!(!saved.is_file);
        assert!(dest.join("Navdata").join("Setup.exe").is_file());
        // The inner .zip stays as a .zip (it is not flattened).
        assert!(dest.join("Navdata").join("2610-r001.zip").is_file());
        assert!(!dest.join("Navdata").join("2610-r001").exists());

        // Segundo guardado: no sobrescribe.
        let again = save_external(&job, &dest, None).unwrap();
        assert_eq!(PathBuf::from(&again.path), dest.join("Navdata (2)"));
    }

    #[test]
    fn mixed_archive_offers_the_rest_and_never_copies_the_package() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("addon.zip");
        make_zip(
            &archive,
            &[
                ("Pkg/manifest.json", Some(br#"{"title":"Test","content_type":"AIRCRAFT"}"#)),
                ("Pkg/layout.json", Some(br#"{"content":[]}"#)),
                ("Crack/Patch.exe", Some(b"MZ")),
                ("Visit site.url", Some(b"[InternetShortcut]")),
            ],
        );
        let sessions = DropSessions::default();
        let insp = inspect(&archive, None, &sessions).unwrap();
        let kinds: Vec<&str> = insp.items.iter().map(|i| i.kind.as_str()).collect();
        assert!(kinds.contains(&"community_package"));
        let rest = insp.items.iter().find(|i| i.kind == "external_rest").unwrap();
        assert!(rest.preselect, "contains an .exe → flagged");

        let dest = tmp.path().join("Destino");
        let job = external_job(&insp.session_id, &rest.source_path, &sessions).unwrap();
        let saved = save_external(&job, &dest, Some("Mi addon: extras")).unwrap();
        let out = PathBuf::from(&saved.path);
        // Even if there is only ONE folder ("Crack"), the rest gets the given name.
        assert_eq!(out, dest.join("Mi addon extras"));
        assert!(out.join("Crack").join("Patch.exe").is_file());
        assert!(!out.join("Pkg").exists(), "the package goes to Community, not here");
        assert!(!out.join("Visit site.url").exists(), "basura fuera");
    }

    #[test]
    fn rest_with_only_a_readme_is_offered_unselected() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("scenery.zip");
        make_zip(
            &archive,
            &[
                ("Pkg/manifest.json", Some(br#"{"title":"KXYZ","content_type":"SCENERY"}"#)),
                ("Pkg/layout.json", Some(br#"{"content":[]}"#)),
                ("readme.txt", Some(b"hola")),
            ],
        );
        let sessions = DropSessions::default();
        let insp = inspect(&archive, None, &sessions).unwrap();
        let rest = insp.items.iter().find(|i| i.kind == "external_rest").unwrap();
        assert!(!rest.preselect);
    }

    #[test]
    fn loose_executable_is_copied_as_a_file() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("Installer.exe");
        std::fs::write(&exe, b"MZ").unwrap();
        let sessions = DropSessions::default();
        let insp = inspect(&exe, None, &sessions).unwrap();
        assert_eq!(insp.items[0].kind, "external_content");
        let dest = tmp.path().join("Destino");
        let job = external_job(&insp.session_id, &insp.items[0].source_path, &sessions).unwrap();
        let saved = save_external(&job, &dest, None).unwrap();
        assert!(saved.is_file);
        assert_eq!(PathBuf::from(&saved.path), dest.join("Installer.exe"));
    }

    #[test]
    fn folder_names_are_windows_safe() {
        assert_eq!(sanitize_folder_name("a:b*c?. "), "a b c");
        assert_eq!(sanitize_folder_name("   "), "SimFleet");
    }
}
