use std::path::{Path, PathBuf};

use once_cell::sync::Lazy;
use regex::Regex;
use serde::Serialize;

/// Supported MSFS install variants. Each (sim, store)
/// combo has its own `UserCfg.opt` at a different path,
/// and therefore its own `Community` folder.
///
/// We use it for two things:
///   1. Automatic detection of the Community folder (the default
///      variant is still the first one found, v0.1.17 behavior, so as not to break
///      users with a single installation).
///   2. **Full uninstall** (v0.1.19): when the user removes a
///      package we want to delete it from every Community that exists,
///      in case they have Steam and MS Store in parallel or MSFS 2020 +
///      MSFS 2024 side by side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MsfsVariant {
    /// MSFS 2020 MS Store version (`Microsoft.FlightSimulator_8wekyb3d8bbwe`).
    MsStore2020,
    /// MSFS 2020 Steam version (profile in `%APPDATA%\Microsoft Flight Simulator\`).
    Steam2020,
    /// MSFS 2024 MS Store version (`Microsoft.Limitless_8wekyb3d8bbwe`).
    MsStore2024,
    /// MSFS 2024 Steam version (profile in `%APPDATA%\Microsoft Flight Simulator 2024\`).
    Steam2024,
}

impl MsfsVariant {
    /// Short label for logs and for the `variant` field that is
    /// serialized to the frontend.
    pub const fn label(self) -> &'static str {
        match self {
            MsfsVariant::MsStore2020 => "msstore-2020",
            MsfsVariant::Steam2020 => "steam-2020",
            MsfsVariant::MsStore2024 => "msstore-2024",
            MsfsVariant::Steam2024 => "steam-2024",
        }
    }
}

/// Description of a detected MSFS Community folder, ready for the UI.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommunityInfo {
    /// Absolute path to the Community directory.
    pub path: String,
    /// Variant label (`steam-2020`, `msstore-2020`,
    /// `steam-2024`, `msstore-2024`). Before it was only `"steam"` /
    /// `"msstore"`; in v0.1.19 it was extended to distinguish between 2020 and
    /// 2024. The frontend treats it as an opaque string so adding
    /// new values is backward-compatible.
    pub variant: &'static str,
    /// True if the directory actually exists and is writable.
    pub exists: bool,
}

/// Attempt to auto-detect **a** MSFS Community folder by parsing
/// `UserCfg.opt`. Returns the first variant found; order of
/// preference: MSFS 2020 MS Store → Steam → MSFS 2024 MS Store → Steam.
///
/// This is the endpoint the scanner / installer uses to know
/// "where do I install new packages". That is why we prefer 2020 (MSFS 2024
/// is still not supported for SceneryAddons/Simplaza downloads
/// in most packages; the universe there is very different).
///
/// Returns `Ok(None)` if we find no installation.
///
/// (v5.1.0) The preference is NO longer fixed to 2020: it picks the variant of the
/// MSFS version the user selected (`crate::sim`). It prioritizes a
/// folder of that version that EXISTS; if none, any of that version; and
/// as a last resort, the first available.
pub fn detect_community_folder() -> anyhow::Result<Option<CommunityInfo>> {
    let all = detect_all_community_folders()?;
    let token = if crate::sim::is_2024() { "2024" } else { "2020" };
    let chosen = all
        .iter()
        .find(|c| c.variant.contains(token) && c.exists)
        .or_else(|| all.iter().find(|c| c.variant.contains(token)))
        .or_else(|| all.iter().find(|c| c.exists))
        .or_else(|| all.first())
        .cloned();
    Ok(chosen)
}

/// Returns **all** the detected Community folders, one per
/// MSFS variant installed on the system. Useful for the full
/// uninstall (v0.1.19): a package can live
/// simultaneously in the Steam and MS Store Community if
/// the user has both versions, or duplicated between 2020 and 2024.
///
/// The list order is stable: 2020 MS Store, 2020 Steam,
/// 2024 MS Store, 2024 Steam. Only variants with a locatable
/// `UserCfg.opt` are included; the rest do not appear.
///
/// **Note on `exists`:** the flag only reflects whether the Community
/// folder physically exists; the UserCfg may point to a
/// path the user moved/deleted. The caller (`uninstall_by_folder`)
/// filters by this flag to avoid touching invalid paths.
pub fn detect_all_community_folders() -> anyhow::Result<Vec<CommunityInfo>> {
    if let Some(dir) = crate::test_env::community_override() {
        return Ok(vec![CommunityInfo {
            exists: dir.is_dir(),
            path: dir.to_string_lossy().into_owned(),
            variant: if crate::sim::is_2024() { "steam-2024" } else { "steam-2020" },
        }]);
    }
    let mut out = Vec::new();
    for (cfg, variant) in find_all_user_cfgs() {
        match read_packages_path(&cfg) {
            Ok(Some(path)) => {
                let community = path.join("Community");
                let exists = community.is_dir();
                out.push(CommunityInfo {
                    path: community.to_string_lossy().into_owned(),
                    variant: variant.label(),
                    exists,
                });
            }
            Ok(None) => {
                tracing::warn!(
                    target: "community",
                    "{}: UserCfg.opt sin InstalledPackagesPath en {}",
                    variant.label(),
                    cfg.display()
                );
            }
            Err(e) => {
                tracing::warn!(
                    target: "community",
                    "{}: could not read {} ({:#})",
                    variant.label(),
                    cfg.display(),
                    e
                );
            }
        }
    }
    Ok(out)
}

/// (05/11) The `Community2024` of each installed MSFS 2024: MSFS 2024 also reads
/// that folder, which sits next to `Community`. It is kept apart from
/// [`detect_all_community_folders`] because nothing is installed there: whatever you already have
/// is only read and managed. In tests, the one from `SIMFLEET_COMMUNITY_DIR` plus «2024».
pub fn secondary_community_folders() -> Vec<PathBuf> {
    if let Some(dir) = crate::test_env::community_override() {
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
            return Vec::new();
        };
        let extra = dir.with_file_name(format!("{name}2024"));
        return if extra.is_dir() { vec![extra] } else { Vec::new() };
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for (cfg, variant) in find_all_user_cfgs() {
        if !matches!(variant, MsfsVariant::MsStore2024 | MsfsVariant::Steam2024) {
            continue;
        }
        if let Ok(Some(path)) = read_packages_path(&cfg) {
            let extra = path.join("Community2024");
            if extra.is_dir() && !out.contains(&extra) {
                out.push(extra);
            }
        }
    }
    out
}

/// (v5.3.4) Which MSFS versions are installed? Returns
/// `(has_2020, has_2024)` depending on which variants have `UserCfg.opt`.
/// The splash uses it to ask for the version ONLY when both are present.
pub fn detect_installed_sims() -> (bool, bool) {
    let mut has_2020 = false;
    let mut has_2024 = false;
    for (_, variant) in find_all_user_cfgs() {
        match variant {
            MsfsVariant::MsStore2020 | MsfsVariant::Steam2020 => has_2020 = true,
            MsfsVariant::MsStore2024 | MsfsVariant::Steam2024 => has_2024 = true,
        }
    }
    (has_2020, has_2024)
}

/// (02/11) Installed MSFS variants, in order of preference; the startup
/// sequence chooses which one to open.
pub fn installed_variants() -> Vec<MsfsVariant> {
    find_all_user_cfgs().into_iter().map(|(_, v)| v).collect()
}

/// (06/11) `UserCfg.opt` of the chosen simulator.
pub fn active_user_cfg() -> Option<PathBuf> {
    let want_2024 = crate::sim::is_2024();
    find_all_user_cfgs()
        .into_iter()
        .find(|(_, v)| matches!(v, MsfsVariant::MsStore2024 | MsfsVariant::Steam2024) == want_2024)
        .map(|(path, _)| path)
}

/// (05/12) The sim's `UserCfg.opt` even before SimFleet knows which sim is
/// used (the sim closed at startup): the active one, else any, 2024 first.
pub fn any_user_cfg() -> Option<PathBuf> {
    active_user_cfg().or_else(|| {
        let all = find_all_user_cfgs();
        all.iter()
            .find(|(_, v)| matches!(v, MsfsVariant::MsStore2024 | MsfsVariant::Steam2024))
            .or(all.first())
            .map(|(p, _)| p.clone())
    })
}

/// Lists all the paths to the `UserCfg.opt` of every MSFS variant
/// present on the system, in order of preference.
fn find_all_user_cfgs() -> Vec<(PathBuf, MsfsVariant)> {
    let mut out = Vec::new();

    // MSFS 2020 — MS Store (WinUI/UWP package).
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let p = Path::new(&local)
            .join("Packages")
            .join("Microsoft.FlightSimulator_8wekyb3d8bbwe")
            .join("LocalCache")
            .join("UserCfg.opt");
        if p.is_file() {
            out.push((p, MsfsVariant::MsStore2020));
        }
    }

    // MSFS 2020 — Steam (classic profile in %APPDATA%).
    if let Some(roaming) = std::env::var_os("APPDATA") {
        let p = Path::new(&roaming)
            .join("Microsoft Flight Simulator")
            .join("UserCfg.opt");
        if p.is_file() {
            out.push((p, MsfsVariant::Steam2020));
        }
    }

    // MSFS 2024 — MS Store. The official package family name is
    // `Microsoft.Limitless_8wekyb3d8bbwe` (the project's internal name
    // before the public rebrand to "Microsoft Flight Simulator 2024").
    // The folder structure is identical to 2020's.
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let p = Path::new(&local)
            .join("Packages")
            .join("Microsoft.Limitless_8wekyb3d8bbwe")
            .join("LocalCache")
            .join("UserCfg.opt");
        if p.is_file() {
            out.push((p, MsfsVariant::MsStore2024));
        }
    }

    // MSFS 2024 — Steam. The `%APPDATA%\Microsoft Flight
    // Simulator 2024\` folder is the direct equivalent of the 2020 one but
    // with a "2024" suffix.
    if let Some(roaming) = std::env::var_os("APPDATA") {
        let p = Path::new(&roaming)
            .join("Microsoft Flight Simulator 2024")
            .join("UserCfg.opt");
        if p.is_file() {
            out.push((p, MsfsVariant::Steam2024));
        }
    }

    out
}

/// (v6.1) ROOT folder of MSFS's state PROFILE where the addons' `work/` live
/// (iFly, PMDG…). NOTE: it is NOT the Community folder
/// (`InstalledPackagesPath`); it is MSFS's user profile. The structure
/// differs by version, verified on disk:
///   · 2020 → `<profile>\Packages\<pkg>\work`
///     (Steam: `%APPDATA%\Microsoft Flight Simulator\Packages`)
///   · 2024 → `<profile>\WASM\MSFS2020\<pkg>\work`
///     (Steam: `%APPDATA%\Microsoft Flight Simulator 2024\WASM\MSFS2020`)
/// `prefer_2024` comes from `pref_sim_version`. Returns the first variant of that
/// version whose root directory exists, or `None` if it is not found.
pub fn addon_work_root(prefer_2024: bool) -> Option<PathBuf> {
    for (cfg, variant) in find_all_user_cfgs() {
        let is_2024 = matches!(
            variant,
            MsfsVariant::MsStore2024 | MsfsVariant::Steam2024
        );
        if is_2024 != prefer_2024 {
            continue;
        }
        for base in state_bases(&cfg, variant) {
            let root = if is_2024 {
                base.join("WASM").join("MSFS2020")
            } else {
                base.join("Packages")
            };
            if root.is_dir() {
                return Some(root);
            }
        }
    }
    None
}

/// The folder that holds a profile's state (the addons' `work`): Steam keeps
/// it next to `UserCfg.opt`; the Microsoft Store builds keep `UserCfg.opt` in
/// `LocalCache` and the state in its sibling `LocalState` (their
/// `LocalCache\Packages` is where packages are installed, never `work`).
fn state_bases(cfg: &Path, variant: MsfsVariant) -> Vec<PathBuf> {
    let Some(profile) = cfg.parent() else { return Vec::new() };
    if matches!(variant, MsfsVariant::MsStore2020 | MsfsVariant::MsStore2024) {
        return profile.parent().map(|package| vec![package.join("LocalState")]).unwrap_or_default();
    }
    vec![profile.to_path_buf()]
}

/// Marketplace packages of every installed sim, by store: MSFS 2020 keeps
/// them in `<InstalledPackagesPath>\Official\<store>`, MSFS 2024 in
/// `Official2024\<store>` (and its 2020-compatible ones in `Official2020`).
pub fn official_package_folders() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for (cfg, _) in find_all_user_cfgs() {
        if let Ok(Some(path)) = read_packages_path(&cfg) {
            for official in ["Official", "Official2024", "Official2020"] {
                for store in ["OneStore", "Steam"] {
                    let dir = path.join(official).join(store);
                    if dir.is_dir() && !out.contains(&dir) {
                        out.push(dir);
                    }
                }
            }
        }
    }
    out
}

/// ALL the candidate state roots (`work/`), across ALL the installed
/// versions/profiles. Unlike `addon_work_root` (which picks
/// a single root per version), this joins:
///   · 2020 → `<profile2020>\Packages`
///   · 2024 → `<profile2024>\WASM\MSFS2024`  (where PMDG 2024 writes its
///            per-registration configs, used by doguer27's app)
///   · 2024 → `<profile2024>\WASM\MSFS2020`  (where iFly leaves its `work`)
/// The aircraft `.ini` installer looks for the `pmdg-aircraft-*` /
/// `ifly-aircraft-*` package in the FIRST of these roots where it really exists,
/// so it works regardless of where each addon created it.
pub fn addon_work_roots_all() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for (cfg, variant) in find_all_user_cfgs() {
        let is_2024 = matches!(
            variant,
            MsfsVariant::MsStore2024 | MsfsVariant::Steam2024
        );
        for base in state_bases(&cfg, variant) {
            if is_2024 {
                out.push(base.join("WASM").join("MSFS2024"));
                out.push(base.join("WASM").join("MSFS2020"));
            } else {
                out.push(base.join("Packages"));
            }
        }
    }
    out.into_iter().filter(|p| p.is_dir()).collect()
}

/// (v6.2.46) `WASM\MSFS2024` root of the MSFS 2024 profile, where PMDG (in
/// 2024) stores the per-registration configs (`{wasm}\work\Aircraft\{atc_id}.ini`),
/// EXACTLY the path doguer27's app uses. The subfolder may not
/// exist yet (PMDG creates it when flying); we return the path if the 2024 PROFILE
/// exists (guaranteed by its `UserCfg.opt`), and the caller does `create_dir_all`.
pub fn pmdg_2024_work_root() -> Option<PathBuf> {
    for (cfg, variant) in find_all_user_cfgs() {
        if matches!(
            variant,
            MsfsVariant::MsStore2024 | MsfsVariant::Steam2024
        ) {
            if let Some(base) = state_bases(&cfg, variant).into_iter().next() {
                return Some(base.join("WASM").join("MSFS2024"));
            }
        }
    }
    None
}

static PACKAGES_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?i)InstalledPackagesPath\s+"(.+?)""#).unwrap());

fn read_packages_path(cfg: &Path) -> anyhow::Result<Option<PathBuf>> {
    let content = std::fs::read_to_string(cfg)?;
    Ok(PACKAGES_RE
        .captures(&content)
        .and_then(|c| c.get(1))
        .map(|m| PathBuf::from(m.as_str().trim())))
}

/// Auxiliary folders where some installers (.exe) leave
/// files outside Community: these are the "extras" that are candidates for
/// cleanup during the full uninstall. We return the **base** paths
/// (without the package name) so the caller combines them with the folder name
/// of the package to delete.
///
/// Each entry is `(label, path_base)` where:
///   · `label`: short label for the log / UI.
///   · `path_base`: folder to which the package's folder name would be
///                  added to form the deletion candidate.
///
/// **What do we include?**
///   · `Documents\MSFS Sceneries\`: historical convention of
///     .exe installers (Aerosoft, Drzewiecki, FSDreamTeam). Some
///     put the assets there instead of Community and then link via
///     symlink or registry. If `Documents\MSFS Sceneries\<pkg>` exists
///     it has to be deleted too.
///   · `Documents\MSFS 2024 Sceneries\`: 2024 variant with the same
///     pattern, seen in addons that already distinguish the version.
///
/// **What do we NOT include?**
///   · MSFS's rolling cache (`rolling.ccc` and similar): these are files
///     shared between all the packages; deleting specific entries
///     requires parsing the binary, and MSFS regenerates them at startup
///     if they are corrupt. Touching them only adds risk with no benefit.
///   · `LocalState\packages\`: it only contains official marketplace
///     packages in the MS Store version, never Community.
pub fn extra_install_locations() -> Vec<(&'static str, PathBuf)> {
    let mut out: Vec<(&'static str, PathBuf)> = Vec::new();

    if crate::test_env::is_active() {
        return out;
    }

    if let Some(docs) = dirs_documents() {
        out.push(("documents-msfs-sceneries", docs.join("MSFS Sceneries")));
        out.push((
            "documents-msfs-2024-sceneries",
            docs.join("MSFS 2024 Sceneries"),
        ));
    }

    out
}

/// Returns `%USERPROFILE%\Documents` when it can be resolved.
/// Tauri does not expose `documents_dir()` without an AppHandle, but the
/// Windows convention is stable: `USERPROFILE` always points to
/// `C:\Users\<user>` and `Documents` is a direct subfolder. This avoids
/// dragging in `dirs` as a dependency for a single path.
fn dirs_documents() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(|p| Path::new(&p).join("Documents"))
}
