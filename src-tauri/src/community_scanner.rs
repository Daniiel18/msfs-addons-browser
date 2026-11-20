//! MSFS Community folder scanner.
//!
//! Walks each immediate subfolder, reads its `manifest.json`, and
//! produces a `ScannedPackage` for each valid package. The output
//! is persisted in `community_packages` (migration 005) — that table
//! is the source of truth for the map view and the update
//! detector, instead of `installed_addons` (which only records
//! what was downloaded through this app).
//!
//! The scan is **synchronous and blocking** because:
//!   · The Community folder lives on a local SSD — reading 200 manifests
//!     is ~200ms.
//!   · We invoke it from a `spawn_blocking` or from a normal
//!     async task — `std::fs` needs no additional ceremony.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedPackage {
    /// (05/11) Real folder, if in Community it is a link.
    pub link_target: Option<String>,
    /// (05/11) That real folder belongs to an installer.
    pub link_managed: bool,
    /// (05/11) Where else this package is (`Community2024`).
    pub also_in: Option<String>,
    pub folder_name: String,
    pub install_path: String,
    pub title: String,
    pub creator: Option<String>,
    pub content_type: Option<String>,
    pub package_version: Option<String>,
    pub minimum_game_version: Option<String>,
    pub icao: Option<String>,
    pub size_bytes: Option<u64>,
    pub folder_modified_at: Option<String>,
    /// Number of entries in `manifest.dependencies`. We use this
    /// to detect liveries: in MSFS liveries are declared as
    /// `content_type=AIRCRAFT` with a dependency on the base aircraft, so
    /// `AIRCRAFT + deps>0` tells a livery apart from a full aircraft.
    pub dependencies_count: usize,
    /// (v4.25.0) Package names declared in
    /// `manifest.dependencies[].name`. They seed the Link Map's 'auto' edges
    /// (livery → its base aircraft) without the user having
    /// to link them by hand.
    pub dependency_names: Vec<String>,
    /// (v4.25.0) Physical state of the package in the simulator. MSFS only
    /// loads packages with `layout.json` present — our toggle
    /// renames it to `layout.json.disabled` to turn them off without moving the
    /// folder. The scanner reflects that state here.
    pub enabled: bool,
    /// (v4.26.0) Names of the folders under the package's `SimObjects/Airplanes`
    /// (and Rotorcraft). A base aircraft "owns" its
    /// container (e.g. `FNX_320`); the liveries reference it.
    pub simobject_dirs: Vec<String>,
    /// (v4.26.0) `base_container` values extracted from the package's
    /// aircraft.cfg files (last path component, e.g.
    /// `FNX_320`). It is the REAL livery → base aircraft reference that
    /// MSFS uses — much more reliable than guessing by folder name.
    pub base_containers: Vec<String>,
    /// (03/11) ICAO types declared by `aircraft.cfg` (`icao_type_designator`).
    /// Encrypted aircraft (PMDG/Fenix/iniBuilds) do not carry it.
    pub icao_types: Vec<String>,
    /// (04/11) Real last update, see `last_update`.
    pub last_update: Option<String>,
    /// (v4.29.0) Absolute path of MSFS's "native" thumbnail,
    /// pre-resolved during the scan. Four strategies in order:
    ///   1. `<pkg>/thumbnail.jpg|png` (package root).
    ///   2. `<pkg>/SimObjects/Airplanes/*/thumbnail.jpg|png`.
    ///   3. `<pkg>/simfleet-thumbnail.jpg` (downloaded by us).
    ///   4. `<pkg>/layout.json` → first entry whose `path` contains
    ///      "thumbnail" — an ultra-safe fallback from the MSFS spec.
    /// None ⇒ the frontend draws the premium silhouette.
    pub thumbnail_path: Option<String>,
    /// (v4.31.0) true if any container under SimObjects/Airplanes
    /// has a `model*` folder with its own 3D geometry → it is a real
    /// AIRCRAFT. If it has containers but NONE with its own model, it is
    /// a modification (cockpit textures, etc.) even if the manifest
    /// says content_type=AIRCRAFT.
    pub has_own_model: bool,
    /// (v7.2.2) true if any container carries its FLIGHT MODEL
    /// (flight_model.cfg or an .air). DEFINITIVE signal of "this is an aircraft":
    /// it holds for encrypted aircraft (PMDG/Fenix/iniBuilds) where
    /// has_own_model is false, and excludes liveries and mods (cockpit/lights/
    /// textures) that declare content_type=AIRCRAFT but inherit the flight of the
    /// base aircraft.
    pub has_flight_model: bool,
    /// (v4.31.0) false if the package carries NO manifest.json — non-standard
    /// 3rd-party (badge in the UI).
    pub has_manifest: bool,
}

/// Literal structure of MSFS's `manifest.json`. We only
/// deserialize the fields we know; the rest is ignored
/// via `#[serde(default)]` and serde's default behavior.
///
/// The manifest may carry `manufacturer` and/or `creator` — we show
/// `creator` when it exists (it is what users see in the sim);
/// otherwise, we fall back to `manufacturer`.
#[derive(Debug, Deserialize)]
struct RawManifest {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    manufacturer: Option<String>,
    #[serde(default)]
    creator: Option<String>,
    #[serde(default)]
    content_type: Option<String>,
    #[serde(default)]
    package_version: Option<String>,
    #[serde(default)]
    minimum_game_version: Option<String>,
    /// Generic array — we do not care about the exact shape, only how many
    /// there are. Using `serde_json::Value` avoids modeling the structure
    /// (which varies between packages).
    #[serde(default)]
    dependencies: Vec<serde_json::Value>,
}

/// Scan result: packages found + count of
/// non-fatal errors (broken manifests, folders without a manifest…).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub packages: Vec<ScannedPackage>,
    pub skipped_no_manifest: usize,
    pub skipped_invalid_manifest: usize,
    pub community_path: String,
    /// (05/11) Links whose real folder no longer exists.
    pub broken_links: Vec<BrokenLink>,
}

/// (05/11) It is not a package, but removing it is offered.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokenLink {
    pub folder_name: String,
    pub target: String,
}

/// (05/11) Merges the scan of a second folder. If a package is in both,
/// the main one rules and where else it is gets noted.
pub fn merge(mut main: ScanReport, extra: ScanReport) -> ScanReport {
    for pkg in extra.packages {
        let same = main
            .packages
            .iter_mut()
            .find(|p| p.folder_name.eq_ignore_ascii_case(&pkg.folder_name));
        match same {
            Some(same) => same.also_in = Some(pkg.install_path),
            None => main.packages.push(pkg),
        }
    }
    main.broken_links.extend(extra.broken_links);
    main.skipped_no_manifest += extra.skipped_no_manifest;
    main.skipped_invalid_manifest += extra.skipped_invalid_manifest;
    main
}

/// Scans Community recursively to the first level. We do not descend
/// because MSFS packages are always `Community/<package>/...`
/// — `<package>/<sub>/manifest.json` is not valid.
/// (v6.2.25) Size cache from the previous scan: folder_name →
/// (mtime_signature, size_bytes). The signature is the same string as
/// `folder_modified_at`; if it has not changed since the last scan, we reuse
/// the stored `size_bytes` and save the recursive walk of the
/// tree (the expensive part when there are hundreds of packages). The rest of the derived
/// data (manifest, SimObjects, thumbnail) is cheap and
/// is always recomputed.
pub type SizeCache = std::collections::HashMap<String, (String, u64)>;

pub fn scan(community_path: &Path, size_cache: &SizeCache) -> anyhow::Result<ScanReport> {
    let mut packages = Vec::new();
    let mut broken_links = Vec::new();
    let mut skipped_no_manifest = 0usize;
    let mut skipped_invalid_manifest = 0usize;

    let entries = std::fs::read_dir(community_path)?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            if let Some(link) = crate::folder_link::read(&path).filter(|link| link.broken) {
                broken_links.push(BrokenLink {
                    folder_name: entry.file_name().to_string_lossy().into_owned(),
                    target: link.target.to_string_lossy().into_owned(),
                });
            }
            continue;
        }
        let folder_name = match path.file_name().and_then(|s| s.to_str()) {
            Some(s) => s.to_string(),
            None => continue,
        };

        // (v4.25.0) enabled/disabled state of the package. Disabled =
        // our toggle renamed `layout.json` → `layout.json.disabled`
        // (MSFS ignores packages without a layout). If NEITHER of the
        // two exists we treat it as enabled — odd packages without a layout
        // must not show up as "turned off by SimFleet".
        let enabled = path.join("layout.json").is_file()
            || !path.join("layout.json.disabled").is_file();

        // (v4.26.0) Own SimObjects containers + referenced
        // base_container — they feed the Link Map's auto-link.
        // (v4.31.0) + has_own_model: is there own 3D geometry?
        let (simobject_dirs, base_containers, has_own_model, has_flight_model, icao_types) =
            scan_simobjects(&path);
        // (v4.29.0) Thumbnail resolved ONCE (not at runtime by the
        // UI). Persisted in the DB so `package_thumbnail` is O(1).
        let thumbnail_path = resolve_thumbnail(&path);

        let manifest_path = path.join("manifest.json");
        let has_manifest = manifest_path.is_file();

        if !has_manifest {
            // (v4.31.0) No manifest.json. MSFS does not load these packages
            // by itself, BUT the user wants to see them marked as
            // 3rd-party IF they have a real addon structure (layout.json
            // or SimObjects). Loose folders with none of that (backups,
            // junk) we keep skipping.
            let looks_like_addon = path.join("layout.json").is_file()
                // (fix) Also `.disabled`: if the package was ONLY detected by
                // layout.json and the user turned it off (layout.json →
                // layout.json.disabled), without this it disappeared from the scan and from the
                // DB, and could no longer be re-enabled from the app.
                || path.join("layout.json.disabled").is_file()
                || !simobject_dirs.is_empty()
                || path.join("SimObjects").is_dir()
                || path.join("scenery").is_dir();
            if !looks_like_addon {
                skipped_no_manifest += 1;
                continue;
            }
            packages.push(ScannedPackage {
                icao_types,
                ..materialize_fallback(
                    &path,
                    &folder_name,
                    enabled,
                    simobject_dirs,
                    base_containers,
                    thumbnail_path,
                    has_own_model,
                    has_flight_model,
                    false, // has_manifest
                    size_cache,
                )
            });
            continue;
        }

        match parse_manifest(&manifest_path) {
            Ok(raw) => {
                packages.push(ScannedPackage {
                    icao_types,
                    ..materialize(
                        &path,
                        &folder_name,
                        raw,
                        enabled,
                        simobject_dirs,
                        base_containers,
                        thumbnail_path.clone(),
                        has_own_model,
                        has_flight_model,
                        size_cache,
                    )
                });
            }
            Err(e) => {
                tracing::debug!(
                    "scanner: invalid manifest in {} ({:#})",
                    manifest_path.display(),
                    e
                );
                // Fallback: even without a valid manifest, we register the
                // package with info derived from the folder name. That
                // lets the user see it on the map with a plausible
                // title and our ICAO heuristic.
                skipped_invalid_manifest += 1;
                packages.push(ScannedPackage {
                    icao_types,
                    ..materialize_fallback(
                        &path,
                        &folder_name,
                        enabled,
                        simobject_dirs,
                        base_containers,
                        thumbnail_path,
                        has_own_model,
                        has_flight_model,
                        true, // has a manifest but it is corrupt
                        size_cache,
                    )
                });
            }
        }
    }

    Ok(ScanReport {
        packages,
        skipped_no_manifest,
        skipped_invalid_manifest,
        community_path: community_path.to_string_lossy().into_owned(),
        broken_links,
    })
}

/// (v4.26.0) Inspects the package's `SimObjects/{Airplanes,Rotorcraft}`:
/// names of own containers + the `base_container`s that
/// their aircraft.cfg files reference. Cheap: lists 1-2 dirs and reads the
/// first KB of each aircraft.cfg.
fn scan_simobjects(root: &Path) -> (Vec<String>, Vec<String>, bool, bool, Vec<String>) {
    let mut dirs: Vec<String> = Vec::new();
    let mut bases: Vec<String> = Vec::new();
    let mut types: Vec<String> = Vec::new();
    // (v4.31.0) Does any container have its own 3D geometry? A real AIRCRAFT
    // carries `model/` or `model.<variant>/` with .gltf/.bin; a
    // modification (cockpit textures, sound) only carries `texture.*`
    // or `panel/` and reuses the base aircraft's model.
    let mut has_own_model = false;
    // (v7.2.2) DEFINITIVE aircraft signal: does any container carry its FLIGHT
    // MODEL (flight_model.cfg or an .air file)? Real aircraft —
    // including the ENCRYPTED ones (PMDG/Fenix/iniBuilds), which do not expose
    // .gltf geometry and therefore have has_own_model=false— ALWAYS carry it.
    // Liveries and mods (cockpit textures, lights, cockpit) NEVER carry it:
    // they inherit the base aircraft's. It is much more reliable than has_own_model,
    // which gives false NEGATIVES (encrypted) and false POSITIVES (a cockpit
    // mod can carry geometry without being an aircraft).
    let mut has_flight_model = false;
    for kind in ["Airplanes", "Rotorcraft"] {
        let so = root.join("SimObjects").join(kind);
        let Ok(entries) = std::fs::read_dir(&so) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                dirs.push(name.to_string());
            }
            // Scan of the container's content ONCE: (a) own 3D
            // geometry (model*/ with .gltf/.bin) and (b) real aircraft signal.
            // Aircraft signal — covers BOTH sims:
            //   · MSFS 2020 and open-model aircraft (iFly/FBW/FSS): they carry their
            //     flight model in the clear → `flight_model.cfg` or an `.air`.
            //   · MSFS 2024 ENCRYPTED aircraft (PMDG/Fenix/iniBuilds/TFDi): they do NOT
            //     expose flight_model.cfg (it is encrypted), but their container carries
            //     a `presets` folder (the aircraft's loadouts) that liveries and
            //     mods do NOT have. (`attachments` alone is NOT valid: the AICopilot
            //     modules carry it; that is why we use `presets`.)
            if !has_own_model || !has_flight_model {
                if let Ok(subs) = std::fs::read_dir(&path) {
                    for sub in subs.flatten() {
                        let sp = sub.path();
                        let sname = sp
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_lowercase();
                        if sp.is_dir() {
                            // `model`, `model.300ER`, `model.WL`, etc.
                            if !has_own_model
                                && (sname == "model" || sname.starts_with("model."))
                                && dir_has_geometry(&sp)
                            {
                                has_own_model = true;
                            }
                            // `presets` → MSFS 2024 encrypted aircraft.
                            if !has_flight_model && sname == "presets" {
                                has_flight_model = true;
                            }
                        } else if !has_flight_model
                            && (sname == "flight_model.cfg"
                                || sp
                                    .extension()
                                    .and_then(|s| s.to_str())
                                    .map(|e| e.eq_ignore_ascii_case("air"))
                                    .unwrap_or(false))
                        {
                            has_flight_model = true;
                        }
                    }
                }
            }
            let cfg = path.join("aircraft.cfg");
            // Lossy: many cfg files are not UTF-8 and without this they were skipped entirely.
            if let Ok(bytes) = std::fs::read(&cfg) {
                let raw = String::from_utf8_lossy(&bytes);
                icao_types_in(&raw, &mut types);
                // `base_container = "..\Asobo_A320_NEO"` (or with more ..\).
                // We take the last path component between quotes.
                for line in raw.lines().take(200) {
                    let lower = line.trim_start();
                    if !lower.to_ascii_lowercase().starts_with("base_container") {
                        continue;
                    }
                    if let Some(value) = line.split('=').nth(1) {
                        let value = value.trim().trim_matches('"');
                        let last = value
                            .rsplit(['\\', '/'])
                            .next()
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        if !last.is_empty() && !last.starts_with('.') {
                            bases.push(last);
                        }
                    }
                    break;
                }
            }
        }
    }
    bases.sort();
    bases.dedup();
    types.sort();
    types.dedup();
    (dirs, bases, has_own_model, has_flight_model, types)
}

/// (03/11) ICAO types of an `aircraft.cfg`: `icao_type_designator = "A20N"`,
/// one for each `[FLTSIM.N]`/`[GENERAL]`. Commented lines do not count.
fn icao_types_in(raw: &str, out: &mut Vec<String>) {
    const KEY: &str = "icao_type_designator";
    for line in raw.lines() {
        let t = line.trim_start();
        if !t.get(..KEY.len()).is_some_and(|k| k.eq_ignore_ascii_case(KEY)) {
            continue;
        }
        let Some(value) = t.split('=').nth(1) else { continue };
        let value = value.split(';').next().unwrap_or("").trim().trim_matches('"').trim();
        if (2..=4).contains(&value.len()) && value.chars().all(|c| c.is_ascii_alphanumeric()) {
            out.push(value.to_ascii_uppercase());
        }
    }
}

/// Does the `model*` folder contain real 3D geometry? An aircraft carries
/// `.gltf`/`.bin`; the modifications that create an empty `model.cfg`
/// pointing at the base carry no geometry. We check the first
/// files without deep recursion.
fn dir_has_geometry(model_dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(model_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(ext.as_str(), "gltf" | "glb" | "bin") {
            return true;
        }
    }
    false
}

/// (v4.29.0) Resolves the package's thumbnail ONCE per scan
/// following the MSFS spec's hierarchy. Each step is a single short
/// `metadata()` or `read()`, not deep recursion — it is the key change
/// so that with hundreds of GB of liveries the scan does not
/// become I/O-bound.
fn resolve_thumbnail(root: &Path) -> Option<String> {
    // (0) (v4.31.0) `ContentInfo/<pkg>/Thumbnail.jpg` — THE official
    //     thumbnail of the MSFS marketplace. It is the exact image the
    //     sim shows in its menu (Fenix, PMDG, DominicDesignTeam… put it
    //     here). It wins over everything: it is the addon's REAL image.
    //     Before we did not look at it, so Fenix/airports were left without a
    //     native photo and the internet download put an incorrect one.
    if let Some(p) = find_in_content_info(root) {
        return Some(p);
    }
    // (1) `<pkg>/thumbnail.{jpg,png,webp,jpeg}` — the MSFS convention.
    //     (Windows is case-insensitive: it matches Thumbnail.JPG.)
    for ext in ["jpg", "png", "jpeg", "webp"] {
        let p = root.join(format!("thumbnail.{ext}"));
        if p.is_file() && is_real_image(&p) {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    // (2) `<pkg>/simfleet-thumbnail.jpg` — the one we downloaded
    //     (Wikipedia). It goes AFTER the native/ContentInfo: if the addon
    //     carries its official image, that one rules.
    let custom = root.join("simfleet-thumbnail.jpg");
    if custom.is_file() && is_real_image(&custom) {
        return Some(custom.to_string_lossy().into_owned());
    }
    // (3) `<pkg>/SimObjects/Airplanes/*/thumbnail.{jpg,png}`.
    for kind in ["Airplanes", "Rotorcraft"] {
        let dir = root.join("SimObjects").join(kind);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let folder = entry.path();
            if !folder.is_dir() {
                continue;
            }
            for ext in ["jpg", "png", "jpeg", "webp"] {
                let p = folder.join(format!("thumbnail.{ext}"));
                if p.is_file() && is_real_image(&p) {
                    return Some(p.to_string_lossy().into_owned());
                }
            }
            // texture.X subfolders (PMDG, Fenix, FBW…)
            if let Ok(subs) = std::fs::read_dir(&folder) {
                for sub in subs.flatten() {
                    let sub_path = sub.path();
                    let Some(name) = sub_path.file_name().and_then(|s| s.to_str())
                    else {
                        continue;
                    };
                    if !name.to_lowercase().starts_with("texture") {
                        continue;
                    }
                    for ext in ["jpg", "png", "jpeg", "webp"] {
                        let p = sub_path.join(format!("thumbnail.{ext}"));
                        if p.is_file() && is_real_image(&p) {
                            return Some(p.to_string_lossy().into_owned());
                        }
                    }
                }
            }
        }
    }
    // (4) `layout.json` — ultra-safe fallback from the MSFS spec.
    //     Any entry whose `path` contains "thumbnail" is used as
    //     is. Streaming-read: bytes() instead of a full Value
    //     to avoid building the whole JSON tree (some layout.json
    //     weigh MBs).
    if let Some(p) = thumbnail_from_layout(root) {
        return Some(p);
    }
    None
}

/// (v4.31.0) Looks for `ContentInfo/<something>/thumbnail.{jpg,png}` — the
/// marketplace's official thumbnail. ContentInfo has one subfolder
/// per package; we look one level in.
fn find_in_content_info(root: &Path) -> Option<String> {
    let ci = root.join("ContentInfo");
    let Ok(subs) = std::fs::read_dir(&ci) else {
        return None;
    };
    for sub in subs.flatten() {
        let dir = sub.path();
        if !dir.is_dir() {
            continue;
        }
        for ext in ["jpg", "png", "jpeg", "webp"] {
            let p = dir.join(format!("thumbnail.{ext}"));
            if p.is_file() && is_real_image(&p) {
                return Some(p.to_string_lossy().into_owned());
            }
        }
    }
    None
}

/// Vetoes the SDK's "PLACEHOLDER" art (same thing as in `command::
/// find_thumbnail`): size <8 KB or name with "placeholder" => no.
fn is_real_image(path: &Path) -> bool {
    let lower = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_lowercase();
    if lower.contains("placeholder") {
        return false;
    }
    std::fs::metadata(path)
        .map(|m| m.len() >= 8 * 1024 && m.len() < 8 * 1024 * 1024)
        .unwrap_or(false)
}

/// Reads `layout.json` looking for the FIRST entry whose `"path"` contains
/// the word "thumbnail". We do not deserialize the whole JSON because
/// layout.json can weigh several MB with thousands of files; a
/// streaming-style parse is enough to find the first valid line.
fn thumbnail_from_layout(root: &Path) -> Option<String> {
    use std::io::{BufRead, BufReader};
    let layout = root.join("layout.json");
    let file = std::fs::File::open(&layout).ok()?;
    let reader = BufReader::new(file);
    for line in reader.lines() {
        let Ok(line) = line else { continue };
        let trimmed = line.trim();
        // We only care about lines with "path" + "thumbnail". The typical
        // format is `{ "path": "model.0/thumbnail.jpg", ... }`.
        if !trimmed.contains("\"path\"") {
            continue;
        }
        let lower = trimmed.to_lowercase();
        if !lower.contains("thumbnail") {
            continue;
        }
        // Extract the value between the FIRST TWO quotes that follow
        // `"path"`. Fragile but enough for the canonical format.
        let Some(after) = trimmed.split("\"path\"").nth(1) else {
            continue;
        };
        let mut chars = after.chars();
        // skip to the first "
        while let Some(c) = chars.next() {
            if c == '"' {
                break;
            }
        }
        let mut buf = String::new();
        for c in chars {
            if c == '"' {
                break;
            }
            buf.push(c);
        }
        if buf.is_empty() {
            continue;
        }
        // The path is relative to the package and uses '/' as a separator.
        let candidate = root.join(buf.replace('/', std::path::MAIN_SEPARATOR_STR));
        if candidate.is_file() && is_real_image(&candidate) {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

fn parse_manifest(path: &Path) -> anyhow::Result<RawManifest> {
    let raw = std::fs::read_to_string(path)?;
    // M11: some manifests come with a UTF-8 BOM at the start.
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let parsed: RawManifest = serde_json::from_str(raw)?;
    Ok(parsed)
}

fn materialize(
    path: &Path,
    folder_name: &str,
    raw: RawManifest,
    enabled: bool,
    simobject_dirs: Vec<String>,
    base_containers: Vec<String>,
    thumbnail_path: Option<String>,
    has_own_model: bool,
    has_flight_model: bool,
    size_cache: &SizeCache,
) -> ScannedPackage {
    let title = raw
        .title
        .as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| pretty_folder_name(folder_name));

    let creator = raw
        .creator
        .or(raw.manufacturer)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let content_type = raw
        .content_type
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    // ICAO only makes sense for SCENERY. Applying the heuristic
    // to AIRCRAFT/INSTRUMENT/MISC produces false positives such as
    // "PMDG" → matching against Palmar Sur airport — and
    // fires update notifications that the user reports as
    // "making no sense". For everything that is not SCENERY the
    // ICAO strictly stays None.
    //
    // (v3.1.3) INVERTED ORDER: we try the folder name FIRST, title
    // as a fallback. Folder names follow rigid conventions
    // (`{vendor}-airport[s]-{ICAO}-{name}`), titles are
    // free-form and give false positives:
    //   · "Paris Orly LFPO" → `ORLY` was caught before `LFPO`
    //   · "Saint Martin & Grand Case" → `CASE` was caught (and the
    //     title does not contain TNCM at all). The folder
    //     `awdesigns-airports-tncm-tffg-saint-martin` DOES have it.
    let icao = if matches_scenery(&content_type) {
        extract_icao(folder_name).or_else(|| extract_icao(&title))
    } else {
        None
    };

    let (size_bytes, folder_modified_at) = folder_metadata(path, folder_name, size_cache);

    // (v4.25.0) Names of the manifest's dependencies. Each entry
    // is usually `{ "name": "fnx-aircraft-320", "package_version": … }`
    // — the name IS the base package's folder name, which lets us
    // auto-link livery → aircraft in the Link Map.
    let dependency_names: Vec<String> = raw
        .dependencies
        .iter()
        .filter_map(|v| v.get("name").and_then(|n| n.as_str()))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let link = crate::folder_link::read(path);
    ScannedPackage {
        link_target: link.as_ref().map(|l| l.target.to_string_lossy().into_owned()),
        link_managed: link.is_some_and(|l| l.managed),
        also_in: None,
        folder_name: folder_name.to_string(),
        install_path: path.to_string_lossy().into_owned(),
        title,
        creator,
        content_type,
        package_version: raw.package_version.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        minimum_game_version: raw
            .minimum_game_version
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        icao,
        size_bytes,
        folder_modified_at,
        dependencies_count: raw.dependencies.len(),
        dependency_names,
        enabled,
        simobject_dirs,
        base_containers,
        icao_types: Vec::new(),
        last_update: last_update(path),
        thumbnail_path,
        has_own_model,
        has_flight_model,
        has_manifest: true,
    }
}

fn materialize_fallback(
    path: &Path,
    folder_name: &str,
    enabled: bool,
    simobject_dirs: Vec<String>,
    base_containers: Vec<String>,
    thumbnail_path: Option<String>,
    has_own_model: bool,
    has_flight_model: bool,
    has_manifest: bool,
    size_cache: &SizeCache,
) -> ScannedPackage {
    let (size_bytes, folder_modified_at) = folder_metadata(path, folder_name, size_cache);
    let title = pretty_folder_name(folder_name);
    // Without a valid manifest we cannot know whether it is SCENERY. Conservative:
    // we do not extract an ICAO to avoid false positives when someone
    // has a livery or sound pack whose folder name looks like an ICAO.
    let link = crate::folder_link::read(path);
    ScannedPackage {
        link_target: link.as_ref().map(|l| l.target.to_string_lossy().into_owned()),
        link_managed: link.is_some_and(|l| l.managed),
        also_in: None,
        folder_name: folder_name.to_string(),
        install_path: path.to_string_lossy().into_owned(),
        title,
        creator: None,
        content_type: None,
        package_version: None,
        minimum_game_version: None,
        icao: None,
        size_bytes,
        folder_modified_at,
        dependencies_count: 0,
        dependency_names: Vec::new(),
        enabled,
        simobject_dirs,
        base_containers,
        icao_types: Vec::new(),
        last_update: last_update(path),
        thumbnail_path,
        has_own_model,
        has_flight_model,
        has_manifest,
    }
}

#[inline]
fn matches_scenery(content_type: &Option<String>) -> bool {
    content_type
        .as_deref()
        .map(|s| s.trim().eq_ignore_ascii_case("SCENERY"))
        .unwrap_or(false)
}

fn folder_metadata(
    path: &Path,
    folder_name: &str,
    size_cache: &SizeCache,
) -> (Option<u64>, Option<String>) {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(_) => return (None, None),
    };
    // "Recently added" (v3.1.0) — before we only used
    // `modified()`, which on Windows reflects the last write INSIDE
    // the folder. If the user manually installs an old addon
    // (unzipping a .zip that preserved original mtimes) the
    // value reflected the .zip's date, not the install's — and that is
    // why the dashboard only saw our drag-drops (which DO
    // generate a fresh mtime when copying).
    //
    // Fix: we take the MAXIMUM between `created()` (birth time, on Windows
    // always present and reflects the folder's creation on this disk
    // = install moment) and `modified()` (last update). Whichever
    // is more recent wins, covering both cases: new install
    // (recent created) and recent edit (modified newer than
    // created).
    let to_secs = |t: std::time::SystemTime| -> Option<i64> {
        t.duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs() as i64)
    };
    let created_secs = meta.created().ok().and_then(to_secs);
    let modified_secs = meta.modified().ok().and_then(to_secs);
    let chosen = match (created_secs, modified_secs) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    let modified = chosen
        .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
        .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string());

    // (v6.2.25) Incremental startup: if the folder's mtime signature
    // has not changed since the last scan, we reuse the cached size
    // and avoid the recursive walk of the tree (the expensive part at scale).
    // A directory's mtime on Windows/NTFS changes when adding,
    // removing or renaming its direct children — exactly what an
    // update/installation does —, so a stale size could only
    // come from deep edits without touching any folder index,
    // a marginal and merely cosmetic case (size is informative
    // data, it does not affect correctness).
    let size = match (&modified, size_cache.get(folder_name)) {
        (Some(m), Some((prev_mtime, prev_size))) if m == prev_mtime => Some(*prev_size),
        _ => directory_size(path).ok(),
    };
    (size, modified)
}

/// (04/11) When the addon really changed: the latest of when its folder was
/// created here (installation) and the dates of `manifest.json` and `layout.json`
/// (new version). The folder's date is no good: turning on and off rename
/// `layout.json`, and that moves it without the addon having changed.
fn last_update(path: &Path) -> Option<String> {
    let secs = |t: std::io::Result<std::time::SystemTime>| {
        t.ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
    };
    let mut latest = secs(std::fs::metadata(path).ok()?.created());
    for file in ["manifest.json", "layout.json", "layout.json.disabled"] {
        if let Ok(meta) = std::fs::metadata(path.join(file)) {
            latest = latest.max(secs(meta.modified()));
        }
    }
    latest
        .and_then(|s| chrono::DateTime::from_timestamp(s, 0))
        .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
}

/// Sums the size of the folder's files. Queried on demand
/// (not cached) — at 200 packages and thousands of files, it is still
/// under 1s on SSD. The cache would fall in `community_packages`
/// and would be invalidated on every scan.
fn directory_size(path: &Path) -> std::io::Result<u64> {
    let mut total: u64 = 0;
    let mut stack: Vec<PathBuf> = vec![path.to_path_buf()];
    while let Some(p) = stack.pop() {
        for entry in std::fs::read_dir(&p)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() {
                if let Ok(m) = entry.metadata() {
                    total = total.saturating_add(m.len());
                }
            }
        }
    }
    Ok(total)
}

/// Converts `bravoairspace-airport-mdsd-las-americas` →
/// `Bravoairspace Airport Mdsd Las Americas`. Heuristic for the
/// fallback when there is no title in the manifest.
fn pretty_folder_name(folder: &str) -> String {
    folder
        .split(|c: char| c == '-' || c == '_')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let mut chars = s.chars();
            match chars.next() {
                Some(c) => c.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Extracts an ICAO (4 consecutive ASCII letters) with a word boundary.
/// Validation against real airports is done in the caller.
///
/// **(v1.1.4) "airport- wins" heuristic**: if there are multiple 4-letter
/// candidates in the text and at least one is immediately preceded
/// by "airport-" / "airport_" / "airport " (typical of scenery
/// packs: `dev-airport-ICAO-name`), we prefer that one over the others.
///
/// Bug this fixes: for `kaze-airport-mhtg-toncontin`, the previous
/// version chose `KAZE` (developer name, coincidentally a real ICAO
/// of Hazlehurst GA) instead of `MHTG` (Toncontin, Honduras). The
/// result: Toncontin appeared in the USA on the map.
fn extract_icao(text: &str) -> Option<String> {
    let upper = text.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    if bytes.len() < 4 {
        return None;
    }

    // Collects ALL the candidates with a word boundary.
    let mut candidates: Vec<(usize, String)> = Vec::new();
    for i in 0..=bytes.len() - 4 {
        let candidate = &bytes[i..i + 4];
        if !candidate.iter().all(|b| b.is_ascii_alphabetic()) {
            continue;
        }
        let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        let after_ok = i + 4 == bytes.len() || !bytes[i + 4].is_ascii_alphanumeric();
        if before_ok && after_ok {
            if let Ok(s) = String::from_utf8(candidate.to_vec()) {
                candidates.push((i, s));
            }
        }
    }
    if candidates.is_empty() {
        return None;
    }
    if candidates.len() == 1 {
        return Some(candidates.into_iter().next().unwrap().1);
    }

    // Priority 1: candidate immediately preceded by "AIRPORT"
    // or "AIRPORTS" + a separator (`-`, `_`, ` `). Scenery packs
    // follow the convention `developer-airport-ICAO-name`,
    // and some vendors use the plural `developer-airports-ICAO-…`
    // (e.g. `awdesigns-airports-tncm-tffg-saint-martin`).
    for (i, cand) in &candidates {
        // Match "AIRPORT-" / "AIRPORT_" / "AIRPORT " — 8 chars before.
        if *i >= 8 {
            let prefix = &bytes[*i - 8..*i];
            if prefix.starts_with(b"AIRPORT")
                && matches!(prefix[7], b'-' | b'_' | b' ')
            {
                return Some(cand.clone());
            }
        }
        // (v3.1.3) Match "AIRPORTS-" plural — 9 chars before.
        if *i >= 9 {
            let prefix = &bytes[*i - 9..*i];
            if prefix.starts_with(b"AIRPORTS")
                && matches!(prefix[8], b'-' | b'_' | b' ')
            {
                return Some(cand.clone());
            }
        }
    }

    // Priority 2: the first match (original behavior). Used
    // when no candidate has "airport-" in front — most
    // folders outside the convention use the dev as an optional prefix.
    Some(candidates.into_iter().next().unwrap().1)
}

/// (v7.2.6) Extracts the REAL ICAO of a scenery by reading its FILE STRUCTURE
/// — the definitive source when `manifest.json` does not carry the ICAO
/// (many packs, especially MSFS 2024 ones, only put the name "Taiyuan Wusu
/// International Airport" and the name regex fishes out a 4-letter word
/// like "WUSU", which is NOT the ICAO — the real one is ZBYN). MSFS ALWAYS names
/// the airport's folder and BGL by its ICAO:
///     Scenery/airport-<icao>-<hash>/scenery/<ICAO>.bgl
/// It first looks for an `airport-<ICAO>-…` folder (strong signal) and, failing that, a
/// `<ICAO>.bgl` file.
fn icao_from_scenery_files(root: &Path) -> Option<String> {
    let scenery = root.join("Scenery");
    if !scenery.is_dir() {
        return None;
    }
    // We collect the BGL candidate ICAOs: we only trust them if there is
    // ONE SINGLE one (a scenery usually carries several 4-letter BGLs — objects,
    // exclusions, libraries — and picking "the first" gives false positives like
    // BALI/MYNN). The `airport-<icao>` folder is a strong signal by itself.
    let mut bgl_icaos: std::collections::HashSet<String> = std::collections::HashSet::new();
    for entry in walkdir::WalkDir::new(&scenery)
        .max_depth(4)
        .into_iter()
        .flatten()
    {
        let name = entry.file_name().to_string_lossy();
        if entry.file_type().is_dir() {
            // `airport-ZBYN-…` → the folder carries the ICAO.
            if let Some(icao) = icao_from_airport_folder(&name) {
                return Some(icao);
            }
        } else if let Some(icao) = icao_from_bgl_filename(&name) {
            bgl_icaos.insert(icao);
        }
    }
    if bgl_icaos.len() == 1 {
        bgl_icaos.into_iter().next()
    } else {
        None
    }
}

/// Same as `extract_icao` but returns ONLY the candidate preceded by
/// `airport-`/`airports-` (the `dev-airport-<ICAO>-name` convention), without
/// falling back to the first 4-letter token. It is the MOST reliable ICAO signal and has
/// priority over the file structure (which may carry a template with
/// another ICAO, e.g. a bundled `airport-MYNN`).
fn extract_icao_airport_prefixed(text: &str) -> Option<String> {
    let upper = text.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    if bytes.len() < 4 {
        return None;
    }
    for i in 0..=bytes.len() - 4 {
        let cand = &bytes[i..i + 4];
        if !cand.iter().all(|b| b.is_ascii_alphabetic()) {
            continue;
        }
        let after_ok = i + 4 == bytes.len() || !bytes[i + 4].is_ascii_alphanumeric();
        if !after_ok {
            continue;
        }
        if i >= 8 {
            let p = &bytes[i - 8..i];
            if p.starts_with(b"AIRPORT") && matches!(p[7], b'-' | b'_' | b' ') {
                return String::from_utf8(cand.to_vec()).ok();
            }
        }
        if i >= 9 {
            let p = &bytes[i - 9..i];
            if p.starts_with(b"AIRPORTS") && matches!(p[8], b'-' | b'_' | b' ') {
                return String::from_utf8(cand.to_vec()).ok();
            }
        }
    }
    None
}

/// (07/11) Stage F: short airport code (`S50`, `0S9`, `EG78`) in a clear
/// pattern: right after `airport-`. It carries some digit (the 4-letter one
/// is already resolved by `extract_icao_airport_prefixed`) and some letter.
fn short_airport_code(folder: &str) -> Option<String> {
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r"(?i)(?:^|[-_ ])airports?[-_ ]([a-z0-9]{3,4})(?:[-_ ]|$)").expect("regex")
    });
    let code = RE.captures(folder)?.get(1)?.as_str().to_ascii_uppercase();
    let mixed = code.chars().any(|c| c.is_ascii_digit()) && code.chars().any(|c| c.is_ascii_alphabetic());
    mixed.then_some(code)
}

/// The code as it is in the airport database, directly or with the US
/// K in front (`S50` → `KS50`). If it is not there, it is not accepted: without it there would be
/// nowhere to put the pin and it could be anything else.
fn known_short_code(code: &str, valid: &std::collections::HashSet<String>) -> Option<String> {
    [code.to_string(), format!("K{code}")].into_iter().find(|c| valid.contains(c))
}

/// `airport-zbyn---` → `Some("ZBYN")`. Requires the `airport-` prefix and 4
/// ASCII letters after it.
fn icao_from_airport_folder(name: &str) -> Option<String> {
    let rest = name.to_ascii_lowercase();
    let rest = rest.strip_prefix("airport-")?;
    let icao: String = rest.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if icao.len() == 4 {
        Some(icao.to_ascii_uppercase())
    } else {
        None
    }
}

/// `ZBYN.bgl` → `Some("ZBYN")`; `ZBYN_OBJ.bgl` → `Some("ZBYN")`. It only accepts a
/// stem of EXACTLY 4 letters or 4 letters followed by a separator (avoids
/// `objects.bgl`, `vegetation.bgl`, etc.).
fn icao_from_bgl_filename(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".bgl")?;
    let bytes = stem.as_bytes();
    if bytes.len() < 4 || !bytes[..4].iter().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    if bytes.len() == 4 || matches!(bytes[4], b'-' | b'_' | b' ' | b'.') {
        Some(stem[..4].to_ascii_uppercase())
    } else {
        None
    }
}

/// (v6.2.25) Loads the size cache of the previous scan from the DB
/// (`folder_name → (folder_modified_at, size_bytes)`). It feeds the
/// incremental startup: folders whose mtime signature did not change
/// reuse their size and skip the recursive walk. Best-effort:
/// if the query fails, an empty one is returned and the scan recomputes everything.
pub async fn load_size_cache(pool: &SqlitePool) -> SizeCache {
    let rows: Vec<(String, Option<String>, Option<i64>)> = sqlx::query_as(
        "SELECT folder_name, folder_modified_at, size_bytes FROM community_packages",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    rows.into_iter()
        .filter_map(|(folder, mtime, size)| {
            let mtime = mtime?;
            let size = size?;
            if size < 0 {
                return None;
            }
            Some((folder, (mtime, size as u64)))
        })
        .collect()
}

/// Synchronizes the scan results with the database. Deletes
/// entries that no longer physically exist (package uninstalled
/// outside the app) and upserts the rest.
pub async fn sync_to_db(pool: &SqlitePool, report: &ScanReport) -> anyhow::Result<usize> {
    let mut tx = pool.begin().await?;

    // Deletes the ones that are gone — by exclusion from the current set.
    // (audit) If NOTHING was found, Community probably
    // does not exist or the disk is disconnected — do not purge the whole DB.
    if report.packages.is_empty() {
        tracing::warn!(
            target: "scanner",
            "sync_to_db: 0 packages scanned in {}; existing rows are kept",
            report.community_path
        );
    } else {
        // SQLite does not support `DELETE … WHERE x NOT IN (?,?,…)` with a generic
        // plural `bind`; we build the placeholders manually.
        let mut sql = String::from("DELETE FROM community_packages WHERE folder_name NOT IN (");
        let mut first = true;
        for _ in &report.packages {
            if !first {
                sql.push(',');
            }
            sql.push('?');
            first = false;
        }
        sql.push(')');
        let mut q = sqlx::query(&sql);
        for p in &report.packages {
            q = q.bind(&p.folder_name);
        }
        q.execute(&mut *tx).await?;
    }

    // (v7.2.6) Set of REAL ICAOs (OurAirports) to validate the name candidate and
    // NOT persist a 4-letter word that is not an airport
    // (e.g. "WUSU" from the title "Taiyuan Wusu International Airport"). If the
    // dataset has not loaded yet (empty set), we do not validate.
    let valid_icaos: std::collections::HashSet<String> =
        sqlx::query_scalar::<_, String>("SELECT icao FROM airports")
            .fetch_all(&mut *tx)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|s| s.trim().to_ascii_uppercase())
            .collect();

    // Upsert by folder_name. We replace all the fields on every
    // scan — simpler than an incremental diff and fast enough.
    for pkg in &report.packages {
        // (v4.28.0) Cleanup of junk icaos from the old scanner: if the
        // pack is a library_pack OR is not SCENERY → we force icao=NULL
        // so it does not sneak into the map. materialize()'s extract_icao() no
        // longer assigns to non-SCENERY, but rows from earlier scans
        // were left with icao=BASE/CITY/MISC/MSFS/HONG…
        let icao_to_persist = if matches_scenery(&pkg.content_type)
            && !is_library_pack(&pkg.title, &pkg.folder_name)
        {
            // (v7.2.6) Order of trust for the ICAO (each step validated
            // against the real airports dataset unless it has not loaded yet):
            //  1. Name with the `…-airport-<ICAO>-…` convention — the most
            //     reliable signal (KMSP, OEJN, KAUS…).
            //  2. Scenery STRUCTURE: `airport-<icao>` folder or a SINGLE
            //     `<ICAO>.bgl` BGL — resolves the packs whose name does NOT carry
            //     the ICAO (e.g. "millet2732s-taiyuanwusu" → ZBYN from the BGL, instead
            //     of "WUSU", which is just a word in the title).
            //  3. Any 4-letter token of the name/title, but ONLY if it is
            //     a real airport (avoids persisting "WUSU").
            let validate = |ic: Option<String>| -> Option<String> {
                let up = ic?.trim().to_ascii_uppercase();
                if up.is_empty() {
                    None
                } else if valid_icaos.is_empty() || valid_icaos.contains(&up) {
                    Some(up)
                } else {
                    None
                }
            };
            let path = std::path::Path::new(&pkg.install_path);
            validate(extract_icao_airport_prefixed(&pkg.folder_name))
                .or_else(|| short_airport_code(&pkg.folder_name).and_then(|c| known_short_code(&c, &valid_icaos)))
                .or_else(|| validate(extract_icao_airport_prefixed(&pkg.title)))
                .or_else(|| validate(icao_from_scenery_files(path)))
                .or_else(|| validate(pkg.icao.clone()))
        } else {
            None
        };
        let simobject_dirs_json = serde_json::to_string(&pkg.simobject_dirs)
            .unwrap_or_else(|_| "[]".to_string());
        let base_containers_json = serde_json::to_string(&pkg.base_containers)
            .unwrap_or_else(|_| "[]".to_string());
        let icao_types_json = serde_json::to_string(&pkg.icao_types)
            .unwrap_or_else(|_| "[]".to_string());
        sqlx::query(
            r#"
            INSERT INTO community_packages (
                folder_name, install_path, title, creator, content_type,
                package_version, minimum_game_version, icao, size_bytes,
                folder_modified_at, dependencies_count, scanned_at, enabled,
                simobject_dirs_json, base_containers_json, thumbnail_path,
                has_own_model, has_flight_model, has_manifest, icao_types_json, last_update,
                link_target, link_managed, also_in
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, datetime('now'), ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)
            ON CONFLICT(folder_name) DO UPDATE SET
                install_path = excluded.install_path,
                title = excluded.title,
                creator = excluded.creator,
                content_type = excluded.content_type,
                package_version = excluded.package_version,
                minimum_game_version = excluded.minimum_game_version,
                icao = excluded.icao,
                size_bytes = excluded.size_bytes,
                folder_modified_at = excluded.folder_modified_at,
                dependencies_count = excluded.dependencies_count,
                scanned_at = datetime('now'),
                enabled = excluded.enabled,
                simobject_dirs_json = excluded.simobject_dirs_json,
                base_containers_json = excluded.base_containers_json,
                thumbnail_path = excluded.thumbnail_path,
                has_own_model = excluded.has_own_model,
                has_flight_model = excluded.has_flight_model,
                has_manifest = excluded.has_manifest,
                icao_types_json = excluded.icao_types_json,
                last_update = excluded.last_update,
                link_target = excluded.link_target,
                link_managed = excluded.link_managed,
                also_in = excluded.also_in
            "#,
        )
        .bind(&pkg.folder_name)
        .bind(&pkg.install_path)
        .bind(&pkg.title)
        .bind(&pkg.creator)
        .bind(&pkg.content_type)
        .bind(&pkg.package_version)
        .bind(&pkg.minimum_game_version)
        .bind(&icao_to_persist)
        .bind(pkg.size_bytes.map(|n| n as i64))
        .bind(&pkg.folder_modified_at)
        .bind(pkg.dependencies_count as i64)
        .bind(pkg.enabled)
        .bind(&simobject_dirs_json)
        .bind(&base_containers_json)
        .bind(&pkg.thumbnail_path)
        .bind(pkg.has_own_model)
        .bind(pkg.has_flight_model)
        .bind(pkg.has_manifest)
        .bind(&icao_types_json)
        .bind(&pkg.last_update)
        .bind(&pkg.link_target)
        .bind(pkg.link_managed)
        .bind(&pkg.also_in)
        .execute(&mut *tx)
        .await?;
    }

    // (v4.25.0) Link graph (Link Map) maintenance:
    //   1. Deletes edges and positions whose endpoints no longer exist
    //      (package uninstalled outside the app).
    //   2. Re-seeds the 'auto' edges from manifest.dependencies —
    //      each livery/soundpack declares its base package by folder
    //      name. The user's 'manual' edges are never touched.
    sqlx::query(
        r#"
        DELETE FROM addon_links
        WHERE source_folder NOT IN (SELECT folder_name FROM community_packages)
           OR target_folder NOT IN (SELECT folder_name FROM community_packages)
        "#,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        r#"
        DELETE FROM addon_link_positions
        WHERE folder_name NOT IN (SELECT folder_name FROM community_packages)
        "#,
    )
    .execute(&mut *tx)
    .await?;
    {
        // (v4.26.0) Auto-link v2 — three levels of evidence, in order
        // of reliability. Only between ADDONS (not SCENERY): the Link Map
        // is for aircraft/liveries/sounds, and airports share
        // vendor prefixes that would generate false links.
        //   1. manifest.dependencies[].name == installed folder.
        //   2. base_container of the livery's aircraft.cfg points to the
        //      SimObjects container of ANOTHER package (the REAL reference
        //      MSFS uses — covers liveries whose folder looks nothing
        //      like the aircraft, e.g. "Etihad A6-API").
        //   3. Folder prefix: `fnx-aircraft-320-DLHDAIQSAL-CFM`
        //      starts with `fnx-aircraft-320` (≥6 chars, the longest
        //      wins).
        let is_addon =
            |p: &ScannedPackage| !matches_scenery(&p.content_type);
        let by_lower: std::collections::HashMap<String, &str> = report
            .packages
            .iter()
            .filter(|p| is_addon(p))
            .map(|p| (p.folder_name.to_lowercase(), p.folder_name.as_str()))
            .collect();
        // Owner of each SimObjects container (lowercase).
        let mut owner_of_container: std::collections::HashMap<String, &str> =
            std::collections::HashMap::new();
        for p in report.packages.iter().filter(|p| is_addon(p)) {
            for d in &p.simobject_dirs {
                owner_of_container
                    .entry(d.to_lowercase())
                    .or_insert(p.folder_name.as_str());
            }
        }
        // (v4.33.0) Level 4: AIRCRAFT by FAMILY. An addon (sound/util/
        // generic livery) that mentions a model connects to the installed
        // aircraft of that family — the "correlation" the
        // user asked for, without internet. E.g.: "BAW_CRJ" → Aerosoft CRJ;
        // "AICopilot PMDG B777" → PMDG 777-300ER. Only packages with
        // their own 3D model count as an aircraft target.
        let mut aircraft_by_family: std::collections::HashMap<String, Vec<&str>> =
            std::collections::HashMap::new();
        for p in report.packages.iter().filter(|p| is_addon(p) && p.has_own_model) {
            if let Some(fam) = aircraft_family(&format!("{} {}", p.title, p.folder_name)) {
                aircraft_by_family
                    .entry(fam)
                    .or_default()
                    .push(p.folder_name.as_str());
            }
        }
        let mut seeded = 0usize;
        for pkg in report.packages.iter().filter(|p| is_addon(p)) {
            let mut sources: Vec<&str> = Vec::new();
            // Level 1 — manifest dependencies.
            for dep in &pkg.dependency_names {
                if let Some(s) = by_lower.get(&dep.to_lowercase()) {
                    sources.push(s);
                }
            }
            // Level 2 — base_container from aircraft.cfg.
            for bc in &pkg.base_containers {
                if let Some(s) = owner_of_container.get(&bc.to_lowercase()) {
                    sources.push(s);
                }
            }
            // Level 3 — folder prefix (only if 1 and 2 gave nothing).
            if sources
                .iter()
                .all(|s| s.eq_ignore_ascii_case(&pkg.folder_name))
            {
                let pkg_lower = pkg.folder_name.to_lowercase();
                let mut best: Option<&str> = None;
                for (cand_lower, cand) in &by_lower {
                    if cand_lower.len() >= 6
                        && *cand_lower != pkg_lower
                        && pkg_lower.starts_with(cand_lower.as_str())
                        && best.map_or(true, |b| cand.len() > b.len())
                    {
                        best = Some(cand);
                    }
                }
                if let Some(b) = best {
                    sources.push(b);
                }
            }
            // Level 4 — correlation by aircraft family. Only if levels 1-3
            // gave no source AND the package itself is NOT an aircraft
            // (an aircraft does not connect to another aircraft by family).
            let no_source_yet = sources
                .iter()
                .all(|s| s.eq_ignore_ascii_case(&pkg.folder_name));
            if no_source_yet && !pkg.has_own_model {
                if let Some(fam) =
                    aircraft_family(&format!("{} {}", pkg.title, pkg.folder_name))
                {
                    if let Some(planes) = aircraft_by_family.get(&fam) {
                        for plane in planes {
                            if !plane.eq_ignore_ascii_case(&pkg.folder_name) {
                                sources.push(plane);
                            }
                        }
                    }
                }
            }
            for source in sources {
                if source.eq_ignore_ascii_case(&pkg.folder_name) {
                    continue; // self-loop (the aircraft references its own container)
                }
                let r = sqlx::query(
                    r#"
                    INSERT OR IGNORE INTO addon_links
                        (source_folder, target_folder, origin)
                    VALUES (?1, ?2, 'auto')
                    "#,
                )
                .bind(source)
                .bind(&pkg.folder_name)
                .execute(&mut *tx)
                .await?;
                seeded += r.rows_affected() as usize;
            }
        }
        if seeded > 0 {
            tracing::info!(target: "scan", "auto-link: {} new links seeded", seeded);
        }
    }

    tx.commit().await?;

    // (v4.24.0) RESCUE of ICAOs embedded WITHOUT a separator. `extract_icao`
    // requires word boundaries, so folders like `montevideosumu` (the
    // ICAO glued at the end) were left with a NULL icao and the airport
    // did not show up on the map (bug reported with SUMU). Here we try ALL the
    // 4-letter windows of the folder/title VALIDATING them against the
    // `airports` table (OurAirports) — only a real match is accepted, with
    // a preference for suffix/prefix to avoid false positives.
    let unresolved: Vec<(String, Option<String>)> = sqlx::query_as(
        r#"
        SELECT folder_name, title FROM community_packages
        WHERE (icao IS NULL OR icao = '')
          AND UPPER(COALESCE(content_type, '')) = 'SCENERY'
        "#,
    )
    .fetch_all(pool)
    .await?;
    for (folder, title) in unresolved {
        // (v4.24.1) Library/add-on packs are NOT rescued: the
        // v4.24.0 rescue promoted real pseudo-ICAOs hidden in
        // common words (ENHA in "enhanced", SING in "singapore",
        // VIGR in "navigraph") and filled the map with night-lights/AIRAC
        // as if they were airports (verified in the user's DB:
        // 58 "Night Enhanced" packs rescued by mistake).
        if is_library_pack(title.as_deref().unwrap_or(""), &folder) {
            continue;
        }
        // (v4.31.0) Smart rescue that resolves BOTH of the user's
        // pathological cases:
        //   · `montevideosumu` → SUMU (deliberate ICAO suffix: the
        //     "montevideo" prefix is EXACTLY an airport's municipality,
        //     so "sumu" is the code the dev glued on).
        //   · `gakki-taiyuanwushu` → ZBYN (the "ushu"/USHU suffix is a
        //     coincidence with the name "Wushu"; the "taiyuanw" prefix
        //     is NOT an exact municipality, so we win by name).
        let rescued = smart_rescue_icao(pool, &folder, title.as_deref()).await;
        if let Some(icao) = rescued {
            sqlx::query("UPDATE community_packages SET icao = ?1 WHERE folder_name = ?2")
                .bind(&icao)
                .bind(&folder)
                .execute(pool)
                .await?;
            tracing::info!(
                target: "scan",
                "icao recovered for '{}': {} (substring validated against airports)",
                folder, icao
            );
        }
    }

    Ok(report.packages.len())
}

/// (v4.33.0) Aircraft family mentioned in the text, normalized to
/// a stable key (a320, b777, crj, md11…). Joins variants into a
/// single family so that an addon (sound/tool/livery) correlates
/// with the installed base aircraft of that family. None if there is no recognizable
/// model. ORDER matters: we try the most
/// specific/longest keys first so as not to confuse 737 with 73x, etc.
pub fn aircraft_family(text: &str) -> Option<String> {
    let t = text.to_lowercase();
    use once_cell::sync::Lazy;
    use regex::Regex;
    // (regex pattern with word-boundary, canonical family). First match
    // wins — the order puts the most specific keys first.
    static RES: Lazy<Vec<(Regex, &'static str)>> = Lazy::new(|| {
        [
            (r"\b(?:a3(?:1[89]|2[01])|a32nx|a20n)\b", "a320"),
            (r"\b(?:a330|a338|a339|a33n)\b", "a330"),
            (r"\ba340\b", "a340"),
            (r"\b(?:a350|a359|a35k)\b", "a350"),
            (r"\b(?:a380|a388|a380x)\b", "a380"),
            (r"\b(?:747|74[478]|jumbo)\b", "b747"),
            (r"\b(?:777|77w|77l|77f|772|773|77er)\b", "b777"),
            (r"\b(?:787|78[789]|dreamliner)\b", "b787"),
            (r"\b(?:767|76[0-9])\b", "b767"),
            (r"\b(?:757)\b", "b757"),
            (r"\b(?:737|738|739|73m|73x|b38m)\b", "b737"),
            (r"\bcrj\b", "crj"),
            (r"\bmd[\s-]?11\b", "md11"),
            (r"\b(?:md[\s-]?8[0-9]|md[\s-]?90)\b", "md80"),
            (r"\batr\b", "atr"),
            (r"\b(?:e1?[79][05]|embraer)\b", "ejet"),
            (r"\b(?:dh[c]?[\s-]?8|q400)\b", "dash8"),
            (r"\btbm\b", "tbm"),
            (r"\b(?:c172|cessna)\b", "c172"),
        ]
        .iter()
        .map(|(p, f)| (Regex::new(p).unwrap(), *f))
        .collect()
    });
    for (re, fam) in RES.iter() {
        if re.is_match(&t) {
            return Some((*fam).to_string());
        }
    }
    None
}

/// (v4.24.1) Is the package a LIBRARY / add-on and not an
/// airport? Single source of truth for the map AND the dashboard: the
/// flag travels in CommunityPackageRow (`isLibraryPack`) and the dashboard's
/// AIRPORTS count uses it the same — so both numbers
/// ALWAYS match and the AIRAC/night lights/enhancements/excludes packs do not
/// show up as airports (user request).
/// (v6.1) A livery inside a pack: the `[FLTSIM.N]` entry of aircraft.cfg.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackLivery {
    /// The entry's `title` (name MSFS shows).
    pub title: String,
    /// `atc_id` — the registration (e.g. "N399DA").
    pub registration: Option<String>,
    /// `atc_airline` — visible airline.
    pub airline: Option<String>,
    /// `texture` — suffix of the texture variant.
    pub texture: Option<String>,
    /// Container (folder under SimObjects/Airplanes) it belongs to.
    pub container: String,
}

/// (v6.1) Enumerates a pack's liveries: reads each
/// `SimObjects/{Airplanes,Rotorcraft}/<dir>/aircraft.cfg` and returns one entry
/// per `[FLTSIM.N]` block with its title + registration + airline. So that when
/// clicking a livery pack (in Addons or Link Map) you can see what liveries it carries.
pub fn list_pack_liveries(install_path: &str) -> Vec<PackLivery> {
    let root = Path::new(install_path);
    let mut out: Vec<PackLivery> = Vec::new();
    for kind in ["Airplanes", "Rotorcraft"] {
        let so = root.join("SimObjects").join(kind);
        let Ok(entries) = std::fs::read_dir(&so) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let container = dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            let cfg = dir.join("aircraft.cfg");
            if let Ok(raw) = std::fs::read_to_string(&cfg).or_else(|_| {
                std::fs::read(&cfg).map(|b| String::from_utf8_lossy(&b).into_owned())
            }) {
                parse_fltsim_blocks(&raw, &container, &mut out);
            }
            // (v6.2.21) FENIX format: its livery packs do not carry
            // aircraft.cfg with [FLTSIM.N] — each livery lives in
            // `<container>/liveries/**/livery.cfg` with `[GENERAL] name` +
            // `[FLTSIM] atc_id/atc_airline`. Without this the modal came out EMPTY
            // for Fenix packs (reported with fnx-aircraft-321-liveries).
            let liveries_dir = dir.join("liveries");
            if liveries_dir.is_dir() {
                for e in walkdir::WalkDir::new(&liveries_dir)
                    .max_depth(4)
                    .into_iter()
                    .flatten()
                {
                    if e.file_type().is_file()
                        && e.file_name().eq_ignore_ascii_case("livery.cfg")
                    {
                        if let Ok(raw) = std::fs::read_to_string(e.path()).or_else(|_| {
                            std::fs::read(e.path())
                                .map(|b| String::from_utf8_lossy(&b).into_owned())
                        }) {
                            parse_fenix_livery_cfg(&raw, &container, &mut out);
                        }
                    }
                }
            }
        }
    }
    // Sorts by airline and then registration for a readable list.
    out.sort_by(|a, b| {
        a.airline
            .cmp(&b.airline)
            .then(a.registration.cmp(&b.registration))
            .then(a.title.cmp(&b.title))
    });
    out
}

/// (v6.2.21) Parses a FENIX `livery.cfg`: `[GENERAL] name = "..."` +
/// `[FLTSIM] atc_id = / atc_airline =`. One file = one livery.
fn parse_fenix_livery_cfg(raw: &str, container: &str, out: &mut Vec<PackLivery>) {
    let unquote = |v: &str| -> Option<String> {
        let s = v.trim().trim_matches('"').trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    };
    let mut title = String::new();
    let mut registration: Option<String> = None;
    let mut airline: Option<String> = None;
    let mut section = String::new();
    for line in raw.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            section = t.to_ascii_lowercase();
            continue;
        }
        let Some((k, v)) = t.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        match (section.as_str(), key.as_str()) {
            ("[general]", "name") => {
                if let Some(s) = unquote(v) {
                    title = s;
                }
            }
            ("[fltsim]", "atc_id") => registration = unquote(v),
            ("[fltsim]", "atc_airline") => airline = unquote(v),
            // (04/11) Some PMDG paints carry it in [GENERAL].
            (_, "atc_id") if registration.is_none() => registration = unquote(v),
            (_, "atc_airline") if airline.is_none() => airline = unquote(v),
            _ => {}
        }
    }
    if !title.is_empty() {
        out.push(PackLivery {
            title,
            registration,
            airline,
            texture: None,
            container: container.to_string(),
        });
    }
}

/// Parses the `[FLTSIM.N]` blocks of an aircraft.cfg and pushes a `PackLivery`
/// for each one that has at least `title`.
fn parse_fltsim_blocks(raw: &str, container: &str, out: &mut Vec<PackLivery>) {
    let unquote = |v: &str| -> Option<String> {
        let s = v.trim().trim_matches('"').trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    };
    let mut in_block = false;
    let mut cur: Option<PackLivery> = None;
    let flush = |cur: &mut Option<PackLivery>, out: &mut Vec<PackLivery>| {
        if let Some(l) = cur.take() {
            if !l.title.is_empty() {
                out.push(l);
            }
        }
    };
    for line in raw.lines() {
        let t = line.trim();
        let low = t.to_ascii_lowercase();
        if low.starts_with("[fltsim.") {
            flush(&mut cur, out);
            in_block = true;
            cur = Some(PackLivery {
                title: String::new(),
                registration: None,
                airline: None,
                texture: None,
                container: container.to_string(),
            });
            continue;
        }
        // Another [..] section closes the fltsim block.
        if t.starts_with('[') {
            flush(&mut cur, out);
            in_block = false;
            continue;
        }
        if !in_block {
            continue;
        }
        let Some((key, val)) = t.split_once('=') else {
            continue;
        };
        let Some(l) = cur.as_mut() else { continue };
        match key.trim().to_ascii_lowercase().as_str() {
            "title" => {
                if let Some(v) = unquote(val) {
                    l.title = v;
                }
            }
            "atc_id" => l.registration = unquote(val),
            "atc_airline" => l.airline = unquote(val),
            "texture" => l.texture = unquote(val),
            _ => {}
        }
    }
    flush(&mut cur, out);
}

pub fn is_library_pack(title: &str, folder_name: &str) -> bool {
    use once_cell::sync::Lazy;
    use regex::Regex;
    static RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(
            r"(?ix)\b(
              librar(?:y|ies) | developers?\s*pack | object\s*pack | asset\s*pack |
              jetways? | vehicles? | vehicle\s*pack | vegetation | trees? | grass |
              autogen | landmark\s*packs? | asobo\s*objects? | simobjects? | sdk | placeholder |
              airac | navdata | navigraph |
              night\s*-?\s*lights? | nightlights? | lights?\s*pack |
              enhancements? | enhanced |
              excludes? | excluder | merge | aerials? | ortho | mesh | photogrammetry |
              city\s*pack | citypack | static\s*aircraft |
              # v4.26.0 - GSX and its replacement packs are NOT airports.
              # The prefix rescue validated FSDR -fsdreamteam- against
              # Desroches Airport and GSX Pro showed up on the map; the
              # z-fsdreamteam-gsx-x of HAECO/CASL/catering did too.
              fsdreamteam-gsx | gsx[\s-]*pro | gsx\s*world
            )\b",
        )
        .unwrap()
    });
    let hay = format!("{} {}", title, folder_name);
    RE.is_match(&hay)
}

/// (v4.27.0) Resolves ICAO by airport NAME. Tokenizes the
/// folder/title (including progressive prefixes for "taiyuanwushu"
/// without a separator), looks each token >=5 chars up against `airports.name`
/// (`LIKE '%token%'`), and returns the ICAO **only if all the
/// matches point to the same airport** (unique result).
/// Verified real case: gakki-taiyuanwushu → "taiyuan" matches
/// "Taiyuan Wusu International Airport" → ZBYN.
/// (v4.31.0) Rescue orchestrator. Combines three signals in order
/// of reliability to tell a deliberate ICAO from an
/// orthographic coincidence:
///   1. **Glued city-ICAO suffix**: the last 4 letters of the
///      folder are a valid ICAO AND the remaining prefix is EXACTLY
///      an airport's municipality → deliberate (montevideo+sumu).
///   2. **Airport name**: a token of the folder matches uniquely
///      in airports.name/municipality (taiyuan → ZBYN).
///   3. **Embedded suffix/prefix** as a last resort.
async fn smart_rescue_icao(
    pool: &SqlitePool,
    folder: &str,
    title: Option<&str>,
) -> Option<String> {
    // (1) ICAO suffix with the city glued in front.
    let lower = folder.to_lowercase();
    let alpha: String = lower.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    if alpha.len() >= 6 {
        let suffix = &alpha[alpha.len() - 4..];
        let prefix = &alpha[..alpha.len() - 4];
        let suffix_upper = suffix.to_uppercase();
        // Is the suffix a real ICAO?
        let suffix_is_icao = sqlx::query_scalar::<_, String>(
            "SELECT icao FROM airports WHERE icao = ?1 LIMIT 1",
        )
        .bind(&suffix_upper)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .is_some();
        if suffix_is_icao && prefix.len() >= 4 {
            // Is the prefix EXACTLY the municipality (or name without
            // spaces) of some airport? Then the dev wrote
            // city+ICAO on purpose.
            let prefix_is_city = sqlx::query_scalar::<_, i64>(
                r#"
                SELECT 1 FROM airports
                WHERE LOWER(REPLACE(municipality,' ','')) = ?1
                   OR LOWER(REPLACE(name,' ','')) = ?1
                LIMIT 1
                "#,
            )
            .bind(prefix)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten()
            .is_some();
            if prefix_is_city {
                return Some(suffix_upper);
            }
        }
    }
    // (2) By airport name.
    for text in [Some(folder), title].into_iter().flatten() {
        if let Some(icao) = rescue_by_airport_name(pool, text).await {
            return Some(icao);
        }
    }
    // (3) Embedded suffix/prefix (last resort).
    for text in [Some(folder), title].into_iter().flatten() {
        if let Some(icao) = rescue_embedded_icao(pool, text).await {
            return Some(icao);
        }
    }
    None
}

async fn rescue_by_airport_name(pool: &SqlitePool, text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let mut tokens: std::collections::HashSet<String> = std::collections::HashSet::new();
    for raw in lower.split(|c: char| !c.is_ascii_alphabetic()) {
        if raw.len() >= 5 {
            tokens.insert(raw.to_string());
        }
        // No separator (`taiyuanwushu`) → we try progressive prefixes
        // of 5..=11 characters. If "taiyuan" matches uniquely and nothing else
        // contradicts, we win.
        if raw.len() > 11 {
            for n in 5..=11 {
                tokens.insert(raw[..n].to_string());
            }
        }
    }
    if tokens.is_empty() {
        return None;
    }
    let mut winners: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    for tok in &tokens {
        let pattern = format!("%{}%", tok);
        let rows = sqlx::query_scalar::<_, String>(
            "SELECT icao FROM airports WHERE LOWER(name) LIKE ?1 LIMIT 2",
        )
        .bind(&pattern)
        .fetch_all(pool)
        .await
        .ok()?;
        // Tokens that match MANY airports are not useful
        // ("inter"/"airport" would match hundreds) — we discard them.
        if rows.len() == 1 {
            winners.insert(rows[0].clone());
        }
    }
    if winners.len() == 1 {
        return winners.into_iter().next();
    }
    None
}

/// (v4.24.0) Looks for an ICAO embedded in `text` without word boundaries: tries
/// each 4-letter window against the `airports` table. Selection:
///   1. window at the END of the string (`montevideosumu` → SUMU),
///   2. window at the START,
///   3. a single distinct match in the interior.
/// Several distinct interior matches → ambiguous → None.
async fn rescue_embedded_icao(pool: &SqlitePool, text: &str) -> Option<String> {
    let upper = text.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    if bytes.len() < 4 {
        return None;
    }
    let mut windows: Vec<(usize, String)> = Vec::new();
    for i in 0..=bytes.len() - 4 {
        let w = &bytes[i..i + 4];
        if w.iter().all(|b| b.is_ascii_alphabetic()) {
            if let Ok(s) = String::from_utf8(w.to_vec()) {
                windows.push((i, s));
            }
        }
    }
    if windows.is_empty() {
        return None;
    }
    // A single query with IN (...) to validate all the windows.
    let mut sql = String::from("SELECT icao FROM airports WHERE icao IN (");
    for (k, _) in windows.iter().enumerate() {
        if k > 0 {
            sql.push(',');
        }
        sql.push('?');
    }
    sql.push(')');
    let mut q = sqlx::query_scalar::<_, String>(&sql);
    for (_, w) in &windows {
        q = q.bind(w.clone());
    }
    let valid: std::collections::HashSet<String> =
        q.fetch_all(pool).await.ok()?.into_iter().collect();
    if valid.is_empty() {
        return None;
    }
    let hits: Vec<&(usize, String)> = windows
        .iter()
        .filter(|(_, w)| valid.contains(w))
        .collect();
    // (v4.24.1) ONLY exact suffix or prefix. The previous rule of
    // "single interior match" promoted pseudo-ICAOs hidden in
    // common words (ENHA in "enhanced", SING in "singapore",
    // VIGR in "navigraph") and filled the map with junk.
    // 1. Exact suffix (`montevideosumu` → SUMU).
    if let Some((_, w)) = hits.iter().find(|(i, _)| i + 4 == bytes.len()) {
        return Some(w.clone());
    }
    // 2. Exact prefix (`sumu-montevideo` → SUMU).
    if let Some((_, w)) = hits.iter().find(|(i, _)| *i == 0) {
        return Some(w.clone());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_livery_registration_is_read_from_any_section() {
        let mut out = Vec::new();
        let cfg = ["[GENERAL]", "name = \"Air Canada\"", "atc_id = \"C-FIVM\"", "[FLTSIM]", "atc_airline = \"ACA\""];
        parse_fenix_livery_cfg(&cfg.join("\n"), "X", &mut out);
        assert_eq!(out[0].registration.as_deref(), Some("C-FIVM"));
        assert_eq!(out[0].airline.as_deref(), Some("ACA"));

        let mut out = Vec::new();
        let cfg = ["[GENERAL]", "name = \"A\"", "atc_id = \"X-AAAA\"", "[FLTSIM]", "atc_id = \"Y-BBBB\""];
        parse_fenix_livery_cfg(&cfg.join("\n"), "X", &mut out);
        assert_eq!(out[0].registration.as_deref(), Some("Y-BBBB"), "[FLTSIM] takes precedence");
    }

    /// Enabling and disabling renames `layout.json`: the date must not change.
    #[test]
    fn toggling_does_not_change_the_update_date() {
        let tmp = tempfile::tempdir().unwrap();
        let pkg = tmp.path().join("addon");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("layout.json"), "{}").unwrap();
        let on = last_update(&pkg).expect("fecha");
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::rename(pkg.join("layout.json"), pkg.join("layout.json.disabled")).unwrap();
        assert_eq!(last_update(&pkg).as_deref(), Some(on.as_str()));
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(pkg.join("manifest.json"), "{}").unwrap();
        assert!(last_update(&pkg).unwrap() > on, "a new version does move it");
    }

    fn package(folder: &str, install_path: &str) -> ScannedPackage {
        ScannedPackage {
            link_target: None,
            link_managed: false,
            also_in: None,
            folder_name: folder.to_string(),
            install_path: install_path.to_string(),
            title: folder.to_string(),
            creator: None,
            content_type: None,
            package_version: None,
            minimum_game_version: None,
            icao: None,
            size_bytes: None,
            folder_modified_at: None,
            dependencies_count: 0,
            dependency_names: Vec::new(),
            enabled: true,
            simobject_dirs: Vec::new(),
            base_containers: Vec::new(),
            icao_types: Vec::new(),
            last_update: None,
            thumbnail_path: None,
            has_own_model: false,
            has_flight_model: false,
            has_manifest: true,
        }
    }

    fn report(packages: Vec<ScannedPackage>) -> ScanReport {
        ScanReport {
            packages,
            skipped_no_manifest: 0,
            skipped_invalid_manifest: 0,
            community_path: String::new(),
            broken_links: Vec::new(),
        }
    }

    /// Community2024 adds its own, and what is repeated is ruled by Community.
    #[test]
    fn a_second_folder_adds_its_packages_and_flags_the_repeated_ones() {
        let main = report(vec![package("acme-airport", r"B:\Community\acme-airport")]);
        let extra = report(vec![
            package("ACME-airport", r"B:\Community2024\ACME-airport"),
            package("solo-2024", r"B:\Community2024\solo-2024"),
        ]);

        let merged = merge(main, extra);

        assert_eq!(merged.packages.len(), 2);
        assert_eq!(merged.packages[0].install_path, r"B:\Community\acme-airport");
        assert_eq!(merged.packages[0].also_in.as_deref(), Some(r"B:\Community2024\ACME-airport"));
        assert_eq!(merged.packages[1].folder_name, "solo-2024");
        assert_eq!(merged.packages[1].also_in, None);
    }

    /// A linked addon is scanned in full and says where it is; a broken link is
    /// counted separately, because there is no package left to read.
    #[cfg(windows)]
    #[test]
    fn a_scan_sees_through_links_and_reports_the_broken_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let community = tmp.path().join("Community");
        let real = tmp.path().join("Addons").join("acme-airport");
        let gone = tmp.path().join("Addons").join("acme-perdido");
        std::fs::create_dir_all(&community).unwrap();
        std::fs::create_dir_all(&real).unwrap();
        std::fs::create_dir_all(&gone).unwrap();
        std::fs::write(real.join("manifest.json"), r#"{"title":"Acme","content_type":"SCENERY"}"#).unwrap();
        std::fs::write(real.join("layout.json"), "{}").unwrap();
        crate::folder_link::tests::junction(&community.join("acme-airport"), &real);
        crate::folder_link::tests::junction(&community.join("acme-perdido"), &gone);
        std::fs::remove_dir_all(&gone).unwrap();

        let found = scan(&community, &SizeCache::new()).unwrap();

        assert_eq!(found.packages.len(), 1);
        let pkg = &found.packages[0];
        assert_eq!(pkg.title, "Acme");
        assert!(pkg.link_target.as_deref().is_some_and(|t| t.ends_with("acme-airport")));
        assert!(!pkg.link_managed);
        assert_eq!(found.broken_links.len(), 1);
        assert_eq!(found.broken_links[0].folder_name, "acme-perdido");
    }

    /// End-to-end scan and save: the INSERT matches its columns.
    #[tokio::test]
    async fn a_scan_saves_the_aircraft_types() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();

        let tmp = tempfile::tempdir().unwrap();
        let pkg = tmp.path().join("acme-aircraft-a320");
        let container = pkg.join("SimObjects").join("Airplanes").join("Acme_A320");
        std::fs::create_dir_all(&container).unwrap();
        std::fs::write(pkg.join("manifest.json"), r#"{"title":"Acme A320","content_type":"AIRCRAFT"}"#).unwrap();
        std::fs::write(pkg.join("layout.json"), "{}").unwrap();
        std::fs::write(container.join("aircraft.cfg"), "[GENERAL]\nicao_type_designator = \"A20N\"\n").unwrap();

        let report = scan(tmp.path(), &SizeCache::new()).unwrap();
        assert_eq!(report.packages.len(), 1);
        sync_to_db(&pool, &report).await.unwrap();
        let (types,): (String,) = sqlx::query_as("SELECT icao_types_json FROM community_packages")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(types, r#"["A20N"]"#);
        let (updated,): (Option<String>,) = sqlx::query_as("SELECT last_update FROM community_packages")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(updated.is_some());
    }

    #[test]
    fn aircraft_cfg_declares_its_icao_types() {
        let cfg = [
            "[GENERAL]",
            "; icao_type_designator = \"B738\"",
            "ICAO_type_designator = \"a20n\" ; neo",
            "[FLTSIM.0]",
            "icao_type_designator=E170",
            "icao_type_designator = \"$$:\"",
            "icao_type_designator = \"ASOBO4J\"",
        ]
        .join("\r\n");
        let mut out = Vec::new();
        icao_types_in(&cfg, &mut out);
        assert_eq!(out, vec!["A20N", "E170"]);
    }

    #[test]
    fn pretty_folder_name_handles_dashes_and_underscores() {
        assert_eq!(
            pretty_folder_name("bravoairspace-airport-mdsd-las-americas"),
            "Bravoairspace Airport Mdsd Las Americas"
        );
        assert_eq!(
            pretty_folder_name("foo_bar-baz"),
            "Foo Bar Baz"
        );
        assert_eq!(pretty_folder_name(""), "");
    }

    #[test]
    fn short_airport_codes_need_a_clear_pattern_and_a_real_airport() {
        let code = |f: &str| short_airport_code(f);
        assert_eq!(code("acme-airport-s50-auburn").as_deref(), Some("S50"));
        assert_eq!(code("acme-airports-0s9-jefferson").as_deref(), Some("0S9"));
        assert_eq!(code("acme_airport_1n7").as_deref(), Some("1N7"));
        assert_eq!(code("fs24-asobo-airport-eg78-outskerries").as_deref(), Some("EG78"));
        assert_eq!(code("acme-airport-klax-los-angeles"), None, "four letters: the other path already handles it");
        assert_eq!(code("acme-airport-123-x"), None, "no letters");
        assert_eq!(code("pmdg-a32-livery"), None, "outside the pattern");
        assert_eq!(code("acme-b73-airport"), None);
        assert_eq!(code("airportsim-a32-liveries"), None);

        let valid: std::collections::HashSet<String> = ["KS50", "EG78"].iter().map(|s| s.to_string()).collect();
        assert_eq!(known_short_code("S50", &valid).as_deref(), Some("KS50"));
        assert_eq!(known_short_code("EG78", &valid).as_deref(), Some("EG78"));
        assert_eq!(known_short_code("0S9", &valid), None);
    }

    #[test]
    fn icao_extraction_word_boundary() {
        assert_eq!(extract_icao("MDSD Las Americas"), Some("MDSD".to_string()));
        assert_eq!(extract_icao("bravoairspace-mdsd"), Some("MDSD".to_string()));
        // 5 consecutive letters don't match a 4-letter ICAO
        assert_eq!(extract_icao("MDSDX International"), None);
        assert_eq!(extract_icao("a320 livery"), None);
    }
}
