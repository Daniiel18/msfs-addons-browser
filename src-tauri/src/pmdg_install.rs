//! (v6.2.45) Installer for PMDG/iFly liveries in **open format**
//! (folder/`.zip` with `livery.cfg` + `texture*`), ported from the app
//! `doguer27/livery_manager_fsto` (its logic verified in `main.py`).
//!
//! What it does (mechanism "A" of that app, the one that works well):
//!   1. Detects the target aircraft by reading `required_tags` from `livery.cfg`
//!      (PMDG) or the `base_container` from `aircraft.cfg` (iFly).
//!   2. (v6.2.47) Copies the livery into its OWN Community package
//!      `pmdg-livery-{name}` / `ifly-livery-{name}` (one folder per
//!      livery, visible as a separate addon) under `SimObjects/Airplanes/…` in
//!      the right variant (`b738_ext`, `b77w_ext`, `900ER`, `GE`, …).
//!   3. Regenerates `layout.json` **in native Rust** (without depending on the
//!      third-party `MSFSLayoutGenerator.exe`).
//!
//! We do NOT install the config `.ini` files here; those follow their own
//! selectable flow in `drop_install` (the aircraft's `work` folder). Only
//! the livery's actual texturing goes here.

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

/// Aircraft family: decides the destination folder structure.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AcType {
    Pmdg,
    Ifly,
}

/// Livery detected inside a drop, ready to install.
#[derive(Clone, Debug)]
pub struct LiveryInfo {
    /// Livery folder (contains `livery.cfg`/`aircraft.cfg` + `texture*`).
    pub path: PathBuf,
    /// Folder name (it will be the destination name).
    pub name: String,
    pub ac_type: AcType,
    /// Aircraft key: "PMDG 737-800", "iFly 737 MAX 8", …
    pub ac_key: String,
    /// SimObjects subfolder for PMDG ("PMDG 737-800"). Empty for iFly.
    pub sim_folder: String,
    /// Variant label for the UI: "PAX", "BCF", "900ER", "GE", …
    pub variant_label: Option<String>,
    /// Airline (from `name =` in `livery.cfg`), for the label.
    pub airline: Option<String>,
}

/// A known PMDG aircraft: visible key, SimObjects folder and the
/// tag→variant map for labeling. The `wasm` is used by the `.ini` installer
/// (in `drop_install`); here we only route textures.
struct PmdgSpec {
    key: &'static str,
    sim_folder: &'static str,
    /// The aircraft's WASM folder (`pmdg-aircraft-77f`, …), where PMDG stores
    /// its per-registration configs in `…\work\Aircraft`.
    wasm: &'static str,
    /// (substring of required_tags → variant label).
    variants: &'static [(&'static str, &'static str)],
}

/// PMDG aircraft database (ported from `AIRCRAFT_DB`). Order
/// matters: the more specific tags (`b739er_ext`) go before the
/// generic ones so they win the substring match.
const PMDG_DB: &[PmdgSpec] = &[
    PmdgSpec {
        key: "PMDG 737-600",
        sim_folder: "PMDG 737-600",
        wasm: "pmdg-aircraft-736",
        variants: &[("b736_ext", "600")],
    },
    PmdgSpec {
        key: "PMDG 737-700",
        sim_folder: "PMDG 737-700",
        wasm: "pmdg-aircraft-737",
        variants: &[
            ("b737bbj1_ext", "BBJ"),
            ("b737_ext", "700"),
        ],
    },
    PmdgSpec {
        key: "PMDG 737-800",
        sim_folder: "PMDG 737-800",
        wasm: "pmdg-aircraft-738",
        variants: &[
            ("b738bdsf_ext", "BDSF"),
            ("b738bcf_ext", "BCF"),
            ("b73bbj2_ext", "BBJ2"),
            ("b738_ext", "PAX"),
        ],
    },
    PmdgSpec {
        key: "PMDG 737-900",
        sim_folder: "PMDG 737-900",
        wasm: "pmdg-aircraft-739",
        variants: &[("b739er_ext", "900ER"), ("b739_ext", "900")],
    },
    PmdgSpec {
        key: "PMDG 777F",
        sim_folder: "PMDG 777F",
        wasm: "pmdg-aircraft-77f",
        variants: &[("b77f_ext", "F")],
    },
    PmdgSpec {
        key: "PMDG 777-300ER",
        sim_folder: "PMDG 777-300ER",
        wasm: "pmdg-aircraft-77w",
        variants: &[("b77w_ext", "300ER")],
    },
    PmdgSpec {
        key: "PMDG 777-200LR",
        sim_folder: "PMDG 777-200LR",
        wasm: "pmdg-aircraft-77l",
        variants: &[("b77l_ext", "200LR")],
    },
    PmdgSpec {
        key: "PMDG 777-200ER",
        sim_folder: "PMDG 777-200ER",
        wasm: "pmdg-aircraft-77er",
        variants: &[
            ("b772_ext,engine_ge", "GE"),
            ("b772_ext,engine_rr", "RR"),
            ("b772_ext,engine_pw", "PW"),
            ("b772_ext", "200ER"),
        ],
    },
];

/// (v6.2.47) Community folder name for ONE livery ("separate
/// folder" mode). It comes from the livery.cfg `name` (airline + registration, e.g.
/// "Air France Cargo (F-GUOB)" → `air-france-cargo-f-guob`); if absent, from the
/// folder name. Per-family prefix to group them and avoid clashes
/// with real packages.
fn package_folder_name(info: &LiveryInfo) -> String {
    let base = info.airline.as_deref().unwrap_or(&info.name);
    let mut slug = sanitize_kebab(base);
    if slug.is_empty() {
        slug = sanitize_kebab(&info.name);
    }
    if slug.is_empty() {
        slug = "livery".to_string();
    }
    let prefix = match info.ac_type {
        AcType::Pmdg => "pmdg-livery",
        AcType::Ifly => "ifly-livery",
    };
    format!("{prefix}-{slug}")
}

/// Converts to ASCII kebab-case: lowercase, spaces→`-`, removes everything that is
/// not `[a-z0-9-]`, collapses and trims dashes. (Same as the original app.)
fn sanitize_kebab(s: &str) -> String {
    let lowered: String = s
        .to_lowercase()
        .chars()
        .map(|c| if c == ' ' || c == '_' { '-' } else { c })
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    // Collapses repeated dashes and trims the ones at the ends.
    let mut out = String::with_capacity(lowered.len());
    let mut prev_dash = false;
    for c in lowered.chars() {
        if c == '-' {
            if !prev_dash && !out.is_empty() {
                out.push('-');
            }
            prev_dash = true;
        } else {
            out.push(c);
            prev_dash = false;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Is the folder `dir` an installable livery? Reads `livery.cfg` (PMDG) or
/// `aircraft.cfg` (iFly) and requires a `texture*` subfolder.
pub fn resolve_livery(dir: &Path) -> Option<LiveryInfo> {
    if !dir.is_dir() {
        return None;
    }
    let mut has_livery_cfg = false;
    let mut has_aircraft_cfg = false;
    let mut has_texture_dir = false;
    for entry in std::fs::read_dir(dir).ok()? {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let lower = name.to_ascii_lowercase();
        if entry.path().is_dir() {
            if lower.starts_with("texture") {
                has_texture_dir = true;
            }
        } else if lower == "livery.cfg" {
            has_livery_cfg = true;
        } else if lower == "aircraft.cfg" {
            has_aircraft_cfg = true;
        }
    }
    if !has_texture_dir {
        return None;
    }

    let folder_name = dir.file_name()?.to_string_lossy().into_owned();

    // --- PMDG: by required_tags from livery.cfg ---
    if has_livery_cfg {
        let cfg = read_lossy(&dir.join_ci("livery.cfg")?);
        let tags = ini_value(&cfg, "required_tags")
            .unwrap_or_default()
            .to_ascii_lowercase();
        if let Some((spec, variant)) = pmdg_match(&tags) {
            return Some(LiveryInfo {
                path: dir.to_path_buf(),
                name: folder_name,
                ac_type: AcType::Pmdg,
                ac_key: spec.key.to_string(),
                sim_folder: spec.sim_folder.to_string(),
                variant_label: Some(variant.to_string()),
                airline: ini_value(&cfg, "name"),
            });
        }
    }

    // --- iFly: aircraft.cfg con base_container hacia iFly ---
    if has_aircraft_cfg {
        let cfg = read_lossy(&dir.join_ci("aircraft.cfg")?).to_ascii_lowercase();
        if cfg.contains("ifly 737-max8") || cfg.contains("ifly-aircraft-737max8") {
            return Some(LiveryInfo {
                path: dir.to_path_buf(),
                name: folder_name,
                ac_type: AcType::Ifly,
                ac_key: "iFly 737 MAX 8".to_string(),
                sim_folder: String::new(),
                variant_label: Some("MAX 8".to_string()),
                airline: None,
            });
        }
    }

    None
}

/// Walks `root` and returns all installable liveries. It does not descend
/// into an already detected livery (its `texture*` folders are not liveries).
pub fn find_liveries(root: &Path) -> Vec<LiveryInfo> {
    let mut out = Vec::new();
    let mut skip_under: Vec<PathBuf> = Vec::new();
    for entry in WalkDir::new(root).sort_by_file_name() {
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_dir() {
            continue;
        }
        let path = entry.path();
        if skip_under.iter().any(|p| path.starts_with(p) && path != p) {
            continue;
        }
        if let Some(info) = resolve_livery(path) {
            skip_under.push(path.to_path_buf());
            out.push(info);
        }
    }
    out
}

/// Installs ONE livery into its OWN Community package (separate folder) and
/// returns its path (so the caller regenerates `layout.json` once).
pub fn install_livery(livery_dir: &Path, community: &Path) -> anyhow::Result<PathBuf> {
    let info = resolve_livery(livery_dir).ok_or_else(|| {
        anyhow::anyhow!(
            "No pude resolver el avión de la livery en {}",
            livery_dir.display()
        )
    })?;

    // (v6.2.47) "Separate folder per livery" mode (doguer27's "addon linker")
    // as the DEFAULT: each livery is its OWN Community package
    // with a readable name (from the livery.cfg `name`) → it shows up as a separate
    // addon in Community and in SimFleet, instead of being buried in a shared package.
    let pkg_name = package_folder_name(&info);
    let pkg = community.join(&pkg_name);
    ensure_manager_package(&pkg, &pkg_name)?;

    let target_base = match info.ac_type {
        AcType::Pmdg => pkg
            .join("SimObjects")
            .join("Airplanes")
            .join(&info.sim_folder)
            .join("liveries")
            .join("pmdg"),
        AcType::Ifly => pkg.join("SimObjects").join("Airplanes"),
    };
    std::fs::create_dir_all(&target_base)?;

    let target = target_base.join(&info.name);
    let backup = target.with_extension("old");
    if target.exists() {
        let _ = std::fs::remove_dir_all(&backup);
        std::fs::rename(&target, &backup)?;
    }
    if let Err(e) = copy_dir(livery_dir, &target) {
        if backup.exists() {
            let _ = std::fs::rename(&backup, &target);
        }
        return Err(e.into());
    }
    let _ = std::fs::remove_dir_all(&backup);
    tracing::info!(
        target: "drop",
        "livery instalada: {} → {}",
        info.name, target.display()
    );
    Ok(pkg)
}

/// Creates the livery package (manifest + placeholder layout) if it does not exist.
/// It does not overwrite an existing manifest.
fn ensure_manager_package(pkg: &Path, title: &str) -> anyhow::Result<()> {
    std::fs::create_dir_all(pkg)?;
    let manifest = pkg.join("manifest.json");
    if !manifest.exists() {
        // Minimal manifest: EXACTLY the one the original app uses (tested
        // in the sim). content_type AIRCRAFT so that MSFS loads it.
        let body = serde_json::json!({
            "dependencies": [],
            "content_type": "AIRCRAFT",
            "title": title,
            "creator": "SimFleet",
            "package_version": "1.0.0"
        });
        std::fs::write(&manifest, serde_json::to_string_pretty(&body)?)?;
    }
    let layout = pkg.join("layout.json");
    if !layout.exists() {
        std::fs::write(&layout, "{\n  \"content\": []\n}")?;
    }
    Ok(())
}

#[derive(Serialize)]
struct LayoutEntry {
    path: String,
    size: u64,
    date: u64,
}
#[derive(Serialize)]
struct Layout {
    content: Vec<LayoutEntry>,
}

/// Regenerates the package's `layout.json` listing all the files (relative
/// paths with `/`, size and date as Windows FILETIME), excluding
/// `layout.json` and `manifest.json`: standard SDK behavior.
pub fn regenerate_layout(pkg_dir: &Path) -> anyhow::Result<()> {
    let mut content = Vec::new();
    for entry in WalkDir::new(pkg_dir).sort_by_file_name() {
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let rel = match path.strip_prefix(pkg_dir) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if rel_str == "layout.json" || rel_str == "manifest.json" {
            continue;
        }
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        content.push(LayoutEntry {
            path: rel_str,
            size: meta.len(),
            date: filetime_ticks(&meta),
        });
    }
    let layout = Layout { content };
    let json = serde_json::to_string_pretty(&layout)?;
    std::fs::write(pkg_dir.join("layout.json"), json)?;
    tracing::info!(
        target: "drop",
        "layout.json regenerado: {} ({} archivos)",
        pkg_dir.display(), layout.content.len()
    );
    Ok(())
}

/// (v6.2.46) The aircraft's WASM folder (`pmdg-aircraft-77f`, …) reading
/// `required_tags` from the `livery.cfg` in `dir`. This is how doguer27's app
/// resolves AUTOMATICALLY WHICH aircraft the `.ini` config belongs to:
/// deterministic, without guessing from existing folders.
pub fn pmdg_wasm_from_dir(dir: &Path) -> Option<&'static str> {
    let cfg = dir.join_ci("livery.cfg")?;
    let content = read_lossy(&cfg);
    let tags = ini_value(&content, "required_tags")?.to_ascii_lowercase();
    pmdg_match(&tags).map(|(spec, _)| spec.wasm)
}

/// (v6.2.45) `atc_id` (registration) of the livery whose `.ini` is in `dir`.
/// This is how the original app names the PMDG config in `work\Aircraft`:
/// `{atc_id}.ini`, so PMDG associates it with that registration. Reads `livery.cfg`.
pub fn atc_id_in_dir(dir: &Path) -> Option<String> {
    let cfg = dir.join_ci("livery.cfg")?;
    let content = read_lossy(&cfg);
    ini_value(&content, "atc_id").map(sanitize_atc_id)
}

/// Makes the atc_id suitable for a file name (PMDG uses the registration as is,
/// but we clean odd separators for safety).
fn sanitize_atc_id(raw: String) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}

// ===========================================================================
// Helpers
// ===========================================================================

/// Windows FILETIME (100ns ticks since 1601-01-01) of the mtime.
fn filetime_ticks(meta: &std::fs::Metadata) -> u64 {
    // Offset segundos entre 1601-01-01 y 1970-01-01.
    const EPOCH_DIFF: u64 = 11_644_473_600;
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| (d.as_secs() + EPOCH_DIFF) * 10_000_000 + (d.subsec_nanos() as u64) / 100)
        .unwrap_or(0)
}

/// Match of required_tags against the PMDG_DB. Returns (spec, label).
fn pmdg_match(tags_lower: &str) -> Option<(&'static PmdgSpec, &'static str)> {
    for spec in PMDG_DB {
        for (tag, label) in spec.variants {
            // The tag may be compound ("b772_ext,engine_ge"): ALL the
            // parts must be present.
            let all = tag.split(',').all(|part| tags_lower.contains(part.trim()));
            if all {
                return Some((spec, label));
            }
        }
    }
    None
}

/// Reads a file as lossy text (PMDG's .cfg files sometimes carry BOM/latin1).
fn read_lossy(path: &Path) -> String {
    match std::fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(_) => String::new(),
    }
}

/// Value of a `key = "value"` key in an INI-style .cfg (case-insensitive
/// on the key; strips quotes). Returns None if missing or empty.
fn ini_value(content: &str, key: &str) -> Option<String> {
    let key_lower = key.to_ascii_lowercase();
    for line in content.lines() {
        let trimmed = line.trim();
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        if k.trim().to_ascii_lowercase() == key_lower {
            let val = v.trim().trim_matches(|c| c == '"' || c == '\'').trim();
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

/// Recursive copy of a directory.
fn copy_dir(src: &Path, dest: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dest)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dest.join(entry.file_name());
        if from.is_dir() {
            copy_dir(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// Extension: finds a child file by case-insensitive name.
trait JoinCi {
    fn join_ci(&self, name: &str) -> Option<PathBuf>;
}
impl JoinCi for Path {
    fn join_ci(&self, name: &str) -> Option<PathBuf> {
        let target = name.to_ascii_lowercase();
        std::fs::read_dir(self).ok()?.flatten().find_map(|e| {
            let n = e.file_name();
            if n.to_string_lossy().to_ascii_lowercase() == target {
                Some(e.path())
            } else {
                None
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_pmdg_bcf_variant() {
        let (spec, label) = pmdg_match("b738bcf_ext").unwrap();
        assert_eq!(spec.key, "PMDG 737-800");
        assert_eq!(label, "BCF");
    }

    #[test]
    fn matches_pmdg_pax_not_bcf() {
        let (spec, label) = pmdg_match("b738_ext").unwrap();
        assert_eq!(spec.key, "PMDG 737-800");
        assert_eq!(label, "PAX");
    }

    #[test]
    fn matches_777_200er_engine() {
        let (spec, label) = pmdg_match("b772_ext,engine_rr").unwrap();
        assert_eq!(spec.key, "PMDG 777-200ER");
        assert_eq!(label, "RR");
    }

    #[test]
    fn matches_739er_before_739() {
        let (_spec, label) = pmdg_match("b739er_ext").unwrap();
        assert_eq!(label, "900ER");
    }

    #[test]
    fn wasm_for_777f_from_tags() {
        // Caso real "Air France Cargo": required_tags = b77f_ext,engine_ge.
        let (spec, _) = pmdg_match("b77f_ext,engine_ge").unwrap();
        assert_eq!(spec.wasm, "pmdg-aircraft-77f");
    }

    #[test]
    fn wasm_for_738_from_tags() {
        let (spec, _) = pmdg_match("b738_ext").unwrap();
        assert_eq!(spec.wasm, "pmdg-aircraft-738");
    }

    #[test]
    fn ini_value_strips_quotes() {
        assert_eq!(
            ini_value("name = \"American Airlines\"\n", "name").as_deref(),
            Some("American Airlines")
        );
    }

    #[test]
    fn kebab_slug_from_livery_name() {
        assert_eq!(
            sanitize_kebab("Air France Cargo (F-GUOB)"),
            "air-france-cargo-f-guob"
        );
        assert_eq!(sanitize_kebab("  Delta__A321  "), "delta-a321");
    }

    #[test]
    fn package_folder_name_prefixes_and_slugs() {
        let info = LiveryInfo {
            path: std::path::PathBuf::from("x"),
            name: "AFR-FGUOB-CO".into(),
            ac_type: AcType::Pmdg,
            ac_key: "PMDG 777F".into(),
            sim_folder: "PMDG 777F".into(),
            variant_label: Some("F".into()),
            airline: Some("Air France Cargo (F-GUOB)".into()),
        };
        assert_eq!(
            package_folder_name(&info),
            "pmdg-livery-air-france-cargo-f-guob"
        );
    }

    /// Reproduces the REAL structure of the "Air France Cargo" pack (nested zip
    /// AFR-FGUOB-CO): livery.cfg (b77f_ext,engine_ge / atc_id F-GUOB) +
    /// `texture` folder + options.ini. Verifies detection + resolution.
    #[test]
    fn detects_air_france_cargo_livery_structure() {
        let tmp = std::env::temp_dir().join(format!(
            "simfleet_livtest_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let liv = tmp.join("AFR-FGUOB-CO");
        std::fs::create_dir_all(liv.join("texture")).unwrap();
        std::fs::write(
            liv.join("livery.cfg"),
            "[Selection]\nrequired_tags = b77f_ext,engine_ge\n\n[GENERAL]\nname = Air France Cargo (F-GUOB)\natc_id = F-GUOB\n",
        )
        .unwrap();
        std::fs::write(liv.join("options.ini"), "[Displays]\nPFD_x=1\n").unwrap();

        let found = find_liveries(&tmp);
        assert_eq!(found.len(), 1, "debe detectar 1 livery");
        let info = &found[0];
        assert_eq!(info.ac_type, AcType::Pmdg);
        assert_eq!(info.ac_key, "PMDG 777F");
        assert_eq!(pmdg_wasm_from_dir(&liv), Some("pmdg-aircraft-77f"));
        assert_eq!(atc_id_in_dir(&liv).as_deref(), Some("F-GUOB"));

        std::fs::remove_dir_all(&tmp).ok();
    }
}
