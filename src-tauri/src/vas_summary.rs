//! Parser of `%LOCALAPPDATA%\VASystem\VAS-ACARS\data.db`, the
//! master index of VAS-ACARS with full metadata per flight.
//!
//! `data.db` is a **bbolt** database (magic `0xED0CDAED`, Go embedded
//! DB format). Inside the pages, each flight is stored as a
//! **Protocol Buffers** message with this structure, observed by
//! reverse engineering over the user's 138 records:
//!
//! ```text
//! Flight {
//!   f2: string         // UUID
//!   f3: varint         // internal id
//!   f4: varint         // internal id
//!   f5: User           // { f2: name, f5: userId }
//!   f6: FlightInfo {
//!     f2: string       // callsign (e.g. "DAL115")
//!     f6: Airport      // ORIGIN
//!     f7: Airport      // DESTINATION
//!     f9: Airline      // { f2: icao, f3: iata, f4: name }
//!     f10: string      // flight number (e.g. "DL115")
//!     f12: string      // short number (e.g. "115")
//!   }
//!   f7: Aircraft {
//!     f1: string       // registration
//!     f3: AircraftType {
//!       f2: string     // long name (e.g. "Airbus A330-941")
//!       f3: AircraftModel {
//!         f1: string   // ICAO type (e.g. "A339")
//!         f2: string   // short name (e.g. "Airbus A330-900neo")
//!       }
//!     }
//!   }
//!   f21: Gates {
//!     f1: string       // departure_gate (e.g. "T4-2A")
//!     f2: string       // arrival_gate (e.g. "11A")
//!   }
//! }
//!
//! Airport {
//!   f2: string         // ICAO (e.g. "KJFK")
//!   f3: string         // IATA (e.g. "JFK")
//!   f4: string         // full name
//!   f6: bytes[10]      // <f1 fixed32 lat><f2 fixed32 lon> in degrees
//!   f7: string         // timezone (e.g. "America/New_York")
//! }
//! ```
//!
//! Strategy: we do NOT parse bbolt formally (B+tree with pages);
//! we scan the file looking for UUIDs (regex), and for each UUID
//! we decode the protobuf message that starts 2 bytes earlier (the
//! tag of field 2 + length byte 0x24 = 36 UUID chars). This is
//! robust because each record fits in a 4KB page and starts
//! with `0x12 0x24` (field 2 wire 2 + length 36).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Structured summary of a flight from `data.db`: everything is optional
/// because not all records have all the fields (aborted flights,
/// with no gate assigned, etc.).
#[derive(Debug, Clone, Default)]
pub struct VasFlightSummary {
    pub uuid: String,
    pub callsign: Option<String>,
    pub origin_icao: Option<String>,
    pub origin_iata: Option<String>,
    pub origin_name: Option<String>,
    pub destination_icao: Option<String>,
    pub destination_iata: Option<String>,
    pub destination_name: Option<String>,
    pub airline_icao: Option<String>,
    pub airline_iata: Option<String>,
    pub airline_name: Option<String>,
    pub flight_number: Option<String>,
    pub registration: Option<String>,
    /// ICAO type code (ej. "A339", "B738", "A359")
    pub aircraft_icao_type: Option<String>,
    /// Long name (e.g. "Airbus A330-941" — with sub-variant)
    pub aircraft_long_name: Option<String>,
    /// Nombre corto (ej. "Airbus A330-900neo")
    pub aircraft_short_name: Option<String>,
    pub departure_gate: Option<String>,
    pub arrival_gate: Option<String>,
    /// **block-out** timestamp (push back from origin gate). UNIX
    /// epoch seconds. None if the flight never left the gate.
    pub block_out_epoch: Option<i64>,
    /// **touchdown** timestamp (wheels-down at destination). None if
    /// it never landed.
    pub touchdown_epoch: Option<i64>,
    /// **block-in** timestamp (parked at destination gate). None if
    /// it never reached the destination gate.
    pub block_in_epoch: Option<i64>,
}

impl VasFlightSummary {
    /// True if the flight is complete: it has the 3 OOOI timestamps
    /// (block-out, touchdown, block-in) and the difference block-in -
    /// block-out is ≥ 600s (10 min). This rules out:
    /// - Flights cancelled at the gate (no block-out)
    /// - Flights aborted mid-flight (no touchdown or block-in)
    /// - Short "test flights" by the user (< 10 min total)
    pub fn is_completed(&self) -> bool {
        let (Some(b_out), Some(td), Some(b_in)) = (
            self.block_out_epoch,
            self.touchdown_epoch,
            self.block_in_epoch,
        ) else {
            return false;
        };
        b_out > 0 && td > b_out && b_in >= td && (b_in - b_out) >= 600
    }

    /// Returns the block-to-block time in seconds if complete.
    pub fn block_to_block_seconds(&self) -> Option<i64> {
        match (self.block_out_epoch, self.block_in_epoch) {
            (Some(a), Some(b)) if b > a => Some(b - a),
            _ => None,
        }
    }

    /// Convierte UNIX epoch a string ISO 8601 UTC ("2026-05-26T16:35:41Z").
    pub fn block_out_iso(&self) -> Option<String> {
        self.block_out_epoch.and_then(epoch_to_iso)
    }
    pub fn block_in_iso(&self) -> Option<String> {
        self.block_in_epoch.and_then(epoch_to_iso)
    }
}

fn epoch_to_iso(secs: i64) -> Option<String> {
    chrono::DateTime::from_timestamp(secs, 0).map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// Path to VAS-ACARS's `data.db`.
pub fn data_db_path() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(
        Path::new(&local)
            .join("VASystem")
            .join("VAS-ACARS")
            .join("data.db"),
    )
}

/// Loads the full flight index from `data.db`. Returns
/// `HashMap<uuid, VasFlightSummary>`. If the file does not exist or
/// is corrupt, returns an empty map (it is not an error: the
/// user simply does not have VAS-ACARS).
///
/// Performance: typical file = 524KB, in-memory parse <100ms.
pub fn load_index() -> HashMap<String, VasFlightSummary> {
    let Some(path) = data_db_path() else {
        return HashMap::new();
    };
    let Ok(bytes) = std::fs::read(&path) else {
        tracing::debug!(target: "vas_summary", "data.db not readable at {}", path.display());
        return HashMap::new();
    };
    if bytes.len() < 32 {
        return HashMap::new();
    }

    // Sanity: confirm the bbolt magic 0xED0CDAED at offset 16. If it
    // does not match, we don't abort, just log a warn (future versions
    // might change the format).
    let magic = u32::from_le_bytes(bytes[16..20].try_into().unwrap_or([0; 4]));
    if magic != 0xED0CDAED {
        tracing::warn!(
            target: "vas_summary",
            "data.db magic mismatch: got 0x{:08X}, expected 0xED0CDAED — format changed?",
            magic
        );
    }

    let mut index = HashMap::new();
    let mut pos = 0;
    // Each record starts with `0x12 0x24` (tag for field 2 wire 2 +
    // length 36 of the UUID). We scan for those markers.
    while pos + 38 < bytes.len() {
        if bytes[pos] == 0x12 && bytes[pos + 1] == 0x24 {
            // Checks that the next 36 bytes look like a UUID
            // (format `[0-9a-f]{8}-[0-9a-f]{4}-7fdd-[0-9a-f]{4}-[0-9a-f]{12}`).
            let uuid_bytes = &bytes[pos + 2..pos + 38];
            if looks_like_uuid(uuid_bytes) {
                // Takes a 2KB window from the marker and parses it.
                // Each flight record is ~700-1500 bytes on disk;
                // 2KB covers it with margin.
                let end = (pos + 2048).min(bytes.len());
                let window = &bytes[pos..end];
                if let Some(summary) = parse_flight_message(window) {
                    index.insert(summary.uuid.clone(), summary);
                }
                pos += 38; // skip this record and continue
                continue;
            }
        }
        pos += 1;
    }

    tracing::info!(
        target: "vas_summary",
        "loaded {} flight summaries from data.db ({}KB)",
        index.len(),
        bytes.len() / 1024
    );
    index
}

/// True if the 36 bytes look like a VAS UUID (hex segments + dashes).
fn looks_like_uuid(b: &[u8]) -> bool {
    if b.len() != 36 {
        return false;
    }
    // Positions of dashes: 8, 13, 18, 23
    if b[8] != b'-' || b[13] != b'-' || b[18] != b'-' || b[23] != b'-' {
        return false;
    }
    // The rest must be hex
    for (i, &c) in b.iter().enumerate() {
        if i == 8 || i == 13 || i == 18 || i == 23 {
            continue;
        }
        let is_hex = c.is_ascii_digit() || (b'a'..=b'f').contains(&c);
        if !is_hex {
            return false;
        }
    }
    true
}

// =============================================================================
// Minimal protobuf decoder (similar to vas_acars.rs but adapted)
// =============================================================================

fn read_varint(d: &[u8], p: usize) -> Option<(u64, usize)> {
    let mut val: u64 = 0;
    let mut shift: u32 = 0;
    let mut pos = p;
    while pos < d.len() {
        let b = d[pos];
        pos += 1;
        val |= ((b & 0x7F) as u64) << shift;
        if b & 0x80 == 0 {
            return Some((val, pos));
        }
        shift += 7;
        if shift > 63 {
            return None;
        }
    }
    None
}

/// Parses the top-level flight message. The window contains tag(0x12) +
/// len(0x24) + uuid + rest. Returns None if the message cannot be
/// decoded (cut off by a bbolt page boundary, etc.).
fn parse_flight_message(window: &[u8]) -> Option<VasFlightSummary> {
    let mut s = VasFlightSummary::default();
    let mut pos = 0;
    let mut fields_extracted = 0u32;

    while pos < window.len() {
        let (key, np) = read_varint(window, pos)?;
        pos = np;
        let field = (key >> 3) as u32;
        let wire = (key & 0x7) as u8;

        match wire {
            0 => {
                let (_, np) = read_varint(window, pos)?;
                pos = np;
            }
            1 => {
                if pos + 8 > window.len() {
                    break;
                }
                pos += 8;
            }
            2 => {
                let (ln, np) = read_varint(window, pos)?;
                pos = np;
                let ln = ln as usize;
                if pos + ln > window.len() {
                    // Truncated message: we return whatever we have so far.
                    break;
                }
                let chunk = &window[pos..pos + ln];
                pos += ln;
                fields_extracted += 1;

                // (v3.5.0 F2) VAS-ACARS uses duplicate field numbers
                // in the same record: f4/f5/f6 appear
                // FIRST as FlightInfo/User/Aircraft (large msgs
                // >40 bytes) and AFTERWARDS as OOOI timestamps (small
                // msgs of 11-12 bytes, `{f1: seconds, f2: nanos}`).
                // We disambiguate by size: ≤16 bytes → timestamp,
                // otherwise → the field's known semantic structure.
                let is_small = chunk.len() <= 16;
                match field {
                    2 => {
                        if let Ok(s_str) = std::str::from_utf8(chunk) {
                            s.uuid = s_str.to_string();
                        }
                    }
                    4 if is_small => {
                        // Block-out timestamp (push back from origin gate).
                        // We only overwrite it if we parse a reasonable
                        // epoch; aborted flights do NOT have this field.
                        if let Some(ts) = parse_timestamp_seconds(chunk) {
                            s.block_out_epoch = Some(ts);
                        }
                    }
                    5 if is_small => {
                        // Touchdown timestamp.
                        if let Some(ts) = parse_timestamp_seconds(chunk) {
                            s.touchdown_epoch = Some(ts);
                        }
                    }
                    6 if is_small => {
                        // Block-in timestamp (parked at dest gate).
                        if let Some(ts) = parse_timestamp_seconds(chunk) {
                            s.block_in_epoch = Some(ts);
                        }
                    }
                    6 => parse_flight_info(chunk, &mut s),
                    7 => parse_aircraft(chunk, &mut s),
                    21 => parse_gates(chunk, &mut s),
                    _ => {}
                }
            }
            5 => {
                if pos + 4 > window.len() {
                    break;
                }
                pos += 4;
            }
            _ => break,
        }
    }

    if fields_extracted > 0 && !s.uuid.is_empty() {
        Some(s)
    } else {
        None
    }
}

/// Decodes the `f6: FlightInfo` sub-message and fills the fields
/// `callsign`, `origin_*`, `destination_*`, `airline_*`, `flight_number`.
fn parse_flight_info(payload: &[u8], out: &mut VasFlightSummary) {
    let mut pos = 0;
    while pos < payload.len() {
        let Some((key, np)) = read_varint(payload, pos) else {
            return;
        };
        pos = np;
        let field = (key >> 3) as u32;
        let wire = (key & 0x7) as u8;
        match wire {
            0 => {
                let Some((_, np)) = read_varint(payload, pos) else {
                    return;
                };
                pos = np;
            }
            1 => pos += 8,
            2 => {
                let Some((ln, np)) = read_varint(payload, pos) else {
                    return;
                };
                pos = np;
                let ln = ln as usize;
                if pos + ln > payload.len() {
                    return;
                }
                let chunk = &payload[pos..pos + ln];
                pos += ln;
                match field {
                    2 => out.callsign = utf8(chunk),
                    6 => parse_airport(chunk, out, true), // origin
                    7 => parse_airport(chunk, out, false), // destination
                    9 => parse_airline(chunk, out),
                    10 => out.flight_number = utf8(chunk),
                    _ => {}
                }
            }
            5 => pos += 4,
            _ => return,
        }
    }
}

/// Decodes an Airport sub-message. `is_origin` indicates whether the
/// fields go to `origin_*` or `destination_*`.
fn parse_airport(payload: &[u8], out: &mut VasFlightSummary, is_origin: bool) {
    let mut pos = 0;
    while pos < payload.len() {
        let Some((key, np)) = read_varint(payload, pos) else {
            return;
        };
        pos = np;
        let field = (key >> 3) as u32;
        let wire = (key & 0x7) as u8;
        match wire {
            0 => {
                let Some((_, np)) = read_varint(payload, pos) else {
                    return;
                };
                pos = np;
            }
            1 => pos += 8,
            2 => {
                let Some((ln, np)) = read_varint(payload, pos) else {
                    return;
                };
                pos = np;
                let ln = ln as usize;
                if pos + ln > payload.len() {
                    return;
                }
                let chunk = &payload[pos..pos + ln];
                pos += ln;
                let s = utf8(chunk);
                match field {
                    2 => {
                        if is_origin {
                            out.origin_icao = s;
                        } else {
                            out.destination_icao = s;
                        }
                    }
                    3 => {
                        if is_origin {
                            out.origin_iata = s;
                        } else {
                            out.destination_iata = s;
                        }
                    }
                    4 => {
                        if is_origin {
                            out.origin_name = s;
                        } else {
                            out.destination_name = s;
                        }
                    }
                    _ => {}
                }
            }
            5 => pos += 4,
            _ => return,
        }
    }
}

/// Decodifica el sub-message Airline.
fn parse_airline(payload: &[u8], out: &mut VasFlightSummary) {
    let mut pos = 0;
    while pos < payload.len() {
        let Some((key, np)) = read_varint(payload, pos) else {
            return;
        };
        pos = np;
        let field = (key >> 3) as u32;
        let wire = (key & 0x7) as u8;
        match wire {
            0 => {
                let Some((_, np)) = read_varint(payload, pos) else {
                    return;
                };
                pos = np;
            }
            1 => pos += 8,
            2 => {
                let Some((ln, np)) = read_varint(payload, pos) else {
                    return;
                };
                pos = np;
                let ln = ln as usize;
                if pos + ln > payload.len() {
                    return;
                }
                let chunk = &payload[pos..pos + ln];
                pos += ln;
                match field {
                    2 => out.airline_icao = utf8(chunk),
                    3 => out.airline_iata = utf8(chunk),
                    4 => out.airline_name = utf8(chunk),
                    _ => {}
                }
            }
            5 => pos += 4,
            _ => return,
        }
    }
}

/// Decodifica el sub-message Aircraft → registration + aircraft type.
fn parse_aircraft(payload: &[u8], out: &mut VasFlightSummary) {
    let mut pos = 0;
    while pos < payload.len() {
        let Some((key, np)) = read_varint(payload, pos) else {
            return;
        };
        pos = np;
        let field = (key >> 3) as u32;
        let wire = (key & 0x7) as u8;
        match wire {
            0 => {
                let Some((_, np)) = read_varint(payload, pos) else {
                    return;
                };
                pos = np;
            }
            1 => pos += 8,
            2 => {
                let Some((ln, np)) = read_varint(payload, pos) else {
                    return;
                };
                pos = np;
                let ln = ln as usize;
                if pos + ln > payload.len() {
                    return;
                }
                let chunk = &payload[pos..pos + ln];
                pos += ln;
                match field {
                    1 => {
                        // Registration — we prefer f1 over f2 (they are usually the same).
                        if out.registration.is_none() {
                            out.registration = utf8(chunk);
                        }
                    }
                    3 => parse_aircraft_type(chunk, out),
                    _ => {}
                }
            }
            5 => pos += 4,
            _ => return,
        }
    }
}

/// Sub-message AircraftType { f2: long_name, f3: AircraftModel }.
fn parse_aircraft_type(payload: &[u8], out: &mut VasFlightSummary) {
    let mut pos = 0;
    while pos < payload.len() {
        let Some((key, np)) = read_varint(payload, pos) else {
            return;
        };
        pos = np;
        let field = (key >> 3) as u32;
        let wire = (key & 0x7) as u8;
        match wire {
            0 => {
                let Some((_, np)) = read_varint(payload, pos) else {
                    return;
                };
                pos = np;
            }
            1 => pos += 8,
            2 => {
                let Some((ln, np)) = read_varint(payload, pos) else {
                    return;
                };
                pos = np;
                let ln = ln as usize;
                if pos + ln > payload.len() {
                    return;
                }
                let chunk = &payload[pos..pos + ln];
                pos += ln;
                match field {
                    2 => out.aircraft_long_name = utf8(chunk),
                    3 => {
                        // AircraftModel { f1: icao_type, f2: short_name }
                        parse_aircraft_model(chunk, out);
                    }
                    _ => {}
                }
            }
            5 => pos += 4,
            _ => return,
        }
    }
}

fn parse_aircraft_model(payload: &[u8], out: &mut VasFlightSummary) {
    let mut pos = 0;
    while pos < payload.len() {
        let Some((key, np)) = read_varint(payload, pos) else {
            return;
        };
        pos = np;
        let field = (key >> 3) as u32;
        let wire = (key & 0x7) as u8;
        match wire {
            0 => {
                let Some((_, np)) = read_varint(payload, pos) else {
                    return;
                };
                pos = np;
            }
            1 => pos += 8,
            2 => {
                let Some((ln, np)) = read_varint(payload, pos) else {
                    return;
                };
                pos = np;
                let ln = ln as usize;
                if pos + ln > payload.len() {
                    return;
                }
                let chunk = &payload[pos..pos + ln];
                pos += ln;
                match field {
                    1 => out.aircraft_icao_type = utf8(chunk),
                    2 => out.aircraft_short_name = utf8(chunk),
                    _ => {}
                }
            }
            5 => pos += 4,
            _ => return,
        }
    }
}

/// Sub-message Gates { f1: departure_gate, f2: arrival_gate }.
fn parse_gates(payload: &[u8], out: &mut VasFlightSummary) {
    let mut pos = 0;
    while pos < payload.len() {
        let Some((key, np)) = read_varint(payload, pos) else {
            return;
        };
        pos = np;
        let field = (key >> 3) as u32;
        let wire = (key & 0x7) as u8;
        match wire {
            0 => {
                let Some((_, np)) = read_varint(payload, pos) else {
                    return;
                };
                pos = np;
            }
            1 => pos += 8,
            2 => {
                let Some((ln, np)) = read_varint(payload, pos) else {
                    return;
                };
                pos = np;
                let ln = ln as usize;
                if pos + ln > payload.len() {
                    return;
                }
                let chunk = &payload[pos..pos + ln];
                pos += ln;
                match field {
                    1 => out.departure_gate = utf8(chunk),
                    2 => out.arrival_gate = utf8(chunk),
                    _ => {}
                }
            }
            5 => pos += 4,
            _ => return,
        }
    }
}

/// Converts bytes to String if they are valid UTF-8; None if not.
fn utf8(b: &[u8]) -> Option<String> {
    std::str::from_utf8(b).ok().map(|s| s.to_string())
}

/// Decodes a protobuf Timestamp `{f1: seconds, f2: nanos}` and
/// returns the **epoch seconds** if they are in a reasonable range
/// (1e9 = year 2001, 4e9 ≈ year 2096). None if the structure does not
/// match; this works as a filter to discard messages that
/// are NOT timestamps (User msg with `f2: string "Daniel Espinal"`
/// which would pass the `wire 0 varint` test but with a small value).
fn parse_timestamp_seconds(payload: &[u8]) -> Option<i64> {
    let mut pos = 0;
    let mut seconds: Option<i64> = None;
    while pos < payload.len() {
        let (key, np) = read_varint(payload, pos)?;
        pos = np;
        let field = (key >> 3) as u32;
        let wire = (key & 0x7) as u8;
        match wire {
            0 => {
                let (v, np) = read_varint(payload, pos)?;
                pos = np;
                if field == 1 {
                    // Sanity: epoch between year 2001 (1e9) and year 2096 (4e9).
                    if (1_000_000_000..4_000_000_000).contains(&v) {
                        seconds = Some(v as i64);
                    } else {
                        // Value out of range: it is not a timestamp.
                        return None;
                    }
                }
            }
            1 => {
                if pos + 8 > payload.len() {
                    return seconds;
                }
                pos += 8;
            }
            2 => {
                // If there is a length-delimited field it is a string/sub-msg,
                // so the message is NOT a pure Timestamp. Abort.
                return None;
            }
            5 => {
                if pos + 4 > payload.len() {
                    return seconds;
                }
                pos += 4;
            }
            _ => return None,
        }
    }
    seconds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_valid_uuid() {
        assert!(looks_like_uuid(
            b"019bf7ad-e887-7fdd-99d1-9517870d9b74"
        ));
        assert!(!looks_like_uuid(b"019bf7ad-e887-7fdd-99d1-9517870d9b7"));
        // wrong dashes
        assert!(!looks_like_uuid(
            b"019bf7adee887x7fddx99d1x9517870d9b74"
        ));
    }

    #[test]
    fn parses_minimal_flight_message() {
        // Builds a protobuf message with UUID (f2) + flight_info (f6).
        //
        // NOTE: the f6 payload must exceed 16 bytes. VAS-ACARS
        // reuses the top-level f4/f5/f6 fields, first as
        // structures (FlightInfo/User/Aircraft, always >40 bytes in
        // real records) and then as OOOI timestamps (11-12 bytes),
        // and `parse_flight_message` disambiguates by size (≤16 →
        // timestamp). A synthetic 8-byte FlightInfo fell into the
        // timestamp branch and the callsign came out None (test broken since
        // v3.5.0 F2; verified against the real data.db: 111/111
        // flights parse callsign/destination/airline correctly).
        let uuid = b"019bf7ad-e887-7fdd-99d1-9517870d9b74";

        let mut msg = Vec::new();
        // f2 wire 2, length 36, UUID
        msg.push(0x12);
        msg.push(36);
        msg.extend_from_slice(uuid);
        // f6 wire 2, length 20, FlightInfo {
        //   f2: "ABC123", f10: "DL115", f12: "115"
        // } — 20 bytes > 16 to take the structure branch.
        msg.push(0x32); // (6<<3)|2 = 50 = 0x32
        msg.push(0x14); // length 20 = (2+6) + (2+5) + (2+3)
        msg.push(0x12); // f2 wire 2 (callsign)
        msg.push(0x06);
        msg.extend_from_slice(b"ABC123");
        msg.push(0x52); // (10<<3)|2 = 82 (flight number)
        msg.push(0x05);
        msg.extend_from_slice(b"DL115");
        msg.push(0x62); // (12<<3)|2 = 98 (short number, ignored)
        msg.push(0x03);
        msg.extend_from_slice(b"115");

        let parsed = parse_flight_message(&msg).unwrap();
        assert_eq!(parsed.uuid, "019bf7ad-e887-7fdd-99d1-9517870d9b74");
        assert_eq!(parsed.callsign.as_deref(), Some("ABC123"));
        assert_eq!(parsed.flight_number.as_deref(), Some("DL115"));
    }

    /// Smoke test against the user's real data.db.
    #[test]
    #[ignore = "needs VAS-ACARS install"]
    fn loads_real_data_db() {
        let idx = load_index();
        eprintln!("Loaded {} summaries", idx.len());
        if idx.is_empty() {
            return;
        }
        let mut with_dest = 0;
        let mut with_reg = 0;
        let mut with_airline = 0;
        let mut with_gates = 0;
        let mut samples = 0;
        for (uuid, s) in &idx {
            if s.destination_icao.is_some() {
                with_dest += 1;
            }
            if s.registration.is_some() {
                with_reg += 1;
            }
            if s.airline_name.is_some() {
                with_airline += 1;
            }
            if s.departure_gate.is_some() || s.arrival_gate.is_some() {
                with_gates += 1;
            }
            if samples < 5 {
                eprintln!(
                    "  {} → {} → {} | {} {} | reg={:?} aircraft={:?} gates=({:?},{:?})",
                    &uuid[..8],
                    s.origin_icao.as_deref().unwrap_or("?"),
                    s.destination_icao.as_deref().unwrap_or("?"),
                    s.airline_name.as_deref().unwrap_or(""),
                    s.flight_number.as_deref().unwrap_or(""),
                    s.registration,
                    s.aircraft_icao_type,
                    s.departure_gate,
                    s.arrival_gate
                );
                samples += 1;
            }
        }
        eprintln!(
            "Total={} with_dest={} with_reg={} with_airline={} with_gates={}",
            idx.len(),
            with_dest,
            with_reg,
            with_airline,
            with_gates
        );
        // Sanity: at least 50% must have a destination
        assert!(
            with_dest * 2 >= idx.len(),
            "expected ≥50% with destination, got {}/{}",
            with_dest,
            idx.len()
        );
    }
}
