//! GSX INI parser — reads the names and coordinates of the parkings
//! from the GSX customization files that live on disk.
//!
//! ## Why this approach
//!
//! After 6 hotfixes fighting SimConnect Facility Data + GSX
//! Client Data Areas (the MSFS 2020 DLL rejects key fields +
//! the public CDA names are not the real ones), we confirmed
//! empirically that the stable path is reading the INIs on disk
//! that GSX writes per airport in:
//!
//!   `%APPDATA%\Virtuali\GSX\MSFS\<icao>-<scenery>-...-GSXVDGS.ini`
//!
//! ## Schema discovered by empirical survey
//!
//! Each `[<header>]` section defines a parking. Headers seen in
//! the user's real INIs (sample of 8 airports: KATL, EDDF, EDDM,
//! CYUL, EGLL, EHAM, CYYZ, FMMI):
//!
//!   - `[gate <letter> <num>[suffix]]`  → "A10", "D1A"
//!   - `[gate <num>]`         (no letter) → "Gate 12"
//!   - `[gate <letter> <num>_mars_]` → "<letter><num>" (GSX's internal MARS
//!                                     suffix — Multiple Aircraft Ramp
//!                                     System; we ignore the `_mars_`)
//!   - `[gate <num>_mars_]`   → "Gate <num>"
//!   - `[gate]` / `[gate ]`   → discarded (empty placeholder)
//!   - `[<cardinal> parking <num>]`  → "NE Parking 7"
//!   - `[parking <num>]`      → "Parking 12"
//!   - `[parking]` / `[parking ]` → discarded
//!   - `[ramp <num>]`         → "Ramp 5"
//!   - `[stand <num>]`        → "Stand 3"
//!   - `[cargo <num>]`        → "Cargo 1"
//!   - `[dock <num>]`         → "Dock 2"
//!   - `[mil <num>]`          → "Military 4"
//!   - `[pad <num>]`          → "Pad 1"        (helipads)
//!   - `[pad]` / `[pad ]`     → discarded
//!   - `[none <num>]`         → discarded (GSX placeholder)
//!   - `[general]`            → discarded (file header)
//!
//! ## Position fields — priority chain
//!
//! Each section can have several fields with coordinates. The survey
//! showed that in ALL the INIs the most reliable + most common is
//! `parkingsystem_stopposition` (the exact coord where the Safedock
//! stops the aircraft — it is the aircraft's real position when
//! parked at the gate). Fallback chain in decreasing order of
//! precision:
//!
//!   1. `parkingsystem_stopposition` — exact parking coord
//!   2. `this_parking_pos`           — parking center
//!   3. `parkingsystem_objectposition` — where the visual Safedock is
//!   4. `pushback_pos`               — where the truck sits (offset ~10m)
//!
//! If the section has none of these, we discard it.
//!
//! ## Does not depend on
//!
//!   · SimConnect Facility Data API (buggy in the MSFS 2020 DLL)
//!   · GSX Client Data Areas (non-public names)
//!   · WASM modules / private GSX SDK
//!   · MSFS running
//!
//! Only local file reading + math. Zero fragility.

use std::path::{Path, PathBuf};

/// A parking listed in an airport's INI.
#[derive(Debug, Clone)]
pub struct GsxParking {
    /// Nombre legible — "A10", "D1A", "NE Parking 7", "Ramp 5".
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    /// Which INI field gave us the coord, for diagnostics.
    pub source_field: &'static str,
    /// (19/10) Position type according to the INI header ("gate",
    /// "parking", "ramp", "cargo", "military", "pad", "other"). "pad"
    /// covers helipads and de-icing pads (GSX names them the same). The
    /// Scenery map uses it to color the pins.
    pub kind: &'static str,
    /// (26/10) `airlinecodes` codes as they are (ICAO "DAL", IATA "WS" and
    /// also handling agents like "SWISSPORT"); the frontend decides
    /// which ones are airlines. Empty = the gate serves anyone.
    pub airlines: Vec<String>,
}

/// (26/10) `airlinecodes = DAL,EDV RPA;SKW` → ["DAL", "EDV", "RPA", "SKW"]
/// (uppercase, no repeats and in their order).
pub fn parse_airline_codes(value: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for code in value.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let code = code.trim().to_ascii_uppercase();
        if !code.is_empty() && !out.contains(&code) {
            out.push(code);
        }
    }
    out
}

/// (19/10) Classifies an INI section header (`gate a 10`,
/// `ne parking 7`, `cargo 1`…) into a position type.
pub fn parking_kind(section: &str) -> &'static str {
    let s = section.trim().to_lowercase();
    let first = s.split_whitespace().next().unwrap_or("");
    match first {
        "gate" | "dock" => "gate",
        "parking" | "stand" => "parking",
        "ramp" => "ramp",
        "cargo" => "cargo",
        "mil" => "military",
        "pad" => "pad",
        _ if s.split_whitespace().nth(1) == Some("parking") => "parking",
        _ => "other",
    }
}

/// Locates GSX's customizations folder. Windows only —
/// `%APPDATA%\Virtuali\GSX\MSFS`. On other OSes it returns None.
pub fn find_gsx_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    let path = PathBuf::from(appdata)
        .join("Virtuali")
        .join("GSX")
        .join("MSFS");
    if path.is_dir() {
        Some(path)
    } else {
        None
    }
}

/// Looks for the most suitable INI for a given ICAO. The files follow
/// the pattern `<icao_lower>-<scenery>-...-GSXVDGS.ini` (with separator
/// variations). If there are several candidates (custom + default +
/// variants), we pick the **most recent** assuming it is the one
/// the user configured most recently.
pub fn find_ini_for_airport(gsx_dir: &Path, icao: &str) -> Option<PathBuf> {
    let icao_lower = icao.to_lowercase();
    let entries = std::fs::read_dir(gsx_dir).ok()?;
    let mut candidates: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let name_lower = name.to_lowercase();
        if !name_lower.ends_with(".ini") {
            continue;
        }
        let matches_icao = name_lower.starts_with(&format!("{}-", icao_lower))
            || name_lower.starts_with(&format!("{} ", icao_lower))
            || name_lower.starts_with(&format!("{}_", icao_lower))
            || name_lower == format!("{}.ini", icao_lower);
        if matches_icao {
            candidates.push(path);
        }
    }
    candidates.into_iter().max_by_key(|p| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .ok()
    })
}

/// Reads two floats from a line like `key = LAT LON [HEADING] [...]`.
/// The value may have 2-4 numbers separated by spaces; only the first two
/// matter to us. Sanitizes valid lat/lon ranges.
fn parse_pos_value(value: &str) -> Option<(f64, f64)> {
    let parts: Vec<&str> = value.split_whitespace().collect();
    if parts.len() < 2 {
        return None;
    }
    let lat = parts[0].parse::<f64>().ok()?;
    let lon = parts[1].parse::<f64>().ok()?;
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    Some((lat, lon))
}

/// Accumulator of candidate position fields for a section,
/// with a priority chain. It only returns the most precise field available.
#[derive(Default)]
struct PositionCandidates {
    stop_position: Option<(f64, f64)>,
    this_parking_pos: Option<(f64, f64)>,
    object_position: Option<(f64, f64)>,
    pushback_pos: Option<(f64, f64)>,
    /// (26/10) Not a position: the `airlinecodes` of the same section.
    airlines: Vec<String>,
}

impl PositionCandidates {
    /// Returns the best available coord + which field gave it.
    fn pick(self) -> Option<((f64, f64), &'static str)> {
        self.stop_position
            .map(|p| (p, "stop_position"))
            .or_else(|| self.this_parking_pos.map(|p| (p, "this_parking_pos")))
            .or_else(|| self.object_position.map(|p| (p, "object_position")))
            .or_else(|| self.pushback_pos.map(|p| (p, "pushback_pos")))
    }
}

/// Parses a GSX INI and returns all the parkings with a
/// known position.
pub fn parse_ini(path: &Path) -> Vec<GsxParking> {
    let content = match std::fs::read_to_string(path) {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(
                target: "gsx_parking",
                "no pude leer {}: {}",
                path.display(),
                e
            );
            return Vec::new();
        }
    };
    let mut current_section: Option<String> = None;
    let mut current_pos = PositionCandidates::default();
    let mut parkings: Vec<GsxParking> = Vec::new();

    fn flush(
        section: &mut Option<String>,
        pos: &mut PositionCandidates,
        parkings: &mut Vec<GsxParking>,
    ) {
        if let Some(s) = section.take() {
            if let Some(name) = format_section_header_to_name(&s) {
                let mut pc = std::mem::take(pos);
                let airlines = std::mem::take(&mut pc.airlines);
                if let Some(((lat, lon), field)) = pc.pick() {
                    parkings.push(GsxParking {
                        name,
                        lat,
                        lon,
                        source_field: field,
                        kind: parking_kind(&s),
                        airlines,
                    });
                }
            } else {
                // Section is not a real parking — discard pos
                *pos = PositionCandidates::default();
            }
        }
    }

    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            flush(&mut current_section, &mut current_pos, &mut parkings);
            current_section = Some(line[1..line.len() - 1].to_string());
            continue;
        }
        // Parse the 4 fields we care about. Strict prefix match
        // with '=' or whitespace after it so as not to confuse
        // parkingsystem_stopposition with parkingsystem_objectposition.
        let (field_key, value) = match line.find('=') {
            Some(eq) => (line[..eq].trim(), line[eq + 1..].trim()),
            None => continue,
        };
        match field_key {
            "parkingsystem_stopposition" => {
                if let Some(p) = parse_pos_value(value) {
                    current_pos.stop_position = Some(p);
                }
            }
            "this_parking_pos" => {
                if let Some(p) = parse_pos_value(value) {
                    current_pos.this_parking_pos = Some(p);
                }
            }
            "parkingsystem_objectposition" => {
                if let Some(p) = parse_pos_value(value) {
                    current_pos.object_position = Some(p);
                }
            }
            "pushback_pos" => {
                if let Some(p) = parse_pos_value(value) {
                    current_pos.pushback_pos = Some(p);
                }
            }
            "airlinecodes" => current_pos.airlines = parse_airline_codes(value),
            _ => {}
        }
    }
    flush(&mut current_section, &mut current_pos, &mut parkings);

    tracing::debug!(
        target: "gsx_parking",
        "parsed {} parkings from {}",
        parkings.len(),
        path.display()
    );
    parkings
}

/// Converts the raw (lowercase) section header into the
/// readable name the user recognizes. Empirical coverage from a survey
/// of 8 different INIs:
///
///   "gate a 10"            → "A10"
///   "gate d 1a"            → "D1A"
///   "gate t 5"             → "T5"
///   "gate a 12_mars_"      → "A12"      (_mars_ suffix ignored)
///   "gate 5_mars_"         → "Gate 5"
///   "gate 12"              → "Gate 12"  (no letter)
///   "gate"                 → None       (empty placeholder)
///   "ramp 5"               → "Ramp 5"
///   "stand 3"              → "Stand 3"
///   "cargo 1"              → "Cargo 1"
///   "dock 2"               → "Dock 2"
///   "mil 4"                → "Military 4"
///   "pad 1"                → "Pad 1"
///   "pad"                  → None
///   "n parking 6"          → "N Parking 6"
///   "ne parking 7"         → "NE Parking 7"
///   "nw parking 1"         → "NW Parking 1"
///   "parking 12"           → "Parking 12"
///   "parking"              → None
///   "none 0"               → None
///   "general"              → None
fn format_section_header_to_name(section: &str) -> Option<String> {
    let s = section.trim().to_lowercase();
    if s.is_empty() || s == "general" || s.starts_with("none") {
        return None;
    }
    let parts: Vec<&str> = s.split_whitespace().collect();

    // Helper to clean the _mars_ suffix (Multiple Aircraft Ramp
    // System) that GSX uses as an internal flag. The name visible to the user
    // is the same, without the suffix.
    fn strip_mars(s: &str) -> &str {
        s.trim_end_matches("_mars_")
            .trim_end_matches("_mars")
    }

    let formatted = match parts.as_slice() {
        // Empty placeholders
        ["gate"] | ["parking"] | ["pad"] | ["ramp"] | ["stand"] => return None,

        // "gate <letter> <num+suffix>" → "A10" / "D1A" / "A12" (de mars)
        ["gate", letter, num_suffix] if letter.len() <= 2 => {
            let ns = strip_mars(num_suffix);
            if ns.is_empty() {
                return None;
            }
            format!("{}{}", letter.to_uppercase(), ns.to_uppercase())
        }
        // "gate <num>" (sin letra) → "Gate 12"
        ["gate", num] => {
            let n = strip_mars(num);
            if n.is_empty() {
                return None;
            }
            format!("Gate {}", n)
        }

        // "ramp <num>" / "stand <num>" / "cargo <num>" / "dock <num>"
        ["ramp", num] => format!("Ramp {}", strip_mars(num)),
        ["stand", num] => format!("Stand {}", strip_mars(num)),
        ["cargo", num] => format!("Cargo {}", strip_mars(num)),
        ["dock", num] => format!("Dock {}", strip_mars(num)),
        ["mil", num] => format!("Military {}", strip_mars(num)),
        ["pad", num] => format!("Pad {}", strip_mars(num)),

        // "<cardinal> parking <num>" — N/S/E/W/NE/NW/SE/SW
        [card, "parking", num]
            if matches!(*card, "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw") =>
        {
            format!("{} Parking {}", card.to_uppercase(), strip_mars(num))
        }

        // Generic "parking <num>"
        ["parking", num] => format!("Parking {}", strip_mars(num)),

        // Fallback: we capitalize the first letter of each word
        _ => {
            let mut result = String::with_capacity(s.len());
            for (i, part) in parts.iter().enumerate() {
                let cleaned = strip_mars(part);
                if cleaned.is_empty() {
                    continue;
                }
                if !result.is_empty() && i > 0 {
                    result.push(' ');
                }
                let mut chars = cleaned.chars();
                if let Some(first) = chars.next() {
                    result.extend(first.to_uppercase());
                    result.push_str(chars.as_str());
                }
            }
            if result.is_empty() {
                return None;
            }
            result
        }
    };
    Some(formatted)
}

/// Looks for the parking closest to `(lat, lon)` inside the INI of
/// airport `icao`. Returns `None` if:
///
///   · There is no `%APPDATA%\Virtuali\GSX\MSFS` folder (GSX not installed).
///   · There is no INI for that ICAO.
///   · All the parkings are > 75m from the player (probably on a
///     taxiway / runway, not at a parking).
///
/// The 75m threshold is tightened vs v3.4.8's 200m: GSX
/// gates have a ~25-30m radius, so anything beyond
/// 75m from the parking's center is no longer "I'm at this gate".
pub fn find_nearest_parking(icao: &str, lat: f64, lon: f64) -> Option<GsxParking> {
    let gsx_dir = find_gsx_dir()?;
    let ini_path = find_ini_for_airport(&gsx_dir, icao)?;
    let parkings = parse_ini(&ini_path);
    if parkings.is_empty() {
        tracing::debug!(
            target: "gsx_parking",
            "{} → INI tiene 0 parkings con posición conocida ({})",
            icao,
            ini_path.display()
        );
        return None;
    }

    let mut best: Option<(f64, GsxParking)> = None;
    // (fix) 1° of longitude is worth 111.32·cos(lat) km, not a constant 111.32. Without the
    // correction, the E-W component weighed too much (×1.4 at 45°, ×2 at 60°) →
    // it picked the wrong gate and the 75 m threshold came out inflated.
    let cos_lat = lat.to_radians().cos();
    for p in parkings {
        let dlat = p.lat - lat;
        let dlon = (p.lon - lon) * cos_lat;
        let d = dlat * dlat + dlon * dlon;
        if best.as_ref().map(|(b, _)| d < *b).unwrap_or(true) {
            best = Some((d, p));
        }
    }
    let (d2, picked) = best?;

    let m_per_deg = 111_320.0_f64;
    let dist_m = d2.sqrt() * m_per_deg;
    if dist_m > 75.0 {
        tracing::debug!(
            target: "gsx_parking",
            "{} más cercano '{}' a {:.0}m (> 75m); no asumimos gate",
            icao,
            picked.name,
            dist_m
        );
        return None;
    }
    tracing::info!(
        target: "gsx_parking",
        "{} → '{}' a {:.1}m del player ({:.6}, {:.6}) [field={}]",
        icao,
        picked.name,
        dist_m,
        lat,
        lon,
        picked.source_field
    );
    Some(picked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_parking_kinds() {
        assert_eq!(parking_kind("gate a 10"), "gate");
        assert_eq!(parking_kind("gate 5_mars_"), "gate");
        assert_eq!(parking_kind("dock 2"), "gate");
        assert_eq!(parking_kind("parking 12"), "parking");
        assert_eq!(parking_kind("ne parking 7"), "parking");
        assert_eq!(parking_kind("stand 3"), "parking");
        assert_eq!(parking_kind("ramp 5"), "ramp");
        assert_eq!(parking_kind("cargo 1"), "cargo");
        assert_eq!(parking_kind("mil 4"), "military");
        assert_eq!(parking_kind("pad 1"), "pad");
        assert_eq!(parking_kind("something else"), "other");
    }

    #[test]
    fn airline_codes_of_a_gate() {
        assert_eq!(parse_airline_codes("DAL,EDV,RPA,SKW"), ["DAL", "EDV", "RPA", "SKW"]);
        assert_eq!(parse_airline_codes("CCA  CSC tba;CES, CCA"), ["CCA", "CSC", "TBA", "CES"]);
        assert!(parse_airline_codes("  ").is_empty());
        let dir = std::env::temp_dir().join(format!("simfleet-gsx-airlines-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ini = dir.join("test.ini");
        std::fs::write(
            &ini,
            "[gate a 1]\nairlinecodes = ACA,MENZ\nthis_parking_pos = 51.1 -114.0 0\n\
             [gate a 2]\nairlinecodes =\nthis_parking_pos = 51.2 -114.1 0\n",
        )
        .unwrap();
        let parsed = parse_ini(&ini);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(parsed[0].airlines, ["ACA", "MENZ"]);
        assert!(parsed[1].airlines.is_empty(), "sin códigos: sirve a cualquiera");
    }

    #[test]
    fn header_format_basics() {
        assert_eq!(format_section_header_to_name("gate a 10"), Some("A10".to_string()));
        assert_eq!(format_section_header_to_name("gate d 1a"), Some("D1A".to_string()));
        assert_eq!(format_section_header_to_name("gate t 5"), Some("T5".to_string()));
        assert_eq!(format_section_header_to_name("ramp 5"), Some("Ramp 5".to_string()));
        assert_eq!(format_section_header_to_name("stand 3"), Some("Stand 3".to_string()));
        assert_eq!(format_section_header_to_name("cargo 1"), Some("Cargo 1".to_string()));
        assert_eq!(format_section_header_to_name("dock 2"), Some("Dock 2".to_string()));
        assert_eq!(format_section_header_to_name("mil 4"), Some("Military 4".to_string()));
        assert_eq!(format_section_header_to_name("pad 1"), Some("Pad 1".to_string()));
    }

    #[test]
    fn header_format_cardinals() {
        assert_eq!(format_section_header_to_name("n parking 6"), Some("N Parking 6".to_string()));
        assert_eq!(format_section_header_to_name("ne parking 7"), Some("NE Parking 7".to_string()));
        assert_eq!(format_section_header_to_name("nw parking 1"), Some("NW Parking 1".to_string()));
        assert_eq!(format_section_header_to_name("sw parking 99"), Some("SW Parking 99".to_string()));
        assert_eq!(format_section_header_to_name("parking 12"), Some("Parking 12".to_string()));
    }

    #[test]
    fn header_format_gate_without_letter() {
        // [gate 12] (no letter, very common — 436 occurrences in the survey)
        assert_eq!(format_section_header_to_name("gate 12"), Some("Gate 12".to_string()));
        assert_eq!(format_section_header_to_name("gate 99"), Some("Gate 99".to_string()));
    }

    #[test]
    fn header_format_mars_suffix() {
        // _mars_ is ignored — the visible name is the same
        assert_eq!(format_section_header_to_name("gate a 12_mars_"), Some("A12".to_string()));
        assert_eq!(format_section_header_to_name("gate b 5_mars"), Some("B5".to_string()));
        assert_eq!(format_section_header_to_name("gate 5_mars_"), Some("Gate 5".to_string()));
    }

    #[test]
    fn header_format_discards() {
        assert_eq!(format_section_header_to_name("general"), None);
        assert_eq!(format_section_header_to_name("none 0"), None);
        assert_eq!(format_section_header_to_name("none"), None);
        assert_eq!(format_section_header_to_name("gate"), None);
        assert_eq!(format_section_header_to_name("parking"), None);
        assert_eq!(format_section_header_to_name("pad"), None);
        assert_eq!(format_section_header_to_name("ramp"), None);
        assert_eq!(format_section_header_to_name(""), None);
    }

    #[test]
    fn parse_pos_value_basic() {
        assert_eq!(
            parse_pos_value("33.6389763280749 -84.439785182476 89.97"),
            Some((33.6389763280749, -84.439785182476))
        );
        assert_eq!(
            parse_pos_value("33.6389763280749 -84.439785182476"),
            Some((33.6389763280749, -84.439785182476))
        );
        assert_eq!(parse_pos_value("33.6"), None);
        assert_eq!(parse_pos_value(""), None);
        assert_eq!(parse_pos_value("999 999"), None); // fuera de rango
    }

    #[test]
    fn position_priority_chain() {
        // stop_position wins over the others
        let mut pc = PositionCandidates::default();
        pc.this_parking_pos = Some((10.0, 20.0));
        pc.stop_position = Some((30.0, 40.0));
        pc.pushback_pos = Some((50.0, 60.0));
        assert_eq!(pc.pick(), Some(((30.0, 40.0), "stop_position")));

        // sin stop_position, gana this_parking_pos
        let mut pc = PositionCandidates::default();
        pc.this_parking_pos = Some((10.0, 20.0));
        pc.pushback_pos = Some((50.0, 60.0));
        assert_eq!(pc.pick(), Some(((10.0, 20.0), "this_parking_pos")));

        // sin stop ni parking, gana object_position
        let mut pc = PositionCandidates::default();
        pc.object_position = Some((10.0, 20.0));
        pc.pushback_pos = Some((50.0, 60.0));
        assert_eq!(pc.pick(), Some(((10.0, 20.0), "object_position")));

        // with nothing, None
        let pc = PositionCandidates::default();
        assert_eq!(pc.pick(), None);

        // only pushback_pos (the user's E26 case)
        let mut pc = PositionCandidates::default();
        pc.pushback_pos = Some((33.6412681488914, -84.4259597340044));
        assert_eq!(
            pc.pick(),
            Some(((33.6412681488914, -84.4259597340044), "pushback_pos"))
        );
    }
}
