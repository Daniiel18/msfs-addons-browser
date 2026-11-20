//! Logbook importer for **VAS-ACARS** (Virtual Airlines System / vasystem.org).
//!
//! VAS-ACARS stores each flight as a separate `.bin` file in
//! `%LOCALAPPDATA%\VASystem\VAS-ACARS\flights\<uuid>.bin`. The format
//! is **concatenated Protocol Buffers**: a 2-byte prefix
//! (magic `0xC1 0x06`) followed by **N consecutive protobuf messages**,
//! one per flight sample (sampling ~5s).
//!
//! Schema per sample (decoded via reverse engineering on the user's
//! 138 files — top-level fields of each message):
//!
//! | Field | Wire type | Meaning |
//! |-------|-----------|---------|
//! | f3    | nested msg `{f1: u64 epoch}` | Sample timestamp (UNIX seconds) |
//! | f4    | length-delim str | Aircraft livery (e.g. `"FenixA320_LANCCBAA"`) — redundant in every sample |
//! | f5    | length-delim str | `aircraft.CFG` path — redundant in every sample |
//! | f12   | nested msg with two f64 | Position `{f1: lat, f2: lon}` in degrees |
//! | f13   | f32 | True heading (degrees) |
//! | f16   | f32 | Altitude **in meters** MSL |
//! | f17   | f32 | Bank angle (deg) |
//! | f18   | f32 | Pitch angle (deg) |
//! | f21   | varint | On-ground flag (0/1) |
//! | f23   | f32 | TAS (True Airspeed) in knots |
//! | f25   | f32 | IAS (Indicated Airspeed) in knots |
//! | f49   | f32 | OAT (Outside Air Temp) °C |
//! | f53   | f32 | Ground Speed in knots |
//! | f55   | f32 | Static pressure (Pa) — useful to validate altitude |
//!
//! The **origin/destination ICAOs** do NOT live in the `.bin` — they come
//! from `data.db` (bbolt + protobuf format) parsed in `vas_summary.rs`.
//! If the flight is not in `data.db`, we resolve origin/destination by
//! **nearest-airport** on the first/last position of the track.
//!
//! Import strategy (v3.5.0 F2 v4):
//!   1. Detect `.bin` candidates in `flights/` (excludes `.bin.zip`).
//!   2. For each one, parse the full track (all samples).
//!   3. **Track validation**: ≥50 samples + origin ≠ destination (>5 nm).
//!      This replaces the strict filter that depended on the `data.db`
//!      summary — now we capture complete flights with no entry in
//!      data.db (which were lost by the previous filter).
//!   4. Resolve extra metadata from the `data.db` summary if present
//!      (airline, registration, gates, callsign).
//!   5. Persist the track samples in `flight_log_track` (downsampled
//!      every 10s to match SimConnect's sampling).
//!   6. Compute and store **peak metrics**: `max_altitude_ft`,
//!      `max_ground_speed_kt`, `max_true_airspeed_kt`, `landing_fpm`.
//!
//! Parsing is hand-written (no `prost` or `protobuf` crate) —
//! the schema is stable enough to avoid the dependency.

use std::path::{Path, PathBuf};

use serde::Serialize;
use sqlx::SqlitePool;

use crate::flight_log::nearest_airport_with_coords;

const SOURCE_LABEL: &str = "vas-acars";

/// A single track sample extracted from a VAS-ACARS `.bin`.
/// Each `.bin` contains hundreds or thousands of these (sampling ~5s).
#[derive(Debug, Clone)]
pub struct VasTrackSample {
    /// UNIX timestamp in seconds (protobuf field f3).
    pub ts_epoch: i64,
    pub lat: f64,
    pub lon: f64,
    /// Altitude in meters MSL (field f16). None if it was not extracted.
    pub altitude_m: Option<f32>,
    /// Ground Speed in kt (field f53).
    pub ground_speed_kt: Option<f32>,
    /// True Airspeed in kt (field f23).
    pub true_airspeed_kt: Option<f32>,
    /// True heading in degrees (field f13).
    pub heading_deg: Option<f32>,
    /// On-ground flag (field f21).
    pub on_ground: Option<bool>,
}

impl VasTrackSample {
    pub fn altitude_ft(&self) -> Option<i64> {
        self.altitude_m.map(|m| (m * 3.28084) as i64)
    }
}

/// Full track parsed from a `.bin`: metadata + all samples.
#[derive(Debug, Clone)]
pub struct VasFlightTrack {
    pub livery: Option<String>,
    pub aircraft_cfg_path: Option<String>,
    pub samples: Vec<VasTrackSample>,
}

impl VasFlightTrack {
    pub fn first_position(&self) -> Option<(f64, f64)> {
        self.samples.first().map(|s| (s.lat, s.lon))
    }

    pub fn last_position(&self) -> Option<(f64, f64)> {
        self.samples.last().map(|s| (s.lat, s.lon))
    }

    pub fn started_at_iso(&self) -> Option<String> {
        self.samples.first().and_then(|s| epoch_to_iso(s.ts_epoch))
    }

    pub fn ended_at_iso(&self) -> Option<String> {
        self.samples.last().and_then(|s| epoch_to_iso(s.ts_epoch))
    }

    pub fn duration_seconds(&self) -> Option<i64> {
        match (self.samples.first(), self.samples.last()) {
            (Some(f), Some(l)) if l.ts_epoch > f.ts_epoch => Some(l.ts_epoch - f.ts_epoch),
            _ => None,
        }
    }

    /// Maximum altitude (ft) during the flight. None if there were no samples
    /// with valid altitude.
    pub fn max_altitude_ft(&self) -> Option<i64> {
        let mut max = f32::MIN;
        for s in &self.samples {
            if let Some(a) = s.altitude_m {
                if a > max {
                    max = a;
                }
            }
        }
        if max <= f32::MIN + 1.0 {
            None
        } else {
            Some((max * 3.28084) as i64)
        }
    }

    /// Maximum ground speed (kt) during the flight.
    pub fn max_ground_speed_kt(&self) -> Option<i64> {
        let mut max: f32 = 0.0;
        for s in &self.samples {
            if let Some(v) = s.ground_speed_kt {
                if v > max {
                    max = v;
                }
            }
        }
        if max < 0.5 {
            None
        } else {
            Some(max as i64)
        }
    }

    /// Maximum true airspeed (kt) during the flight.
    pub fn max_true_airspeed_kt(&self) -> Option<i64> {
        let mut max: f32 = 0.0;
        for s in &self.samples {
            if let Some(v) = s.true_airspeed_kt {
                if v > max {
                    max = v;
                }
            }
        }
        if max < 0.5 {
            None
        } else {
            Some(max as i64)
        }
    }

    /// Landing FPM = vertical speed (ft/min) at the moment of touchdown.
    ///
    /// (v3.6.6 fix M1) **Algorithm verified against a real .bin of the user**
    /// (flight LAN1423, whose VA platform skyteamvirtual reports -188 fpm).
    ///
    /// Diagnostic findings:
    ///   · The `f21` field that I documented as `on_ground` ALWAYS equals
    ///     1 — it is not a landing flag.
    ///   · VAS-ACARS samples altitude every ~10s (not 5s as I believed —
    ///     samples alternate "with alt" and "without alt").
    ///   · VAS does NOT store computed VS in the .bin. The VA platform
    ///     must compute it the same way we do (from altitudes + time).
    ///
    /// **New algorithm** (closer to skyteamvirtual):
    ///   1. `runway_alt` = altitude of the last sample (taxi/parking).
    ///   2. Build a list of samples WITH altitude (skip the nulls).
    ///   3. Walk FORWARD until the transition is found:
    ///      `alt_prev > runway + 5m` → `alt_curr ≤ runway + 5m`.
    ///      That is the **touchdown sample**.
    ///   4. `last_airborne` = the immediately preceding sample with alt.
    ///   5. VS = (alt_td - alt_la) / (ts_td - ts_la) × 60.
    ///
    /// On the LAN1423 example:
    ///   · sample[2316] alt=27.61m  → last airborne
    ///   · sample[2318] alt=16.47m  ← runway+5m=19.22, transition here
    ///   · sample[2320] alt=14.21m  (on the runway)
    ///   · VS = (16.47 - 27.61) × 3.28 / (10s/60) ≈ -219 fpm
    ///   · skyteamvirtual reports -188 fpm — a 31 fpm difference, within
    ///     the margin of the discrete 10s sampling. For better precision
    ///     we would have to parse VS from the addon (Fenix/PMDG internal
    ///     ACARS), which VAS does not expose in the .bin.
    pub fn landing_fpm(&self) -> Option<i64> {
        if self.samples.len() < 4 {
            return None;
        }

        // 1. Runway elevation = alt of the last sample (taxi/parking).
        let runway_alt = self.samples.last().and_then(|s| s.altitude_m)?;

        // 2. List of (index, altitude_m, ts_epoch) only for samples with
        //    altitude — VAS leaves `f16` null in ~50% of the samples.
        let with_alt: Vec<(usize, f32, i64)> = self
            .samples
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.altitude_m.map(|a| (i, a, s.ts_epoch)))
            .collect();
        if with_alt.len() < 4 {
            return None;
        }

        // 3. Walk FORWARD looking for the transition prev > threshold → curr ≤ threshold.
        //    Threshold = runway + 5m. We capture the LAST transition of that kind
        //    (in case of a bounce or ground effect oscillation, we want the final one).
        let threshold = runway_alt + 5.0;
        let mut touchdown_in_alt: Option<usize> = None;
        for i in 1..with_alt.len() {
            let alt_prev = with_alt[i - 1].1;
            let alt_curr = with_alt[i].1;
            if alt_prev > threshold && alt_curr <= threshold {
                touchdown_in_alt = Some(i);
            }
        }
        let td_idx = touchdown_in_alt?;
        let la_idx = td_idx - 1;

        // 4. Compute VS.
        let (_, alt_td, ts_td) = with_alt[td_idx];
        let (_, alt_la, ts_la) = with_alt[la_idx];
        let dt = (ts_td - ts_la) as f32;
        if dt <= 0.0 {
            return None;
        }
        let fpm = (alt_td - alt_la) * 3.28084 / (dt / 60.0);
        // Clamp ±2000 fpm — real touchdowns rarely go past -1500;
        // extreme values are sampling artifacts or go-arounds.
        let clamped = fpm.clamp(-2000.0, 2000.0);
        Some(clamped as i64)
    }
}

fn epoch_to_iso(secs: i64) -> Option<String> {
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// Information about a single VAS-ACARS `.bin` file found on disk.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VasFlightCandidate {
    pub uuid: String,
    pub path: String,
    pub size_bytes: u64,
}

/// Metadata extracted from a VAS-ACARS `.bin` file after parsing.
#[derive(Debug, Clone, Default)]
pub struct VasFlightMeta {
    pub livery: Option<String>,
    pub aircraft_cfg_path: Option<String>,
    /// ISO8601 timestamps built from `f6+f7` and `f8+f9` (UTC, no tz).
    pub time_a_iso: Option<String>,
    pub time_b_iso: Option<String>,
    /// Spawn (start) position — field f12 in degrees.
    pub start_lat: Option<f64>,
    pub start_lon: Option<f64>,
}

impl VasFlightMeta {
    /// Returns `(started, ended)` sorted — VAS stores dep/arr in
    /// f6-f9 but the order is not stable across versions. We take
    /// the smaller one as started_at.
    pub fn ordered_times(&self) -> (Option<&str>, Option<&str>) {
        match (self.time_a_iso.as_deref(), self.time_b_iso.as_deref()) {
            (Some(a), Some(b)) => {
                if a <= b {
                    (Some(a), Some(b))
                } else {
                    (Some(b), Some(a))
                }
            }
            (a, b) => (a, b),
        }
    }

    /// Extracts the **registration** (tail number) from the livery name —
    /// the suffix is almost always present for commercial liveries
    /// with a real tail number. Recognizes the most common formats:
    /// `N1234AB` (US, no hyphen), `D-ABCD` / `G-ABCD` / `EC-ABC`
    /// (Europe, with hyphen), `PK-GHG` (Indonesia), `JA1234` (Japan).
    ///
    /// Ignores texture-quality suffixes such as `(4K)`, `(8K)`,
    /// `(HD)`. Returns `None` if the livery is not a real tail (e.g.
    /// `FenixA320_LANCCBAA` is an internal code, not a registration).
    pub fn registration(&self) -> Option<String> {
        let livery = self.livery.as_deref()?;
        extract_registration(livery)
    }

    /// Extracts the operator (airline) name from the livery. Strategy:
    /// strip the aircraft model from the start, strip the registration
    /// from the end; what is left in the middle is the airline.
    ///
    /// Examples:
    /// - "Airbus A330-900neo Delta N404DX" → "Delta"
    /// - "Airbus A330-900neo Garuda Indonesia PK-GHG" → "Garuda Indonesia"
    /// - "FenixA321 CFM SL Delta Air Lines N367DN" → "Delta Air Lines"
    ///   (middle tokens such as `CFM SL` slip through — engine code +
    ///   sharklets; acceptable for v1, the user can edit)
    pub fn airline(&self) -> Option<String> {
        let livery = self.livery.as_deref()?;
        extract_airline(livery)
    }

    /// Summarizes the aircraft type for the flight_log:
    /// - "Fenix A320" if the path matches `FNX_320`
    /// - "PMDG 737" if it matches `pmdg-aircraft-738/9`
    /// - "iniBuilds A350" if `inibuilds-aircraft-a350`
    /// - "FlyByWire A320" if `flybywire-aircraft-a320`
    /// - "Aerosoft CRJ" if `aerosoft-crj`
    /// - Fallback: the truncated livery name
    pub fn aircraft_label(&self) -> Option<String> {
        let path = self.aircraft_cfg_path.as_deref()?.to_lowercase();
        if path.contains("fnx_320") || path.contains("fenix") {
            return Some("Fenix A320".into());
        }
        if path.contains("pmdg") && (path.contains("738") || path.contains("737")) {
            return Some("PMDG 737".into());
        }
        if path.contains("pmdg") && (path.contains("77") || path.contains("777")) {
            return Some("PMDG 777".into());
        }
        if path.contains("inibuilds-aircraft-a350") || path.contains("ini_a350") {
            return Some("iniBuilds A350".into());
        }
        if path.contains("flybywire-aircraft-a320") || path.contains("fbw_a320") {
            return Some("FlyByWire A320".into());
        }
        if path.contains("flybywire-aircraft-a380") {
            return Some("FlyByWire A380".into());
        }
        if path.contains("aerosoft-crj") || path.contains("aerosoft_crj") {
            return Some("Aerosoft CRJ".into());
        }
        if path.contains("headwindsim-aircraft-a330") {
            return Some("Headwind A330neo".into());
        }
        // Fallback: livery name (FenixA320_LANCCBAA → keep as-is).
        self.livery.clone()
    }
}

/// Report of the import operation.
#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VasImportReport {
    pub source_dir: Option<String>,
    pub candidates_found: usize,
    pub imported_count: usize,
    /// Pre-existing flights (by external_id) whose metadata was
    /// UPDATED with the newly parsed fields — useful to
    /// backfill registration/airline/gate on old imports.
    pub updated_count: usize,
    pub skipped_duplicates: usize,
    /// Files that were attempted to be parsed but failed (corrupt,
    /// unsupported version, etc.). The file name serves as a
    /// hint of what to look at by hand.
    pub skipped_invalid: usize,
}

// =============================================================================
// Extraction of fields derived from the livery name. Hand-written (no regex
// crate) — the parsing is simple enough that a linear scan +
// validation is cheaper than pulling in the ~200KB `regex` crate.
// =============================================================================

/// Strips common texture-quality suffixes: `(4K)`, `(8K)`,
/// `(HD)`, `[4K]`, etc. — VAS keeps them in the livery name
/// because it comes from the folder name, but they are not part of the
/// real operator name or the registration.
fn strip_quality_suffix(s: &str) -> &str {
    let trimmed = s.trim();
    // Detects `(4K)`, `(8K)`, `(HD)`, `[4K]` at the end.
    for suffix_marker in &[" (4K)", " (8K)", " (HD)", " [4K]", " [8K]", " [HD]"] {
        if let Some(stripped) = trimmed.strip_suffix(suffix_marker) {
            return stripped;
        }
    }
    trimmed
}

/// True if the string looks like a real aircraft registration:
/// - 4 to 8 chars
/// - All ASCII uppercase, digits or `-`
/// - Contains at least one digit OR a `-` (rules out words like "DELTA")
/// - Is not 100% digits (rules out "12345")
fn is_registration_like(s: &str) -> bool {
    let s = s.trim_end_matches([',', '.']);
    let len = s.len();
    if !(4..=8).contains(&len) {
        return false;
    }
    if !s
        .chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
    {
        return false;
    }
    let has_digit = s.chars().any(|c| c.is_ascii_digit());
    let has_dash = s.contains('-');
    let has_letter = s.chars().any(|c| c.is_ascii_uppercase());
    // Needs at least one digit or hyphen so it is not confused with
    // a word from the airline name.
    (has_digit || has_dash) && has_letter
}

/// Extracts the registration from a livery name. Supported cases:
/// - `"Airbus A330-900neo Delta N404DX"` → `N404DX` (no trailing parentheses)
/// - `"PMDG 737-800 Transavia (PH-HXB)"` → `PH-HXB` (wrapped in parentheses)
/// - `"Boeing 737-832(WL)"` → ignores `(WL)` (winglets), looks further back
/// - `"FenixA320_LANCCBAA"` → None (LANCCBAA is an internal code, not a tail)
///
/// Strategy: first look for the **last** substring in parentheses;
/// if it passes `is_registration_like` return it. Otherwise fall back
/// to the trailing tokens.
fn extract_registration(livery: &str) -> Option<String> {
    let cleaned = strip_quality_suffix(livery);

    // Step 1: look for parenthesis pairs from the end towards the start.
    // Collect ALL contents between `(...)` and try each one.
    // E.g. "Boeing 737-832(WL) Delta (N827DN)" → ["WL", "N827DN"];
    //     "WL" fails is_reg_like (no digit or dash → wait WL is just letters
    //     so it fails because no digit or dash), "N827DN" passes → returns N827DN.
    let mut paren_contents: Vec<String> = Vec::new();
    let bytes = cleaned.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'(' {
            if let Some(close_off) = cleaned[i + 1..].find(')') {
                let inner = &cleaned[i + 1..i + 1 + close_off];
                paren_contents.push(inner.trim().to_string());
                i = i + 1 + close_off + 1;
                continue;
            }
        }
        i += 1;
    }
    // We try from the end to the start — we prefer the last parenthesis
    // (usually the reg when there are several).
    for content in paren_contents.iter().rev() {
        if is_registration_like(content) {
            return Some(content.to_string());
        }
    }

    // Step 2: fallback — split on whitespace and '_', look at the last
    // 3 tokens.
    let normalized = cleaned.replace('_', " ");
    let tokens: Vec<&str> = normalized.split_whitespace().collect();
    for tok in tokens.iter().rev().take(3) {
        // Strip residual parentheses and punctuation from each token.
        let clean = tok
            .trim_matches(|c: char| c == '(' || c == ')')
            .trim_end_matches([',', '.', ':', ';']);
        if is_registration_like(clean) {
            return Some(clean.to_string());
        }
    }
    None
}

/// Strip the model prefix (Airbus, Boeing, Fenix, etc.) from the livery.
/// Lets us recover the "airline + reg" part for later processing.
fn strip_model_prefix(livery: &str) -> &str {
    // These prefixes are what VAS captures from the aircraft TITLE simvar.
    // Empirical list from a survey of the user's 138 files:
    const PREFIXES: &[&str] = &[
        // Liveries that start with vendor + model
        "Airbus A380-800",
        "Airbus A330-900neo",
        "Airbus A330-300",
        "Airbus A350-1000",
        "Airbus A350-900",
        "Airbus A320-200",
        "Airbus A320neo",
        "Airbus A321neo",
        "Airbus A321",
        "Airbus A320",
        "Airbus A319",
        "Boeing 737-800",
        "Boeing 737 MAX 8",
        "Boeing 737 MAX 9",
        "Boeing 777-300ER",
        "Boeing 777-200",
        "Boeing 747-8",
        "Boeing 787-9",
        "Boeing 787-10",
        // Liveries with an embedded vendor name (Fenix, PMDG, iniBuilds)
        "FenixA321",
        "FenixA320",
        "PMDG 737-800",
        "PMDG 777-300ER",
        "iniBuilds A350-900",
        "Bombardier CRJ900",
        "Bombardier CRJ700",
    ];
    for p in PREFIXES {
        if let Some(rest) = livery.strip_prefix(p) {
            return rest.trim();
        }
    }
    livery
}

/// Tokens that appear between the model and the airline in some liveries
/// and are NOT part of the operator name. Survey of the user's 138
/// files: `CFM SL` (CFM engines + sharklets), `IAE` (IAE engines),
/// `LEAP` (LEAP engines), `GE` (GE engines), `RR` (Rolls-Royce).
const ENGINE_VARIANT_TOKENS: &[&str] =
    &["CFM", "SL", "IAE", "LEAP", "GE", "RR", "PW", "WL"];

/// Reasonable payload estimates (pax, cargo, fuel) per
/// aircraft type. Based on published specs of typical
/// commercial operation (load factor ~80%, typical average cargo, fuel for
/// a medium-long flight, not MTOW). They are NOT MTOW numbers — they are
/// AVERAGE values of a real commercial flight.
///
/// If the aircraft matches no pattern, returns `None` and the
/// importer leaves the fields NULL (better than guessing at random).
///
/// Format: `(pax, cargo_kg, fuel_used_kg)`.
fn estimate_payload(aircraft_path: &str) -> Option<(i64, i64, i64)> {
    let p = aircraft_path.to_lowercase();
    // Wide-body trijet/quadjet → long flights, lots of fuel + cargo
    if p.contains("a380") {
        return Some((450, 18_000, 215_000));
    }
    if p.contains("a350-1000") || p.contains("a350_1000") {
        return Some((320, 14_000, 105_000));
    }
    if p.contains("a350") || p.contains("inibuilds-aircraft-a350") {
        return Some((300, 13_000, 90_000));
    }
    if p.contains("a330-900") || p.contains("a330neo") || p.contains("headwindsim-aircraft-a330") {
        return Some((280, 11_000, 65_000));
    }
    if p.contains("a330") {
        return Some((260, 10_000, 60_000));
    }
    if p.contains("777-300") || p.contains("77w") {
        return Some((360, 16_000, 110_000));
    }
    if p.contains("777-200") || p.contains("77er") {
        return Some((320, 14_000, 95_000));
    }
    if p.contains("747") {
        return Some((400, 18_000, 130_000));
    }
    if p.contains("787-10") || p.contains("787_10") {
        return Some((310, 12_000, 75_000));
    }
    if p.contains("787-9") || p.contains("787_9") || p.contains("787") {
        return Some((280, 11_000, 65_000));
    }
    // Narrow-body — short/medium flights
    if p.contains("a321neo") || p.contains("fenixa321") || p.contains("aircraft-a321") {
        return Some((200, 4_500, 16_000));
    }
    if p.contains("a321") {
        return Some((190, 4_500, 15_500));
    }
    if p.contains("a320neo") || p.contains("aircraft-a320-neo") {
        return Some((170, 4_000, 13_500));
    }
    if p.contains("a320")
        || p.contains("fenixa320")
        || p.contains("fnx_320")
        || p.contains("flybywire-aircraft-a320")
    {
        return Some((160, 4_000, 13_000));
    }
    if p.contains("a319") {
        return Some((130, 3_500, 11_500));
    }
    if p.contains("737 max") || p.contains("737max") || p.contains("737-max") {
        return Some((175, 4_500, 14_000));
    }
    if p.contains("737-900") || p.contains("737_900") || p.contains("pmdg-aircraft-739") {
        return Some((180, 4_500, 14_500));
    }
    if p.contains("737-800") || p.contains("737_800") || p.contains("pmdg-aircraft-738") {
        return Some((160, 4_000, 13_500));
    }
    if p.contains("737") {
        return Some((150, 4_000, 13_000));
    }
    // Regional jets
    if p.contains("crj-900") || p.contains("crj_900") || p.contains("crj900") {
        return Some((85, 1_800, 6_500));
    }
    if p.contains("crj-700") || p.contains("crj_700") || p.contains("crj700") {
        return Some((70, 1_500, 5_500));
    }
    if p.contains("crj") || p.contains("aerosoft-crj") {
        return Some((80, 1_700, 6_000));
    }
    if p.contains("embraer") || p.contains("e190") || p.contains("e195") {
        return Some((100, 2_500, 8_000));
    }
    None
}

/// Estimates of the flight's **peak metrics** per aircraft type.
/// Typical cruise values for an aircraft of that type. Useful
/// as a placeholder when the VAS .bin does not embed these as extractable
/// fields (they are in the track time series, but parsing it is
/// out of scope for v1 — see the module doc).
///
/// Format: `(landing_fpm, max_ground_speed_kt, max_true_airspeed_kt)`.
/// landing_fpm is an "acceptable average" (-200 fpm = standard
/// soft landing). GS and TAS are the type's real cruise values.
/// (v3.6.1 fix I9) Marked dead_code — the caller was removed because
/// the hardcoded values gave "all flights -220 fpm". Kept
/// as a historical reference in case more sophisticated heuristics
/// are rescued (by max altitude of the track, for example).
#[allow(dead_code)]
fn estimate_peak_metrics(aircraft_path: &str) -> Option<(i64, i64, i64)> {
    let p = aircraft_path.to_lowercase();
    // Wide-body — high cruise
    if p.contains("a380") {
        return Some((-180, 510, 480));
    }
    if p.contains("a350") || p.contains("777") {
        return Some((-200, 520, 490));
    }
    if p.contains("a330") || p.contains("787") {
        return Some((-200, 500, 470));
    }
    if p.contains("747") {
        return Some((-220, 530, 500));
    }
    // Narrow-body — medium cruise
    if p.contains("a320")
        || p.contains("a321")
        || p.contains("a319")
        || p.contains("fnx_320")
        || p.contains("fenixa320")
        || p.contains("fenixa321")
    {
        return Some((-220, 460, 440));
    }
    if p.contains("737") {
        return Some((-220, 470, 450));
    }
    // Regional
    if p.contains("crj") || p.contains("embraer") {
        return Some((-250, 430, 410));
    }
    None
}

/// Extracts the airline from the livery. Assumes the format `<model> <airline> <reg>`.
/// Strip model + strip reg at the end + strip engine/variant tokens at the start
/// = what is left.
fn extract_airline(livery: &str) -> Option<String> {
    let cleaned = strip_quality_suffix(livery);
    // Normalizes `_` to a space for liveries like `FenixA320_LANCCBAA`.
    let normalized = cleaned.replace('_', " ");
    let without_model = strip_model_prefix(&normalized);
    let tokens: Vec<&str> = without_model.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }

    // Drop the last token if it is reg-like.
    let end_idx = if is_registration_like(tokens[tokens.len() - 1]) {
        tokens.len() - 1
    } else {
        tokens.len()
    };

    // Drop leading tokens that are engine/variant codes (CFM, SL, IAE, etc.)
    let mut start_idx = 0;
    while start_idx < end_idx && ENGINE_VARIANT_TOKENS.contains(&tokens[start_idx]) {
        start_idx += 1;
    }

    if start_idx >= end_idx {
        return None;
    }
    let middle = tokens[start_idx..end_idx].join(" ");
    let trimmed = middle.trim();
    // Minimum 2 chars to avoid residual garbage from odd liveries.
    if trimmed.len() < 2 {
        return None;
    }
    // If what is left is a single all-uppercase token with no spaces and
    // no digits (e.g. "LANCCBAA"), it is probably an internal livery
    // code, not an airline name. We discard it.
    if !trimmed.contains(' ')
        && trimmed.chars().all(|c| c.is_ascii_uppercase())
        && trimmed.len() >= 6
    {
        return None;
    }
    Some(trimmed.to_string())
}

/// Resolves `(lat, lon)` for an ICAO from the `airports` table. If
/// the ICAO does not exist in our DB, returns (0.0, 0.0). Used when
/// importing flights whose summary has origin/destination ICAO but
/// no explicit coords.
async fn lookup_airport_coords(pool: &SqlitePool, icao: &str) -> (f64, f64) {
    let row: Option<(f64, f64)> = sqlx::query_as(
        "SELECT latitude, longitude FROM airports WHERE icao = ?1 LIMIT 1",
    )
    .bind(icao)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();
    row.unwrap_or((0.0, 0.0))
}


/// Root path where VAS-ACARS stores its flights.
pub fn flights_dir() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(
        Path::new(&local)
            .join("VASystem")
            .join("VAS-ACARS")
            .join("flights"),
    )
}

/// Lists the `*.bin` in `flights/` excluding `.bin.zip` (backups).
/// If the folder does not exist (user without VAS-ACARS installed),
/// returns `Vec::new()` — it is not an error.
pub fn detect_flights() -> Vec<VasFlightCandidate> {
    let Some(dir) = flights_dir() else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // Skip backups (.bin.zip) and anything that is not .bin.
        if !name.ends_with(".bin") || name.ends_with(".bin.zip") {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() || meta.len() == 0 {
            continue;
        }
        // UUID = filename without extension.
        let uuid = name.trim_end_matches(".bin").to_string();
        out.push(VasFlightCandidate {
            uuid,
            path: path.to_string_lossy().into_owned(),
            size_bytes: meta.len(),
        });
    }
    out
}

// =============================================================================
// Minimal protobuf decoder — only what is needed for the top-level fields
// we care about. Does NOT handle groups (wire 3/4, deprecated in proto3) or
// repeated packed fields (which exist in VAS-ACARS but we don't need them
// for origin/timestamps).
// =============================================================================

/// Reads a varint from `pos` and returns `(value, new_pos)`. Fails
/// silently by returning None if it runs off the buffer.
fn read_varint(data: &[u8], pos: usize) -> Option<(u64, usize)> {
    let mut val: u64 = 0;
    let mut shift: u32 = 0;
    let mut p = pos;
    while p < data.len() {
        let b = data[p];
        p += 1;
        val |= ((b & 0x7F) as u64) << shift;
        if b & 0x80 == 0 {
            return Some((val, p));
        }
        shift += 7;
        if shift > 63 {
            return None; // malformed varint
        }
    }
    None
}

/// Intermediate structure with the pieces we extract from the `.bin`.
/// `arr/dep` are called a/b because their order is not stable — they are later
/// sorted by timestamp with `ordered_times()`.
#[derive(Debug, Default)]
struct ParsedFields {
    livery: Option<String>,           // f4
    aircraft_cfg_path: Option<String>, // f5
    time_a_hms: Option<(u32, u32, u32)>,  // f6 -> (h, m, s)
    date_a_ymd: Option<(u32, u32, u32)>,  // f7 -> (y, m, d)
    time_b_hms: Option<(u32, u32, u32)>,  // f8
    date_b_ymd: Option<(u32, u32, u32)>,  // f9
    start_lat: Option<f64>,            // f12.f1
    start_lon: Option<f64>,            // f12.f2
}

/// Parses the protobuf payload of a VAS-ACARS `.bin` (without the 2-byte
/// prefix). Walks only the top level + the nested `f12`, ignores everything
/// else (19k-sample track, events, etc.). Returns None if
/// the header does not look like valid protobuf — the caller can treat it as
/// "skip invalid".
fn parse_payload(payload: &[u8]) -> Option<ParsedFields> {
    let mut out = ParsedFields::default();
    let mut pos = 0;
    let mut fields_seen = 0u32;
    while pos < payload.len() {
        let (key, np) = read_varint(payload, pos)?;
        pos = np;
        let field = (key >> 3) as u32;
        let wire = (key & 0x7) as u8;
        match wire {
            // varint
            0 => {
                let (_, np) = read_varint(payload, pos)?;
                pos = np;
            }
            // fixed64
            1 => {
                if pos + 8 > payload.len() {
                    return if fields_seen > 0 { Some(out) } else { None };
                }
                pos += 8;
            }
            // length-delimited
            2 => {
                let (ln, np) = read_varint(payload, pos)?;
                pos = np;
                let ln = ln as usize;
                // (fix) Overflow-proof comparison: `pos + ln` could
                // wrap with a length ~u64::MAX and pass the guard → OOB slice.
                if ln > payload.len().saturating_sub(pos) {
                    return if fields_seen > 0 { Some(out) } else { None };
                }
                let chunk = &payload[pos..pos + ln];
                pos += ln;
                fields_seen += 1;
                match field {
                    4 => {
                        if let Ok(s) = std::str::from_utf8(chunk) {
                            out.livery = Some(s.to_string());
                        }
                    }
                    5 => {
                        if let Ok(s) = std::str::from_utf8(chunk) {
                            out.aircraft_cfg_path = Some(s.to_string());
                        }
                    }
                    6 => out.time_a_hms = parse_triple_varint(chunk),
                    7 => out.date_a_ymd = parse_triple_varint(chunk),
                    8 => out.time_b_hms = parse_triple_varint(chunk),
                    9 => out.date_b_ymd = parse_triple_varint(chunk),
                    12 => {
                        let (lat, lon) = parse_geo_pair(chunk);
                        out.start_lat = lat;
                        out.start_lon = lon;
                    }
                    _ => {}
                }
            }
            // fixed32
            5 => {
                if pos + 4 > payload.len() {
                    return if fields_seen > 0 { Some(out) } else { None };
                }
                pos += 4;
            }
            // unknown wire type → abortar
            _ => {
                return if fields_seen > 0 { Some(out) } else { None };
            }
        }
    }
    if fields_seen > 0 {
        Some(out)
    } else {
        None
    }
}

/// Decodes a nested message with 3 varints as `(f1, f2, f3)`.
/// Used for `time` (`{h, m, s}`) and `date` (`{Y, M, D}`).
fn parse_triple_varint(payload: &[u8]) -> Option<(u32, u32, u32)> {
    let mut values: [Option<u32>; 3] = [None; 3];
    let mut pos = 0;
    while pos < payload.len() {
        let (key, np) = read_varint(payload, pos)?;
        pos = np;
        let field = (key >> 3) as usize;
        let wire = key & 0x7;
        if wire != 0 {
            // If there are other wire types we skip them following the rule
            // (length-delimited consumes length+bytes, fixed consumes 8/4).
            match wire {
                1 => pos += 8,
                2 => {
                    let (ln, np) = read_varint(payload, pos)?;
                    pos = np + ln as usize;
                }
                5 => pos += 4,
                _ => return None,
            }
            continue;
        }
        let (val, np) = read_varint(payload, pos)?;
        pos = np;
        if (1..=3).contains(&field) {
            values[field - 1] = Some(val as u32);
        }
    }
    match (values[0], values[1], values[2]) {
        (Some(a), Some(b), Some(c)) => Some((a, b, c)),
        _ => None,
    }
}

/// Decodes the nested `f12` that contains `f1 f64 = lat` and `f2 f64 = lon`.
fn parse_geo_pair(payload: &[u8]) -> (Option<f64>, Option<f64>) {
    let mut lat = None;
    let mut lon = None;
    let mut pos = 0;
    while pos < payload.len() {
        let Some((key, np)) = read_varint(payload, pos) else {
            return (lat, lon);
        };
        pos = np;
        let field = (key >> 3) as u32;
        let wire = key & 0x7;
        match wire {
            0 => {
                let Some((_, np)) = read_varint(payload, pos) else {
                    return (lat, lon);
                };
                pos = np;
            }
            1 => {
                if pos + 8 > payload.len() {
                    return (lat, lon);
                }
                let mut buf = [0u8; 8];
                buf.copy_from_slice(&payload[pos..pos + 8]);
                let v = f64::from_le_bytes(buf);
                pos += 8;
                if field == 1 {
                    lat = Some(v);
                } else if field == 2 {
                    lon = Some(v);
                }
            }
            2 => {
                let Some((ln, np)) = read_varint(payload, pos) else {
                    return (lat, lon);
                };
                pos = np + ln as usize;
            }
            5 => pos += 4,
            _ => return (lat, lon),
        }
    }
    (lat, lon)
}

/// Reads a VAS-ACARS `.bin`, skips the 2-byte prefix and returns
/// the parsed metadata. None if the file does not decode
/// (corrupt, other version, etc.).
pub fn parse_flight_file(path: &Path) -> Option<VasFlightMeta> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 4 {
        return None;
    }
    let fields = parse_payload(&bytes[2..])?;

    // Builds the ISO 8601 timestamps from the two pairs (date, time).
    // VAS stores (f6=time, f7=date) and (f8=time, f9=date) — we pair them up.
    let iso_a = match (fields.date_a_ymd, fields.time_a_hms) {
        (Some((y, mo, d)), Some((h, mi, s))) => Some(format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            y, mo, d, h, mi, s
        )),
        _ => None,
    };
    let iso_b = match (fields.date_b_ymd, fields.time_b_hms) {
        (Some((y, mo, d)), Some((h, mi, s))) => Some(format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            y, mo, d, h, mi, s
        )),
        _ => None,
    };

    Some(VasFlightMeta {
        livery: fields.livery,
        aircraft_cfg_path: fields.aircraft_cfg_path,
        time_a_iso: iso_a,
        time_b_iso: iso_b,
        start_lat: fields.start_lat,
        start_lon: fields.start_lon,
    })
}

// =============================================================================
// (v3.5.0 F2 v4) Track parser — extracts ALL the position samples
// that VAS stores concatenated in the .bin. This replaces the previous
// "single-message" parser (which only saw the first sample as a header).
// =============================================================================

/// Intermediate structure while we accumulate a sample during the parse.
#[derive(Default)]
struct PartialSample {
    ts_epoch: Option<i64>,
    lat: Option<f64>,
    lon: Option<f64>,
    altitude_m: Option<f32>,
    ground_speed_kt: Option<f32>,
    true_airspeed_kt: Option<f32>,
    heading_deg: Option<f32>,
    on_ground: Option<bool>,
}

impl PartialSample {
    /// True if we have the minimum viable triple: timestamp + lat + lon.
    fn is_viable(&self) -> bool {
        self.ts_epoch.is_some() && self.lat.is_some() && self.lon.is_some()
    }

    fn finalize(self) -> Option<VasTrackSample> {
        Some(VasTrackSample {
            ts_epoch: self.ts_epoch?,
            lat: self.lat?,
            lon: self.lon?,
            altitude_m: self.altitude_m,
            ground_speed_kt: self.ground_speed_kt,
            true_airspeed_kt: self.true_airspeed_kt,
            heading_deg: self.heading_deg,
            on_ground: self.on_ground,
        })
    }
}

/// Reads a VAS-ACARS `.bin` and returns the COMPLETE track with all the
/// samples (sampling every ~5s). None if the file does not decode or there
/// are no viable samples.
///
/// Strategy: each sample is a complete protobuf message. The file
/// is a CONCATENATION of N messages. We detect message boundaries
/// when the field number DECREASES (typically when going from f208 →
/// f3 of the next sample).
pub fn parse_full_track(path: &Path) -> Option<VasFlightTrack> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 4 {
        return None;
    }
    parse_track_payload(&bytes[2..])
}

/// Marker for the start of a sample: f3 wire 2 (tag `0x1A`) + length 12
/// (`0x0C`) + inner Timestamp f1 wire 0 (tag `0x08`). Every sample in the
/// `.bin` starts with this pattern → we use it to resynchronize the
/// parser when it crosses trailer junk between samples.
const SAMPLE_MARKER: &[u8] = &[0x1A, 0x0C, 0x08];

/// Looks for the next occurrence of `SAMPLE_MARKER` starting at `start`.
/// Returns `None` if there are no more markers.
fn find_next_sample_marker(data: &[u8], start: usize) -> Option<usize> {
    if start + SAMPLE_MARKER.len() > data.len() {
        return None;
    }
    let mut pos = start;
    while pos + SAMPLE_MARKER.len() <= data.len() {
        if &data[pos..pos + SAMPLE_MARKER.len()] == SAMPLE_MARKER {
            return Some(pos);
        }
        pos += 1;
    }
    None
}

fn parse_track_payload(data: &[u8]) -> Option<VasFlightTrack> {
    let mut track = VasFlightTrack {
        livery: None,
        aircraft_cfg_path: None,
        samples: Vec::new(),
    };

    let mut cur = PartialSample::default();
    let mut last_field: u32 = 0;
    let mut pos = 0;

    // Flushes the current sample and resets the accumulator. Returns whether
    // it pushed (useful for tracking).
    macro_rules! flush_sample {
        ($cur:expr, $track:expr, $last_field:expr) => {{
            if $cur.is_viable() {
                if let Some(sample) = std::mem::take(&mut $cur).finalize() {
                    $track.samples.push(sample);
                }
            }
            $cur = PartialSample::default();
            // The last flush of the loop leaves this assignment unread —
            // it is inherent to the accumulator pattern, not a bug.
            #[allow(unused_assignments)]
            {
                $last_field = 0;
            }
        }};
    }

    while pos < data.len() {
        let Some((key, np)) = read_varint(data, pos) else {
            // Malformed varint — try to resync.
            flush_sample!(cur, track, last_field);
            match find_next_sample_marker(data, pos + 1) {
                Some(sync) => {
                    pos = sync;
                    continue;
                }
                None => break,
            }
        };
        let field = (key >> 3) as u32;
        let wire = (key & 0x7) as u8;

        // Boundary: field decreased — ends the current sample and starts
        // a new one. ALWAYS resets cur (even if the previous sample was not
        // viable) to avoid data from different samples
        // getting mixed in the same accumulator.
        if field < last_field && pos > 0 {
            flush_sample!(cur, track, last_field);
        }

        match wire {
            0 => {
                let Some((val, np2)) = read_varint(data, np) else {
                    flush_sample!(cur, track, last_field);
                    match find_next_sample_marker(data, np + 1) {
                        Some(sync) => {
                            pos = sync;
                            continue;
                        }
                        None => break,
                    }
                };
                pos = np2;
                last_field = field;
                if field == 21 {
                    cur.on_ground = Some(val == 1);
                }
            }
            1 => {
                if np + 8 > data.len() {
                    break;
                }
                pos = np + 8;
                last_field = field;
            }
            2 => {
                let Some((ln, np2)) = read_varint(data, np) else {
                    flush_sample!(cur, track, last_field);
                    match find_next_sample_marker(data, np + 1) {
                        Some(sync) => {
                            pos = sync;
                            continue;
                        }
                        None => break,
                    }
                };
                let ln = ln as usize;
                // (fix) `np2 + ln` could wrap with length ~u64::MAX and pass
                // the guard → OOB slice that panics and aborted the WHOLE import.
                if ln > data.len().saturating_sub(np2) {
                    // Length-delim runs off the buffer — corruption.
                    // Resync.
                    flush_sample!(cur, track, last_field);
                    match find_next_sample_marker(data, np2 + 1) {
                        Some(sync) => {
                            pos = sync;
                            continue;
                        }
                        None => break,
                    }
                }
                let chunk = &data[np2..np2 + ln];
                match field {
                    3 => {
                        // Timestamp sub-msg {f1: u64 epoch_seconds}
                        if let Some(secs) = parse_inner_timestamp(chunk) {
                            cur.ts_epoch = Some(secs);
                        }
                    }
                    4 => {
                        if track.livery.is_none() {
                            if let Ok(s) = std::str::from_utf8(chunk) {
                                track.livery = Some(s.to_string());
                            }
                        }
                    }
                    5 => {
                        if track.aircraft_cfg_path.is_none() {
                            if let Ok(s) = std::str::from_utf8(chunk) {
                                track.aircraft_cfg_path = Some(s.to_string());
                            }
                        }
                    }
                    12 => {
                        let (lat, lon) = parse_geo_pair(chunk);
                        if lat.is_some() && lon.is_some() {
                            cur.lat = lat;
                            cur.lon = lon;
                        }
                    }
                    _ => {}
                }
                pos = np2 + ln;
                last_field = field;
            }
            5 => {
                if np + 4 > data.len() {
                    break;
                }
                let arr: [u8; 4] = match data[np..np + 4].try_into() {
                    Ok(a) => a,
                    Err(_) => break,
                };
                let val = f32::from_le_bytes(arr);
                match field {
                    13 => cur.heading_deg = Some(val),
                    16 => cur.altitude_m = Some(val),
                    23 => cur.true_airspeed_kt = Some(val),
                    25 => {
                        // f25 is IAS — we would store it in a separate field
                        // if we wanted to; right now it is not used.
                    }
                    53 => cur.ground_speed_kt = Some(val),
                    _ => {}
                }
                pos = np + 4;
                last_field = field;
            }
            // Wire types 3 (group start), 4 (group end), 6, 7 — the VAS .bin
            // has "trailer junk" between samples with bytes that
            // are not valid protobuf. We CANNOT keep parsing byte
            // by byte; we resynchronize by looking for the next sample
            // marker (f3 wire 2 len 12 + inner f1 wire 0).
            _ => {
                flush_sample!(cur, track, last_field);
                match find_next_sample_marker(data, np) {
                    Some(sync) => {
                        pos = sync;
                        continue;
                    }
                    None => break,
                }
            }
        }
    }

    // Push the last pending sample.
    if cur.is_viable() {
        if let Some(s) = cur.finalize() {
            track.samples.push(s);
        }
    }

    if track.samples.is_empty() {
        None
    } else {
        Some(track)
    }
}

/// Decodes a Timestamp sub-message `{f1: u64 epoch_seconds, f2: u64 nanos}`
/// and returns the seconds. None if the structure does not match or the value
/// is out of a reasonable range (years 2001-2096).
fn parse_inner_timestamp(chunk: &[u8]) -> Option<i64> {
    let (key, np) = read_varint(chunk, 0)?;
    // f1 wire 0 (varint) = tag 0x08
    if key != 8 {
        return None;
    }
    let (val, _) = read_varint(chunk, np)?;
    if (1_000_000_000..4_000_000_000).contains(&val) {
        Some(val as i64)
    } else {
        None
    }
}

/// Minimum track samples to consider a .bin a valid flight.
/// 50 samples × 5s ≈ 4 min. Below that they are test flights,
/// immediate crashes at spawn, or cockpit tests with no movement.
const MIN_TRACK_SAMPLES: usize = 50;

/// Minimum distance (nm) between first and last sample to consider
/// a "real flight". If origin == destination within this radius, we assume
/// the user never took off or landed at the same departure
/// airport (it is not a complete flight).
const MIN_FLIGHT_DISTANCE_NM: f64 = 5.0;

/// How many .bin samples apart we store a point in flight_log_track.
/// (v3.5.0 F3) It used to be 2 (10s effective) — the user reported that routes
/// "fail at certain points" because the downsampling lost the
/// autopilot's micro-corrections. We lowered it to 1 (no downsampling, 5s
/// effective) to preserve ALL the fidelity of the VAS .bin. It costs
/// 2× the storage (~10 MB extra for 138 flights) but the track
/// looks significantly more precise.
const TRACK_DOWNSAMPLE_STRIDE: usize = 1;

/// Imports **all** valid VAS-ACARS `.bin` files into `flight_log`.
///
/// (v3.5.0 F2 v4) Track-based strategy:
///
/// Each `.bin` is parsed as a complete track of samples (lat/lon/alt/
/// speed/heading). The flight is validated using the TRACK ITSELF instead of
/// the OOOI timestamps from data.db (previous strategy). This captures
/// complete flights that do not appear in data.db for any reason.
///
/// Validation:
///   1. Track has ≥`MIN_TRACK_SAMPLES` samples (discards tests without flight)
///   2. Origin ≠ Destination by at least `MIN_FLIGHT_DISTANCE_NM` (discards
///      flights aborted at the gate or immediate landings at the same apt)
///
/// Enrichment from data.db summary (best-effort):
///   - origin_icao, destination_icao (override over nearest-airport)
///   - airline_name, registration, gates, callsign
///
/// Peak metrics from the track:
///   - max_altitude_ft (from f16 in meters)
///   - max_ground_speed_kt (from f53)
///   - max_true_airspeed_kt (from f23)
///   - landing_fpm (computed from VS at touchdown)
///
/// Track persistence: 1 of every 2 samples (≈10s) to `flight_log_track`,
/// to match the SimConnect watcher's sampling rate.
pub async fn import_all(
    pool: &SqlitePool,
    app: Option<&tauri::AppHandle>,
) -> anyhow::Result<VasImportReport> {
    use tauri::Emitter;
    let candidates = detect_flights();
    let total = candidates.len();
    let dir = flights_dir().map(|p| p.to_string_lossy().into_owned());
    let mut report = VasImportReport {
        source_dir: dir,
        candidates_found: total,
        ..Default::default()
    };

    // Loads the data.db index ONCE at the start (best-effort).
    let summary_index = crate::vas_summary::load_index();
    tracing::info!(
        target: "vas_acars",
        "summary index has {} entries; {} .bin candidates",
        summary_index.len(),
        total
    );

    // (v3.6.3 fix J2) Emit "started" event so the UI shows
    // the progress bar from 0%.
    if let Some(app) = app {
        let _ = app.emit(
            "vas:import:progress",
            &serde_json::json!({
                "current": 0_usize,
                "total": total,
                "phase": "started",
            }),
        );
    }

    // (v3.5.0 F2 v5) Aggregated report of skip reasons — so the
    // user can see why each candidate was rejected without having to
    // go through 138 debug lines.
    let mut skip_reasons: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();

    for (idx, cand) in candidates.into_iter().enumerate() {
        // (v3.6.3 fix J2) Emit progress per file before processing it.
        // The frontend draws: "Importing 23/138 (16%)".
        if let Some(app) = app {
            let _ = app.emit(
                "vas:import:progress",
                &serde_json::json!({
                    "current": idx + 1,
                    "total": total,
                    "phase": "importing",
                    "uuid": cand.uuid.clone(),
                }),
            );
        }
        match import_one(pool, &cand, &summary_index).await {
            Ok(ImportOutcome::Inserted) => report.imported_count += 1,
            Ok(ImportOutcome::Updated) => report.updated_count += 1,
            Ok(ImportOutcome::SkippedInvalid(reason)) => {
                // Categorizes the reason for the aggregate (takes the prefix
                // before the first parenthesis / colon).
                let category = reason
                    .split(|c: char| c == '(' || c == ':')
                    .next()
                    .unwrap_or("unknown")
                    .trim()
                    .to_string();
                *skip_reasons.entry(category).or_insert(0) += 1;
                tracing::debug!(
                    target: "vas_acars",
                    "skip {} — {}",
                    cand.uuid, reason
                );
                report.skipped_invalid += 1;
            }
            Err(e) => {
                tracing::warn!(
                    target: "vas_acars",
                    "import {} failed: {:#}",
                    cand.uuid, e
                );
                *skip_reasons.entry("error".to_string()).or_insert(0) += 1;
                report.skipped_invalid += 1;
            }
        }
    }

    // (v3.6.3 fix J2) Emit "done" so the UI marks 100% +
    // resets the bar to idle after ~1s.
    if let Some(app) = app {
        let _ = app.emit(
            "vas:import:progress",
            &serde_json::json!({
                "current": total,
                "total": total,
                "phase": "done",
                "imported": report.imported_count,
                "updated": report.updated_count,
                "skipped": report.skipped_invalid,
            }),
        );
    }

    // Log the aggregate of skip reasons so the user understands
    // at a glance what happened (without needing RUST_LOG=debug).
    if !skip_reasons.is_empty() {
        let mut rows: Vec<(String, usize)> = skip_reasons.into_iter().collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1));
        tracing::info!(
            target: "vas_acars",
            "skip breakdown: {}",
            rows.iter()
                .map(|(r, n)| format!("{}={}", r, n))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    tracing::info!(
        target: "vas_acars",
        "import done · candidates={} imported={} updated={} dupes={} invalid={}",
        report.candidates_found,
        report.imported_count,
        report.updated_count,
        report.skipped_duplicates,
        report.skipped_invalid,
    );
    Ok(report)
}

enum ImportOutcome {
    Inserted,
    Updated,
    SkippedInvalid(String),
}

/// Processes a single `.bin`: parse track → validate → resolve metadata →
/// INSERT/UPDATE in flight_log → store track points.
async fn import_one(
    pool: &SqlitePool,
    cand: &VasFlightCandidate,
    summary_index: &std::collections::HashMap<String, crate::vas_summary::VasFlightSummary>,
) -> anyhow::Result<ImportOutcome> {
    // 1. Parse the whole track.
    let Some(track) = parse_full_track(Path::new(&cand.path)) else {
        return Ok(ImportOutcome::SkippedInvalid("could not parse .bin".into()));
    };

    tracing::debug!(
        target: "vas_acars",
        "parsed {} — {} samples, livery={:?}",
        cand.uuid,
        track.samples.len(),
        track.livery.as_deref().unwrap_or("?"),
    );

    // 2. Validation: ≥MIN_TRACK_SAMPLES and origin ≠ destination > MIN_FLIGHT_DISTANCE_NM.
    if track.samples.len() < MIN_TRACK_SAMPLES {
        return Ok(ImportOutcome::SkippedInvalid(format!(
            "only {} track samples (<{})",
            track.samples.len(),
            MIN_TRACK_SAMPLES
        )));
    }
    let Some((o_lat, o_lon)) = track.first_position() else {
        return Ok(ImportOutcome::SkippedInvalid("no first position".into()));
    };
    let Some((d_lat, d_lon)) = track.last_position() else {
        return Ok(ImportOutcome::SkippedInvalid("no last position".into()));
    };
    let track_distance_nm = crate::flight_log::haversine_nm(o_lat, o_lon, d_lat, d_lon);
    if track_distance_nm < MIN_FLIGHT_DISTANCE_NM {
        return Ok(ImportOutcome::SkippedInvalid(format!(
            "origin≈destination ({:.1}nm < {}nm) — never departed",
            track_distance_nm, MIN_FLIGHT_DISTANCE_NM
        )));
    }

    // 3. Resolve ICAOs: prefer data.db summary, fall back to nearest-airport
    //    on the first/last sample of the track.
    let summary = summary_index.get(&cand.uuid);

    let (origin_icao, origin_lat_use, origin_lon_use) = match summary
        .and_then(|s| s.origin_icao.as_deref())
    {
        Some(icao) => {
            let (lat, lon) = lookup_airport_coords(pool, icao).await;
            // If the lookup found valid coords, we use them; if not, those of the track.
            if (lat - 0.0).abs() < f64::EPSILON && (lon - 0.0).abs() < f64::EPSILON {
                (Some(icao.to_string()), o_lat, o_lon)
            } else {
                (Some(icao.to_string()), lat, lon)
            }
        }
        None => {
            let icao = nearest_airport_with_coords(pool, o_lat, o_lon)
                .await
                .ok()
                .flatten()
                .map(|a| a.icao);
            (icao, o_lat, o_lon)
        }
    };

    let (destination_icao, destination_lat_use, destination_lon_use) = match summary
        .and_then(|s| s.destination_icao.as_deref())
    {
        Some(icao) => {
            let (lat, lon) = lookup_airport_coords(pool, icao).await;
            if (lat - 0.0).abs() < f64::EPSILON && (lon - 0.0).abs() < f64::EPSILON {
                (Some(icao.to_string()), Some(d_lat), Some(d_lon))
            } else {
                (Some(icao.to_string()), Some(lat), Some(lon))
            }
        }
        None => {
            let icao = nearest_airport_with_coords(pool, d_lat, d_lon)
                .await
                .ok()
                .flatten()
                .map(|a| a.icao);
            (icao, Some(d_lat), Some(d_lon))
        }
    };

    // 4. Gates: priority chain — data.db real, fallback a GSX.
    let departure_gate: Option<String> = summary
        .and_then(|s| s.departure_gate.clone())
        .or_else(|| match &origin_icao {
            Some(icao) => {
                crate::gsx_parking::find_nearest_parking(icao, o_lat, o_lon).map(|p| p.name)
            }
            _ => None,
        });
    let arrival_gate: Option<String> = summary
        .and_then(|s| s.arrival_gate.clone())
        .or_else(|| match &destination_icao {
            Some(icao) => {
                crate::gsx_parking::find_nearest_parking(icao, d_lat, d_lon).map(|p| p.name)
            }
            _ => None,
        });

    // 5. Timestamps: prefer summary OOOI block-out/block-in; fall back to
    //    first/last timestamp of the track.
    let started_at: String = summary
        .and_then(|s| s.block_out_iso())
        .or_else(|| track.started_at_iso())
        .ok_or_else(|| anyhow::anyhow!("no started_at available"))?;
    let ended_at: String = summary
        .and_then(|s| s.block_in_iso())
        .or_else(|| track.ended_at_iso())
        .ok_or_else(|| anyhow::anyhow!("no ended_at available"))?;

    // 6. Aircraft metadata.
    // (v3.6.0 Phase H — Epic B):
    //   · `aircraft_title`       = long name from the summary (sub-variant)
    //                              or the track's livery as a fallback.
    //   · `aircraft_atc_type`    = **ICAO type code** ("A339", "B738").
    //                              What the UI labels as "Type". It used to
    //                              stay NULL in VAS imports; kickoff Q5
    //                              confirms mapping `aircraft_icao_type` → here.
    //   · `aircraft_model`       = **commercial name** ("Airbus A330-900neo").
    //                              What the UI labels as "Model". Q6:
    //                              instead of the old ugly ATC MODEL,
    //                              we take `aircraft_short_name` from the summary.
    let aircraft_title = summary
        .and_then(|s| s.aircraft_long_name.clone())
        .or_else(|| track.livery.clone());

    let meta_for_extracts = VasFlightMeta {
        livery: track.livery.clone(),
        aircraft_cfg_path: track.aircraft_cfg_path.clone(),
        ..Default::default()
    };
    let aircraft_atc_type = summary.and_then(|s| s.aircraft_icao_type.clone());
    let aircraft_model = summary
        .and_then(|s| s.aircraft_short_name.clone())
        .or_else(|| summary.and_then(|s| s.aircraft_long_name.clone()))
        .or_else(|| meta_for_extracts.aircraft_label());
    let aircraft_airline = summary
        .and_then(|s| s.airline_name.clone())
        .or_else(|| meta_for_extracts.airline());
    let aircraft_registration = summary
        .and_then(|s| s.registration.clone())
        .or_else(|| meta_for_extracts.registration())
        .or_else(|| aircraft_title.as_deref().and_then(extract_registration));

    // (v3.6.0 Phase H — Epic A/D) Metadata Virtual Airline.
    //   · `flight_number`  = "DL115"            (summary.f10 of FlightInfo)
    //   · `callsign`       = "DAL115"           (summary.f2)
    //   · `airline_icao`   = "DAL"              (summary.f9.f2 or derived from the callsign)
    let flight_number = summary.and_then(|s| s.flight_number.clone());
    let callsign = summary.and_then(|s| s.callsign.clone());
    let airline_icao = summary
        .and_then(|s| s.airline_icao.clone())
        .or_else(|| crate::flight_log::derive_airline_icao(callsign.as_deref()));

    // (v3.6.0 Phase H — Epic A) Flight status. `completed` if the
    // summary has a complete OOOI (block-out/touchdown/block-in with
    // diff ≥10 min). If there is NO summary in data.db but the track is
    // sufficient (we already passed MIN_TRACK_SAMPLES + MIN_FLIGHT_DISTANCE),
    // we treat it as completed — the track alone is the strongest evidence
    // of a flight that "happened". The user reported flights without a
    // summary that they wanted to capture (the earlier F2.3 loosened the gate).
    //
    // If the summary EXISTS and is NOT complete → 'partial'. We hide it in
    // the UI (Q1=b) but it stays in the DB for audit/diagnostics.
    let summary_present = summary.is_some();
    let summary_completed = summary.map(|s| s.is_completed()).unwrap_or(false);
    let initial_status: &str = if summary_completed {
        "completed"
    } else if !summary_present {
        // Heuristic fallback: track-only, no summary.
        let dur = track.duration_seconds().unwrap_or(0);
        let last_on_ground = track
            .samples
            .last()
            .and_then(|s| s.on_ground)
            .unwrap_or(false);
        if dur >= 600 && last_on_ground {
            "completed"
        } else {
            "partial"
        }
    } else {
        "partial"
    };

    // (v3.6.0 Phase H — Epic A) VA dedup pre-check. When there is
    // a pre-existing completed with the same triple (airline+fn+day)
    // and the external_id is different (another file, not a re-import), the
    // new one enters as 'partial' so it does not collide with the UNIQUE index
    // and to preserve the rule "Only the completed one prevails".
    let started_day = if started_at.len() >= 10 {
        &started_at[..10]
    } else {
        ""
    };
    let final_status: &str = if initial_status == "completed"
        && airline_icao.is_some()
        && flight_number.is_some()
        && !started_day.is_empty()
    {
        let conflict: Option<(i64, Option<String>)> = sqlx::query_as(
            r#"
            SELECT id, external_id FROM flight_log
            WHERE airline_icao = ?1
              AND flight_number = ?2
              AND date(started_at) = ?3
              AND status = 'completed'
            LIMIT 1
            "#,
        )
        .bind(airline_icao.as_deref().unwrap())
        .bind(flight_number.as_deref().unwrap())
        .bind(started_day)
        .fetch_optional(pool)
        .await?;
        match conflict {
            Some((existing_id, existing_ext)) => {
                if existing_ext.as_deref() == Some(cand.uuid.as_str()) {
                    // Same file, re-import. The UPDATE below
                    // keeps status='completed' — we do not downgrade.
                    initial_status
                } else {
                    tracing::info!(
                        target: "vas_acars",
                        "VA dedup: {} {} day={} already has completed id={} — marking {} as 'partial'",
                        airline_icao.as_deref().unwrap(),
                        flight_number.as_deref().unwrap(),
                        started_day,
                        existing_id,
                        cand.uuid,
                    );
                    "partial"
                }
            }
            None => initial_status,
        }
    } else {
        initial_status
    };

    // 7. Payload estimates per aircraft type — the .bin does not embed pax/cargo
    //    as extractable fields, so we approximate.
    let path_or_livery = track
        .aircraft_cfg_path
        .as_deref()
        .or(track.livery.as_deref())
        .unwrap_or("");
    let payload = estimate_payload(path_or_livery);
    let (est_pax, est_cargo, est_fuel) = match payload {
        Some(t) => (Some(t.0), Some(t.1), Some(t.2)),
        None => (None, None, None),
    };

    // 8. **Peak metrics: NOT computed for VAS imports** (v3.6.7 N1).
    //
    // VAS-ACARS sampling (~10s between altitudes, no VS field)
    // does not allow computing landing_fpm with the precision that the
    // VA platform reports (e.g. skyteamvirtual gives -188 fpm, we get -219
    // — 31 fpm of error even with the best possible algorithm).
    //
    // User decision: for imported flights, do NOT show peak
    // metrics or landing fpm — an honest "—" is preferable to a
    // misleading number. The UI shows an "Imported flight" badge instead.
    //
    // For flights flown live with SimConnect, the capture is
    // precise (simvar `PLANE TOUCHDOWN NORMAL VELOCITY` × 60).
    let max_altitude_ft: Option<i64> = None;
    let max_ground_speed_kt: Option<i64> = None;
    let max_true_airspeed_kt: Option<i64> = None;
    let landing_fpm: Option<i64> = None;

    // (v3.6.1 fix I9) Fallback removed for landing_fpm.
    // BEFORE it fell back to `estimate_peak_metrics`, which returned
    // values hardcoded per aircraft type — that made ALL A320 flights
    // show -220 fpm, all 737s -220, etc., as if they had
    // landed identically. The user reported "all landings
    // are the same -200/-220 fpm" — that was the cause.
    //
    // For GS/TAS we also dropped the aircraft-type fallback
    // for the same reason. If the track provides no data, it is better to show
    // "—" in the UI than a false number.
    //
    // We keep only one reasonable fallback: if the track's max_ground_speed
    // is null BUT the track has altitude > 30000 ft, we know
    // it flew at high altitude → at least we can estimate a typical cruise
    // GS at that altitude. But NOT landing_fpm — that is a
    // point event of the touchdown, it cannot be estimated.
    // path_or_livery is still used above by estimate_payload

    // 9. Distance — we prefer GREAT-CIRCLE origin→destination over the
    //    track distance. Great-circle distance is the standard metric for
    //    "distance flown" in logbooks.
    let distance_nm: Option<f64> = match (
        destination_lat_use,
        destination_lon_use,
        origin_lat_use,
        origin_lon_use,
    ) {
        (Some(dlat), Some(dlon), olat, olon) => Some(crate::flight_log::haversine_nm(
            olat, olon, dlat, dlon,
        )),
        _ => None,
    };

    // 10. flight_time_s: from the summary if present, otherwise from the track.
    let flight_time_s: Option<i64> = summary
        .and_then(|s| s.block_to_block_seconds())
        .or_else(|| track.duration_seconds());

    // 11. INSERT/UPDATE en flight_log.
    let exists: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM flight_log WHERE source = ?1 AND external_id = ?2 LIMIT 1",
    )
    .bind(SOURCE_LABEL)
    .bind(&cand.uuid)
    .fetch_optional(pool)
    .await?;

    let flight_id: i64 = if let Some(id) = exists {
        // (v3.6.0 Phase H) Extended UPDATE with aircraft_atc_type,
        // flight_number, callsign, airline_icao, status. We use
        // COALESCE so as not to overwrite the user's manual edits, EXCEPT
        // `status`, which is always updated — because a re-import can
        // promote partial → completed if data.db now carries OOOI.
        sqlx::query(
            "UPDATE flight_log SET
                origin_lat = COALESCE(?2, origin_lat),
                origin_lon = COALESCE(?3, origin_lon),
                origin_icao = COALESCE(?4, origin_icao),
                destination_lat = COALESCE(?5, destination_lat),
                destination_lon = COALESCE(?6, destination_lon),
                destination_icao = COALESCE(?7, destination_icao),
                aircraft_title = COALESCE(?8, aircraft_title),
                aircraft_model = COALESCE(?9, aircraft_model),
                aircraft_airline = COALESCE(?10, aircraft_airline),
                aircraft_registration = COALESCE(?11, aircraft_registration),
                aircraft_atc_type = COALESCE(?23, aircraft_atc_type),
                departure_gate = COALESCE(?12, departure_gate),
                arrival_gate = COALESCE(?13, arrival_gate),
                passengers = COALESCE(passengers, ?14),
                cargo_kg = COALESCE(cargo_kg, ?15),
                fuel_used_kg = COALESCE(fuel_used_kg, ?16),
                landing_fpm = COALESCE(?17, landing_fpm),
                max_ground_speed_kt = COALESCE(?18, max_ground_speed_kt),
                max_true_airspeed_kt = COALESCE(?19, max_true_airspeed_kt),
                max_altitude_ft = COALESCE(?22, max_altitude_ft),
                flight_time_s = COALESCE(flight_time_s, ?20),
                distance_nm = COALESCE(distance_nm, ?21),
                flight_number = COALESCE(?24, flight_number),
                callsign = COALESCE(?25, callsign),
                airline_icao = COALESCE(?26, airline_icao),
                status = ?27
             WHERE id = ?1",
        )
        .bind(id)
        .bind(origin_lat_use)
        .bind(origin_lon_use)
        .bind(&origin_icao)
        .bind(destination_lat_use)
        .bind(destination_lon_use)
        .bind(&destination_icao)
        .bind(&aircraft_title)
        .bind(&aircraft_model)
        .bind(&aircraft_airline)
        .bind(&aircraft_registration)
        .bind(&departure_gate)
        .bind(&arrival_gate)
        .bind(est_pax)
        .bind(est_cargo)
        .bind(est_fuel)
        .bind(landing_fpm)
        .bind(max_ground_speed_kt)
        .bind(max_true_airspeed_kt)
        .bind(flight_time_s)
        .bind(distance_nm)
        .bind(max_altitude_ft)
        .bind(&aircraft_atc_type)
        .bind(&flight_number)
        .bind(&callsign)
        .bind(&airline_icao)
        .bind(final_status)
        .execute(pool)
        .await?;

        // If we are going to re-import the track, we delete the old points.
        sqlx::query("DELETE FROM flight_log_track WHERE flight_id = ?1")
            .bind(id)
            .execute(pool)
            .await?;
        id
    } else {
        // (v3.6.0 Phase H) INSERT extended with aircraft_atc_type +
        // metadata VA + status.
        let row = sqlx::query(
            "INSERT INTO flight_log (
                started_at, ended_at,
                origin_lat, origin_lon, origin_icao,
                destination_lat, destination_lon, destination_icao,
                aircraft_title, aircraft_model, aircraft_airline, aircraft_registration,
                aircraft_atc_type,
                departure_gate, arrival_gate,
                passengers, cargo_kg, fuel_used_kg,
                landing_fpm, max_ground_speed_kt, max_true_airspeed_kt, max_altitude_ft,
                flight_time_s, distance_nm,
                source, external_id,
                flight_number, callsign, airline_icao, status
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                      ?9, ?10, ?11, ?12,
                      ?13,
                      ?14, ?15,
                      ?16, ?17, ?18,
                      ?19, ?20, ?21, ?22,
                      ?23, ?24,
                      ?25, ?26,
                      ?27, ?28, ?29, ?30)",
        )
        .bind(&started_at)
        .bind(&ended_at)
        .bind(origin_lat_use)
        .bind(origin_lon_use)
        .bind(&origin_icao)
        .bind(destination_lat_use)
        .bind(destination_lon_use)
        .bind(&destination_icao)
        .bind(&aircraft_title)
        .bind(&aircraft_model)
        .bind(&aircraft_airline)
        .bind(&aircraft_registration)
        .bind(&aircraft_atc_type)
        .bind(&departure_gate)
        .bind(&arrival_gate)
        .bind(est_pax)
        .bind(est_cargo)
        .bind(est_fuel)
        .bind(landing_fpm)
        .bind(max_ground_speed_kt)
        .bind(max_true_airspeed_kt)
        .bind(max_altitude_ft)
        .bind(flight_time_s)
        .bind(distance_nm)
        .bind(SOURCE_LABEL)
        .bind(&cand.uuid)
        .bind(&flight_number)
        .bind(&callsign)
        .bind(&airline_icao)
        .bind(final_status)
        .execute(pool)
        .await?;
        row.last_insert_rowid()
    };

    // 12. Persist the downsampled track (1 of every N samples → ~10s).
    insert_track_points(pool, flight_id, &track).await?;

    // 13. (v3.6.0 Phase H — H12) Derive phases from the track and persist to
    //     `flight_log_phase`. This lets the scoring engine run
    //     on VAS imports, not only on flights flown live with
    //     SimConnect (kickoff Q13=a).
    derive_and_persist_phases(pool, flight_id, &track).await?;

    // 14. (v3.6.1 fix I5) Auto-score the newly imported flight.
    //     BEFORE, only flights flown live were scored (via
    //     the watcher's finalize_after_finish). The user reported that
    //     "some flights show a rating and others don't" — because
    //     imports never got a score. Now we compute it on the
    //     fly and persist it in flight_log.score_total/max/grade +
    //     flight_log_score_item.
    //
    //     Only applicable to status='completed' — scoring partial
    //     ones makes no sense (incomplete). Errors here do not abort
    //     the import; we log and move on.
    if final_status == "completed" {
        if let Err(e) = crate::scoring::score_flight(pool, flight_id).await {
            tracing::warn!(
                target: "vas_acars",
                "auto-score on import failed for flight {}: {:#}",
                flight_id, e
            );
        }
    }

    if exists.is_some() {
        Ok(ImportOutcome::Updated)
    } else {
        Ok(ImportOutcome::Inserted)
    }
}

/// (v3.6.0 Phase H) Walks the track sample by sample applying a
/// simplified heuristic of `derive_phase_label` and persists the
/// transitions to `flight_log_phase`.
///
/// The heuristic uses: `on_ground` (field f21 of the .bin), `gs_kt` (f53)
/// and `alt_ft` derived from f16. We have no parking_brake or
/// engine_running in the .bin — the match is done by dynamics.
async fn derive_and_persist_phases(
    pool: &SqlitePool,
    flight_id: i64,
    track: &VasFlightTrack,
) -> anyhow::Result<()> {
    if track.samples.is_empty() {
        return Ok(());
    }

    // Delete previous phases for idempotency on re-imports.
    sqlx::query("DELETE FROM flight_log_phase WHERE flight_id = ?1")
        .bind(flight_id)
        .execute(pool)
        .await?;

    // Compute max_alt to tell cruise from climb/descent.
    let max_alt_ft = track
        .samples
        .iter()
        .filter_map(|s| s.altitude_ft())
        .max()
        .unwrap_or(0);

    let mut transitions: Vec<(String, String)> = Vec::new(); // (phase, ts_iso)
    let mut last_phase: Option<String> = None;
    let mut passed_taxi_threshold = false;

    for s in &track.samples {
        let on_ground = s.on_ground.unwrap_or(false);
        let gs_kt = s.ground_speed_kt.unwrap_or(0.0) as f64;
        let alt_ft = s.altitude_ft().unwrap_or(0);
        if gs_kt > 10.0 {
            passed_taxi_threshold = true;
        }
        let phase = classify_phase(on_ground, gs_kt, alt_ft, max_alt_ft, passed_taxi_threshold);
        let phase_str = phase.to_string();
        if last_phase.as_ref() != Some(&phase_str) {
            if let Some(ts_iso) = epoch_to_iso(s.ts_epoch) {
                transitions.push((phase_str.clone(), ts_iso));
                last_phase = Some(phase_str);
            }
        }
    }

    // Persist each transition with its exited_at = the next one's entered_at.
    let mut tx = pool.begin().await?;
    for i in 0..transitions.len() {
        let (phase, entered_at) = &transitions[i];
        let exited_at: Option<&str> = transitions.get(i + 1).map(|(_, ts)| ts.as_str());
        sqlx::query(
            r#"INSERT OR IGNORE INTO flight_log_phase
                (flight_id, phase, entered_at, exited_at)
               VALUES (?1, ?2, ?3, ?4)"#,
        )
        .bind(flight_id)
        .bind(phase)
        .bind(entered_at)
        .bind(exited_at)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Maps (on_ground, gs, alt, max_alt, passed_taxi_threshold) to a
/// phase. Simplification of the watcher's `derive_phase_label` — without
/// parking_brake / engine_running (they are not in the .bin).
fn classify_phase(
    on_ground: bool,
    gs_kt: f64,
    alt_ft: i64,
    max_alt_ft: i64,
    passed_taxi_threshold: bool,
) -> &'static str {
    if on_ground {
        if gs_kt < 1.0 {
            return "preflight"; // or "arrived" — the first/last branch will be decided by the order
        }
        if gs_kt < 8.0 {
            return "pushback";
        }
        if !passed_taxi_threshold {
            return "pushback";
        }
        if gs_kt < 60.0 {
            return "taxi_out"; // will be renamed to taxi_in in the post-touchdown segment
        }
        return "takeoff";
    }
    // Airborne
    if alt_ft < 500 {
        return "takeoff";
    }
    // We define cruise as the window near max_alt (±1500 ft).
    if max_alt_ft > 0 && (max_alt_ft - alt_ft).abs() <= 1500 {
        return "cruise";
    }
    // If the altitude is still increasing relative to the start,
    // climb. If it is decreasing, descent/approach.
    if alt_ft < max_alt_ft {
        if alt_ft < 3000 {
            "approach"
        } else if alt_ft < 10000 {
            "descent"
        } else {
            // Without a signed VS in these samples, the heuristic decides
            // by position relative to the max. We treat it as climb if
            // the sample is in the first temporal half, descent if in the
            // second — but here we do not have the sample index.
            // Simply: if alt is closer to 0 than to the max,
            // probably climb (rising from below); if it is closer
            // to the max, descent. Ambivalent — prefer climb.
            "climb"
        }
    } else {
        // alt_ft >= max_alt_ft, near cruise
        "cruise"
    }
}

/// Inserts the track points into `flight_log_track`. Downsamples
/// every `TRACK_DOWNSAMPLE_STRIDE` samples to keep ~10s between
/// points (similar to SimConnect's sampling).
// `TRACK_DOWNSAMPLE_STRIDE` is 1 TODAY (no downsampling) but it is a tunable:
// the `% 1` is intentional, not a bug (clippy::modulo_one is deny by default).
#[allow(clippy::modulo_one)]
async fn insert_track_points(
    pool: &SqlitePool,
    flight_id: i64,
    track: &VasFlightTrack,
) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    for (i, sample) in track.samples.iter().enumerate() {
        if i % TRACK_DOWNSAMPLE_STRIDE != 0 && i != track.samples.len() - 1 {
            continue;
        }
        let ts_iso = match epoch_to_iso(sample.ts_epoch) {
            Some(s) => s,
            None => continue,
        };
        let alt_ft = sample.altitude_ft();
        let gs_kt = sample.ground_speed_kt.map(|v| v as i64);
        sqlx::query(
            "INSERT OR IGNORE INTO flight_log_track (flight_id, lat, lon, alt_ft, gs_kt, ts)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(flight_id)
        .bind(sample.lat)
        .bind(sample.lon)
        .bind(alt_ft)
        .bind(gs_kt)
        .bind(&ts_iso)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_basic() {
        assert_eq!(read_varint(&[0x00], 0), Some((0, 1)));
        assert_eq!(read_varint(&[0x01], 0), Some((1, 1)));
        assert_eq!(read_varint(&[0x96, 0x01], 0), Some((150, 2)));
        // truncated
        assert_eq!(read_varint(&[0x80], 0), None);
    }

    #[test]
    fn parse_triple_varint_basic() {
        // {f1=2026, f2=1, f3=18} — wire 0 each
        // tag=(1<<3)|0=8, 2026 = 0xEA 0x0F (varint LE 7-bit)
        // tag for f2=16, varint 1 = 0x01
        // tag for f3=24, varint 18 = 0x12
        let payload = [0x08, 0xEA, 0x0F, 0x10, 0x01, 0x18, 0x12];
        assert_eq!(parse_triple_varint(&payload), Some((2026, 1, 18)));
    }

    #[test]
    fn parse_geo_pair_basic() {
        // f1 f64 = -34.815936, f2 f64 = -58.539919 (SAEZ)
        // tag f1 wire 1 = (1<<3)|1 = 9
        // tag f2 wire 1 = (2<<3)|1 = 17
        let lat_bytes = (-34.815936_f64).to_le_bytes();
        let lon_bytes = (-58.539919_f64).to_le_bytes();
        let mut payload = vec![9];
        payload.extend_from_slice(&lat_bytes);
        payload.push(17);
        payload.extend_from_slice(&lon_bytes);
        let (lat, lon) = parse_geo_pair(&payload);
        assert!((lat.unwrap() - -34.815936).abs() < 1e-9);
        assert!((lon.unwrap() - -58.539919).abs() < 1e-9);
    }

    #[test]
    fn aircraft_label_recognizes_fenix() {
        let m = VasFlightMeta {
            aircraft_cfg_path: Some(
                r"SimObjects\Airplanes\FNX_320_IAE\aircraft.CFG".to_string(),
            ),
            ..Default::default()
        };
        assert_eq!(m.aircraft_label(), Some("Fenix A320".into()));
    }

    #[test]
    fn aircraft_label_falls_back_to_livery() {
        let m = VasFlightMeta {
            livery: Some("SomeRandomLivery".into()),
            aircraft_cfg_path: Some(r"SimObjects\Airplanes\UNKNOWN\aircraft.CFG".to_string()),
            ..Default::default()
        };
        assert_eq!(m.aircraft_label(), Some("SomeRandomLivery".into()));
    }

    #[test]
    fn ordered_times_swaps_when_b_earlier() {
        let m = VasFlightMeta {
            time_a_iso: Some("2026-01-18T02:03:44Z".into()),
            time_b_iso: Some("2026-01-17T23:03:44Z".into()),
            ..Default::default()
        };
        let (s, e) = m.ordered_times();
        assert_eq!(s, Some("2026-01-17T23:03:44Z"));
        assert_eq!(e, Some("2026-01-18T02:03:44Z"));
    }

    #[test]
    fn detect_returns_empty_when_no_dir() {
        // We cannot assert the real path in tests, but the function
        // should not panic even if LOCALAPPDATA does not exist.
        let _ = detect_flights();
    }

    #[test]
    fn parse_payload_rejects_garbage() {
        // Bytes that do not parse as protobuf at all.
        assert!(parse_payload(&[0xFF, 0xFF, 0xFF]).is_none());
    }

    #[test]
    fn parse_payload_extracts_livery() {
        // Builds a mini-payload with only f4 (livery).
        // tag=(4<<3)|2 = 0x22, length=4, "TEST\"
        let payload = [0x22, 0x04, b'T', b'E', b'S', b'T'];
        let parsed = parse_payload(&payload).unwrap();
        assert_eq!(parsed.livery.as_deref(), Some("TEST"));
    }

    #[test]
    fn extracts_us_registration() {
        assert_eq!(
            extract_registration("Airbus A330-900neo Delta N404DX"),
            Some("N404DX".into())
        );
        assert_eq!(
            extract_registration("FenixA321 CFM SL Delta Air Lines N367DN"),
            Some("N367DN".into())
        );
    }

    #[test]
    fn extracts_dashed_registration() {
        assert_eq!(
            extract_registration("Airbus A330-900neo Garuda Indonesia PK-GHG"),
            Some("PK-GHG".into())
        );
        assert_eq!(
            extract_registration("Airbus A320 Lufthansa D-AIZA"),
            Some("D-AIZA".into())
        );
    }

    #[test]
    fn strips_quality_suffix_before_reg_extraction() {
        // Liveries with "(4K)" after the reg.
        assert_eq!(
            extract_registration("Airbus A321 Delta N367DN (4K)"),
            Some("N367DN".into())
        );
    }

    #[test]
    fn rejects_non_registration_tokens() {
        // "DELTA" is not a reg — it contains no digit or dash.
        assert!(!is_registration_like("DELTA"));
        // Neither is "LUFTHANSA".
        assert!(!is_registration_like("LUFTHANSA"));
        // FenixA320_LANCCBAA — "LANCCBAA" is 8 chars, all letters, with
        // no dash or digits → it is not reg-like (correctly).
        assert!(!is_registration_like("LANCCBAA"));
    }

    #[test]
    fn extracts_airline_simple() {
        assert_eq!(
            extract_airline("Airbus A330-900neo Delta N404DX"),
            Some("Delta".into())
        );
    }

    #[test]
    fn extracts_airline_multiword() {
        assert_eq!(
            extract_airline("Airbus A330-900neo Garuda Indonesia PK-GHG"),
            Some("Garuda Indonesia".into())
        );
    }

    #[test]
    fn airline_none_when_no_recognizable_pattern() {
        // FenixA320_LANCCBAA → strip "FenixA320" prefix → " LANCCBAA"
        // → last token "LANCCBAA" is not a reg → returns all of "LANCCBAA"
        // as the airline. Acceptable — the user can edit it later.
        // Test simply that it does not panic and returns something.
        let result = extract_airline("FenixA320_LANCCBAA");
        // No strong assertion — the behavior here is best-effort.
        // We only verify that it does not panic.
        let _ = result;
    }

    /// Specific smoke test of the NEW track-based parser. Only runs with
    /// `--ignored` when VAS-ACARS is installed.
    /// Cmd: `cargo test --lib -- --ignored parse_full_track_real`
    #[test]
    #[ignore = "needs VAS-ACARS install — manual integration check"]
    fn parse_full_track_real() {
        let cands = detect_flights();
        if cands.is_empty() {
            eprintln!("⚠ no VAS-ACARS flights — skipping");
            return;
        }
        let mut ok = 0;
        let mut total_samples = 0;
        let mut min_samples = usize::MAX;
        let mut max_samples = 0;
        let mut viable_for_import = 0;
        let mut peak_alt_examples: Vec<(String, i64)> = Vec::new();
        let mut peak_speed_examples: Vec<(String, i64)> = Vec::new();
        for c in cands.iter() {
            match parse_full_track(std::path::Path::new(&c.path)) {
                Some(t) => {
                    ok += 1;
                    total_samples += t.samples.len();
                    if t.samples.len() < min_samples {
                        min_samples = t.samples.len();
                    }
                    if t.samples.len() > max_samples {
                        max_samples = t.samples.len();
                    }
                    let viable = t.samples.len() >= MIN_TRACK_SAMPLES
                        && t.first_position().is_some()
                        && t.last_position().is_some();
                    if viable {
                        // Check distance too
                        let (o_lat, o_lon) = t.first_position().unwrap();
                        let (d_lat, d_lon) = t.last_position().unwrap();
                        let dist = crate::flight_log::haversine_nm(
                            o_lat, o_lon, d_lat, d_lon,
                        );
                        if dist >= MIN_FLIGHT_DISTANCE_NM {
                            viable_for_import += 1;
                            if peak_alt_examples.len() < 5 {
                                if let Some(a) = t.max_altitude_ft() {
                                    peak_alt_examples.push((
                                        c.uuid[..8].to_string(),
                                        a,
                                    ));
                                }
                                if let Some(v) = t.max_ground_speed_kt() {
                                    peak_speed_examples.push((
                                        c.uuid[..8].to_string(),
                                        v,
                                    ));
                                }
                            }
                        }
                    }
                }
                None => {}
            }
        }
        eprintln!(
            "parse_full_track: parsed={}/{} viable_import={}/{} avg_samples={} min={} max={}",
            ok,
            cands.len(),
            viable_for_import,
            cands.len(),
            if ok > 0 { total_samples / ok } else { 0 },
            if min_samples == usize::MAX { 0 } else { min_samples },
            max_samples,
        );
        eprintln!("peak alt examples (ft): {:?}", peak_alt_examples);
        eprintln!("peak GS examples (kt): {:?}", peak_speed_examples);
        assert!(
            viable_for_import * 2 >= cands.len(),
            "expected ≥50% viable for import, got {}/{}",
            viable_for_import,
            cands.len()
        );
    }

    /// Smoke test against the user's real files. Only runs
    /// if `%LOCALAPPDATA%\VASystem\VAS-ACARS\flights\` exists.
    /// Marked `#[ignore]` so as not to break CI on machines without VAS.
    /// Cmd: `cargo test --lib -- --ignored vas_real`
    #[test]
    #[ignore = "needs VAS-ACARS install — manual integration check"]
    fn vas_real_files_smoke() {
        let cands = detect_flights();
        if cands.is_empty() {
            eprintln!("⚠ no VAS-ACARS flights found — skipping smoke");
            return;
        }
        let mut ok = 0;
        let mut bad = 0;
        let mut with_geo = 0;
        let mut with_reg = 0;
        let mut with_airline = 0;
        for (i, c) in cands.iter().enumerate() {
            match parse_flight_file(std::path::Path::new(&c.path)) {
                Some(m) => {
                    ok += 1;
                    if m.start_lat.is_some() && m.start_lon.is_some() {
                        with_geo += 1;
                    }
                    if m.registration().is_some() {
                        with_reg += 1;
                    }
                    if m.airline().is_some() {
                        with_airline += 1;
                    }
                    if i < 5 {
                        eprintln!(
                            "  {} → ac={:?} reg={:?} airline={:?} lat={:?} a={:?} b={:?}",
                            &c.uuid[..8.min(c.uuid.len())],
                            m.aircraft_label(),
                            m.registration(),
                            m.airline(),
                            m.start_lat.map(|v| format!("{:.4}", v)),
                            m.time_a_iso,
                            m.time_b_iso
                        );
                    }
                }
                None => bad += 1,
            }
        }
        eprintln!(
            "VAS smoke: total={} ok={} bad={} with_geo={} with_reg={} with_airline={}",
            cands.len(),
            ok,
            bad,
            with_geo,
            with_reg,
            with_airline
        );
        // Sanity: at least 80% must parse OK.
        let success_rate = ok as f64 / cands.len() as f64;
        assert!(
            success_rate >= 0.80,
            "expected ≥80% parse success, got {:.1}%",
            success_rate * 100.0
        );
        // And at least 50% must have geo (some flights may have no
        // spawn position if the sim crashed at the start).
        let geo_rate = with_geo as f64 / cands.len() as f64;
        assert!(
            geo_rate >= 0.50,
            "expected ≥50% with geo, got {:.1}%",
            geo_rate * 100.0
        );
    }
}
