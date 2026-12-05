use std::path::{Path, PathBuf};

use crate::db::repo;
use crate::gsx::{self, GsxClient, GsxProfile};
use crate::AppState;

/// Source for the baseline row in `update_check_cache`.
const GSX_SOURCE: &str = "gsx";

/// Returns the GSX Pro profiles available for an ICAO (empty if there
/// are no matches). The command is idempotent and respects the 24h cache
/// in SQLite — a second call with the same ICAO does not touch the
/// network. Empty or blank ICAOs short-circuit to `[]`.
#[tauri::command]
pub async fn gsx_lookup(
    icao: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<GsxProfile>, String> {
    let trimmed = icao.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    gsx::lookup_with_cache(&state.gsx, &state.db, trimmed)
        .await
        .map_err(|e| e.to_string())
}

/// Lists the ICAOs that have at least one GSX profile installed
/// locally in `%APPDATA%\Virtuali\GSX\MSFS`. Used to
/// show a check on each scenery card when a profile is
/// installed.
///
/// Detection strategy:
///   1. **File name**: most follow `ICAO-devname.ini`.
///   2. **`afcad_path` inside the .ini**: if the name does not start
///      with 4 letters + hyphen, we open the .ini and look for a
///      `MHTG.bgl` (any ICAO followed by `.bgl`).
/// (19/10) A position (gate/parking) of an airport's GSX profile.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsxParkingDto {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub kind: &'static str,
    /// (26/10) The profile's `airlinecodes` (empty = any airline).
    pub airlines: Vec<String>,
}

/// (19/10) Gates and parkings of an airport's installed GSX profile.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsxAirportParkings {
    pub icao: String,
    /// Name of the GSX INI they come from (the most recent one for that ICAO).
    pub file_name: String,
    pub parkings: Vec<GsxParkingDto>,
}

/// (19/10) Scenery map: gates and parkings that the GSX profile
/// installed for `icao` (`%APPDATA%\Virtuali\GSX\MSFS`) has, with its
/// exact coordinate. `None` if GSX is not there or there is no profile for it.
/// MARS sub-positions repeat the name: we keep the first one.
#[tauri::command]
pub async fn gsx_airport_parkings(icao: String) -> Result<Option<GsxAirportParkings>, String> {
    tokio::task::spawn_blocking(move || {
        let icao = icao.trim().to_uppercase();
        let dir = crate::gsx_parking::find_gsx_dir()?;
        let path = crate::gsx_parking::find_ini_for_airport(&dir, &icao)?;
        // (26/10) For repeated ones only the first one's position counts,
        // but their airlines are added together.
        let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        let mut parkings: Vec<GsxParkingDto> = Vec::new();
        for p in crate::gsx_parking::parse_ini(&path) {
            match index.get(&p.name.to_uppercase()) {
                Some(&i) => {
                    for a in p.airlines {
                        if !parkings[i].airlines.contains(&a) {
                            parkings[i].airlines.push(a);
                        }
                    }
                }
                None => {
                    index.insert(p.name.to_uppercase(), parkings.len());
                    parkings.push(GsxParkingDto {
                        name: p.name,
                        lat: p.lat,
                        lon: p.lon,
                        kind: p.kind,
                        airlines: p.airlines,
                    });
                }
            }
        }
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        tracing::info!(
            target: "gsx_parking",
            "{icao}: {} positions from GSX profile {file_name}",
            parkings.len()
        );
        Some(GsxAirportParkings {
            icao,
            file_name,
            parkings,
        })
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn gsx_list_installed_icaos() -> Result<Vec<String>, String> {
    tokio::task::spawn_blocking(|| {
        let folder = gsx_profiles_folder().ok_or_else(|| {
            crate::tr!("gsx.resolveAppdataFailed")
        })?;
        if !folder.is_dir() {
            return Ok::<Vec<String>, String>(Vec::new());
        }
        let mut out: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let dir = std::fs::read_dir(&folder).map_err(|e| e.to_string())?;
        for entry in dir.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let stem = match path.file_stem().and_then(|s| s.to_str()) {
                Some(s) => s,
                None => continue,
            };
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            if !ext.eq_ignore_ascii_case("ini") {
                continue;
            }

            // Method 1 — name prefix. `MHTG-pdqiuo.ini` → MHTG.
            if let Some(icao) = leading_icao_from_filename(stem) {
                out.insert(icao);
                continue;
            }

            // Method 2 — read the contents. Look for ICAO.bgl.
            if let Ok(content) = std::fs::read_to_string(&path) {
                if let Some(icao) = icao_from_afcad_path(&content) {
                    out.insert(icao);
                }
            }
        }
        Ok(out.into_iter().collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// (05/11) A GSX profile from disk.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsxLocalProfile {
    pub icao: String,
    pub file: String,
    pub path: String,
    /// Profile author (`creator` from `[general]`).
    pub creator: Option<String>,
    /// Scenery developer that names the file, according to the catalog.
    pub scenery_dev: Option<String>,
}

/// The author the `.ini` declares.
fn profile_creator(content: &str) -> Option<String> {
    content
        .lines()
        .take_while(|line| !line.trim_start().starts_with("[gate"))
        .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            let value = value.trim();
            (key.trim().eq_ignore_ascii_case("creator") && !value.is_empty()).then(|| value.to_string())
        })
}

/// Name of a developer to look for in a file: «Flightbeam Studios»
/// appears as `flightbeam`.
fn dev_key(dev: &str) -> String {
    let key = crate::updates::canon_dev(dev);
    for suffix in ["studios", "studio", "simulations", "simulation", "designs", "design"] {
        if let Some(short) = key.strip_suffix(suffix) {
            if short.len() >= 4 {
                return short.to_string();
            }
        }
    }
    key
}

/// The developer from `devs` that names the file, if any does. The leading
/// ICAO does not count. The longest name wins.
fn named_dev(file_stem: &str, icao: &str, devs: &[String]) -> Option<String> {
    let name = file_stem
        .get(..icao.len())
        .filter(|start| start.eq_ignore_ascii_case(icao))
        .map_or(file_stem, |start| &file_stem[start.len()..]);
    let rest = crate::updates::canon_dev(name);
    let mut keyed: Vec<(String, &String)> = devs.iter().map(|d| (dev_key(d), d)).collect();
    keyed.sort_by_key(|(key, _)| std::cmp::Reverse(key.len()));
    keyed
        .into_iter()
        .find(|(key, _)| key.len() >= 4 && rest.contains(key.as_str()))
        .map(|(_, dev)| dev.clone())
}

/// (05/11) Profiles on disk, with their author and the scenery they name.
#[tauri::command]
pub async fn gsx_local_profiles(state: tauri::State<'_, AppState>) -> Result<Vec<GsxLocalProfile>, String> {
    let devs: Vec<(String, String)> = sqlx::query_as(
        "SELECT DISTINCT icao, developer FROM addons WHERE icao IS NOT NULL AND developer IS NOT NULL",
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    let mut by_icao: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    for (icao, dev) in devs {
        by_icao.entry(icao.to_ascii_uppercase()).or_default().push(dev);
    }
    tokio::task::spawn_blocking(move || {
        let folder = gsx_profiles_folder().ok_or_else(|| crate::tr!("gsx.resolveAppdataFailed"))?;
        if !folder.is_dir() {
            return Ok::<Vec<GsxLocalProfile>, String>(Vec::new());
        }
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&folder).map_err(|e| e.to_string())?.flatten() {
            let path = entry.path();
            let is_ini = path.extension().and_then(|s| s.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("ini"));
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()).filter(|_| is_ini && path.is_file()) else {
                continue;
            };
            let content = std::fs::read_to_string(&path).unwrap_or_default();
            let Some(icao) = leading_icao_from_filename(stem).or_else(|| icao_from_afcad_path(&content)) else {
                continue;
            };
            let scenery_dev = by_icao.get(&icao).and_then(|devs| named_dev(stem, &icao, devs));
            out.push(GsxLocalProfile {
                creator: profile_creator(&content),
                scenery_dev,
                file: entry.file_name().to_string_lossy().into_owned(),
                path: path.to_string_lossy().into_owned(),
                icao,
            });
        }
        out.sort_by(|a, b| (&a.icao, &a.file).cmp(&(&b.icao, &b.file)));
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// (v6.2.44) Update notice for an installed GSX profile. The map
/// badge turns amber and the pre-flight flags it, with a link to re-download.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsxProfileUpdate {
    pub icao: String,
    pub has_update: bool,
    pub latest_version: Option<String>,
    pub link: String,
    /// (26/10) Title and image of the profile on flightsim.to (from the account),
    /// for its card in the updates modal.
    pub title: Option<String>,
    pub thumbnail: Option<String>,
}

/// Installed ICAOs with the mtime (epoch secs) of the MOST RECENT .ini of
/// each one — the local "download date" that we compare with the update
/// date published on flightsim.to.
fn installed_profiles_mtimes() -> Vec<(String, String, i64)> {
    let Some(folder) = gsx_profiles_folder() else {
        return Vec::new();
    };
    if !folder.is_dir() {
        return Vec::new();
    }
    // icao → (stem of the newest .ini, mtime). We store the stem so we can
    // match the SPECIFIC profile (vendor) in the catalog, not the top match.
    let mut map: std::collections::HashMap<String, (String, i64)> =
        std::collections::HashMap::new();
    let Ok(dir) = std::fs::read_dir(&folder) else {
        return Vec::new();
    };
    for entry in dir.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        if !ext.eq_ignore_ascii_case("ini") {
            continue;
        }
        let icao = leading_icao_from_filename(stem).or_else(|| {
            std::fs::read_to_string(&path)
                .ok()
                .and_then(|c| icao_from_afcad_path(&c))
        });
        let Some(icao) = icao else { continue };
        let mtime = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let e = map.entry(icao).or_insert((String::new(), 0));
        if mtime > e.1 {
            *e = (stem.to_string(), mtime);
        }
    }
    map.into_iter()
        .map(|(icao, (stem, mt))| (icao, stem, mt))
        .collect()
}

/// (v6.2.58) Resolves the SPECIFIC catalog profile for an installed
/// ICAO+stem: extracts distinctive tokens from the filename (the vendor, e.g.
/// "flytampa" from `eham-flytampa`) and looks for the profile whose title contains them.
/// If there is no vendor match, falls back to the first one in the catalog.
async fn resolve_specific_profile(
    gsx: &GsxClient,
    db: &sqlx::SqlitePool,
    icao: &str,
    stem: &str,
) -> Option<GsxProfile> {
    let profiles = gsx::lookup_with_cache(gsx, db, icao)
        .await
        .unwrap_or_default();
    if profiles.is_empty() {
        return None;
    }
    let icao_low = icao.to_ascii_lowercase();
    let tokens: Vec<String> = stem
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| {
            t.len() >= 4
                && *t != icao_low
                && *t != "handler"
                && *t != "afcad"
                && *t != "profile"
        })
        .map(|s| s.to_string())
        .collect();
    profiles
        .iter()
        .find(|p| {
            let title = p.title.to_ascii_lowercase();
            tokens.iter().any(|t| title.contains(t.as_str()))
        })
        .cloned()
        .or_else(|| profiles.into_iter().next())
}

/// (v6.2.58) Checks whether there are updates for the installed GSX profiles using
/// a **baseline** (not the local .ini date, which gave false positives
/// such as the EHAM one). The first time we see an installed profile we store the
/// catalog's current `updatedAt` as the baseline and flag NOTHING; we only
/// flag an update when the catalog ADVANCES past that baseline —
/// then there really was a new version. The baseline is cleared with
/// `gsx_ack_update` when the badge is pressed.
#[tauri::command]
pub async fn gsx_check_profile_updates(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<GsxProfileUpdate>, String> {
    let installed = tokio::task::spawn_blocking(installed_profiles_mtimes)
        .await
        .map_err(|e| e.to_string())?;
    // (26/10) With a flightsim.to session, the account drives it ("My Downloads": what
    // you downloaded and has a new version), with no network and instantly. The baseline
    // below only seeded the FIRST time it saw a profile, so it
    // never flagged those that already had newer versions.
    if let Some(acct) = crate::fsto_account::logged_in(&state.db).await {
        let items = crate::fsto_account::active_items(&state.db, &acct).await;
        let pairs: Vec<(String, String)> = installed.iter().map(|(i, s, _)| (i.clone(), s.clone())).collect();
        return Ok(crate::fsto_account::gsx_matches(&items, &pairs)
            .into_iter()
            .map(|(icao, item)| GsxProfileUpdate {
                icao,
                has_update: true,
                latest_version: item.latest_version,
                link: item.link,
                title: Some(item.title),
                thumbnail: item.thumbnail,
            })
            .collect());
    }
    let mut out = Vec::with_capacity(installed.len());
    for (icao, stem, _mtime) in installed {
        let Some(prof) =
            resolve_specific_profile(&state.gsx, &state.db, &icao, &stem).await
        else {
            continue;
        };
        // Comparable signal = the catalog's `updatedAt` as epoch. Without a date it
        // cannot be compared reliably → we do not flag.
        let cur = prof.updated_at.as_deref().and_then(parse_iso_secs);
        // Baseline persisted in `update_check_cache` (last_known_version = the
        // epoch we saw the first time).
        let baseline = repo::get_update_check_cache(&state.db, &icao, GSX_SOURCE)
            .await
            .ok()
            .flatten()
            .and_then(|r| r.last_known_version)
            .and_then(|s| s.parse::<i64>().ok());
        let has_update = match (baseline, cur) {
            // We already had a baseline → genuine update if the catalog advanced.
            (Some(base), Some(cur)) => cur > base,
            // First time we see this profile → seed baseline, do not flag.
            (None, Some(cur)) => {
                let id_s = prof.id.to_string();
                let _ = repo::set_update_check_cache(
                    &state.db,
                    &icao,
                    GSX_SOURCE,
                    Some(&cur.to_string()),
                    Some(&id_s),
                )
                .await;
                false
            }
            _ => false,
        };
        out.push(GsxProfileUpdate {
            icao,
            has_update,
            latest_version: prof.version.clone(),
            link: prof.link.clone(),
            title: None,
            thumbnail: None,
        });
    }
    Ok(out)
}

/// (v6.2.58) "I'm already handling it": advances the GSX profile's baseline to the
/// catalog's current `updatedAt`, so the amber badge clears after
/// pressing it (the click opens flightsim.to to re-download). If an even newer
/// version comes out later, it will be flagged again.
#[tauri::command]
pub async fn gsx_ack_update(
    icao: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let icao_up = icao.trim().to_ascii_uppercase();
    if icao_up.is_empty() {
        return Ok(());
    }
    // We need the installed .ini's stem to resolve the specific profile.
    let installed = tokio::task::spawn_blocking(installed_profiles_mtimes)
        .await
        .map_err(|e| e.to_string())?;
    let stem = installed
        .into_iter()
        .find(|(ic, _, _)| ic.eq_ignore_ascii_case(&icao_up))
        .map(|(_, stem, _)| stem)
        .unwrap_or_default();
    // (26/10) If it was flagged by the flightsim.to account: ignored there too
    // (until the next version).
    if let Some(acct) = crate::fsto_account::logged_in(&state.db).await {
        let ids: Vec<i64> = crate::fsto_account::gsx_matches(&acct.items, &[(icao_up.clone(), stem.clone())])
            .into_iter()
            .map(|(_, i)| i.file_id)
            .collect();
        crate::fsto_account::dismiss(&state.db, &ids).await;
    }
    if let Some(prof) =
        resolve_specific_profile(&state.gsx, &state.db, &icao_up, &stem).await
    {
        if let Some(cur) = prof.updated_at.as_deref().and_then(parse_iso_secs) {
            let id_s = prof.id.to_string();
            repo::set_update_check_cache(
                &state.db,
                &icao_up,
                GSX_SOURCE,
                Some(&cur.to_string()),
                Some(&id_s),
            )
            .await
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Parsea un ISO-8601 (`2026-07-19T12:14:01Z`) a epoch secs.
fn parse_iso_secs(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s.trim())
        .ok()
        .map(|dt| dt.timestamp())
}

/// (v2.0.0) Result of installing GSX profile(s) from a file.
/// If the source was a single .ini/.py, `installed_files.len() == 1`
/// and `archive_kind = "single"`. If it was .zip/.rar, it reflects how many
/// valid `.ini`/`.py` were extracted + copied.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsxInstallReport {
    pub archive_kind: String,
    pub installed_files: Vec<String>,
    /// List of files in the archive that were IGNORED (not .ini/.py).
    pub skipped_files: Vec<String>,
}

/// Installs GSX profile(s) from a file. Accepts:
///   · loose `.ini`/`.py` — copied as is (1 profile).
///   · `.zip` — extracts to temp, scans recursively and copies each .ini/.py.
///   · `.rar` — same using `unrar`.
///
/// Rules:
///   · The original file name is kept at the destination — GSX
///     is not strict about the extension, it only needs the ICAO
///     to be in the filename or in the .ini's `afcad_path`.
///   · A file already in the folder is replaced (an intended reinstall);
///     the old one is kept first in `<data>/backups/gsx-profiles`.
///   · Subdirectories are ignored when copying — all .ini/.py go
///     directly to the root folder `Virtuali\GSX\MSFS\`. GSX does not use
///     subfolders.
///
/// Reason for starting to support .zip/.rar (v2.0.0): the user reported
/// "it doesn't support .rar when the gsx profiles are compressed". It used to
/// fail with "only .ini and .py are valid" — now it unpacks the
/// archive and copies what it finds.
#[tauri::command]
pub async fn gsx_install_profile(
    source_path: String,
) -> Result<GsxInstallReport, String> {
    tokio::task::spawn_blocking(move || {
        let src = Path::new(&source_path);
        if !src.is_file() {
            return Err(crate::tr!("gsx.fileNotFound", path = src.display()));
        }
        let ext = src
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let folder = gsx_profiles_folder().ok_or_else(|| {
            crate::tr!("gsx.resolveAppdataFailed")
        })?;
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;

        match ext.as_str() {
            "ini" | "py" => {
                let file_name = src
                    .file_name()
                    .ok_or_else(|| crate::tr!("gsx.fileNoName"))?;
                let dest = folder.join(file_name);
                crate::user_backup::copy_over(src, &dest, "gsx-profiles").map_err(|e| e.to_string())?;
                Ok(GsxInstallReport {
                    archive_kind: "single".to_string(),
                    installed_files: vec![dest.to_string_lossy().into_owned()],
                    skipped_files: Vec::new(),
                })
            }
            "zip" => install_from_zip(src, &folder),
            "rar" => install_from_rar(src, &folder),
            other => Err(crate::tr!("gsx.unsupportedExt", ext = other)),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Extracts a .zip to a tempdir and copies all the .ini/.py found
/// (even in subfolders) to the destination. Returns the report with the
/// list of installed files and the ones it ignored.
fn install_from_zip(src: &Path, dest_folder: &Path) -> Result<GsxInstallReport, String> {
    let file = std::fs::File::open(src).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    archive
        .extract(temp.path())
        .map_err(|e| crate::tr!("gsx.zipExtractError", e = e))?;
    collect_and_copy_profiles(temp.path(), dest_folder, "zip")
}

/// Same for .rar using the `unrar` crate. The library takes care
/// of multi-volume archives (`foo.part1.rar` + `foo.part2.rar`).
fn install_from_rar(src: &Path, dest_folder: &Path) -> Result<GsxInstallReport, String> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    // `unrar::Archive` extracts everything to the current directory; we switch
    // to `temp.path()` via `process()`, which accepts a destination path.
    let archive = unrar::Archive::new(src)
        .open_for_processing()
        .map_err(|e| crate::tr!("gsx.rarOpenError", e = e))?;
    let mut iter = archive;
    loop {
        let header = match iter.read_header() {
            Ok(Some(h)) => h,
            Ok(None) => break,
            Err(e) => return Err(crate::tr!("gsx.rarReadError", e = e)),
        };
        if crate::drop_install::rar_entry_path_is_unsafe(&header.entry().filename) {
            tracing::warn!(
                target: "gsx",
                "RAR entry with an unsafe path skipped: {}",
                header.entry().filename.display()
            );
            iter = header
                .skip()
                .map_err(|e| crate::tr!("gsx.rarReadError", e = e))?;
            continue;
        }
        iter = header
            .extract_with_base(temp.path())
            .map_err(|e| crate::tr!("gsx.rarExtractError", e = e))?;
    }
    collect_and_copy_profiles(temp.path(), dest_folder, "rar")
}

/// Recursive walk over `extracted_root` looking for .ini/.py and copies them
/// to `dest_folder` with their original filename. Subdirs are ignored
/// (we only care about the final filename). If a file appears several
/// times with the same name in different subfolders, the last one wins
/// (not common in real profile packs).
fn collect_and_copy_profiles(
    extracted_root: &Path,
    dest_folder: &Path,
    kind: &str,
) -> Result<GsxInstallReport, String> {
    let mut installed = Vec::new();
    let mut skipped = Vec::new();
    for entry in walkdir::WalkDir::new(extracted_root)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let p = entry.path();
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        if ext != "ini" && ext != "py" {
            if !name.is_empty() {
                skipped.push(name);
            }
            continue;
        }
        let dest = dest_folder.join(p.file_name().unwrap());
        crate::user_backup::copy_over(p, &dest, "gsx-profiles").map_err(|e| {
            crate::tr!("gsx.copyError", path = p.display(), e = e)
        })?;
        installed.push(dest.to_string_lossy().into_owned());
    }
    if installed.is_empty() {
        return Err(crate::tr!("gsx.noProfilesInArchive", kind = kind));
    }
    Ok(GsxInstallReport {
        archive_kind: kind.to_string(),
        installed_files: installed,
        skipped_files: skipped,
    })
}

/// (v1.1.4) Reads a plain text file and returns it as a string.
/// Used by the "Import inventory" modal to read the CSV/TXT/JSON
/// that the user selected with the file picker — without the dependency on
/// tauri-plugin-fs (which would add +500KB to the bundle for just this).
///
/// Safety cap: 10MB. A normal export is <100KB. Any larger
/// file is probably not a valid export.
#[tauri::command]
pub async fn read_text_file(path: String) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        let p = Path::new(&path);
        if !p.is_file() {
            return Err(crate::tr!("gsx.fileNotFound", path = p.display()));
        }
        let meta = std::fs::metadata(p).map_err(|e| e.to_string())?;
        if meta.len() > 10 * 1024 * 1024 {
            return Err(crate::tr!("gsx.fileTooLarge", bytes = meta.len()));
        }
        std::fs::read_to_string(p).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// `%APPDATA%\Virtuali\GSX\MSFS` resolved at runtime. Returns None
/// if `APPDATA` does not exist (should not happen on real Windows).
fn gsx_profiles_folder() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("Virtuali").join("GSX").join("MSFS"))
}

/// `MHTG-pdqiuo` → `Some("MHTG")`. Accepts 4 ASCII letters followed
/// by a non-alphanumeric separator (`-`, `_`, ` `, `.`).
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

/// Looks for an `afcad_path = ...XXXX.bgl` in the .ini contents
/// and extracts XXXX. Fallback when the filename does not expose the ICAO.
fn icao_from_afcad_path(content: &str) -> Option<String> {
    let lower = content.to_ascii_lowercase();
    let key = "afcad_path";
    let idx = lower.find(key)?;
    let line_end = lower[idx..]
        .find('\n')
        .map(|n| idx + n)
        .unwrap_or(content.len());
    let line = &content[idx..line_end];
    // Looks for any "XXXX.bgl" sequence (4 letters + .bgl) — the ICAO
    // typically appears as the AFCAD's BGL name.
    let upper = line.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    if bytes.len() < 8 {
        return None;
    }
    for i in 0..=bytes.len() - 8 {
        if &bytes[i + 4..i + 8] != b".BGL" {
            continue;
        }
        let icao = &bytes[i..i + 4];
        if !icao.iter().all(|b| b.is_ascii_alphabetic()) {
            continue;
        }
        let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if before_ok {
            return Some(String::from_utf8(icao.to_vec()).ok()?);
        }
    }
    None
}

#[cfg(test)]
mod local_profile_tests {
    use super::*;

    fn devs(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_file_name_can_tell_which_scenery_a_profile_is_for() {
        let known = devs(&["Simaddons", "Roman Design"]);
        assert_eq!(named_dev("cyow-Simaddons-Montreuil", "CYOW", &known).as_deref(), Some("Simaddons"));
        assert_eq!(named_dev("cyow-Roman-Design-v2", "CYOW", &known).as_deref(), Some("Roman Design"));
        assert_eq!(named_dev("cyow-ee7mjp", "CYOW", &known), None, "name without a hint");
        assert_eq!(
            named_dev("Simaddons-Ottawa", "CYOW", &known).as_deref(),
            Some("Simaddons"),
            "the ICAO came from inside the profile: the name goes whole"
        );
    }

    #[test]
    fn studio_words_and_punctuation_do_not_hide_a_developer() {
        assert_eq!(
            named_dev("ksfo-flightbeam-v3", "KSFO", &devs(&["Flightbeam Studios"])).as_deref(),
            Some("Flightbeam Studios")
        );
        assert_eq!(named_dev("efhk-MKStudios-GSX", "EFHK", &devs(&["MK–STUDIOS"])).as_deref(), Some("MK–STUDIOS"));
    }

    #[test]
    fn short_names_and_the_icao_do_not_count() {
        assert_eq!(named_dev("kjfk-abc-test", "KJFK", &devs(&["ABC"])), None, "too short");
        assert_eq!(named_dev("orbx-profile", "ORBX", &devs(&["Orbx"])), None, "the ICAO at the start does not count");
    }

    #[test]
    fn the_creator_comes_from_the_general_section() {
        let ini = "[general]\ncreator = MontreuilSimulations\nmsfs2024only = 0\n\n[gate 1]\ncreator = otro\n";
        assert_eq!(profile_creator(ini).as_deref(), Some("MontreuilSimulations"));
        assert_eq!(profile_creator("[general]\ncreator =\n[gate 1]\n"), None);
    }
}

/// (05/12) #7 — GSX service states right now (`None` while GSX is not
/// running); later changes arrive as `gsx://services` events.
#[tauri::command]
pub fn gsx_services_now() -> Option<crate::sim_lvars::GsxServices> {
    crate::sim_lvars::gsx_now()
}
