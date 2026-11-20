//! Scanner of **aircraft addon liveries** installed in Community.
//!
//! Originally only PMDG (v3.0.0). In v3.1.0 generalized to cover
//! any vendor following the standard MSFS convention:
//!   · `{vendor}-aircraft-{model}` (base aircraft with all
//!     the variants inside: Fenix, iniBuilds, FlyByWire pattern…)
//!   · `{vendor}-aircraft-{model}-liveries` (dedicated liveries
//!     package: PMDG pattern)
//!
//! Common structure inside each package:
//!   `{package}/SimObjects/Airplanes/{Aircraft Title}/aircraft.cfg`
//!
//! The `aircraft.cfg` defines one or more [fltsim.N] sections, one per
//! variant. Relevant fields we parse:
//!   · title          → canonical name of the variant.
//!   · ui_variation   → friendly name in the sim.
//!   · atc_id         → tail number / registration.
//!   · atc_airline    → operator (United, Lufthansa…).
//!   · texture        → livery subfolder.
//!   · ui_thumbnailfile → relative path of the thumbnail (DDS/PNG/JPG).
//!
//! Recognized vendors (extensible):
//!   · pmdg, fnx (Fenix), inibuilds, fbw (FlyByWire), aerosoft,
//!     leonardo, headwind, dc-designs, justflight…
//!
//! This operation is synchronous and blocking because the folder lives
//! on a local SSD. In the command we wrap it in `spawn_blocking`.

use std::path::{Path, PathBuf};

use serde::Serialize;

/// An individual installed livery. It maps 1:1 to a `[fltsim.N]`
/// section of the `aircraft.cfg`. (I keep the name `PmdgLivery`
/// for backward compat with the frontend; the `vendor` field distinguishes
/// PMDG / Fenix / etc.)
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PmdgLivery {
    /// Vendor del addon: "pmdg" | "fnx" | "inibuilds" | "fbw" |
    /// "aerosoft" | …
    pub vendor: String,
    /// Model at PACKAGE LEVEL: "77er", "77w", "320",
    /// "a350", "320neo", "crj", etc. When the package contains
    /// multiple sub-models (Aerosoft CRJ brings 550/700/900/1000),
    /// the concrete sub-model lives in `variant_folder`.
    pub model: String,
    /// (v3.5.0) Concrete sub-model: name of the subdirectory in
    /// `SimObjects/Airplanes/`. For Aerosoft CRJ this shows
    /// "Aerosoft_CRJ_700", "Aerosoft_CRJ_900", etc. The UI can
    /// group by this field to tell variants apart within the
    /// same package. Empty when there is a single variant.
    pub variant_folder: Option<String>,
    /// Nombre del paquete tal como aparece en Community
    /// (ej. "pmdg-aircraft-77er-liveries", "fnx-aircraft-320",
    /// "aerosoft-crj").
    pub package_folder: String,
    /// `title` of the section: unique within the aircraft.cfg.
    pub title: String,
    /// `ui_variation` or `ui_type`: friendly string in the MSFS UI.
    pub variation: Option<String>,
    /// `atc_id` — registro / tail number (ej. "N12345", "G-VIIA").
    pub tail_number: Option<String>,
    /// `atc_airline` — operador en plain text (ej. "United Airlines").
    pub airline: Option<String>,
    /// `texture`: livery subfolder inside the package.
    pub texture: Option<String>,
    /// Data URL of the thumbnail (PNG/JPG → base64). DDS is not supported
    /// because WebView2 does not render it. If the livery only has .dds
    /// we return `None` and the UI shows a placeholder.
    pub thumbnail_data_url: Option<String>,
}

/// List of recognized vendor prefixes. Any Community
/// folder whose name matches `{vendor}-aircraft-…` (case
/// insensitive) enters the scanner. Extensible: adding new vendors
/// is trivial.
const KNOWN_VENDORS: &[&str] = &[
    "pmdg",
    "fnx",      // Fenix Simulations
    "inibuilds",
    "fbw",      // FlyByWire
    "aerosoft",
    "leonardo",
    "headwind",
    "dc-designs",
    "justflight",
    "asobo",    // shouldn't show, but just in case
];

/// Walks the Community folder and returns ALL the aircraft addon
/// liveries detected in any package with a recognized
/// vendor prefix.
///
/// **Robustness**:
///   · If a package has several `SimObjects/Airplanes/*` subdirs,
///     we parse each one's `aircraft.cfg` and merge.
///   · If an aircraft.cfg is malformed / invalid UTF-8, we
///     log it and move on to the next.
///   · Missing thumbnails don't break the entry: we return
///     `thumbnail_data_url = None`.
pub fn scan_pmdg_liveries(community_path: &Path) -> anyhow::Result<Vec<PmdgLivery>> {
    let mut liveries = Vec::new();
    if !community_path.is_dir() {
        anyhow::bail!(
            "Community no es un directorio: {}",
            community_path.display()
        );
    }

    let entries = std::fs::read_dir(community_path)?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let folder_name = match path.file_name().and_then(|s| s.to_str()) {
            Some(s) => s.to_string(),
            None => continue,
        };
        let lower = folder_name.to_lowercase();

        // Detectamos vendor + modelo. Patterns soportados:
        //   {vendor}-aircraft-{model}-liveries  (PMDG style)
        //   {vendor}-aircraft-{model}           (Fenix/iniBuilds/FBW style)
        let Some((vendor, model)) = detect_vendor_model(&lower) else {
            continue;
        };

        // Each package contains SimObjects/Airplanes/*: one or more
        // subdirs. We iterate over all of them.
        let airplanes_dir = path.join("SimObjects").join("Airplanes");
        if !airplanes_dir.is_dir() {
            tracing::debug!(
                target: "aircraft_liveries",
                "{}: sin SimObjects/Airplanes — skip",
                folder_name
            );
            continue;
        }
        let plane_entries = match std::fs::read_dir(&airplanes_dir) {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!(
                    target: "aircraft_liveries",
                    "{}: no se pudo leer SimObjects/Airplanes: {}",
                    folder_name, e
                );
                continue;
            }
        };
        for plane_entry in plane_entries.flatten() {
            let plane_dir = plane_entry.path();
            if !plane_dir.is_dir() {
                continue;
            }
            let cfg_path = plane_dir.join("aircraft.cfg");
            if !cfg_path.is_file() {
                continue;
            }
            // Concrete sub-model: name of the subdir under
            // SimObjects/Airplanes/. For Aerosoft CRJ this shows
            // "Aerosoft_CRJ_700" etc.; we store it in the livery
            // so the UI groups variants of the same package.
            let variant_folder = plane_dir
                .file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string());
            match parse_aircraft_cfg(&cfg_path, &plane_dir) {
                Ok(found) => {
                    for mut liv in found {
                        liv.vendor = vendor.clone();
                        liv.model = model.clone();
                        liv.package_folder = folder_name.clone();
                        liv.variant_folder = variant_folder.clone();
                        liveries.push(liv);
                    }
                }
                Err(e) => {
                    tracing::warn!(
                        target: "aircraft_liveries",
                        "{}: aircraft.cfg parse falló: {}",
                        plane_dir.display(),
                        e
                    );
                }
            }
        }
    }

    tracing::info!(
        target: "aircraft_liveries",
        "scan completo: {} liveries de aircraft addons encontradas en {}",
        liveries.len(),
        community_path.display()
    );
    Ok(liveries)
}

/// Matches `{vendor}-aircraft-{model}` with an optional `-liveries` at the
/// end. Returns `(vendor, model)` if it matches a known vendor.
///
/// (v3.5.0) Extended to cover NON-canonical patterns used by
/// some historical vendors that do not follow the `-aircraft-` infix:
///   · `aerosoft-crj`, `aerosoft-crj-pro`, `aerosoft-crj-bundle`
///     → ("aerosoft", "crj")
/// The list is strictly whitelisted for safety; without this
/// we would confuse `aerosoft-airport-xyz` with an aircraft pack.
///
/// Examples:
///   · "pmdg-aircraft-77er-liveries" → ("pmdg", "77er")
///   · "fnx-aircraft-320"            → ("fnx", "320")
///   · "inibuilds-aircraft-a350"     → ("inibuilds", "a350")
///   · "fbw-aircraft-a32nx"          → ("fbw", "a32nx")
///   · "aerosoft-crj"                → ("aerosoft", "crj")
///   · "aerosoft-crj-pro"            → ("aerosoft", "crj")
fn detect_vendor_model(lower_folder: &str) -> Option<(String, String)> {
    // 1. Canonical pattern {vendor}-aircraft-{model}[-liveries].
    for vendor in KNOWN_VENDORS {
        let prefix = format!("{}-aircraft-", vendor);
        if let Some(rest) = lower_folder.strip_prefix(&prefix) {
            // Strip `-liveries` opcional al final.
            let model = rest.trim_end_matches("-liveries").to_string();
            if model.is_empty() {
                continue;
            }
            return Some((vendor.to_string(), model));
        }
    }

    // 2. Whitelist of NON-canonical patterns (vendor-model[-suffix]).
    //    Each entry: (prefix, vendor, normalized_model). The prefix is
    //    checked with `starts_with` to tolerate suffixes (`-pro`,
    //    `-bundle`, `-700`, etc.); the normalized model is the same.
    const NON_CANONICAL: &[(&str, &str, &str)] = &[
        ("aerosoft-crj", "aerosoft", "crj"),
        // More entries can be added here when the user reports
        // another pack that does not follow the convention. E.g.:
        // ("flightfactor-757", "flightfactor", "757"),
    ];
    for (prefix, vendor, model) in NON_CANONICAL {
        if lower_folder == *prefix || lower_folder.starts_with(&format!("{}-", prefix)) {
            return Some((vendor.to_string(), model.to_string()));
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_canonical_pmdg_pattern() {
        let result = detect_vendor_model("pmdg-aircraft-77er-liveries");
        assert_eq!(result, Some(("pmdg".to_string(), "77er".to_string())));
    }

    #[test]
    fn detects_canonical_fenix_pattern() {
        let result = detect_vendor_model("fnx-aircraft-320");
        assert_eq!(result, Some(("fnx".to_string(), "320".to_string())));
    }

    #[test]
    fn detects_aerosoft_crj_no_aircraft_infix() {
        let result = detect_vendor_model("aerosoft-crj");
        assert_eq!(result, Some(("aerosoft".to_string(), "crj".to_string())));
    }

    #[test]
    fn detects_aerosoft_crj_pro_suffix() {
        let result = detect_vendor_model("aerosoft-crj-pro");
        assert_eq!(result, Some(("aerosoft".to_string(), "crj".to_string())));
    }

    #[test]
    fn ignores_aerosoft_airport_packages() {
        assert_eq!(detect_vendor_model("aerosoft-airport-eddm"), None);
        assert_eq!(detect_vendor_model("aerosoft-eddl-professional"), None);
    }

    #[test]
    fn ignores_unknown_vendors() {
        assert_eq!(detect_vendor_model("random-aircraft-737"), None);
        assert_eq!(detect_vendor_model("foo-bar"), None);
    }
}

/// Parses an `aircraft.cfg` in INI-like format (it is not pure INI:
/// it uses `=` without mandatory spaces, comments with `//` or `;`,
/// `[fltsim.N]` sections).
///
/// Returns ONE `PmdgLivery` per `[fltsim.N]` section.
/// `plane_dir` is used to resolve `ui_thumbnailfile` to an
/// absolute path (relative to the aircraft.cfg folder).
fn parse_aircraft_cfg(
    cfg_path: &Path,
    plane_dir: &Path,
) -> anyhow::Result<Vec<PmdgLivery>> {
    let bytes = std::fs::read(cfg_path)?;
    let text = decode_aircraft_cfg(&bytes);

    let mut out = Vec::new();
    let mut current: Option<PmdgLiveryDraft> = None;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("//") || line.starts_with(';') || line.starts_with('#') {
            continue;
        }

        if line.starts_with('[') && line.ends_with(']') {
            if let Some(draft) = current.take() {
                if let Some(liv) = draft.finalize(plane_dir) {
                    out.push(liv);
                }
            }
            let header = line[1..line.len() - 1].to_lowercase();
            if header.starts_with("fltsim.") {
                current = Some(PmdgLiveryDraft::default());
            } else {
                current = None;
            }
            continue;
        }

        let Some(draft) = current.as_mut() else {
            continue;
        };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_lowercase();
        let value = value
            .split_once("//")
            .map(|(v, _)| v)
            .unwrap_or(value)
            .trim()
            .trim_matches('"')
            .to_string();
        match key.as_str() {
            "title" => draft.title = Some(value),
            "ui_variation" | "ui_type" => draft.variation = Some(value),
            "atc_id" => draft.tail_number = Some(value),
            "atc_airline" => draft.airline = Some(value),
            "texture" => draft.texture = Some(value),
            "ui_thumbnailfile" => draft.thumbnail = Some(value),
            _ => {}
        }
    }
    if let Some(draft) = current.take() {
        if let Some(liv) = draft.finalize(plane_dir) {
            out.push(liv);
        }
    }
    Ok(out)
}

fn decode_aircraft_cfg(bytes: &[u8]) -> String {
    let trimmed = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &bytes[3..]
    } else {
        bytes
    };
    String::from_utf8_lossy(trimmed).into_owned()
}

#[derive(Debug, Default)]
struct PmdgLiveryDraft {
    title: Option<String>,
    variation: Option<String>,
    tail_number: Option<String>,
    airline: Option<String>,
    texture: Option<String>,
    thumbnail: Option<String>,
}

impl PmdgLiveryDraft {
    fn finalize(self, plane_dir: &Path) -> Option<PmdgLivery> {
        let title = self.title?;
        let thumbnail_path: Option<PathBuf> = self.thumbnail.as_ref().and_then(|rel| {
            let candidate = plane_dir.join(rel);
            if candidate.is_file() {
                Some(candidate)
            } else {
                None
            }
        });
        let thumbnail_path = thumbnail_path.or_else(|| {
            let tex = self.texture.as_ref()?;
            let folder = plane_dir.join(format!("texture.{}", tex));
            for ext in &["jpg", "png", "jpeg"] {
                let p: PathBuf = folder.join(format!("thumbnail.{}", ext));
                if p.is_file() {
                    return Some(p);
                }
            }
            None
        });

        let thumbnail_data_url = thumbnail_path.and_then(|p| encode_thumbnail(&p));

        Some(PmdgLivery {
            vendor: String::new(), // populated by the caller
            model: String::new(),
            variant_folder: None, // populated by the caller
            package_folder: String::new(),
            title,
            variation: self.variation,
            tail_number: self.tail_number,
            airline: self.airline,
            texture: self.texture,
            thumbnail_data_url,
        })
    }
}

fn encode_thumbnail(path: &Path) -> Option<String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())?;
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        _ => return None,
    };
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > 1024 * 1024 {
        return None;
    }
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let b64 = STANDARD.encode(&bytes);
    Some(format!("data:{};base64,{}", mime, b64))
}
