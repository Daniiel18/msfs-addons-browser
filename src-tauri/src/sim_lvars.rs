//! L-vars read straight through SimConnect: brake temperatures, the GSX menu
//! subtitle (the assigned gate) and real tyre wear.
//!
//! SimConnect accepts `L:` names in data definitions (MSFS 2024, and MSFS 2020
//! since SU12), as the watcher already does for the FlyByWire parking brake.
//! This replaces the MobiFlight WASM bridge, which needed that module in the
//! Community folder and shared MobiFlight Connector's default channel: it
//! cleared Connector's registered variables on every connect.

use base64::Engine as _;

/// Brake temperatures in °C of the FlyByWire A32NX (four wheels). The iFly 737
/// MAX only publishes the brake-temperature indication (a 0–9.9 index, not °C),
/// and Fenix and iniBuilds no per-wheel temperature: their brake wear comes
/// from the flight telemetry.
pub const BRAKE_TEMP: &[&str] = &[
    "L:A32NX_REPORTED_BRAKE_TEMPERATURE_1",
    "L:A32NX_REPORTED_BRAKE_TEMPERATURE_2",
    "L:A32NX_REPORTED_BRAKE_TEMPERATURE_3",
    "L:A32NX_REPORTED_BRAKE_TEMPERATURE_4",
];

/// GSX Pro (4.0 and later) writes its menu subtitle — the gate while the main
/// menu is open — into L-vars: the number of base64 characters, then chunks of
/// four base64 characters (6 bits each, lowest first). 16 chunks hold 48 bytes,
/// enough for any gate or stand name.
pub const GSX_SUBTITLE_LEN: &str = "L:FSDT_GSX_MENU_SUBTITLE_LEN";
pub const GSX_SUBTITLE_CHUNKS: usize = 16;
const CHARS_PER_CHUNK: usize = 4;
/// The standard base64 alphabet GSX uses for the slot.
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Real tyre wear (0–100) as the iniBuilds A350 publishes it: main gear wheels
/// 0–11 and the two nose gear wheels. The highest one is the set's wear.
pub const TIRE_WEAR: &[&str] = &[
    "L:INI_TIRE0_WEAR",
    "L:INI_TIRE1_WEAR",
    "L:INI_TIRE2_WEAR",
    "L:INI_TIRE3_WEAR",
    "L:INI_TIRE4_WEAR",
    "L:INI_TIRE5_WEAR",
    "L:INI_TIRE6_WEAR",
    "L:INI_TIRE7_WEAR",
    "L:INI_TIRE8_WEAR",
    "L:INI_TIRE9_WEAR",
    "L:INI_TIRE10_WEAR",
    "L:INI_TIRE11_WEAR",
    "L:INI_TIRE0_NG_WEAR",
    "L:INI_TIRE1_NG_WEAR",
];

/// (05/12) GSX Pro service states, as its manual lists them ("Developers -
/// Interfacing with GSX", read-only variables): 1 can be called, 2 not
/// available, 3 bypassed, 4 requested, 5 being performed, 6 completed. 0 means
/// GSX is not running. Order: [`GsxServices::states`].
pub const GSX_STATES: &[&str] = &[
    "L:FSDT_GSX_BOARDING_STATE",
    "L:FSDT_GSX_DEBOARDING_STATE",
    "L:FSDT_GSX_CATERING_STATE",
    "L:FSDT_GSX_REFUELING_STATE",
    "L:FSDT_GSX_DEPARTURE_STATE",
    "L:FSDT_GSX_DEICE_STATE",
];
/// Cargo loading / unloading progress (0–100, average of the loaders) and the
/// running passenger counts across buses.
pub const GSX_PROGRESS: &[&str] = &[
    "L:FSDT_GSX_BOARDING_CARGO_PERCENT",
    "L:FSDT_GSX_DEBOARDING_CARGO_PERCENT",
    "L:FSDT_GSX_NUMPASSENGERS_BOARDING_TOTAL",
    "L:FSDT_GSX_NUMPASSENGERS_DEBOARDING_TOTAL",
];

/// The turnaround as GSX reports it.
#[derive(Debug, Default, Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsxServices {
    pub boarding: u8,
    pub deboarding: u8,
    pub catering: u8,
    pub refueling: u8,
    /// Pushback.
    pub departure: u8,
    pub deice: u8,
    pub boarding_cargo_pct: u8,
    pub deboarding_cargo_pct: u8,
    pub pax_boarded: u32,
    pub pax_deboarded: u32,
}

/// GSX's "service has been completed".
pub const GSX_COMPLETED: u8 = 6;

static GSX_NOW: std::sync::Mutex<Option<GsxServices>> = std::sync::Mutex::new(None);

/// The latest GSX states (for a screen that opens mid-turnaround).
pub fn gsx_now() -> Option<GsxServices> {
    GSX_NOW.lock().ok().and_then(|g| *g)
}

pub fn set_gsx_now(g: Option<GsxServices>) {
    if let Ok(mut now) = GSX_NOW.lock() {
        *now = g;
    }
}

impl GsxServices {
    pub fn states(&self) -> [u8; 6] {
        [self.boarding, self.deboarding, self.catering, self.refueling, self.departure, self.deice]
    }
}

/// Every L-var of the request, in the order the values arrive.
pub fn names() -> Vec<String> {
    let mut v: Vec<String> = BRAKE_TEMP.iter().map(|s| s.to_string()).collect();
    v.push(GSX_SUBTITLE_LEN.to_string());
    v.extend((0..GSX_SUBTITLE_CHUNKS).map(|i| format!("L:FSDT_GSX_MENU_SUBTITLE_B{i}")));
    v.extend(TIRE_WEAR.iter().map(|s| s.to_string()));
    // Appended last so the earlier offsets never move.
    v.extend(GSX_STATES.iter().map(|s| s.to_string()));
    v.extend(GSX_PROGRESS.iter().map(|s| s.to_string()));
    v
}

/// What one sample of the request says.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Reading {
    pub max_brake_temp_c: Option<f64>,
    pub gsx_subtitle: Option<String>,
    pub max_tire_wear_pct: Option<f64>,
    /// `None` while GSX is not running (every state reads 0).
    pub gsx: Option<GsxServices>,
}

/// One sample, with the values in the order of [`names`]. L-vars an aircraft
/// does not have read as 0 and are ignored.
pub fn read(values: &[f64]) -> Reading {
    let gsx_at = BRAKE_TEMP.len();
    let tyres_at = gsx_at + 1 + GSX_SUBTITLE_CHUNKS;
    let states_at = tyres_at + TIRE_WEAR.len();
    let part = |from: usize, len: usize| values.get(from..from + len).unwrap_or_default();
    Reading {
        max_brake_temp_c: max_of(part(0, BRAKE_TEMP.len()), |f| f > 1.0 && f < 3000.0),
        gsx_subtitle: gsx_subtitle(part(gsx_at, 1 + GSX_SUBTITLE_CHUNKS)),
        max_tire_wear_pct: max_of(part(tyres_at, TIRE_WEAR.len()), |f| f > 0.0 && f <= 100.0),
        gsx: gsx_services(part(states_at, GSX_STATES.len()), part(states_at + GSX_STATES.len(), GSX_PROGRESS.len())),
    }
}

/// GSX's service states; `None` when none is a known state (GSX not running).
fn gsx_services(states: &[f64], progress: &[f64]) -> Option<GsxServices> {
    if states.len() != GSX_STATES.len() || progress.len() != GSX_PROGRESS.len() {
        return None;
    }
    let state = |f: f64| -> u8 {
        let n = if f.is_finite() { f.round() } else { 0.0 };
        if (1.0..=6.0).contains(&n) { n as u8 } else { 0 }
    };
    let pct = |f: f64| -> u8 { if f.is_finite() { f.clamp(0.0, 100.0).round() as u8 } else { 0 } };
    let count = |f: f64| -> u32 { if f.is_finite() && f > 0.0 { f.round().min(10_000.0) as u32 } else { 0 } };
    let g = GsxServices {
        boarding: state(states[0]),
        deboarding: state(states[1]),
        catering: state(states[2]),
        refueling: state(states[3]),
        departure: state(states[4]),
        deice: state(states[5]),
        boarding_cargo_pct: pct(progress[0]),
        deboarding_cargo_pct: pct(progress[1]),
        pax_boarded: count(progress[2]),
        pax_deboarded: count(progress[3]),
    };
    g.states().iter().any(|s| *s != 0).then_some(g)
}

fn max_of(values: &[f64], valid: impl Fn(f64) -> bool) -> Option<f64> {
    values
        .iter()
        .copied()
        .filter(|f| f.is_finite() && valid(*f))
        .fold(None, |max, f| Some(max.map_or(f, |m: f64| m.max(f))))
}

/// Decodes the subtitle slot: `slot[0]` is the number of base64 characters,
/// then the chunks.
fn gsx_subtitle(slot: &[f64]) -> Option<String> {
    let (&len, chunks) = slot.split_first()?;
    if !len.is_finite() || len < 1.0 {
        return None;
    }
    let total = (len.round() as usize).min(chunks.len() * CHARS_PER_CHUNK);
    let mut b64 = String::with_capacity(total + 4);
    let mut remaining = total;
    for chunk in chunks {
        if remaining == 0 {
            break;
        }
        let mut value = chunk.round().max(0.0) as u64;
        let count = remaining.min(CHARS_PER_CHUNK);
        for _ in 0..count {
            b64.push(B64[(value % 64) as usize] as char);
            value /= 64;
        }
        remaining -= count;
    }
    if b64.is_empty() {
        return None;
    }
    while b64.len() % 4 != 0 {
        b64.push('=');
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(&b64).ok()?;
    let s = String::from_utf8_lossy(&bytes).trim().to_string();
    (!s.is_empty() && !s.chars().any(char::is_control)).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The slot as GSX writes it for `text`: length, then the chunks.
    fn gsx_slot(text: &str) -> Vec<f64> {
        let b64 = base64::engine::general_purpose::STANDARD_NO_PAD.encode(text);
        let mut slot = vec![b64.len() as f64];
        for chunk in b64.as_bytes().chunks(CHARS_PER_CHUNK) {
            let value = chunk
                .iter()
                .rev()
                .fold(0u64, |acc, c| acc * 64 + B64.iter().position(|b| b == c).unwrap() as u64);
            slot.push(value as f64);
        }
        slot.resize(1 + GSX_SUBTITLE_CHUNKS, 0.0);
        slot
    }

    fn sample(brakes: &[f64], gsx: &[f64], tyres: &[f64]) -> Vec<f64> {
        let mut v = vec![0.0; names().len()];
        v[..brakes.len()].copy_from_slice(brakes);
        v[BRAKE_TEMP.len()..BRAKE_TEMP.len() + gsx.len()].copy_from_slice(gsx);
        let at = BRAKE_TEMP.len() + 1 + GSX_SUBTITLE_CHUNKS;
        v[at..at + tyres.len()].copy_from_slice(tyres);
        v
    }

    #[test]
    fn the_request_lists_every_lvar_once_in_order() {
        let n = names();
        assert_eq!(
            n.len(),
            BRAKE_TEMP.len() + 1 + GSX_SUBTITLE_CHUNKS + TIRE_WEAR.len() + GSX_STATES.len() + GSX_PROGRESS.len()
        );
        assert_eq!(n[BRAKE_TEMP.len()], GSX_SUBTITLE_LEN);
        assert_eq!(n[BRAKE_TEMP.len() + 1], "L:FSDT_GSX_MENU_SUBTITLE_B0");
        assert!(n.iter().all(|s| s.starts_with("L:")));
    }

    #[test]
    fn the_gsx_gate_is_decoded_as_gsx_writes_it() {
        for gate in ["Gate B 14", "N Cargo Apron 12", "Stand 501R"] {
            let r = read(&sample(&[], &gsx_slot(gate), &[]));
            assert_eq!(r.gsx_subtitle.as_deref(), Some(gate));
        }
        assert_eq!(read(&sample(&[], &[], &[])).gsx_subtitle, None);
    }

    #[test]
    fn gsx_states_follow_the_manual_and_absent_gsx_is_none() {
        let mut v = vec![0.0; names().len()];
        assert_eq!(read(&v).gsx, None);
        let at = BRAKE_TEMP.len() + 1 + GSX_SUBTITLE_CHUNKS + TIRE_WEAR.len();
        // boarding being performed, deboarding completed, catering requested,
        // refuel can be called, pushback not available, de-ice bypassed.
        v[at..at + 6].copy_from_slice(&[5.0, 6.0, 4.0, 1.0, 2.0, 3.0]);
        v[at + 6..at + 10].copy_from_slice(&[37.5, 0.0, 88.0, 0.0]);
        let g = read(&v).gsx.unwrap();
        assert_eq!(g.states(), [5, 6, 4, 1, 2, 3]);
        assert_eq!((g.boarding_cargo_pct, g.pax_boarded), (38, 88));
        // Unknown values count as "GSX not running".
        v[at..at + 6].copy_from_slice(&[9.0, -1.0, f64::NAN, 0.0, 0.0, 0.0]);
        assert_eq!(read(&v).gsx, None);
    }

    #[test]
    fn brakes_and_tyres_keep_the_highest_valid_value() {
        let r = read(&sample(&[120.0, 310.5, 1.0, 0.0], &[], &[0.0, 42.5, 101.0, 12.0]));
        assert_eq!(r.max_brake_temp_c, Some(310.5));
        assert_eq!(r.max_tire_wear_pct, Some(42.5));
        // An aircraft without these L-vars reads zeros: nothing.
        assert_eq!(read(&vec![0.0; names().len()]), Reading::default());
        // A short or missing sample never panics.
        assert_eq!(read(&[]), Reading::default());
    }
}
