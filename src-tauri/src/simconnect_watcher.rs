//! Watcher for the "flight in progress".
//!
//! ## Two detection layers
//!
//! 1. **SimConnect FFI** (preferred) — opens a real connection to MSFS
//!    via `SimConnect.dll`. Subscribes to position / speed / on-ground
//!    simvars and emits events to the frontend with real-time
//!    coordinates. When it detects takeoff (ground→air transition
//!    with groundspeed > 30 kt) it inserts a row into `flight_log`.
//!    When it detects landing, it closes it with destination + distance.
//!
//! 2. **Process + SimBrief fallback** — if SimConnect.dll is not
//!    available (sim not installed / SDK not in PATH) or the handshake
//!    fails, we fall back to process polling (`sysinfo`) and cross-check with
//!    the latest fresh SimBrief OFP to answer at least
//!    "you are flying BIKF→KJFK right now".
//!
//! The watcher emits the same events in both layers — the frontend
//! can't tell the difference except for the presence of real
//! coordinates (live position).

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use sqlx::SqlitePool;
use tauri::AppHandle;
use tauri::Emitter;
use tokio::sync::Mutex;

const FALLBACK_POLL_INTERVAL: Duration = Duration::from_secs(5);

#[cfg(target_os = "windows")]
const MSFS_PROCESS_NAMES: &[&str] = &["FlightSimulator.exe", "FlightSimulator2024.exe"];


#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlightStatus {
    /// `true` if we detect a running MSFS process or if the
    /// SimConnect handshake succeeded.
    pub sim_running: bool,
    /// `true` if the SimConnect connection is active — in that case
    /// the `currentLat/Lon/Alt` fields are populated live.
    pub simconnect_connected: bool,
    pub origin_icao: Option<String>,
    pub origin_name: Option<String>,
    pub destination_icao: Option<String>,
    pub destination_name: Option<String>,
    pub aircraft_icao: Option<String>,
    /// (v6.2.2) REAL aircraft in flight (from the sim, not the OFP) — for Crew VS:
    /// registration (`ATC ID`) and airline (`ATC AIRLINE`). SimConnect only.
    pub aircraft_registration: Option<String>,
    pub aircraft_airline: Option<String>,
    /// (v7) Aircraft title/model in flight (from the sim) — used by Discord
    /// Rich Presence to show which aircraft you are flying.
    pub aircraft_title: Option<String>,
    pub distance_nm: Option<i64>,
    /// Current position of the user aircraft (only when SimConnect
    /// is connected). Updated roughly every second.
    pub current_lat: Option<f64>,
    pub current_lon: Option<f64>,
    pub current_alt_ft: Option<i64>,
    pub current_ground_speed_kt: Option<i64>,
    /// (v1.1.4) True heading of the aircraft in degrees (0..360). Used
    /// by the FlightBook map to rotate the aircraft icon at the
    /// live position.
    pub current_heading_deg: Option<i64>,
    /// (29/11) Transponder squawk (decoded BCD, e.g. 7000), live. SimConnect only.
    pub squawk: Option<i64>,
    pub on_ground: Option<bool>,
    /// (v0.1.25) Granular flight phase in human-readable language:
    /// "preflight" | "engine_start" | "pushback" | "taxi_out" |
    /// "takeoff" | "climbing" | "cruise" | "descent" | "approach" |
    /// "landed_rollout" | "taxi_in" | "parking" | "deboarding".
    /// The watcher derives it on every tick from the simvars (vs,
    /// altitude, gs, on_ground, parking_brake, engines). The frontend
    /// uses it to show a professional status instead of "Flying".
    pub phase_label: Option<String>,
    /// (v3.0.0) Current gate / parking position of the aircraft while on the ground.
    /// Populated when SimConnect connects (async request to the
    /// nearest airport) and persisted in `flight_log.departure_gate`
    /// when the OUT is triggered. The UI uses it to draw the gate in the
    /// FlyingNowBadge before the flight starts.
    pub current_gate: Option<String>,
    /// (v3.0.0) ICAO of the airport where the aircraft currently is (nearest).
    /// Used by the frontend to stop the SimBrief auto-refresh
    /// when the OFP origin matches the aircraft's current
    /// position.
    pub current_airport_icao: Option<String>,
    pub last_checked_at: String,
}

#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct WatcherState {
    pub status: FlightStatus,
}

pub type SharedState = Arc<Mutex<WatcherState>>;

/// (v6) Watcher state WITHOUT starting the SimConnect loop or the process
/// fallback. Used by SAFE MODE (`SIMFLEET_SAFE_MODE`): a second
/// SimFleet instance (test build) that runs alongside the main one
/// while the user flies, but NEVER touches SimConnect — so it does not capture
/// or alter the in-progress flight data of the main instance.
pub fn disabled_state() -> SharedState {
    Arc::new(Mutex::new(WatcherState::default()))
}

pub fn spawn(pool: SqlitePool, app: AppHandle) -> SharedState {
    let state: SharedState = Arc::new(Mutex::new(WatcherState::default()));
    let task_state = state.clone();

    tokio::spawn(async move {
        tracing::info!(target: "simconnect", "watcher arrancando");

        // Main attempt: SimConnect FFI. Lives in its own
        // blocking thread (the SimConnect API is sync and requires a
        // poll loop with sleeps).
        #[cfg(target_os = "windows")]
        {
            let pool_for_sc = pool.clone();
            let app_for_sc = app.clone();
            let state_for_sc = task_state.clone();
            tokio::task::spawn_blocking(move || {
                windows_simconnect::run_loop(pool_for_sc, app_for_sc, state_for_sc);
            });
        }

        // Process+SimBrief fallback — always runs in parallel. If
        // SimConnect is active, the main watcher overwrites the relevant
        // fields; if not, this fallback is the only
        // source.
        let mut last_emitted = FlightStatus::default();
        // (v3.4.10) Heartbeat — force an emit every N polls even if the
        // status has not changed. Ensures the frontend always
        // has the current state even if the listener subscribed
        // late and the initial emit was lost.
        const FALLBACK_HEARTBEAT_EVERY: u32 = 6; // ~30s with FALLBACK_POLL_INTERVAL=5s
        let mut polls_since_emit: u32 = 0;
        loop {
            let status = compute_fallback_status(&pool, &task_state).await;
            let changed = status_changed_for_fallback(&last_emitted, &status);
            // (v4.0.0 — P1 flicker fix) **NEVER emit from the fallback
            // when SimConnect is connected.**
            //
            // Bug reported by the user: the SimBrief badge + FlyingNow
            // flickered for ~1s every ~5s throughout the flight. Root
            // cause: this thread emits a `FlightStatus` every 5s with
            // `..Default::default()` → the `live` fields (current_lat,
            // current_lon, phase_label, current_airport_icao…) come out
            // as None. The frontend did `set({ status: s })` (full
            // replace) and the badge fell into the check
            // `if (!currentAirportIcao && !originIcao) return null` in
            // FlyingNowBadge.tsx until the next frame from the SC thread
            // (4Hz). Result: ~250ms flicker every 5s.
            //
            // When SimConnect is connected, **it is the authoritative
            // source** of the live fields. This fallback was designed for
            // when there is NO SimConnect (process detected
            // + SimBrief OFP). Keeping the polling is useful to
            // detect process disconnections, but the emit to
            // the frontend is counterproductive noise.
            //
            // We keep `should_emit_now = false` when sc_connected,
            // but we still:
            //   · Update `task_state.shared.status` (below) so
            //     `getFlightStatus()` at bootstrap has fresh data
            //     from the fallback.
            //   · Compute the status to detect transitions.
            let should_emit_now = (changed || polls_since_emit >= FALLBACK_HEARTBEAT_EVERY)
                && !status.simconnect_connected;
            if should_emit_now {
                // (v4.5.1) We only log when the state CHANGES; the periodic
                // heartbeat keeps emitting to the UI but silently
                // so the log doesn't bloat.
                if changed {
                    tracing::info!(
                        target: "simconnect",
                        "emit flight://current (fallback, changed) sim_running={} sc_connected={} origin={:?}",
                        status.sim_running, status.simconnect_connected, status.origin_icao
                    );
                }
                if let Err(e) = app.emit("flight://current", &status) {
                    tracing::warn!(target: "simconnect", "emit flight://current failed: {e:#}");
                }
                crate::diagnostics::note_simconnect_emit(status.simconnect_connected);
                last_emitted = status.clone();
                polls_since_emit = 0;
            } else {
                polls_since_emit += 1;
            }
            {
                let mut guard = task_state.lock().await;
                // We only update the fallback fields (process +
                // SimBrief). The SimConnect fields (current_lat
                // etc.) are set by the other thread.
                guard.status.sim_running = status.sim_running;
                guard.status.origin_icao = status.origin_icao.clone();
                guard.status.origin_name = status.origin_name.clone();
                guard.status.destination_icao = status.destination_icao.clone();
                guard.status.destination_name = status.destination_name.clone();
                guard.status.aircraft_icao = status.aircraft_icao.clone();
                guard.status.distance_nm = status.distance_nm;
                guard.status.last_checked_at = status.last_checked_at.clone();
            }
            tokio::time::sleep(FALLBACK_POLL_INTERVAL).await;
        }
    });

    state
}

async fn compute_fallback_status(pool: &SqlitePool, state: &SharedState) -> FlightStatus {
    let sim_running_proc = tokio::task::spawn_blocking(detect_sim_running)
        .await
        .unwrap_or(false);
    // (v3.0.0) When SimConnect says "connected" BUT the process is
    // no longer there, we assume MSFS crashed and our side has not yet closed the
    // SimConnect connection. Forcing sim_running=false
    // makes the main watcher enter its disconnection heartbeat
    // sooner — the UI stops "waiting" for a sim that
    // won't come back.
    let sc_connected = state.lock().await.status.simconnect_connected;
    let sim_running = if sc_connected && !sim_running_proc {
        // Connection present but process absent — we leave
        // sim_running=true (sc_connected is an authoritative signal) for only
        // one more tick; on the main watcher's next cycle
        // the heartbeat resets sc_connected and we fall to false here.
        sc_connected
    } else {
        sim_running_proc || sc_connected
    };

    let mut status = FlightStatus {
        sim_running,
        simconnect_connected: sc_connected,
        last_checked_at: chrono::Utc::now()
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string(),
        ..Default::default()
    };

    if !sim_running {
        return status;
    }

    // (19/10) ANCHOR: with SimConnect connected, the origin of the flight in progress
    // (if any) or the airport where the aircraft is. Only an OFP of MINE
    // with that origin is valid. Before, the most recent OFP of the shared
    // account (including Hector's) was copied every 5 s and the map drew its route.
    let open_origin = if sc_connected {
        open_flight_origin(pool).await
    } else {
        None
    };
    let anchor = if sc_connected {
        open_origin
            .clone()
            .or(state.lock().await.status.current_airport_icao.clone())
    } else {
        None
    };
    if let Ok(Some(latest)) = latest_recent_simbrief(pool, anchor.as_deref()).await {
        status.origin_icao = Some(latest.origin_icao);
        status.origin_name = latest.origin_name;
        status.destination_icao = Some(latest.destination_icao);
        status.destination_name = latest.destination_name;
        status.aircraft_icao = latest.aircraft_icao;
        status.distance_nm = latest.distance_nm;
    } else if let Some(origin) = open_origin {
        // Flight in progress without an OFP of mine: we keep its real origin.
        status.origin_icao = Some(origin);
    }
    status
}

/// (19/10) Origin of the open (unfinished) flight from the last 24 h.
async fn open_flight_origin(pool: &SqlitePool) -> Option<String> {
    sqlx::query_scalar::<_, Option<String>>(
        r#"
        SELECT origin_icao FROM flight_log
        WHERE ended_at IS NULL
          AND CAST(strftime('%s', started_at) AS INTEGER)
              > CAST(strftime('%s', 'now', '-24 hours') AS INTEGER)
        ORDER BY id DESC
        LIMIT 1
        "#,
    )
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
    .flatten()
    .filter(|s| !s.trim().is_empty())
}

async fn latest_recent_simbrief(
    pool: &SqlitePool,
    anchor: Option<&str>,
) -> anyhow::Result<Option<crate::simbrief::SimBriefFlight>> {
    // (v4.20.0) We exclude already CONSUMED OFPs: if a COMPLETED flight with
    // the same origin→destination (or linked to that ofp_id) ended AFTER
    // the OFP was generated, that plan has already been flown. Before, after
    // the flight ended, the OFP was still "recent" (<6h) and the
    // status showed the old route again with PRE-FLIGHT phase in the
    // map panel and the header badge (reported bug).
    let rows = sqlx::query_as::<_, crate::simbrief::SimBriefFlight>(
        &format!(
            r#"
        SELECT {cols}
        FROM simbrief_flights sf
        WHERE generated_at IS NOT NULL
          AND CAST(generated_at AS INTEGER) > strftime('%s', 'now', '-6 hours')
          AND NOT EXISTS (
            SELECT 1 FROM flight_log fl
            WHERE fl.ended_at IS NOT NULL
              AND (
                fl.simbrief_ofp_id = sf.ofp_id
                OR (fl.origin_icao = sf.origin_icao
                    AND fl.destination_icao = sf.destination_icao)
              )
              AND CAST(strftime('%s', fl.ended_at) AS INTEGER)
                  > CAST(sf.generated_at AS INTEGER)
          )
        ORDER BY CAST(generated_at AS INTEGER) DESC
        LIMIT 20
        "#,
            cols = crate::simbrief::OFP_COLUMNS,
        ),
    )
    .fetch_all(pool)
    .await?;
    // (19/10) Ownership (email/357 + "Not mine") and anchoring by airport.
    let owner = crate::simbrief::ownership_filter(pool).await;
    Ok(rows
        .into_iter()
        .find(|r| crate::simbrief::ofp_eligible(r, &owner, anchor)))
}

fn status_changed_for_fallback(prev: &FlightStatus, next: &FlightStatus) -> bool {
    prev.sim_running != next.sim_running
        || prev.origin_icao != next.origin_icao
        || prev.destination_icao != next.destination_icao
}

#[cfg(target_os = "windows")]
fn detect_sim_running() -> bool {
    use sysinfo::{ProcessRefreshKind, RefreshKind, System};
    let mut sys =
        System::new_with_specifics(RefreshKind::new().with_processes(ProcessRefreshKind::new()));
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, false);
    for (_, proc) in sys.processes() {
        let name = proc.name().to_string_lossy();
        for target in MSFS_PROCESS_NAMES {
            if name.eq_ignore_ascii_case(target) {
                return true;
            }
        }
    }
    false
}

#[cfg(not(target_os = "windows"))]
fn detect_sim_running() -> bool {
    false
}

/// (#11) Seconds without SimConnect data during a flight before the sim's
/// window is checked for "Not responding".
const SIM_HANG_NOTICE_S: u64 = 90;

/// (#11) How far (nm) from the last point an interrupted flight may come back
/// and still be resumed; farther away it is a new session and the flight
/// stays incomplete.
const INTERRUPTED_RESUME_NM: f64 = 60.0;

/// (#11) `true` when Windows marks a visible window of the sim as not
/// responding (`IsHungAppWindow`: no message processed for 5 s).
#[cfg(target_os = "windows")]
fn sim_window_hung() -> bool {
    use sysinfo::{ProcessRefreshKind, RefreshKind, System};
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsHungAppWindow, IsWindowVisible,
    };
    let mut sys =
        System::new_with_specifics(RefreshKind::new().with_processes(ProcessRefreshKind::new()));
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, false);
    let pids: Vec<u32> = sys
        .processes()
        .iter()
        .filter(|(_, p)| {
            let name = p.name().to_string_lossy();
            MSFS_PROCESS_NAMES.iter().any(|t| name.eq_ignore_ascii_case(t))
        })
        .map(|(pid, _)| pid.as_u32())
        .collect();
    if pids.is_empty() {
        return false;
    }
    struct Ctx {
        pids: Vec<u32>,
        hung: bool,
    }
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: `lp` points to the live `Ctx` of `sim_window_hung` during EnumWindows.
        let ctx = unsafe { &mut *(lp.0 as *mut Ctx) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid as *mut u32)) };
        if ctx.pids.contains(&pid)
            && unsafe { IsWindowVisible(hwnd) }.as_bool()
            && unsafe { IsHungAppWindow(hwnd) }.as_bool()
        {
            ctx.hung = true;
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut ctx = Ctx { pids, hung: false };
    // SAFETY: synchronous callback; `ctx` lives until EnumWindows returns.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut ctx as *mut Ctx as isize)) };
    ctx.hung
}

#[cfg(not(target_os = "windows"))]
fn sim_window_hung() -> bool {
    false
}

// ============================================================================
// SimConnect FFI loop (Windows only)
// ============================================================================

#[cfg(target_os = "windows")]
mod windows_simconnect {
    use std::ffi::c_void;
    use std::ptr;
    use std::time::Duration;

    use sqlx::SqlitePool;
    use tauri::{AppHandle, Emitter};
    use tokio::sync::Mutex as TokioMutex;

    use crate::simconnect_ffi as sc;
    use crate::simconnect_ffi::consts::*;

    use super::SharedState;

    /// (v6.2.24) Map of dwSendID → label of the SimConnect call that
    /// sent it. Resolves the `EXCEPTION ... sendID=N` (e.g. the recurring
    /// DATA_ERROR code=20 in the logs) to the EXACT request the sim
    /// rejected — before they were anonymous and undebuggable.
    static SEND_LABELS: once_cell::sync::Lazy<
        std::sync::Mutex<std::collections::HashMap<u32, String>>,
    > = once_cell::sync::Lazy::new(|| {
        std::sync::Mutex::new(std::collections::HashMap::new())
    });

    /// Records the label of the LAST packet sent (via
    /// `SimConnect_GetLastSentPacketID`). Call immediately after
    /// each AddToDataDefinition / RequestDataOnSimObject to track it.
    fn note_sent(lib: &sc::SimConnectLib, handle: sc::HANDLE, label: &str) {
        let Some(f) = lib.GetLastSentPacketID else {
            return;
        };
        let mut id: u32 = 0;
        let hr = unsafe { f(handle, &mut id) };
        if sc::succeeded(hr) && id != 0 {
            if let Ok(mut m) = SEND_LABELS.lock() {
                if m.len() > 1024 {
                    m.clear();
                }
                m.insert(id, label.to_string());
            }
        }
    }

    /// Label recorded for a sendID (or "?" if it was not tracked).
    fn sent_label(send_id: u32) -> String {
        SEND_LABELS
            .lock()
            .ok()
            .map(|m| match m.get(&send_id) {
                Some(label) => label.clone(),
                // Untracked: name the closest tracked send before it, so
                // the culprit can still be found from the log.
                None => match m.iter().filter(|(id, _)| **id < send_id).max_by_key(|(id, _)| **id) {
                    Some((id, label)) => format!("? (after #{id} {label})"),
                    None => "?".to_string(),
                },
            })
            .unwrap_or_else(|| "?".to_string())
    }

    /// Data we request from the user aircraft. ORDER MATTERS — it must
    /// match the order in which we call `AddToDataDefinition`.
    /// SimConnect fills this struct directly with the bytes of the
    /// payload, so `#[repr(C, packed(4))]` is mandatory so
    /// the alignment matches.
    ///
    /// `eng_combustion_N` (v0.1.22): `ENG COMBUSTION:N` with units
    /// "bool" — 1.0 if the engine is on (combustion active),
    /// 0.0 if off. For aircraft with fewer engines than the max (4),
    /// the spare slots always read 0.0. The "all off"
    /// condition is met naturally when the real slots drop
    /// to 0, without having to know NUMBER OF ENGINES.
    #[repr(C, packed(4))]
    #[derive(Debug, Default, Clone, Copy)]
    struct AircraftData {
        latitude_deg: f64,
        longitude_deg: f64,
        altitude_ft: f64,
        /// `INDICATED ALTITUDE` (v1.1.4) — the aircraft's altimeter
        /// reading (with QNH set below/above transition,
        /// 29.92" above). This is the height the pilot SEES in the
        /// aircraft and therefore the one we report in `currentAltFt`.
        /// `PLANE ALTITUDE` (geometric MSL) is still captured in
        /// `altitude_ft` for a consistent `max_altitude_ft`.
        indicated_alt_ft: f64,
        ground_velocity_kt: f64,
        on_ground: f64, // bool in SimConnect comes as float64 0.0/1.0
        vertical_speed_fpm: f64,
        true_airspeed_kt: f64,
        /// `PLANE HEADING DEGREES TRUE` — true heading 0..360°.
        /// Used to rotate the aircraft icon on the live map.
        heading_deg: f64,
        eng_combustion_1: f64,
        eng_combustion_2: f64,
        eng_combustion_3: f64,
        eng_combustion_4: f64,
        /// `BRAKE PARKING POSITION` (bool) — 1.0 brake set, 0.0
        /// brake released. The 1.0→0.0 transition while on the ground with
        /// engines running triggers the OUT event (block-out, start
        /// of the real block time, ACARS style).
        parking_brake: f64,
        /// `FUEL TOTAL QUANTITY WEIGHT` in pounds (v0.1.25). We
        /// capture it at OUT (initial) and at IN (final), and the
        /// difference → `fuel_used_kg` after converting lb→kg.
        fuel_total_weight_lb: f64,
        /// (v2.2.0) `PUSHBACK STATE` enum 0..3:
        ///   0 = NoPushback (in motion or stopped, no pushback)
        ///   1 = Pushing back (moving backwards via tug)
        ///   2 = Pushing forward (rare — tow forward)
        ///   3 = Stopped (pushback paused)
        /// We use it to EXPLICITLY label "pushback" in the
        /// phase_label when GSX or the internal ATC triggers it, instead of
        /// guessing from a speed threshold.
        pushback_state: f64,
        /// (v3.6.7 N2) `PLANE TOUCHDOWN NORMAL VELOCITY` in
        /// **feet/second** (negative = descent) — the EXACT simvar
        /// MSFS updates AT the moment of touchdown. What all
        /// serious landing rate tools use (LandingToast, Better
        /// Pushback, Smart Landing). Multiply by 60 → fpm.
        ///
        /// MSFS updates it at frame resolution (typically 60Hz),
        /// it is not an average over samples like our previous
        /// estimate from altitudes. This gives the REAL touchdown FPM
        /// that matches what the VA platforms report.
        touchdown_normal_velocity_fps: f64,
        // ==========================================================
        // (v3.7.0 — Phase O) VAS-aligned simvars for the
        // expanded rubric. Persisted per sample in `flight_log_track`.
        // The evaluators read these fields per phase (e.g. flaps=0
        // during pre-departure, light_landing=1 during takeoff…).
        // ==========================================================
        /// `PLANE PITCH DEGREES` — pitch in RADIANS (not degrees despite
        /// the name — SimConnect quirk). We convert it to
        /// degrees when consuming it. Range ±π/2 ≈ ±1.57 rad.
        pitch_radians: f64,
        /// `PLANE BANK DEGREES` — bank also in RADIANS. Same
        /// conversion.
        bank_radians: f64,
        /// `G FORCE` — current G multiplier (1.0 at rest, >2 aggressive
        /// turn).
        g_force: f64,
        /// `AIRSPEED INDICATED` in knots — the aircraft's IAS bug
        /// reading. Different from AIRSPEED TRUE (which we already capture in
        /// `true_airspeed_kt`) — IAS is what ATC/VAS-ACARS uses
        /// for speed rules (e.g. "≤250 kt below 10k").
        indicated_airspeed_kt: f64,
        /// `FLAPS HANDLE PERCENT` — 0.0..1.0 (NOT 0..100 as the
        /// name says — SimConnect quirk). Multiply by 100 when
        /// consuming. 0 = retracted, 1 = fully extended.
        flaps_handle_pct: f64,
        /// `GEAR HANDLE POSITION` — 0.0 (up) / 1.0 (down). Bool.
        gear_handle: f64,
        /// `SPOILERS HANDLE POSITION` — 0.0..1.0 (another that looks like a %
        /// but is a fraction). 0 = retracted, 1 = fully extended.
        spoilers_handle_pct: f64,
        /// `LIGHT NAV` — bool 0/1. Navigation lights.
        light_nav: f64,
        /// `LIGHT BEACON` — bool 0/1. Rotating red beacon.
        light_beacon: f64,
        /// `LIGHT TAXI` — bool 0/1. Taxi light (taxiing).
        light_taxi: f64,
        /// `LIGHT LANDING` — bool 0/1. Landing lights (the
        /// bright ones that come on below 10k ft and during takeoff).
        light_landing: f64,
        /// `LIGHT STROBE` — bool 0/1. Strobes (white flashes on the
        /// wingtips).
        light_strobe: f64,
        /// `TRANSPONDER CODE:1` — BCD code of the XPDR. We'll treat it
        /// as i64 when persisting (4 digits).
        transponder_code: f64,
        // ==========================================================
        // (v4.0.0 — P4) Engine metrics per slot 1..4. Persisted
        // per sample in `flight_log_track` (migration 024). The P5
        // Performance modal charts them with Recharts.
        //
        // Aircraft with fewer than 4 engines: the spare slots read
        // values close to 0 (SimConnect returns 0 when the slot
        // is not populated). That convention matches the one we
        // already use for eng_combustion_3 / eng_combustion_4.
        //
        // Units requested from the SDK:
        //   N1, N2   → percent
        //   EGT      → celsius
        //   Fuel FF  → pounds per hour
        //   Oil T    → celsius
        //   Oil P    → psi
        // ==========================================================
        eng_n1_1: f64,
        eng_n1_2: f64,
        eng_n1_3: f64,
        eng_n1_4: f64,
        eng_n2_1: f64,
        eng_n2_2: f64,
        eng_n2_3: f64,
        eng_n2_4: f64,
        eng_egt_1: f64,
        eng_egt_2: f64,
        eng_egt_3: f64,
        eng_egt_4: f64,
        eng_ff_pph_1: f64,
        eng_ff_pph_2: f64,
        eng_ff_pph_3: f64,
        eng_ff_pph_4: f64,
        eng_oil_temp_1: f64,
        eng_oil_temp_2: f64,
        eng_oil_temp_3: f64,
        eng_oil_temp_4: f64,
        eng_oil_press_1: f64,
        eng_oil_press_2: f64,
        eng_oil_press_3: f64,
        eng_oil_press_4: f64,
        // ==========================================================
        // (v4.0.0 P7.7) Replay/Slew detection.
        //
        // - `SIMULATION RATE`: 1.0 normal, 0.25/0.5/2.0/4.0/16.0 etc.
        //   in forward replay, ~0 when paused. Float.
        // - `IS SLEW ACTIVE`: 1 when the user is moving the
        //   aircraft with Slew mode (teleport, free movement with the
        //   keyboard). Bool.
        // - `ABSOLUTE TIME`: seconds since 1/1/0001. Monotonically
        //   increasing except during slew/backward replay, which is the
        //   most reliable signal. Float (~1ms precision).
        // ==========================================================
        simulation_rate: f64,
        is_slew_active: f64,
        absolute_time_s: f64,
        // (v4.0.0 P7.7 iter 2) Freeze flags. Third-party apps like
        // "Flight Recorder" (SAMMaster) use these SimConnect events:
        //   - FREEZE_LATITUDE_LONGITUDE_SET
        //   - FREEZE_ALTITUDE_SET
        //   - FREEZE_ATTITUDE_SET
        // During playback they freeze the aircraft and inject
        // pre-recorded positions. Since the SIM runs normally (sim_rate=1, !slew,
        // abs_time advances), my P7.7 iter 1 did NOT detect this.
        //
        // These simvars report whether ANY of the freezes is
        // active — they are the direct signature of an external replay.
        is_lat_lon_freeze: f64,
        is_altitude_freeze: f64,
        is_attitude_freeze: f64,
        // (v4.0.0 P7.8) Height above ground (AGL). The scoring rubric
        // defines its phases by AGL bands:
        //   takeoff_accel    0..1000 ft AGL
        //   initial_climb    1000..10000 ft AGL
        //   final_approach   < 1800 ft AGL
        // `PLANE ALTITUDE` (MSL) doesn't work for this — an airport at
        // 5000ft MSL puts the aircraft at 6000 MSL when it is at 1000 AGL.
        // That's why we capture AGL explicitly for `derive_scoring_phase`.
        alt_above_ground_ft: f64,
        // (v4.0.0 P7.9) AMBIENT weather — the sim knows the real weather at
        // the aircraft's position. It is persisted per track sample so that
        // the Weather modal draws the flight's REAL wind/temp/clouds/rain
        // without depending on paid historical weather APIs.
        ambient_wind_dir_deg: f64,
        ambient_wind_vel_kt: f64,
        ambient_temp_c: f64,
        ambient_pressure_mbar: f64,
        ambient_visibility_m: f64,
        ambient_precip_state: f64,
        // (v3.21.0) STALL WARNING (bool 0/1) — for the "Stall
        // never indicated" rule of the Flight Evaluation. It must go AT THE END of the
        // struct (and of AddToDataDefinition) so as not to shift offsets.
        stall_warning: f64,
        // (v3.26.0 P7.10) Damage/overstress warnings — ALSO at the end
        // (after stall_warning), same order in AddToDataDefinition.
        overspeed_warning: f64,
        oil_press_warning: f64,
    }

    /// (v3.5.0) Companion struct to `AircraftData` with the
    /// STRING256 simvars that describe the aircraft (TITLE / ATC TYPE / ATC
    /// AIRLINE / ATC ID).
    ///
    /// **BUG FIX post-rebuild**: the initial version included
    /// `ATC MODEL` as the 5th field, but that simvar **does not exist** in
    /// the SimConnect SDK (I confused it with the `model=` field of
    /// `aircraft.cfg`). SimConnect rejected the AddToDataDefinition
    /// with `DEFINITION_ERROR` and dragged the watcher into a zombie
    /// state where it kept logging pauses but no longer processed
    /// Facility Data or phase transitions. Without `ATC MODEL`,
    /// we derive the model from `TITLE` (which typically includes the
    /// aircraft name).
    ///
    /// SimConnect fills the 4 contiguous buffers in the order of
    /// AddToDataDefinition. Each one is **256 bytes of NUL-terminated
    /// ASCII** — not strictly UTF-8, but `from_utf8_lossy`
    /// handles rogue addons with extended characters.
    ///
    /// It is requested with `PERIOD_SECOND + FLAG_DEFAULT`: emitted every
    /// second so that after a `start_flight()` the next
    /// dispatch persists the meta in under 1s.
    #[repr(C, packed(4))]
    #[derive(Clone, Copy)]
    struct AircraftMeta {
        title: [u8; 256],
        atc_type: [u8; 256],
        atc_airline: [u8; 256],
        atc_id: [u8; 256],
    }

    impl Default for AircraftMeta {
        fn default() -> Self {
            Self {
                title: [0; 256],
                atc_type: [0; 256],
                atc_airline: [0; 256],
                atc_id: [0; 256],
            }
        }
    }

    /// (v4.0.0 P7.6b) Minimal struct of the touchdown stream. Same
    /// field order as the `AddToDataDefinition` registered below:
    ///   1. SIM ON GROUND      (bool)
    ///   2. VERTICAL SPEED     (feet per minute)
    ///   3. RADIO HEIGHT       (feet)
    ///   4. G FORCE            (number)
    ///
    /// Only 4 doubles = 32 bytes. The dispatch handler decodes it
    /// frame by frame and detects the `0→1 edge` of on_ground to capture
    /// the exact touchdown VS.
    #[repr(C, packed(4))]
    #[derive(Clone, Copy, Default)]
    struct TouchdownData {
        on_ground: f64,
        vertical_speed_fpm: f64,
        radio_height_ft: f64,
        g_force: f64,
    }

    /// (19/10) Tech Log flow. Same order as its AddToDataDefinition.
    #[repr(C, packed(4))]
    #[derive(Clone, Copy, Default)]
    struct MxExtraData {
        mach: f64,
        flaps_index: f64,
        gear_pct: f64,
        rev_pct_1: f64,
        rev_pct_2: f64,
        wheel_rpm_l: f64,
        wheel_rpm_r: f64,
        apu_pct: f64,
        total_weight_lb: f64,
        body_vx_fps: f64,
        body_vz_fps: f64,
        on_runway: f64,
        oat_c: f64,
        spoilers_pct: f64,
    }

    #[repr(C, packed(4))]
    #[derive(Clone, Copy, Default)]
    struct MxPairData {
        a: f64,
        b: f64,
    }

    /// Reads a cstring from a 256-byte buffer — cuts at the
    /// first NUL, trims, returns None if empty. SimConnect
    /// pads the buffer with NULs after the real string.
    fn read_cstr(buf: &[u8; 256]) -> Option<String> {
        let end = buf.iter().position(|&b| b == 0).unwrap_or(256);
        if end == 0 { return None; }
        let s = String::from_utf8_lossy(&buf[..end]).trim().to_string();
        if s.is_empty() { None } else { Some(s) }
    }

    const DEFINE_ID_AIRCRAFT: u32 = 1;
    const REQUEST_ID_AIRCRAFT: u32 = 1;
    /// (v3.5.0) Aircraft meta strings — TITLE, ATC TYPE, ATC
    /// MODEL, ATC AIRLINE, ATC ID. Separated from DEFINE_ID_AIRCRAFT
    /// because mixing STRING256 (256 bytes) with FLOAT64 (8 bytes) in
    /// a single `#[repr(C, packed(4))]` can cause alignment
    /// problems depending on the exact SDK. We request it as a separate
    /// request with period SECOND + FLAG_CHANGED (only emits on change).
    const DEFINE_ID_AIRCRAFT_META: u32 = 2;
    const REQUEST_ID_AIRCRAFT_META: u32 = 2;
    /// (v4.0.0 P7.6b) Touchdown stream — frame-exact.
    ///
    /// The main stream (DEFINE_ID_AIRCRAFT) runs at SIM_FRAME but
    /// with `interval=15` (every 15 frames ≈ 4Hz). At that resolution the
    /// touchdown can fall between two samples and we lose the exact VS.
    ///
    /// This stream is minimal (32 bytes: SIM_ON_GROUND, VERTICAL_SPEED,
    /// RADIO_HEIGHT, G_FORCE) and subscribes with `interval=1` — every
    /// frame. At 60fps = 16ms resolution. It's what LandingToast uses.
    ///
    /// Cost: ~3-5% extra CPU (Q4 of the kickoff = accepted). The struct is
    /// 4 doubles = 32 bytes × 60 Hz = ~2 KB/s of SimConnect traffic.
    /// The dispatch handler only detects the 0→1 edge of SIM_ON_GROUND
    /// and stores the instantaneous VS — the remaining frames are ignored with
    /// an early return.
    const DEFINE_ID_TOUCHDOWN: u32 = 3;
    const REQUEST_ID_TOUCHDOWN: u32 = 3;
    /// (19/10) Stage 3A — own Tech Log: extra simvars in definitions
    /// SEPARATE from the main one. If one does not exist in the simulator, SimConnect
    /// invalidates only its definition and flight logging stays intact
    /// (putting an unknown simvar in the main one once left the watcher
    /// zombie). Brake temperatures and flap/gear speed warnings
    /// go in their own definitions in case they are missing in MSFS 2020.
    const DEFINE_ID_MX: u32 = 4;
    const REQUEST_ID_MX: u32 = 4;
    const DEFINE_ID_MX_BRAKES: u32 = 5;
    const REQUEST_ID_MX_BRAKES: u32 = 5;
    const DEFINE_ID_MX_WARN: u32 = 6;
    const REQUEST_ID_MX_WARN: u32 = 6;
    /// (21/10) FlyByWire parking brake: its lever lives in the local
    /// variable `L:A32NX_PARK_BRAKE_LEVER_POS` (the standard `BRAKE PARKING
    /// POSITION` simvar does not change on the FBW). Separate definition: if the simulator
    /// does not accept `L:` variables via SimConnect, only this one is lost.
    const DEFINE_ID_FBW_PB: u32 = 7;
    const REQUEST_ID_FBW_PB: u32 = 7;
    /// (02/11) Stage 5b — standard switches of the own Cockpit.
    const DEFINE_ID_COCKPIT: u32 = 8;
    const REQUEST_ID_COCKPIT: u32 = 8;
    /// L-vars read straight through SimConnect once a second: brake
    /// temperatures, the GSX gate subtitle and real tyre wear (`sim_lvars`).
    const DEFINE_ID_LVARS: u32 = 10;
    const REQUEST_ID_LVARS: u32 = 10;
    /// First client event id (own Cockpit).
    const COCKPIT_EVENT_BASE: u32 = 9000;
    /// -1 = no data, 0 = released, 1 = set.
    static FBW_PARK_BRAKE: std::sync::atomic::AtomicI8 = std::sync::atomic::AtomicI8::new(-1);
    /// The loaded aircraft is a FlyByWire (by its title).
    static AIRCRAFT_IS_FBW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    /// The loaded aircraft is the iniBuilds A350 (it publishes real tyre wear).
    static AIRCRAFT_IS_INI_A350: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    /// Parking brake to store in the track: the FBW lever's if it is
    /// an FBW and there is data; otherwise, the standard simvar.
    fn effective_parking_brake(sim_value: f64) -> bool {
        use std::sync::atomic::Ordering;
        if AIRCRAFT_IS_FBW.load(Ordering::Relaxed) {
            match FBW_PARK_BRAKE.load(Ordering::Relaxed) {
                1 => return true,
                0 => return false,
                _ => {}
            }
        }
        sim_value >= 0.5
    }
    /// Arbitrary local ID for the "Pause" event — only we
    /// use this ID within the process, it doesn't clash with anything.
    const EVENT_ID_PAUSE: u32 = 100;
    /// (02/11) "Sim" event: 1 = flight loaded, 0 = in the menu (startup
    /// sequence: steps that wait for the aircraft to be loaded).
    const EVENT_ID_SIM: u32 = 101;
    /// Field definition for the parkings of an AIRPORT (v0.1.26).
    /// AddToFacilityDefinition is called once with this ID; MSFS
    /// remembers it and uses it for all subsequent RequestFacilityData calls.
    const DEFINE_ID_AIRPORT_PARKING: u32 = 200;

    /// How many ticks of gs < 1 kt we must see in `Landed` before
    /// closing the flight if the engines have not shut down. Fallback for
    /// gliders and aircraft whose MSFS engine definition does not translate
    /// to `ENG COMBUSTION` (electric helicopters, odd ULMs).
    ///
    /// (v1.1.4) The watcher now runs at ~4Hz (SIM_FRAME, interval=15),
    /// so 90 seconds = 360 ticks.
    const LANDED_IDLE_TIMEOUT_TICKS: u32 = 360;

    /// (v1.1.4) Approximate sampling rate in Hz — used to
    /// convert ticks⇔seconds in watcher calculations.
    const TICKS_PER_SECOND: u32 = 4;
    /// Ticks between each persist of live position + track point. ~10s
    /// same as before (10 ticks at 1Hz).
    const PERSIST_INTERVAL_TICKS: u32 = 10 * TICKS_PER_SECOND;
    /// (v4.18.0) ACCELERATED track cadence when the aircraft is ROLLING on
    /// the ground (on_ground + gs ≥ 2 kt): one point every 2 s ≈ 15-20 m while taxiing
    /// → the trace follows the taxiways with VATSIM-Radar-style precision.
    /// With 10 s the corners came out angular and impossible to smooth without
    /// falsifying (reported bug). In the air the 10 s is kept (at 450 kt
    /// that is dense enough) and also when stopped at the gate (the pre-departure
    /// buffer keeps its ~40 min window).
    const GROUND_MOVING_PERSIST_TICKS: u32 = 2 * TICKS_PER_SECOND;
    /// (v5.3.4) Minimum grace after the fuel cutoff before closing
    /// the flight: ~25s. Gives time for engine spool-down and for the pilot to
    /// set the parking brake AFTER cutting fuel. On aircraft that do NOT
    /// report `TURB ENG N2` (e.g. PMDG) the close fired at the exact instant
    /// of the fuel cutoff (`ENG COMBUSTION`→0); with this grace it waits.
    const ENGINES_OFF_GRACE_TICKS: u32 = 25 * TICKS_PER_SECOND;
    /// How many ticks between each `flight://current` emit to the frontend.
    /// Without throttling, 4Hz floods the UI; with 4 ticks we emit about every ~1s,
    /// which is the same as before from the user's point of view.
    const EMIT_INTERVAL_TICKS: u32 = TICKS_PER_SECOND;

    /// State machine to detect the full OOOI cycle:
    /// `OnGround → BlockOut → Airborne → Landed → OnGround`.
    ///
    /// Change v0.1.22: added `Landed` so the flight is not closed on the
    /// runway; the real close happens at engine shutdown.
    /// Change v0.1.23: added `BlockOut` to start the flight when
    /// releasing the parking brake (push-back) instead of at takeoff.
    /// `flight_time_s` is now real block-to-block — it includes taxi
    /// out, takeoff roll, flight, taxi in.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum FlightPhase {
        Disconnected,
        OnGround,
        /// OUT event fired: brake released + engines running on the
        /// ground. `start_flight()` has already been called. We wait for takeoff
        /// or engine shutdown (departure cancellation).
        BlockOut,
        Airborne,
        /// Touchdown completed, taxiing to the gate. The flight remains
        /// open in the DB. Waits for engine shutdown (or idle timeout).
        Landed,
    }

    /// (05/11) First phase on connect. "Airborne" is only believed if the
    /// position is real: while loading, MSFS 2024 leaves the aircraft at (0, 90) at
    /// 101,932 ft and 533 kt, and that opened a ghost flight that "landed" at
    /// 0 fpm when the aircraft appeared in its place. It stays without a phase until then.
    fn phase_on_connect(on_ground: bool, position_seems_real: bool) -> FlightPhase {
        match (on_ground, position_seems_real) {
            (true, _) => FlightPhase::OnGround,
            (false, true) => FlightPhase::Airborne,
            (false, false) => FlightPhase::Disconnected,
        }
    }

    /// Pending state of a gate request via the Facility Data
    /// API (v0.1.26). Created when we call `RequestFacilityData`
    /// for the origin airport (OUT/preflight) or destination (IN),
    /// filled in with each `RECV_FACILITY_DATA` event, and
    /// processed on `RECV_FACILITY_DATA_END`.
    ///
    /// (v3.0.0) `flight_id` is an `Option`: "preflight" requests are
    /// fired BEFORE the OUT (when the watcher detects the aircraft at
    /// the gate with engines off), so there is no flight_id yet.
    /// The result is stored in the SharedState (`current_gate`)
    /// so the UI shows it and then, at OUT, we copy it to
    /// `flight_log.departure_gate`.
    struct PendingGate {
        flight_id: Option<i64>,
        /// "departure" | "arrival" | "preflight"
        role: &'static str,
        player_lat: f64,
        player_lon: f64,
        airport_icao: String,
        /// (v3.4.5) Airport center in absolute coordinates
        /// (degrees). Populated on receiving the first
        /// `SIMCONNECT_RECV_FACILITY_DATA` with type=AIRPORT.
        /// The absolute coordinates of each parking are computed
        /// as airport_center + bias_offset.
        airport_lat: Option<f64>,
        airport_lon: Option<f64>,
        parkings: Vec<ParkingSpot>,
    }

    /// A TAXI_PARKING entry parsed from the buffer of
    /// SIMCONNECT_RECV_FACILITY_DATA. Expected buffer layout
    /// (order of AddToFacilityDefinition — v3.4.5):
    ///   [i32 TYPE enum] [i32 NAME enum] [u32 NUMBER] [i32 SUFFIX]
    ///   [f32 BIAS_X] [f32 BIAS_Z]
    /// Total 4×6 = 24 bytes (types from the SDK's TAXI_PARKING table).
    ///
    /// `BIAS_X` (east) and `BIAS_Z` (north) are offsets in METERS
    /// from the airport reference — to convert them to degrees:
    ///   d_lat = bias_z / 111_320
    ///   d_lon = bias_x / (111_320 * cos(airport_lat_rad))
    #[derive(Debug, Clone)]
    struct ParkingSpot {
        /// SIMCONNECT_AIRPORT_PARKING_TYPE — parking category
        /// (GATE_SMALL/MEDIUM/HEAVY, RAMP_GA, CARGO, MIL, DOCK_GA…).
        /// We use it to decide the "Gate" vs "Ramp" vs "Stand" prefix.
        type_id: u32,
        /// SIMCONNECT_AIRPORT_PARKING_NAME — letter or cardinal of the
        /// parking. 13..=38 are GATE_A..GATE_Z; 2..=10 are
        /// PARKING/N_PARKING/NE_PARKING/…; 11=generic GATE; 12=DOCK.
        name_id: u32,
        number: u32,
        suffix: u32,
        /// (v3.4.5) BIAS_X — east offset in meters from the airport
        /// center. NOTE: we used to read LATITUDE directly but
        /// SimConnect rejected it with DATA_ERROR — TAXI_PARKING does not
        /// have those fields in the MSFS 2020 SDK.
        bias_x: f64,
        /// BIAS_Z — north offset in meters from the airport reference.
        bias_z: f64,
    }

    impl ParkingSpot {
        /// (v3.0.0) Human-readable format — "A34" / "B12" / "Stand 3" /
        /// "Ramp 4". Before (v2.x) we only read `NAME` and
        /// interpreted it as TYPE, which gave a generic "Stand · 341° 855m".
        /// Now we separate TYPE (category) and NAME (letter),
        /// and format it the way the sim does:
        ///   · GATE_A..GATE_Z + number  →  "A34", "C7B"
        ///   · generic GATE + number    →  "Gate 5"
        ///   · cardinal PARKING         →  "NE Parking 12"
        ///   · RAMP/DOCK_GA             →  "Ramp 4" / "Dock 2"
        fn display_name(&self) -> String {
            // Letter of the NAME enum (12..=37 = GATE_A..GATE_Z, SDK table).
            let letter_from_name: Option<char> = match self.name_id {
                n if (12..=37).contains(&n) => {
                    Some((b'A' + (n - 12) as u8) as char)
                }
                _ => None,
            };
            // Optional suffix (1=A, 2=B…).
            let suffix_char: String = match self.suffix {
                n if (1..=26).contains(&n) => {
                    ((b'A' + (n as u8 - 1)) as char).to_string()
                }
                _ => String::new(),
            };

            // 1) Gates with an explicit letter in NAME → "A34" / "C7B".
            if let Some(letter) = letter_from_name {
                if self.number == 0 && suffix_char.is_empty() {
                    return format!("Gate {}", letter);
                }
                return format!("{}{}{}", letter, self.number, suffix_char);
            }

            // 2) Prefix from the NAME enum (cardinals + generics).
            let name_prefix = match self.name_id {
                1 => "Parking",
                2 => "N Parking",
                3 => "NE Parking",
                4 => "E Parking",
                5 => "SE Parking",
                6 => "S Parking",
                7 => "SW Parking",
                8 => "W Parking",
                9 => "NW Parking",
                10 => "Gate",
                11 => "Dock",
                _ => "",
            };

            // 3) If NAME told us nothing useful, we use TYPE as a fallback.
            let prefix = if !name_prefix.is_empty() {
                name_prefix.to_string()
            } else {
                match self.type_id {
                    1..=4 | 14 => "Ramp".to_string(), // RAMP_GA* (14 = RAMP_GA_EXTRA)
                    5 => "Cargo".to_string(),          // RAMP_CARGO
                    6 | 7 => "Military".to_string(),   // RAMP_MIL_*
                    8..=10 | 15 => "Gate".to_string(), // GATE_SMALL/MED/HEAVY (15 = GATE_EXTRA)
                    11 => "Dock".to_string(),          // DOCK_GA
                    12 => "Fuel".to_string(),
                    13 => "Vehicles".to_string(),
                    _ => "Stand".to_string(),
                }
            };

            if self.number == 0 && suffix_char.is_empty() {
                prefix
            } else {
                format!("{} {}{}", prefix, self.number, suffix_char)
            }
        }
    }

    #[cfg(test)]
    mod parking_name_tests {
        use super::ParkingSpot;

        fn spot(type_id: u32, name_id: u32, number: u32, suffix: u32) -> ParkingSpot {
            ParkingSpot { type_id, name_id, number, suffix, bias_x: 0.0, bias_z: 0.0 }
        }

        /// NAME/TYPE values from the SDK's TAXI_PARKING table (NONE = 0).
        #[test]
        fn names_follow_the_sdk_numbering() {
            assert_eq!(spot(9, 12, 34, 0).display_name(), "A34"); // GATE_A
            assert_eq!(spot(10, 37, 7, 2).display_name(), "Z7B"); // GATE_Z, suffix B
            assert_eq!(spot(8, 10, 5, 0).display_name(), "Gate 5"); // GATE
            assert_eq!(spot(1, 3, 12, 0).display_name(), "NE Parking 12");
            assert_eq!(spot(5, 0, 4, 0).display_name(), "Cargo 4"); // RAMP_CARGO, no name
            assert_eq!(spot(2, 0, 3, 0).display_name(), "Ramp 3"); // RAMP_GA_SMALL
        }
    }

    // (v4.22.0) `RestoreCheck` + `restore_is_stale` removed — restore
    // validation is now done via distance+time inside
    // `close_stale_open_flights` and the reconnection flow (v2.0.4+);
    // this copy was left orphaned with no callers.

    /// Main loop — runs in a dedicated blocking thread.
    /// Pattern: try_connect → poll loop → on disconnect, sleep + retry.
    pub fn run_loop(pool: SqlitePool, app: AppHandle, state: SharedState) {
        let lib = unsafe {
            match sc::SimConnectLib::load() {
                Ok(l) => l,
                Err(e) => {
                    tracing::info!(
                        target: "simconnect",
                        "SimConnect.dll not available — falling back to process+SimBrief: {e:#}"
                    );
                    return;
                }
            }
        };
        tracing::info!(target: "simconnect", "SimConnect.dll cargada OK");

        loop {
            match try_connect_and_pump(&lib, &pool, &app, &state) {
                Ok(()) => {
                    tracing::info!(target: "simconnect", "ciclo limpio — reintentando en 10s");
                }
                Err(e) => {
                    tracing::debug!(target: "simconnect", "cycle failed: {e:#}");
                }
            }
            // (v6.2.2) The sim session ended (QUIT / disconnect / loading screen
            // when returning to the menu): closes any flight that landed
            // but was left open, so it appears in the FlightBook without waiting
            // for the app to restart.
            finalize_landed_open_sync(&pool, &app);
            // Mark as disconnected and emit an event to the frontend.
            mark_disconnected(&app, &state);
            std::thread::sleep(Duration::from_secs(10));
        }
    }

    /// (02/11) Stage 5b — sends the own Cockpit's commands: each event
    /// is associated once per connection and goes to the user's aircraft.
    fn send_cockpit_commands(
        lib: &sc::SimConnectLib,
        handle: sc::HANDLE,
        events: &mut std::collections::HashMap<&'static str, u32>,
    ) {
        let cmds = crate::cockpit_std::take_queue();
        if cmds.is_empty() {
            return;
        }
        let (Some(map), Some(transmit)) = (lib.MapClientEventToSimEvent, lib.TransmitClientEvent) else {
            tracing::warn!(target: "cockpit", "this SimConnect.dll does not allow sending events: {} command(s) lost", cmds.len());
            return;
        };
        for (name, data) in cmds {
            let id = match events.get(name) {
                Some(id) => *id,
                None => {
                    let id = COCKPIT_EVENT_BASE + events.len() as u32;
                    let cname = sc::cstr(name);
                    let hr = unsafe { map(handle, id, cname.as_ptr()) };
                    if !sc::succeeded(hr) {
                        tracing::warn!(target: "cockpit", "MapClientEventToSimEvent {name} failed (0x{hr:08x})");
                        continue;
                    }
                    events.insert(name, id);
                    id
                }
            };
            let hr = unsafe {
                transmit(
                    handle,
                    SIMCONNECT_OBJECT_ID_USER,
                    id,
                    data,
                    sc::SIMCONNECT_GROUP_PRIORITY_HIGHEST,
                    sc::SIMCONNECT_EVENT_FLAG_GROUPID_IS_PRIORITY,
                )
            };
            if sc::succeeded(hr) {
                tracing::info!(target: "cockpit", "evento {name} ({data})");
            } else {
                tracing::warn!(target: "cockpit", "TransmitClientEvent {name} failed (0x{hr:08x})");
            }
        }
    }

    fn mark_disconnected(app: &AppHandle, state: &SharedState) {
        crate::cockpit_std::disconnected();
        crate::mx::failures::disconnected();
        crate::launch_flow::sim_disconnected();
        // Brief spinlock on the async lock — the blocking thread
        // can't await, so `try_lock` in a short loop. If
        // the lock is still busy after 50 attempts, we let it go
        // (the next cycle will try again).
        //
        // (v3.0.0) Clears ALL the fields derived from the connection
        // — including `phase_label`, which used to keep the last
        // value ("cruise", "approach"…) when MSFS crashed. Now
        // the UI sees `phaseLabel = null` + `simconnectConnected = false`
        // and the "Flying now" badge disappears or falls back to the
        // process-only fallback.
        for _ in 0..50 {
            if let Ok(mut guard) = state.try_lock() {
                guard.status.simconnect_connected = false;
                guard.status.current_lat = None;
                guard.status.current_lon = None;
                guard.status.current_alt_ft = None;
                guard.status.current_ground_speed_kt = None;
                guard.status.current_heading_deg = None;
                guard.status.on_ground = None;
                guard.status.phase_label = None;
                guard.status.current_gate = None;
                guard.status.current_airport_icao = None;
                let snapshot = guard.status.clone();
                drop(guard);
                let _ = app.emit("flight://current", &snapshot);
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// (v6.2.2) Finalizes the flights that ALREADY landed (have `landing_fpm`)
    /// but were left OPEN, WHEN the sim session ENDS — not only on
    /// startup. Covers Héctor's real case: lands and exits to the menu without
    /// shutting down the engines (neither the ENGINE SHUTDOWN close nor the 90s
    /// IDLE TIMEOUT fires). Before, the flight stayed INVISIBLE in the FlightBook
    /// until the next startup; now it is closed as soon as the sim sends QUIT
    /// or the heartbeat is lost (loading screen when returning to the menu), so it
    /// appears without restarting the app. Only touches rows with `landing_fpm` → a
    /// flight that is truly in the air is never closed here. Runs in an
    /// ephemeral runtime because this thread is blocking (it can't `await`).
    fn finalize_landed_open_sync(pool: &SqlitePool, app: &AppHandle) {
        let n = std::thread::scope(|s| {
            s.spawn(|| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .ok()?;
                rt.block_on(async {
                    crate::flight_log::finalize_landed_open_flights(pool)
                        .await
                        .ok()
                })
            })
            .join()
            .ok()
            .flatten()
        });
        if let Some(n) = n {
            if n > 0 {
                tracing::info!(
                    target: "simconnect",
                    "finalized {} landed flight(s) when the sim session closed",
                    n
                );
                let _ = app.emit("flightlog://changed", ());
            }
        }
    }

    fn try_connect_and_pump(
        lib: &sc::SimConnectLib,
        pool: &SqlitePool,
        app: &AppHandle,
        state: &SharedState,
    ) -> anyhow::Result<()> {
        // Open
        let mut handle: sc::HANDLE = ptr::null_mut();
        let app_name = sc::cstr("SimFleet");
        let hr = unsafe {
            (lib.Open)(
                &mut handle,
                app_name.as_ptr(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                SIMCONNECT_OPEN_CONFIGINDEX_LOCAL,
            )
        };
        if !sc::succeeded(hr) {
            anyhow::bail!("SimConnect_Open failed (HRESULT 0x{:08x})", hr);
        }
        if handle.is_null() {
            anyhow::bail!("SimConnect_Open returned a null handle");
        }
        tracing::info!(target: "simconnect", "Open OK — connected to MSFS");

        // Cleanup guaranteed on exit.
        struct Guard<'a> {
            lib: &'a sc::SimConnectLib,
            handle: sc::HANDLE,
        }
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                if !self.handle.is_null() {
                    unsafe {
                        (self.lib.Close)(self.handle);
                    }
                }
            }
        }
        let _guard = Guard { lib, handle };

        // Add data definitions — order matches AircraftData.
        let units_deg = sc::cstr("degrees");
        let units_feet = sc::cstr("feet");
        let units_knots = sc::cstr("knots");
        let units_bool = sc::cstr("bool");
        let units_fpm = sc::cstr("feet per minute");
        let units_pounds = sc::cstr("pounds");
        // (v3.6.7 N2) "feet per second" for PLANE TOUCHDOWN NORMAL VELOCITY.
        let units_fps = sc::cstr("feet per second");
        // (v3.7.0 Phase O) Units for the new VAS-aligned simvars.
        // SimConnect quirk: PITCH/BANK DEGREES come in RADIANS — the
        // "radians" unit is what the SDK accepts. "percent over 100"
        // for FLAPS/SPOILERS HANDLE gives a 0..1 fraction — we scale it when
        // consuming. "number" for G FORCE (multiplier). The xpdr
        // comes as a number.
        let units_radians = sc::cstr("radians");
        let units_pct_over_100 = sc::cstr("percent over 100");
        let units_number = sc::cstr("number");
        // (v4.0.0 — P4) Units for engine simvars.
        //   · "percent"          → N1/N2 (0..100, not the fraction).
        //   · "celsius"          → EGT / Oil Temp (more useful than Rankine).
        //   · "pounds per hour"  → Fuel Flow (PPH is the standard).
        //   · "psi"              → Oil Pressure (more readable than psf).
        let units_percent = sc::cstr("percent");
        let units_celsius = sc::cstr("celsius");
        let units_pph = sc::cstr("pounds per hour");
        let units_psi = sc::cstr("psi");
        // (v4.0.0 P7.7) "seconds" for ABSOLUTE TIME (replay detection).
        let units_seconds = sc::cstr("seconds");
        // (v4.0.0 P7.9) Units for weather AMBIENT.
        let units_millibars = sc::cstr("millibars");
        let units_meters = sc::cstr("meters");

        let names: &[(&str, &std::ffi::CStr)] = &[
            ("PLANE LATITUDE", units_deg.as_c_str()),
            ("PLANE LONGITUDE", units_deg.as_c_str()),
            ("PLANE ALTITUDE", units_feet.as_c_str()),
            // (v1.1.4) Indicated altitude — the aircraft's altimeter one.
            // The user reported that at FL400 the app showed 41,619 ft;
            // that difference is exactly what happens with PLANE ALTITUDE
            // (geometric MSL) vs INDICATED ALTITUDE (with QNH 29.92" at FL).
            ("INDICATED ALTITUDE", units_feet.as_c_str()),
            ("GROUND VELOCITY", units_knots.as_c_str()),
            ("SIM ON GROUND", units_bool.as_c_str()),
            // VERTICAL SPEED in feet/minute — we need it to
            // capture the touchdown FPM.
            ("VERTICAL SPEED", units_fpm.as_c_str()),
            // True airspeed — for max speed tracking
            // independent of wind.
            ("AIRSPEED TRUE", units_knots.as_c_str()),
            // (v1.1.4) True heading — rotates the aircraft icon
            // on the FlightBook live map.
            ("PLANE HEADING DEGREES TRUE", units_deg.as_c_str()),
            // Engine combustion 1..4 (v0.1.22) — bool 0/1 per engine.
            // For "all off" we sum the 4; on aircraft with
            // fewer than 4 engines the spare slots always read 0.0,
            // so the sum drops to 0 when the real engines
            // shut down. The OOOI flight close (on-block) depends on
            // this.
            ("ENG COMBUSTION:1", units_bool.as_c_str()),
            ("ENG COMBUSTION:2", units_bool.as_c_str()),
            ("ENG COMBUSTION:3", units_bool.as_c_str()),
            ("ENG COMBUSTION:4", units_bool.as_c_str()),
            // (v0.1.23) Parking brake — to detect OUT (block-out).
            // Brake release with engines running on the ground = OUT.
            // Real ACARS: "Out of gate".
            ("BRAKE PARKING POSITION", units_bool.as_c_str()),
            // (v0.1.25) Fuel total weight — captured at OUT and at IN
            // to report fuel consumption (kg) per flight.
            ("FUEL TOTAL QUANTITY WEIGHT", units_pounds.as_c_str()),
            // (v2.2.0) Pushback state — enum 0..3. Used to
            // label the "pushback" phase explicitly when GSX
            // (or the internal ATC) triggers it, instead of guessing
            // from a speed threshold.
            ("PUSHBACK STATE", units_bool.as_c_str()),
            // (v3.6.7 N2) REAL touchdown rate via a dedicated simvar.
            // MSFS updates it AT touchdown at frame resolution
            // (60Hz). Unit "feet per second" — multiply × 60 → fpm.
            // It's what LandingToast / Better Pushback / etc. use.
            //
            // Before, we computed VS from altitudes / time at 4Hz, which
            // averaged the flare + contact → gave values 2× the
            // real ones (-365 fpm when the real one was -188). This simvar is
            // the exact touchdown VS.
            ("PLANE TOUCHDOWN NORMAL VELOCITY", units_fps.as_c_str()),
            // ----------------------------------------------------------
            // (v3.7.0 — Phase O) VAS-aligned simvars. Same order as
            // the new fields in `AircraftData`.
            // ----------------------------------------------------------
            ("PLANE PITCH DEGREES", units_radians.as_c_str()),
            ("PLANE BANK DEGREES", units_radians.as_c_str()),
            ("G FORCE", units_number.as_c_str()),
            ("AIRSPEED INDICATED", units_knots.as_c_str()),
            ("FLAPS HANDLE PERCENT", units_pct_over_100.as_c_str()),
            ("GEAR HANDLE POSITION", units_bool.as_c_str()),
            ("SPOILERS HANDLE POSITION", units_pct_over_100.as_c_str()),
            ("LIGHT NAV", units_bool.as_c_str()),
            ("LIGHT BEACON", units_bool.as_c_str()),
            ("LIGHT TAXI", units_bool.as_c_str()),
            ("LIGHT LANDING", units_bool.as_c_str()),
            ("LIGHT STROBE", units_bool.as_c_str()),
            ("TRANSPONDER CODE:1", units_number.as_c_str()),
            // ----------------------------------------------------------
            // (v4.0.0 — P4) Engine metrics per slot 1..4 for the
            // P5 Performance modal. The order MUST match the fields of
            // the AircraftData struct (eng_n1_1..4, eng_n2_1..4,
            // egt_1..4, ff_pph_1..4, oil_temp_1..4, oil_press_1..4).
            // SimConnect copies the bytes in order — an offset here
            // breaks the alignment of ALL the following fields.
            // ----------------------------------------------------------
            ("TURB ENG N1:1", units_percent.as_c_str()),
            ("TURB ENG N1:2", units_percent.as_c_str()),
            ("TURB ENG N1:3", units_percent.as_c_str()),
            ("TURB ENG N1:4", units_percent.as_c_str()),
            ("TURB ENG N2:1", units_percent.as_c_str()),
            ("TURB ENG N2:2", units_percent.as_c_str()),
            ("TURB ENG N2:3", units_percent.as_c_str()),
            ("TURB ENG N2:4", units_percent.as_c_str()),
            ("GENERAL ENG EXHAUST GAS TEMPERATURE:1", units_celsius.as_c_str()),
            ("GENERAL ENG EXHAUST GAS TEMPERATURE:2", units_celsius.as_c_str()),
            ("GENERAL ENG EXHAUST GAS TEMPERATURE:3", units_celsius.as_c_str()),
            ("GENERAL ENG EXHAUST GAS TEMPERATURE:4", units_celsius.as_c_str()),
            ("ENG FUEL FLOW PPH:1", units_pph.as_c_str()),
            ("ENG FUEL FLOW PPH:2", units_pph.as_c_str()),
            ("ENG FUEL FLOW PPH:3", units_pph.as_c_str()),
            ("ENG FUEL FLOW PPH:4", units_pph.as_c_str()),
            ("ENG OIL TEMPERATURE:1", units_celsius.as_c_str()),
            ("ENG OIL TEMPERATURE:2", units_celsius.as_c_str()),
            ("ENG OIL TEMPERATURE:3", units_celsius.as_c_str()),
            ("ENG OIL TEMPERATURE:4", units_celsius.as_c_str()),
            ("ENG OIL PRESSURE:1", units_psi.as_c_str()),
            ("ENG OIL PRESSURE:2", units_psi.as_c_str()),
            ("ENG OIL PRESSURE:3", units_psi.as_c_str()),
            ("ENG OIL PRESSURE:4", units_psi.as_c_str()),
            // ----------------------------------------------------------
            // (v4.0.0 P7.7) Replay/Slew detection. Same order as the
            // fields of the AircraftData struct.
            // ----------------------------------------------------------
            ("SIMULATION RATE", units_number.as_c_str()),
            ("IS SLEW ACTIVE", units_bool.as_c_str()),
            ("ABSOLUTE TIME", units_seconds.as_c_str()),
            // (v4.0.0 P7.7 iter 2) External replay (3rd-party Flight Recorder).
            ("IS LATITUDE LONGITUDE FREEZE ON", units_bool.as_c_str()),
            ("IS ALTITUDE FREEZE ON", units_bool.as_c_str()),
            ("IS ATTITUDE FREEZE ON", units_bool.as_c_str()),
            // (v4.0.0 P7.8) AGL for derive_scoring_phase.
            ("PLANE ALT ABOVE GROUND", units_feet.as_c_str()),
            // (v4.0.0 P7.9) Weather AMBIENT — order = the struct's fields.
            ("AMBIENT WIND DIRECTION", units_deg.as_c_str()),
            ("AMBIENT WIND VELOCITY", units_knots.as_c_str()),
            ("AMBIENT TEMPERATURE", units_celsius.as_c_str()),
            ("AMBIENT PRESSURE", units_millibars.as_c_str()),
            ("AMBIENT VISIBILITY", units_meters.as_c_str()),
            ("AMBIENT PRECIP STATE", units_number.as_c_str()),
            // (v3.21.0) Stall warning — at the end, same as in the struct.
            ("STALL WARNING", units_bool.as_c_str()),
            // (v3.26.0 P7.10) Damage/overstress warnings — same order as
            // the overspeed_warning / oil_press_warning fields of the struct.
            ("OVERSPEED WARNING", units_bool.as_c_str()),
            ("WARNING OIL PRESSURE", units_bool.as_c_str()),
        ];

        for (name, units) in names {
            let n = sc::cstr(name);
            let hr = unsafe {
                (lib.AddToDataDefinition)(
                    handle,
                    DEFINE_ID_AIRCRAFT,
                    n.as_ptr(),
                    units.as_ptr(),
                    SIMCONNECT_DATATYPE_FLOAT64,
                    0.0,
                    u32::MAX, // SIMCONNECT_UNUSED — Datum ID auto
                )
            };
            note_sent(lib, handle, &format!("AddToDataDefinition[AIRCRAFT] '{name}'"));
            if !sc::succeeded(hr) {
                anyhow::bail!("AddToDataDefinition '{}' failed (0x{:08x})", name, hr);
            }
        }
        tracing::info!(
            target: "simconnect",
            "data definitions registradas ({} simvars)",
            names.len()
        );

        // (v1.1.4) Subscribe to SIM_FRAME with interval=15 — that is ~4Hz
        // at the typical 60fps of MSFS (one sample every ~250ms). We moved from the
        // previous SECOND (1Hz) to 4Hz because the user reported
        // that the landing FPM read -103 when the real one was -300:
        // at 1Hz the sample probably fell in the flare (just before
        // touchdown) or post-touchdown, missing the peak. With 4Hz
        // we have 4× more resolution to capture the exact moment.
        let hr = unsafe {
            (lib.RequestDataOnSimObject)(
                handle,
                REQUEST_ID_AIRCRAFT,
                DEFINE_ID_AIRCRAFT,
                SIMCONNECT_OBJECT_ID_USER,
                SIMCONNECT_PERIOD_SIM_FRAME,
                SIMCONNECT_DATA_REQUEST_FLAG_DEFAULT,
                0,
                15,
                0,
            )
        };
        note_sent(lib, handle, "RequestDataOnSimObject[AIRCRAFT]");
        if !sc::succeeded(hr) {
            anyhow::bail!("RequestDataOnSimObject failed (0x{:08x})", hr);
        }

        // (v3.5.0) Aircraft meta strings — TITLE, ATC TYPE,
        // ATC AIRLINE, ATC ID. STRING256 each. The order **must
        // match** the layout of `AircraftMeta` above.
        //
        // The user explicitly asked us to stop depending on
        // external APIs (SimBrief) or folder names to
        // identify the aircraft: these are the CANONICAL SimConnect
        // variables, the same ones MSFS exposes to the ATC pilot.
        //
        // - `ATC ID` replaces `ATC TAIL NUMBER` (deprecated in MSFS
        //   2024); in MSFS 2020 both are equal, so using
        //   `ATC ID` is portable.
        // - `TITLE` is the internal livery path (e.g. "Asobo A320
        //   Neo Iberia"); useful when the user wants to tell
        //   liveries apart. It also serves to derive the "model" because
        //   the `ATC MODEL` simvar **does not exist** in the SDK (rejected
        //   with DEFINITION_ERROR + DATA_ERROR — the app falls into a zombie
        //   state afterwards).
        //
        // IMPORTANT NOTE about `UnitsName`: the SDK documents NULL
        // for string types. We use `ptr::null()` directly instead of
        // a pointer to an empty string — SimConnect seemed to accept
        // "" but the safe path is null.
        let meta_names = &[
            "TITLE",
            "ATC TYPE",
            "ATC AIRLINE",
            "ATC ID",
        ];
        let mut meta_defs_ok = true;
        for name in meta_names {
            let n = sc::cstr(name);
            let hr = unsafe {
                (lib.AddToDataDefinition)(
                    handle,
                    DEFINE_ID_AIRCRAFT_META,
                    n.as_ptr(),
                    ptr::null(),
                    sc::SIMCONNECT_DATATYPE_STRING256,
                    0.0,
                    u32::MAX,
                )
            };
            note_sent(lib, handle, &format!("AddToDataDefinition[META] '{name}'"));
            if !sc::succeeded(hr) {
                tracing::warn!(
                    target: "simconnect",
                    "AddToDataDefinition meta '{}' failed (0x{:08x}); aircraft meta disabled",
                    name, hr
                );
                meta_defs_ok = false;
                break;
            }
        }
        if meta_defs_ok {
            // PERIOD_SECOND + FLAG_DEFAULT — emitted every second
            // regardless of changes. A payload of 1280 bytes/s is
            // negligible compared to typical SimConnect bandwidth.
            // We need continuous emission to guarantee that after
            // a `start_flight()` (created with title=None due to a timing
            // race between the meta dispatch and the OUT callsite)
            // the next dispatch within <1s persists the strings via
            // `update_aircraft_meta`.
            let hr = unsafe {
                (lib.RequestDataOnSimObject)(
                    handle,
                    REQUEST_ID_AIRCRAFT_META,
                    DEFINE_ID_AIRCRAFT_META,
                    SIMCONNECT_OBJECT_ID_USER,
                    SIMCONNECT_PERIOD_SECOND,
                    SIMCONNECT_DATA_REQUEST_FLAG_DEFAULT,
                    0,
                    0,
                    0,
                )
            };
            note_sent(lib, handle, "RequestDataOnSimObject[META]");
            if !sc::succeeded(hr) {
                tracing::warn!(
                    target: "simconnect",
                    "RequestDataOnSimObject meta failed (0x{:08x})",
                    hr
                );
            } else {
                tracing::info!(
                    target: "simconnect",
                    "AircraftMeta subscribed (TITLE, ATC TYPE, AIRLINE, ID) — emit every 1s (FLAG_DEFAULT)"
                );
            }
        }

        // (v4.0.0 P7.6b) Stream B — frame-exact touchdown.
        //
        // 4 vars in a minimal struct (32 bytes). Subscribed with
        // `interval=1` → every simulator frame. At 60fps = 16ms
        // resolution, enough to capture the exact edge of
        // SIM ON GROUND and read the instantaneous touchdown VS.
        //
        // This stream is processed in a separate branch of the dispatch
        // handler (check `request_id == REQUEST_ID_TOUCHDOWN`).
        let touchdown_names: &[(&str, &std::ffi::CStr)] = &[
            ("SIM ON GROUND", units_bool.as_c_str()),
            ("VERTICAL SPEED", units_fpm.as_c_str()),
            ("RADIO HEIGHT", units_feet.as_c_str()),
            ("G FORCE", units_number.as_c_str()),
        ];
        let mut touchdown_defs_ok = true;
        for (name, unit) in touchdown_names.iter() {
            let cname = sc::cstr(name);
            let hr = unsafe {
                (lib.AddToDataDefinition)(
                    handle,
                    DEFINE_ID_TOUCHDOWN,
                    cname.as_ptr(),
                    unit.as_ptr(),
                    sc::SIMCONNECT_DATATYPE_FLOAT64,
                    0.0,
                    u32::MAX,
                )
            };
            note_sent(lib, handle, &format!("AddToDataDefinition[TOUCHDOWN] '{name}'"));
            if !sc::succeeded(hr) {
                tracing::warn!(
                    target: "simconnect",
                    "AddToDataDefinition touchdown '{}' failed (0x{:08x}); stream B disabled",
                    name, hr
                );
                touchdown_defs_ok = false;
                break;
            }
        }
        if touchdown_defs_ok {
            // SIM_FRAME interval=1 — emit every frame. DEFAULT flag
            // (emit always, no filtering by changes — SIM ON GROUND
            // rarely changes, we want the exact edge).
            let hr = unsafe {
                (lib.RequestDataOnSimObject)(
                    handle,
                    REQUEST_ID_TOUCHDOWN,
                    DEFINE_ID_TOUCHDOWN,
                    SIMCONNECT_OBJECT_ID_USER,
                    SIMCONNECT_PERIOD_SIM_FRAME,
                    SIMCONNECT_DATA_REQUEST_FLAG_DEFAULT,
                    0,
                    1, // interval=1 → every frame
                    0,
                )
            };
            note_sent(lib, handle, "RequestDataOnSimObject[TOUCHDOWN]");
            if !sc::succeeded(hr) {
                tracing::warn!(
                    target: "simconnect",
                    "RequestDataOnSimObject touchdown failed (0x{:08x})",
                    hr
                );
            } else {
                tracing::info!(
                    target: "simconnect",
                    "Touchdown stream subscribed (SIM_FRAME interval=1) — frame-exact FPM capture"
                );
            }
        }

        // (19/10) Stage 3A — Tech Log definitions (separate from the
        // main one: a failure here does not affect the flight log).
        {
            let u = |s: &str| sc::cstr(s);
            let groups: [(u32, u32, &str, Vec<(&str, std::ffi::CString)>); 4] = [
                (
                    DEFINE_ID_MX,
                    REQUEST_ID_MX,
                    "MX",
                    vec![
                        ("AIRSPEED MACH", u("mach")),
                        ("FLAPS HANDLE INDEX", u("number")),
                        ("GEAR TOTAL PCT EXTENDED", u("percent over 100")),
                        ("TURB ENG REVERSE NOZZLE PERCENT:1", u("percent")),
                        ("TURB ENG REVERSE NOZZLE PERCENT:2", u("percent")),
                        ("LEFT WHEEL RPM", u("rpm")),
                        ("RIGHT WHEEL RPM", u("rpm")),
                        ("APU PCT RPM", u("percent")),
                        ("TOTAL WEIGHT", u("pounds")),
                        ("VELOCITY BODY X", u("feet per second")),
                        ("VELOCITY BODY Z", u("feet per second")),
                        ("ON ANY RUNWAY", u("bool")),
                        ("AMBIENT TEMPERATURE", u("celsius")),
                        ("SPOILERS HANDLE POSITION", u("percent")),
                    ],
                ),
                (
                    DEFINE_ID_MX_BRAKES,
                    REQUEST_ID_MX_BRAKES,
                    "MX_BRAKES",
                    vec![
                        ("BRAKE LEFT TEMPERATURE", u("celsius")),
                        ("BRAKE RIGHT TEMPERATURE", u("celsius")),
                    ],
                ),
                (
                    DEFINE_ID_MX_WARN,
                    REQUEST_ID_MX_WARN,
                    "MX_WARN",
                    vec![
                        ("FLAP SPEED EXCEEDED", u("bool")),
                        ("GEAR SPEED EXCEEDED", u("bool")),
                    ],
                ),
                (
                    DEFINE_ID_FBW_PB,
                    REQUEST_ID_FBW_PB,
                    "FBW_PB",
                    vec![("L:A32NX_PARK_BRAKE_LEVER_POS", u("number"))],
                ),
            ];
            for (define_id, request_id, label, vars) in groups.iter() {
                let mut ok = true;
                for (name, unit) in vars.iter() {
                    let cname = sc::cstr(name);
                    let hr = unsafe {
                        (lib.AddToDataDefinition)(
                            handle,
                            *define_id,
                            cname.as_ptr(),
                            unit.as_ptr(),
                            SIMCONNECT_DATATYPE_FLOAT64,
                            0.0,
                            u32::MAX,
                        )
                    };
                    note_sent(lib, handle, &format!("AddToDataDefinition[{label}] '{name}'"));
                    if !sc::succeeded(hr) {
                        tracing::warn!(target: "simconnect", "AddToDataDefinition {label} '{name}' failed (0x{hr:08x}); {label} stream disabled");
                        ok = false;
                        break;
                    }
                }
                if ok {
                    let hr = unsafe {
                        (lib.RequestDataOnSimObject)(
                            handle,
                            *request_id,
                            *define_id,
                            SIMCONNECT_OBJECT_ID_USER,
                            SIMCONNECT_PERIOD_SIM_FRAME,
                            SIMCONNECT_DATA_REQUEST_FLAG_DEFAULT,
                            0,
                            15,
                            0,
                        )
                    };
                    note_sent(lib, handle, &format!("RequestDataOnSimObject[{label}]"));
                    if !sc::succeeded(hr) {
                        tracing::warn!(target: "simconnect", "RequestDataOnSimObject {label} failed (0x{hr:08x})");
                    }
                }
            }
            tracing::info!(target: "simconnect", "Tech Log: flujos MX / MX_BRAKES / MX_WARN / FBW_PB registrados");
        }

        // (02/11) Stage 5b — own Cockpit: standard switches every
        // second (separate: if one doesn't exist, only this is lost).
        {
            let mut ok = true;
            for (name, unit) in crate::cockpit_std::sim_vars() {
                let (cname, cunit) = (sc::cstr(name), sc::cstr(unit));
                let hr = unsafe {
                    (lib.AddToDataDefinition)(
                        handle,
                        DEFINE_ID_COCKPIT,
                        cname.as_ptr(),
                        cunit.as_ptr(),
                        SIMCONNECT_DATATYPE_FLOAT64,
                        0.0,
                        u32::MAX,
                    )
                };
                note_sent(lib, handle, &format!("AddToDataDefinition[COCKPIT] '{name}'"));
                if !sc::succeeded(hr) {
                    tracing::warn!(target: "simconnect", "AddToDataDefinition COCKPIT '{name}' failed (0x{hr:08x}); own Cockpit has no readings");
                    ok = false;
                    break;
                }
            }
            if ok {
                let hr = unsafe {
                    (lib.RequestDataOnSimObject)(
                        handle,
                        REQUEST_ID_COCKPIT,
                        DEFINE_ID_COCKPIT,
                        SIMCONNECT_OBJECT_ID_USER,
                        SIMCONNECT_PERIOD_SECOND,
                        SIMCONNECT_DATA_REQUEST_FLAG_DEFAULT,
                        0,
                        0,
                        0,
                    )
                };
                note_sent(lib, handle, "RequestDataOnSimObject[COCKPIT]");
                if !sc::succeeded(hr) {
                    tracing::warn!(target: "simconnect", "RequestDataOnSimObject COCKPIT failed (0x{hr:08x})");
                }
            }
        }
        // Events already associated on this connection (name → id).
        let mut cockpit_events: std::collections::HashMap<&'static str, u32> = std::collections::HashMap::new();

        // (v0.1.25) Subscribe to the "Pause" event so as not to count
        // paused time within the flight's block-time. The event
        // fires with dwData = 1 on pause and 0 on unpause.
        let event_pause_name = sc::cstr("Pause");
        let hr = unsafe {
            (lib.SubscribeToSystemEvent)(
                handle,
                EVENT_ID_PAUSE,
                event_pause_name.as_ptr(),
            )
        };
        note_sent(lib, handle, "SubscribeToSystemEvent 'Pause'");
        if !sc::succeeded(hr) {
            // Non-fatal: if the subscription fails we continue without pause
            // detection (pauses will count toward block time as before).
            tracing::warn!(
                target: "simconnect",
                "SubscribeToSystemEvent('Pause') failed (0x{:08x}); pause not detectable",
                hr
            );
        } else {
            tracing::info!(target: "simconnect", "evento 'Pause' suscrito OK");
        }
        let event_sim_name = sc::cstr("Sim");
        let hr = unsafe { (lib.SubscribeToSystemEvent)(handle, EVENT_ID_SIM, event_sim_name.as_ptr()) };
        note_sent(lib, handle, "SubscribeToSystemEvent 'Sim'");
        if !sc::succeeded(hr) {
            tracing::warn!(target: "simconnect", "SubscribeToSystemEvent('Sim') failed (0x{hr:08x})");
        }

        // (v0.1.26 / refactor v3.0.0) Defines the TAXI_PARKING fields
        // once. The AIRPORT hierarchy is built with
        // OPEN/CLOSE markers + the child's fields. The order is the order
        // in which MSFS writes the bytes in the event buffer.
        //
        // Field types from the official SDK. **v3.4.4 BUG FIX**: TAXI_PARKING
        // does NOT have direct LATITUDE/LONGITUDE as I assumed — SimConnect
        // rejects them with DATA_ERROR (code=20, sendID=31/32 in the user's
        // log). The absolute coordinates are computed like this:
        //   absolute_lat = airport.LATITUDE  + (parking.BIAS_Y / m_per_deg_lat)
        //   absolute_lon = airport.LONGITUDE + (parking.BIAS_X / m_per_deg_lon)
        // BIAS_X and BIAS_Y are offsets in METERS from the center of the
        // airport (X=east+, Y=north+).
        //
        //   AIRPORT level fields:
        //     LATITUDE   → FLOAT64 (degrees) — airport center
        //     LONGITUDE  → FLOAT64 (degrees) — airport center
        //
        //   TAXI_PARKING level fields:
        //     TYPE       → DWORD enum SIMCONNECT_AIRPORT_PARKING_TYPE
        //                  (RAMP_GA, GATE_SMALL/MED/HEAVY, DOCK_GA, …).
        //     NAME       → DWORD enum SIMCONNECT_AIRPORT_PARKING_NAME
        //                  (PARKING, N_PARKING…NW_PARKING, GATE, DOCK,
        //                   GATE_A…GATE_Z = 13..=38).
        //     NUMBER     → DWORD
        //     SUFFIX     → DWORD letter (0=none, 1=A...)
        //     BIAS_X     → FLOAT64 (meters east of airport center)
        //     BIAS_Y     → FLOAT64 (meters north of airport center)
        // (v3.4.6) **Pivot to GSX**: SimConnect Facility Data turned out
        // to be buggy/incomplete in the bundled MSFS 2020 DLL — 5
        // consecutive hotfixes uncovered different bugs
        // (nonexistent ATC MODEL, STRING256 type ID, RECV_ID_FACILITY
        // constants, LATITUDE/LONGITUDE in TAXI_PARKING, BIAS_Y). Each
        // fix uncovered the next one. The DLL is clearly incomplete
        // for this API.
        //
        // Decision: disable TAXI_PARKING completely. We keep
        // only AIRPORT (LATITUDE/LONGITUDE) as a sanity check of the
        // request flow. The gate name now comes from the GSX WASM module
        // via the Client Data Area `FSDT_GSX_AIRCRAFT_DATA` (set up
        // below).
        // (v4.2.0) RE-ENABLED TAXI_PARKING as a FALLBACK. The precise
        // gate still comes from the GSX INI (priority); but when
        // an airport has NO GSX profile, we request the parkings from
        // MSFS itself (where GSX also takes them from). The layout must
        // match the RECV_FACILITY_DATA parser EXACTLY:
        //   AIRPORT      → [f64 LATITUDE][f64 LONGITUDE]
        //   TAXI_PARKING → [i32 TYPE][i32 NAME][u32 NUMBER][i32 SUFFIX]
        //                  [f32 BIAS_X][f32 BIAS_Z]
        // (05/12) #31 — checked against the SDK's TAXI_PARKING table: the
        // north offset is BIAS_Z (there is no BIAS_Y, which made MSFS 2024
        // answer DATA_ERROR and drop the whole definition), both offsets are
        // FLOAT32, and NAME/TYPE start at NONE = 0 (GATE_A..GATE_Z = 12..37).
        // The older notes above (BIAS_Y, FLOAT64, 13..=38) are superseded.
        let mut facility_def_ok = false;
        if let Some(add_fac) = lib.AddToFacilityDefinition {
            let fields = &[
                "OPEN AIRPORT",
                "LATITUDE",
                "LONGITUDE",
                "OPEN TAXI_PARKING",
                "TYPE",
                "NAME",
                "NUMBER",
                "SUFFIX",
                "BIAS_X",
                // (05/12) BIAS_Z is the north offset: there is no BIAS_Y
                // (SDK table; MSFS 2024 rejected it with DATA_ERROR #31).
                "BIAS_Z",
                "CLOSE TAXI_PARKING",
                "CLOSE AIRPORT",
            ];
            let mut all_ok = true;
            for fname in fields {
                let cname = sc::cstr(fname);
                let hr = unsafe {
                    add_fac(handle, DEFINE_ID_AIRPORT_PARKING, cname.as_ptr())
                };
                note_sent(lib, handle, &format!("AddToFacilityDefinition '{fname}'"));
                if !sc::succeeded(hr) {
                    tracing::warn!(
                        target: "simconnect",
                        "AddToFacilityDefinition '{}' failed (0x{:08x}); real gates disabled",
                        fname,
                        hr
                    );
                    all_ok = false;
                    break;
                }
            }
            facility_def_ok = all_ok;
            if all_ok {
                tracing::info!(
                    target: "simconnect",
                    "AIRPORT/TAXI_PARKING facility definition registrada OK ({} fields)",
                    fields.len()
                );
            }
        } else {
            tracing::warn!(
                target: "simconnect",
                "SimConnect.dll no exporta AddToFacilityDefinition; gates reales deshabilitados"
            );
        }

        // (v3.4.7 → removed in v3.4.15) **GSX Client Data Area
        // discovery removed**. We tried 4 candidate CDA names
        // (`FSDT_GSX_AIRCRAFT_DATA`, `FSDT_GSX_MENU`,
        // `FSDT_GSX_PIPE_TO_PLANE`, `FSDT_GSX_BYPASS_PIN`) and all 4
        // returned an async `ILLEGAL_OPERATION` because GSX does not
        // publish those CDAs under those names in the current session.
        // That spammed 4 EXCEPTIONs/second to the log and never brought
        // any value — the working gates come from `gsx_parking.rs`,
        // which reads the INIs from disk. Cleaned up here.
        //
        // The dispatch handler for `SIMCONNECT_RECV_ID_CLIENT_DATA`
        // is kept (it does no harm) in case in a future iteration
        // we want to subscribe to a specific CDA.

        // Brake temperatures, the GSX gate subtitle and real tyre wear: L-vars
        // read straight through SimConnect once a second (see `sim_lvars`; it
        // replaces the MobiFlight bridge). If the simulator refuses one, only
        // these readings are lost.
        {
            let mut ok = true;
            for name in crate::sim_lvars::names() {
                let cname = sc::cstr(&name);
                let unit = sc::cstr("number");
                let hr = unsafe {
                    (lib.AddToDataDefinition)(
                        handle,
                        DEFINE_ID_LVARS,
                        cname.as_ptr(),
                        unit.as_ptr(),
                        SIMCONNECT_DATATYPE_FLOAT64,
                        0.0,
                        u32::MAX,
                    )
                };
                note_sent(&lib, handle, &format!("AddToDataDefinition[LVARS] '{name}'"));
                if !sc::succeeded(hr) {
                    tracing::warn!(target: "simconnect", "L-var '{name}' refused (0x{hr:08x}); L-var readings disabled");
                    ok = false;
                    break;
                }
            }
            if ok {
                let hr = unsafe {
                    (lib.RequestDataOnSimObject)(
                        handle,
                        REQUEST_ID_LVARS,
                        DEFINE_ID_LVARS,
                        SIMCONNECT_OBJECT_ID_USER,
                        SIMCONNECT_PERIOD_SECOND,
                        SIMCONNECT_DATA_REQUEST_FLAG_DEFAULT,
                        0,
                        0,
                        0,
                    )
                };
                note_sent(&lib, handle, "RequestDataOnSimObject[LVARS]");
                if !sc::succeeded(hr) {
                    tracing::warn!(target: "simconnect", "RequestDataOnSimObject LVARS failed (0x{hr:08x})");
                }
            }
        }

        // Mark as connected.
        update_connected(state, app, true);

        // Poll loop. The SimConnect API is pull — we call
        // `GetNextDispatch` repeatedly. It returns E_FAIL when there is
        // nothing (which is normal); we only care about messages with a
        // specific dwID.
        //
        // **v3.0.0 — Heartbeat / crash detection**. MSFS can:
        //   · Close cleanly: fires `RECV_ID_QUIT` and we exit.
        //   · Crash (Alt+F4, CTD, addon blue-screen): does NOT
        //     fire QUIT — the dispatch just returns E_FAIL
        //     forever. Before, we hung doing an endless
        //     poll and the UI showed the last state as if
        //     the flight were still going.
        //
        // New logic:
        //   1. We track `last_dispatch_at` every time we receive
        //      a real message (not E_FAIL).
        //   2. Every ~3s without valid messages we check the
        //      FlightSimulator.exe / FlightSimulator2024.exe process.
        //   3. If it isn't running → sim crashed → we break the loop,
        //      the caller calls `mark_disconnected` and starts the retry.
        let mut last_dispatch_at = std::time::Instant::now();
        let mut last_process_check_at = std::time::Instant::now();
        let mut phase = FlightPhase::Disconnected;
        // The id of the active flight in `flight_log`. We wrap it in
        // `Arc<Mutex>` so we can pass it to async tasks (where the flight
        // is started/finished) and read the result back. Without this the
        // async tasks that write to it would not be
        // `Send`.
        let current_flight_id: std::sync::Arc<std::sync::Mutex<Option<i64>>> =
            std::sync::Arc::new(std::sync::Mutex::new(None));

        // **ACARS-like restore**: when the watcher starts, if the
        // DB has a recent open flight, we resume it. That
        // resolves "?" as origin when the app was closed mid-flight
        // and reopened.
        //
        // We use `tokio::runtime::Handle::current().block_on()` because
        // this thread is blocking (spawn_blocking) and we need to
        // run the async query here. The handle is inherited from the
        // runtime that called spawn_blocking.
        let restore_result = std::thread::scope(|s| {
            let handle = s.spawn(|| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .ok()?;
                rt.block_on(async {
                    // (v6.2.1) Before restoring: if an open flight is left that
                    // ALREADY landed (has landing_fpm) but was not closed because the
                    // pilot left without shutting down the engines, we finalize it as
                    // completed so it appears in the FlightBook with its
                    // landing (an already-finished flight is not "resumed").
                    match crate::flight_log::finalize_landed_open_flights(pool).await {
                        Ok(n) if n > 0 => tracing::info!(
                            target: "simconnect",
                            "finalized {} landed flight(s) that had been left open",
                            n
                        ),
                        Err(e) => tracing::warn!(
                            target: "simconnect",
                            "finalize_landed_open_flights failed: {e:#}"
                        ),
                        _ => {}
                    }
                    let open = crate::flight_log::latest_open_flight(pool).await.ok()?;
                    let interrupted = crate::flight_log::interrupted_flight(pool).await;
                    Some((open, interrupted))
                })
            });
            handle.join().ok().flatten()
        });
        // (#11) Was the restored flight cut short by the sim process ending?
        // Then it only resumes if the aircraft comes back near its last point.
        let (restore_result, restore_interrupted) = match restore_result {
            Some((open, interrupted)) => {
                let was = open.as_ref().is_some_and(|o| interrupted == Some(o.id));
                (open, was)
            }
            None => (None, false),
        };
        // (#11) The sim stopped answering mid-flight: said once per hang.
        let mut hang_noticed = false;
        let mut last_hang_check_at = std::time::Instant::now();
        let mut max_alt_ft: i64 = 0;
        let mut max_gs_kt: i64 = 0;
        let mut max_tas_kt: i64 = 0;
        // (#32) Highest simulation rate of the open flight (1.0 = real time).
        let mut max_sim_rate: f64 = 1.0;
        let mut ticks_since_persist: u32 = 0;
        // (v1.1.4) Throttle of the frontend emit — the watcher samples
        // at 4Hz but the UI only needs one emit/second.
        let mut ticks_since_emit: u32 = 0;
        // Window of the latest VS values read — on detecting touchdown
        // we pick the MOST negative as the "landing FPM". SimConnect
        // sometimes emits a spurious 0 on the phase change, so
        // taking the window's minimum avoids that artifact.
        // (v1.1.4) At 4Hz, 24 samples = ~6s — covers the flare and the
        // first fraction of a second after touchdown. The user
        // reported that with the old window (4s at 1Hz) it captured
        // -103 when the real one was -300.
        let mut recent_vs: std::collections::VecDeque<f64> =
            std::collections::VecDeque::with_capacity(24);
        // (v0.1.25) Initial fuel in lb (at OUT). If SimConnect
        // connected after the OUT, it stays None and we don't report fuel.
        let mut initial_fuel_lb: Option<f64> = None;
        // (v0.1.25) Paused-time accumulator in seconds.
        // Grows each time the sim receives an Unpause with a previous
        // Pause active. Subtracted from flight_time_s at finish.
        let mut paused_seconds_total: u64 = 0;
        // Timestamp of when the current pause started; None = sim not
        // paused. Managed by the SIMCONNECT_RECV_EVENT handler
        // for `Pause` (dwData = 1 → start, 0 → end).
        let mut paused_since: Option<std::time::Instant> = None;
        // (v1.1.2) Flag that turns on when in BlockOut we cross
        // > 10 kt — it means the pushback is over. phase_label uses
        // it to avoid re-labelling "pushback" if we
        // stop (waiting for ATC, runway backtrack, etc.).
        let mut passed_taxi_threshold = false;
        // (v0.1.26) Active parking requests. Each entry is:
        //   request_id → PendingGate { flight_id, role, player lat/lon, collected parkings }
        // MSFS sends several FACILITY_DATA events followed by a
        // FACILITY_DATA_END. On receiving END we process the list,
        // pick the parking closest to the saved player, and
        // update flight_log.departure_gate / arrival_gate.
        let mut pending_gates: std::collections::HashMap<u32, PendingGate> =
            std::collections::HashMap::new();
        // Monotonic counter within each base. Wraps at the maximum
        // of the range (~1000 requests per session is more than enough).
        let mut next_gate_seq_dep: u32 = 0;
        let mut next_gate_seq_arr: u32 = 0;
        let mut next_gate_seq_pre: u32 = 0;
        // (v4.3.0) Gate from GSX's in-sim menu (file on disk, via
        // `crate::gsx_menu`). When an airport has NO GSX profile the
        // INI doesn't match and the simulator's Facility Data API
        // returns nothing in MSFS 2020; but GSX ALWAYS shows the gate in its
        // menu. We cache the last gate seen + when, and remember which one
        // we already applied so as not to re-fire in a loop. It NEVER overwrites the
        // gate of a GSX profile (the INI has priority in
        // `request_gate_facility`).
        let mut last_menu_gate: Option<(String, std::time::Instant)> = None;
        let mut last_applied_menu_gate: Option<String> = None;
        let mut last_menu_read_at = std::time::Instant::now()
            .checked_sub(Duration::from_secs(60))
            .unwrap_or_else(std::time::Instant::now);
        // Latest GSX menu subtitle (the gate), decoded from the
        // `L:FSDT_GSX_MENU_SUBTITLE_*` L-vars read through SimConnect
        // (`sim_lvars`, once a second); the gate detection below uses it.
        let mut latest_gsx_subtitle: Option<String> = None;
        // (05/12) #7 — GSX service states (requested, being performed,
        // completed…), sent to the interface whenever they change.
        let mut latest_gsx_services: Option<crate::sim_lvars::GsxServices> = None;
        // (v3.0.0) Throttle of the preflight gate detection — we re-fire
        // every time the aircraft changes airport on the ground. If
        // it sits at the same gate we only request it ONCE.
        let mut preflight_gate_airport: Option<String> = None;
        let mut preflight_gate_at: Option<std::time::Instant> = None;
        // (v3.4.11) Player position at the last gate request
        // (preflight + arrival). Allows re-firing the detection
        // when the aircraft has moved significantly since the last
        // time — e.g. taxi from an initial gate to another gate at the same
        // airport, or taxi to the destination gate after touchdown.
        let mut last_gate_request_pos: Option<(f64, f64)> = None;
        let mut last_arrival_check_at = std::time::Instant::now()
            .checked_sub(Duration::from_secs(60))
            .unwrap_or_else(std::time::Instant::now);
        let mut last_known_airport_icao: Option<String> = None;
        // (v3.5.0) BUG FIX — before, we initialized it to `Instant::now()`, which
        // left gate detection MUTE for the first 10s
        // after connecting SimConnect. If the user spawned cold &
        // dark and opened SimFleet right after, the gate didn't show up
        // until a few seconds later and was sometimes lost if the
        // user started moving first. We subtract 60s to guarantee
        // that the FIRST tick with `gs<1 + real pos` fires the request
        // immediately — the first SimConnect sample already has the
        // aircraft at its gate. The 10s throttle only applies between
        // successive requests, not to the initial one.
        let mut last_airport_check_at = std::time::Instant::now()
            .checked_sub(Duration::from_secs(60))
            .unwrap_or_else(std::time::Instant::now);
        // (v0.1.22) We capture landing_fpm at touchdown
        // (Airborne → Landed) and keep it here until finish.
        // We also persist it in the DB immediately via
        // `touch_landing` so as not to lose it if the app crashes between
        // touchdown and engine shutdown.
        let mut captured_landing_fpm: Option<i64> = None;
        // (v4.0.0 P7.5) Post-touchdown observation window. The simvar
        // `PLANE TOUCHDOWN NORMAL VELOCITY` is updated AT touchdown
        // but sometimes MSFS doesn't have it ready on the first post-
        // touchdown tick (especially with custom aircraft like Fenix). So,
        // during the ~3 seconds after touch (12 ticks
        // at 4Hz) we keep reading the simvar and `vs` and keep
        // the MIN (most negative). Reset to 0 when we leave Landed or
        // when the window expires.
        let mut post_touchdown_ticks_remaining: u32 = 0;
        // (v4.0.0 P7.6b) State of Stream B (frame-exact touchdown).
        // `prev_on_ground` remembers the previous value to detect the
        // 0→1 edge. `stream_b_recent_vs` is a short buffer (~500ms
        // at 60fps = 30 frames) to grab the min VS just before
        // touchdown (the impact frame itself usually reads vs=0 because
        // the aircraft is already on the gear).
        let mut prev_on_ground: Option<bool> = None;
        let mut stream_b_recent_vs: std::collections::VecDeque<f64> =
            std::collections::VecDeque::with_capacity(30);

        // (v4.0.0 P7.7) Replay/Slew detection state.
        //
        // `in_replay_mode`: true while the watcher must IGNORE all
        // sim input (don't persist track, don't transition phases,
        // don't spawn OOOI events). It turns true when we detect
        // any of:
        //   - SIMULATION RATE != 1.0
        //   - IS SLEW ACTIVE == 1 (Q14 of the kickoff: slew counts the same)
        //   - ABSOLUTE TIME goes backwards vs the previous sample
        //
        // `replay_stable_ticks_normal`: consecutive ticks under
        // normal conditions. We need 20 ticks (~5s at 4Hz) of
        // sustained normal operation before LEAVING replay mode.
        // Without this, a mini-blip of the sim (resume from replay) could
        // trigger us into a mid-replay transition.
        //
        // `prev_absolute_time_s`: to detect time going backwards —
        // the most reliable replay/slew signal according to the SimConnect docs.
        let mut in_replay_mode: bool = false;
        let mut replay_stable_ticks_normal: u32 = 0;
        // (#22) Own flight autosave: decides when to call FlightSave.
        let mut autosave_ticker = crate::flight_autosave::Ticker::default();
        let mut autosave_unavailable_logged = false;
        let mut prev_absolute_time_s: Option<f64> = None;
        // State of the landing OSD:
        //  · osd_emitted  — already emitted for this touch (avoids per-tick spam).
        //  · osd_touch_fpm — FPM of the CURRENT touch (set by STREAM-B on EACH
        //    touch; re-armed on climbing >150ft AGL). It is NOT the "most negative of
        //    the session" → each landing refreshes its value.
        //  · osd_bounced — there was a bounce in this landing.
        let mut osd_emitted = false;
        let mut osd_touch_fpm: Option<i64> = None;
        let mut osd_bounced = false;
        // (v6.1 fix) Touchdown "armed" flag: we only count a touch as a
        // landing if the aircraft REALLY flew (radio altitude > 100ft) since the
        // last ground contact. Without this, appearing at the airport
        // (ground spawn) triggered a false OSD/STREAM-B. It is re-armed on climbing
        // and disarmed on settling on the ground (phase no longer Airborne).
        let mut flew_high = false;
        // (v6.2.35 fix) SAME idea for the STATE MACHINE (handle_aircraft_data):
        // we only allow the Airborne→Landed transition if the aircraft REALLY flew
        // (AGL > 100ft) since the last takeoff. Without this, a bump in the takeoff
        // roll (the aircraft leaves the ground for 1 tick at 30-50kt) triggered
        // (Airborne, on_ground, gs<50) → Landed → a FALSE landing in the middle of the
        // takeoff, which finalized the flight (destination "?"). Re-armed on settling.
        let mut airborne_confirmed = false;
        // (v3.30.0 #2) PRE-DEPARTURE sample buffer (cold-and-dark).
        // The track is only persisted once a flight_id exists (post-OUT),
        // so the pre-departure rules came out as "No data to evaluate".
        // Here we buffer a MINIMAL snapshot (what those rules read:
        // brake/N1/flaps/spoilers) on every persist cycle while there is NO
        // flight_id and the aircraft is on the ground; when the flight is created
        // (OUT) it is flushed preserving the original ts and the
        // pre_departure phase range is recorded. Bounded cap (in handle_aircraft_data)
        // so it doesn't grow during long preflights.
        let mut predeparture_buffer: std::collections::VecDeque<(
            String,
            crate::flight_log::TrackPointInsert,
        )> = std::collections::VecDeque::new();
        // True if we saw at least one engine on during this
        // flight. Without this, the "all engines off" condition
        // would be trivially true when starting the sim before
        // turning on the engines — and would trigger a spurious finish. It
        // is also set to true on restore for safety (an open flight
        // in the DB implies that at some point there were engines
        // running).
        let mut engines_seen_running = false;
        // (v4.32.0) Does the aircraft use N2 (turbine)? It turns on when we see N2
        // ≥ 50% at any point. If true, the flight close uses the
        // N2<5% trigger (late); if we never saw high N2 (GA piston,
        // electric, turboprop that doesn't report N2) we fall back to the
        // combustion criterion so as not to close too late/never.
        let mut n2_seen_running = false;
        // Consecutive ticks in Landed with gs < 1 kt. Fallback to
        // close gliders/electrics that never trigger ENG COMBUSTION
        // or users who forget to shut down the engines and leave the
        // app open.
        let mut idle_ticks_in_landed: u32 = 0;
        // (v5.3.4) Consecutive ticks in Landed with ALL engines
        // off (combustion). Grace so as not to close the flight at the
        // instant of the fuel cutoff (see ENGINES_OFF_GRACE_TICKS).
        let mut engines_off_ticks: u32 = 0;
        // (v5.3.4) `true` right after closing a flight (IN). While it
        // lasts (until engines start again), the badge/card show
        // "deboarding" instead of "preflight" — the flight is ALREADY over.
        let mut flight_just_ended = false;
        // (v6.2.7) Moment the flight closed. "deboarding" is only shown
        // ~10 min after landing; then it goes back to "preflight" so as not to show
        // "deboarding" during the BOARDING of the next flight (engines still
        // off → the flag stayed stuck).
        let mut flight_ended_at: Option<std::time::Instant> = None;

        // Highest brake temperature (°C) and tyre wear (%) seen in the open
        // flight through the L-vars (`sim_lvars`); stored with
        // `touch_max_brake_temp` / `touch_max_tire_wear` as they grow. They
        // belong to `lvar_flight` and start again with each flight.
        let mut max_brake_temp_c: Option<f64> = None;
        let mut max_tire_wear_pct: Option<f64> = None;
        let mut lvar_flight: Option<i64> = None;

        // (v3.5.0) Cache of the aircraft's meta strings — updated
        // when a REQUEST_ID_AIRCRAFT_META dispatch arrives.
        // We use it when firing `start_flight` (OUT/OFF) to
        // populate the aircraft_title / atc_type /
        // model / airline / registration fields from the start, and it is persisted again via
        // `update_aircraft_meta` when it changes mid-flight (the user
        // went into the Hangar and changed livery).
        let mut aircraft_meta_cache: Option<AircraftMeta> = None;

        // (v4.23.0) Data for the SMART RESTORE CHECK: on receiving the
        // FIRST SimConnect sample we compare the aircraft's real position
        // against the last saved point of the restored flight.
        // If it is >20 nm away or the last tick is >6 h old (PC turned off
        // mid-flight, new sim session), the flight is closed
        // as 'partial' (NOT completed) and the incomplete flights
        // modal asks the user whether to keep or delete it.
        let mut restore_check: Option<(i64, f64, f64, Option<String>)> = None;
        if let Some(open) = restore_result {
            tracing::info!(
                target: "simconnect",
                "RESTORING open flight id={} origin={:?} (started_at={})",
                open.id,
                open.origin_icao,
                open.started_at
            );
            if let Ok(mut g) = current_flight_id.lock() {
                *g = Some(open.id);
            }
            phase = FlightPhase::Airborne;
            // If the row had max_altitude_ft, we seed it so
            // we don't overwrite it with a lower value on the first
            // tick (descent case).
            if let Some(alt) = open.max_altitude_ft {
                if alt > 0 {
                    max_alt_ft = alt;
                }
            }
            engines_seen_running = true;
            // (v4.30.0) Seed origin_icao in the shared status when
            // recovering the flight. Without this, the FlyingNowBadge was
            // hidden (guard `if live && !currentAirportIcao &&
            // !originIcao → null`) because in cruise currentAirportIcao
            // is None and the restore did not rebuild the origin — the badge,
            // the destination panel and the live route disappeared after
            // updating/restarting mid-flight. With the origin
            // present, the SimBrief OFP match also resolves the
            // destination, so the whole flight context reappears.
            if let Some(ref oicao) = open.origin_icao {
                if let Ok(mut g) = state.try_lock() {
                    g.status.origin_icao = Some(oicao.clone());
                }
            }
            if let (Some(lat), Some(lon)) =
                (open.last_position_lat, open.last_position_lon)
            {
                restore_check =
                    Some((open.id, lat, lon, open.last_position_at.clone()));
            }
        } else {
            tracing::debug!(target: "simconnect", "no previous open flight — starting clean");
        }

        loop {
            // (02/11) Pending orders of the own Cockpit.
            send_cockpit_commands(lib, handle, &mut cockpit_events);
            // (#22) A save the pilot asked to load.
            apply_pending_load(lib, handle, app, pool, &current_flight_id, &mut phase);
            let mut p_data: *mut sc::SIMCONNECT_RECV = ptr::null_mut();
            let mut cb_data: u32 = 0;
            let hr = unsafe {
                (lib.GetNextDispatch)(handle, &mut p_data, &mut cb_data)
            };
            if !sc::succeeded(hr) {
                // E_FAIL = nothing in the queue. Here we do the heartbeat:
                // if we have gone > 5s without messages AND the MSFS process
                // is no longer running, we assume a crash and break the
                // loop so the caller restarts the connection.
                if last_process_check_at.elapsed() >= Duration::from_secs(3)
                    && last_dispatch_at.elapsed() >= Duration::from_secs(5)
                {
                    last_process_check_at = std::time::Instant::now();
                    if !super::detect_sim_running() {
                        tracing::warn!(
                            target: "simconnect",
                            "MSFS not responding (no dispatch in {}s + process gone) — assuming crash; closing connection",
                            last_dispatch_at.elapsed().as_secs()
                        );
                        // (#11) A flight left open is not closed here: reopening
                        // the sim at the same place resumes it. It is marked
                        // as interrupted so the incomplete flights notice
                        // offers it right away instead of after 24 h.
                        mark_open_flight_interrupted(pool, app, &current_flight_id, "the sim ended mid-flight");
                        return Ok(());
                    }
                    // (#11) Process alive but silent: if Windows marks its
                    // window as not responding for a while during a flight,
                    // the pilot hears it in minutes (it once took 80).
                    if !hang_noticed
                        && last_dispatch_at.elapsed() >= Duration::from_secs(super::SIM_HANG_NOTICE_S)
                        && last_hang_check_at.elapsed() >= Duration::from_secs(15)
                    {
                        last_hang_check_at = std::time::Instant::now();
                        let flying = current_flight_id.lock().ok().and_then(|g| *g).is_some();
                        if flying && super::sim_window_hung() {
                            hang_noticed = true;
                            tracing::warn!(
                                target: "simconnect",
                                "MSFS window not responding and no data for {}s during a flight",
                                last_dispatch_at.elapsed().as_secs()
                            );
                            crate::desktop_notice::show(
                                app,
                                crate::tr!("sim.hang.title"),
                                Some(crate::tr!("sim.hang.body")),
                                Some("error".into()),
                                false,
                            );
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(80));
                continue;
            }
            if p_data.is_null() {
                std::thread::sleep(Duration::from_millis(80));
                continue;
            }

            // We received something valid → reset the heartbeat.
            if hang_noticed {
                hang_noticed = false;
                tracing::info!(target: "simconnect", "MSFS is answering again");
            }
            last_dispatch_at = std::time::Instant::now();
            let dw_id = unsafe { (*p_data).dwID };
            match dw_id {
                SIMCONNECT_RECV_ID_QUIT => {
                    tracing::info!(target: "simconnect", "MSFS sent QUIT — closing cycle");
                    // (05/12) Closing the sim mid-flight is an interruption
                    // too (before, only a crash was): offer to resume.
                    mark_open_flight_interrupted(pool, app, &current_flight_id, "the sim closed mid-flight");
                    return Ok(());
                }
                SIMCONNECT_RECV_ID_EXCEPTION => {
                    let exc = unsafe {
                        &*(p_data as *const sc::SIMCONNECT_RECV_EXCEPTION)
                    };
                    // (v2.0.0) We also log `dwSendID` and `dwIndex`
                    // to correlate the exception with the send that
                    // triggered it. Essential to diagnose RequestFacilityData
                    // problems (typical errors: 22 =
                    // UNRECOGNIZED_ID, 30 = NAME_UNRECOGNIZED, etc).
                    let exc_code = exc.dwException;
                    let send_id = exc.dwSendID;
                    let index = exc.dwIndex;
                    let label = match exc_code {
                        1 => "ERROR",
                        2 => "SIZE_MISMATCH",
                        3 => "UNRECOGNIZED_ID",
                        4 => "UNOPENED",
                        5 => "VERSION_MISMATCH",
                        6 => "TOO_MANY_GROUPS",
                        7 => "NAME_UNRECOGNIZED",
                        8 => "TOO_MANY_EVENT_NAMES",
                        9 => "EVENT_ID_DUPLICATE",
                        10 => "TOO_MANY_MAPS",
                        11 => "TOO_MANY_OBJECTS",
                        12 => "TOO_MANY_REQUESTS",
                        13 => "WEATHER_INVALID_PORT",
                        14 => "WEATHER_INVALID_METAR",
                        15 => "WEATHER_UNABLE_TO_GET_OBSERVATION",
                        16 => "WEATHER_UNABLE_TO_CREATE_STATION",
                        17 => "WEATHER_UNABLE_TO_REMOVE_STATION",
                        18 => "INVALID_DATA_TYPE",
                        19 => "INVALID_DATA_SIZE",
                        20 => "DATA_ERROR",
                        21 => "INVALID_ARRAY",
                        22 => "CREATE_OBJECT_FAILED",
                        23 => "LOAD_FLIGHTPLAN_FAILED",
                        24 => "OPERATION_INVALID_FOR_OBJECT_TYPE",
                        25 => "ILLEGAL_OPERATION",
                        26 => "ALREADY_SUBSCRIBED",
                        27 => "INVALID_ENUM",
                        28 => "DEFINITION_ERROR",
                        29 => "DUPLICATE_ID",
                        30 => "DATUM_ID",
                        31 => "OUT_OF_BOUNDS",
                        32 => "ALREADY_CREATED",
                        33 => "OBJECT_OUTSIDE_REALITY_BUBBLE",
                        34 => "OBJECT_CONTAINER",
                        35 => "OBJECT_AI",
                        36 => "OBJECT_ATC",
                        37 => "OBJECT_SCHEDULE",
                        _ => "OTHER",
                    };
                    // (v6.2.24) Resolves the sendID to the exact call that
                    // sent it — before, the DATA_ERROR was anonymous and undebuggable.
                    tracing::warn!(
                        target: "simconnect",
                        "EXCEPTION code={} ({}) sendID={} [{}] index={}",
                        exc_code, label, send_id, sent_label(send_id), index
                    );
                }
                SIMCONNECT_RECV_ID_EVENT => {
                    // (v0.1.25) System events — currently we only
                    // subscribe to "Pause". dwData = 1 → sim paused,
                    // 0 → sim running.
                    let evt = unsafe {
                        &*(p_data as *const sc::SIMCONNECT_RECV_EVENT)
                    };
                    if evt.uEventID == EVENT_ID_PAUSE {
                        let paused = evt.dwData == 1;
                        if paused && paused_since.is_none() {
                            paused_since = Some(std::time::Instant::now());
                            tracing::info!(target: "simconnect", "sim PAUSADO");
                        } else if !paused {
                            if let Some(start) = paused_since.take() {
                                let secs = start.elapsed().as_secs();
                                let has_flight = current_flight_id
                                    .lock()
                                    .ok()
                                    .and_then(|g| *g)
                                    .is_some();
                                if has_flight {
                                    paused_seconds_total =
                                        paused_seconds_total.saturating_add(secs);
                                }
                                tracing::info!(
                                    target: "simconnect",
                                    "sim UNPAUSED — this pause {}s, accumulated total {}s (counted={})",
                                    secs,
                                    paused_seconds_total,
                                    has_flight
                                );
                            }
                        }
                    } else if evt.uEventID == EVENT_ID_SIM {
                        crate::launch_flow::sim_event(evt.dwData == 1);
                    }
                }
                SIMCONNECT_RECV_ID_SIMOBJECT_DATA => {
                    // Data access: the struct starts at the
                    // offset of `dwData` (which is where we placed the
                    // `[DWORD; 1]` marker).
                    let header = p_data as *const sc::SIMCONNECT_RECV_SIMOBJECT_DATA;
                    let request_id = unsafe { (*header).dwRequestID };

                    // (v4.0.0 P7.6b) Stream B — frame-exact touchdown.
                    // Processes ONLY the 0→1 edge detection of
                    // SIM_ON_GROUND to capture the exact touchdown VS.
                    // It does NOT run the state machine — that stays
                    // in Stream A (4Hz). Performance: ~60 events/s
                    // but we only store VS in a buffer + detect the
                    // edge (O(1) operations).
                    //
                    // (v4.0.0 P7.7 iter 3) DURING REPLAY: skip entirely.
                    // If the watcher is in replay mode, we don't process
                    // this dispatch — Flight Recorder and others can
                    // fire artificial edges when "landing" a replayed
                    // aircraft. Without this check, Stream B captures false
                    // touchdowns during playback.
                    if request_id == REQUEST_ID_TOUCHDOWN && in_replay_mode {
                        // We keep prev_on_ground updated so
                        // that on leaving replay there is no spurious
                        // edge (false→true for no real reason).
                        let data_ptr = unsafe {
                            let header_size =
                                std::mem::size_of::<sc::SIMCONNECT_RECV_SIMOBJECT_DATA>();
                            let base = p_data as *const u8;
                            base.add(header_size - 4) as *const TouchdownData
                        };
                        if !data_ptr.is_null() {
                            let td = unsafe { *data_ptr };
                            prev_on_ground = Some(td.on_ground >= 0.5);
                        }
                        stream_b_recent_vs.clear();
                        continue;
                    }
                    if request_id == REQUEST_ID_TOUCHDOWN {
                        let data_ptr = unsafe {
                            let header_size =
                                std::mem::size_of::<sc::SIMCONNECT_RECV_SIMOBJECT_DATA>();
                            let base = p_data as *const u8;
                            base.add(header_size - 4) as *const TouchdownData
                        };
                        if data_ptr.is_null() {
                            continue;
                        }
                        let td = unsafe { *data_ptr };
                        let on_ground_now = td.on_ground >= 0.5;
                        let vs_now = td.vertical_speed_fpm;
                        let radio_alt = td.radio_height_ft;
                        let g = td.g_force;

                        // (v6.1 fix) Arms the touchdown on flying >100ft; disarms it
                        // once it is settled on the ground (phase not Airborne).
                        // That way a ground spawn does NOT count as a landing.
                        if !on_ground_now && radio_alt > 100.0 {
                            flew_high = true;
                        } else if on_ground_now && !matches!(phase, FlightPhase::Airborne) {
                            flew_high = false;
                        }

                        // Keep a buffer of ~30 frames (~500ms at 60fps).
                        if vs_now.is_finite() {
                            if stream_b_recent_vs.len() >= 30 {
                                stream_b_recent_vs.pop_front();
                            }
                            stream_b_recent_vs.push_back(vs_now);
                        }

                        // 0→1 edge detection = REAL touchdown.
                        // Only fires when:
                        //   1. We are in Airborne (not in a previous taxi)
                        //   2. RADIO HEIGHT is low (≤30 ft typical
                        //      at touchdown — aircraft report
                        //      gear-to-ground height here)
                        //   3. The previous state was false (not on_ground)
                        let prev = prev_on_ground.unwrap_or(false);
                        if !prev
                            && on_ground_now
                            && flew_high
                            && matches!(phase, FlightPhase::Airborne)
                            && radio_alt < 50.0
                        {
                            // (v4.0.0 P7.6b iter 2) STRATEGY THAT
                            // MATCHES LANDING TOAST:
                            //
                            // LandingToast uses the `live_vs` of the exact frame
                            // where SIM_ON_GROUND transitions 0→1
                            // — verified against our log:
                            //   STREAM-B fpm=-614 (live_vs=-525.7)
                            //   LandingToast reported -525.
                            //
                            // The min(buffer) was MORE negative (-614)
                            // because it included the slope of the pre-flare
                            // descent. The aeronautical convention
                            // (FAA, LandingToast, VA platforms) uses
                            // the exact VS AT touch, not the peak of the
                            // descent → we switch to `live_vs`.
                            //
                            // Fallback to min(buffer_tail=5) if the live
                            // vs on this frame is 0 or positive (rare case
                            // where the gear already absorbed and vs is already
                            // zero/positive on the exact edge).
                            let fpm_candidate: Option<i64> = if vs_now.is_finite()
                                && vs_now < -0.01
                            {
                                Some(vs_now as i64)
                            } else {
                                // Fallback: min of the last 5
                                // frames (~80ms) — captures the VS just
                                // before the touch without grabbing the distant
                                // slope of the descent.
                                let tail_min = stream_b_recent_vs
                                    .iter()
                                    .rev()
                                    .take(5)
                                    .copied()
                                    .filter(|v| v.is_finite())
                                    .fold(f64::INFINITY, f64::min);
                                if tail_min.is_finite() && tail_min < 0.0 {
                                    Some(tail_min as i64)
                                } else {
                                    None
                                }
                            };

                            if let Some(fpm_val) = fpm_candidate {
                                // (v4.0.0 P7.6b iter 2) "Most negative wins"
                                // policy — if a later bounce has a less negative
                                // value, we KEEP the worst one (the first real touch).
                                let should_update = match captured_landing_fpm {
                                    None => true,
                                    Some(prev) => fpm_val < prev,
                                };

                                // (v4.0.0 P7.6b iter 3) Bounce
                                // detection — if we already had a captured FPM
                                // and the 0→1 edge fired again, it is
                                // because the aircraft jumped off the ground and touched again.
                                // LandingToast flags it as
                                // "Bouncing Detected". We persist it to
                                // the DB so the UI draws it next to
                                // the FPM (user's question v3.13.3).
                                let is_bounce = captured_landing_fpm.is_some();
                                if is_bounce {
                                    let id_opt = current_flight_id.lock().ok().and_then(|g| *g);
                                    if let Some(id) = id_opt {
                                        let pool_c = pool.clone();
                                        tokio::spawn(async move {
                                            let _ = sqlx::query(
                                                "UPDATE flight_log SET bounced = 1 WHERE id = ?1"
                                            )
                                            .bind(id)
                                            .execute(&pool_c)
                                            .await;
                                        });
                                    }
                                }

                                // (v6 #2b) OSD: FPM of the CURRENT touch (refreshes on
                                // each landing) + bounce flag. osd_emitted
                                // set to false forces a re-emit with the new value on the
                                // next tick (also re-emits after a bounce).
                                osd_touch_fpm = Some(fpm_val);
                                osd_bounced |= is_bounce;
                                osd_emitted = false;

                                tracing::info!(
                                    target: "simconnect",
                                    "STREAM-B TOUCHDOWN: live_vs={:.1}fpm radio_alt={:.1}ft g={:.2} → candidate={} (prev_captured={:?} update={} bounce={})",
                                    vs_now, radio_alt, g, fpm_val, captured_landing_fpm, should_update, is_bounce
                                );

                                if should_update {
                                    captured_landing_fpm = Some(fpm_val);

                                    let id_opt = current_flight_id.lock().ok().and_then(|g| *g);
                                    if let Some(id) = id_opt {
                                        let pool_c = pool.clone();
                                        tokio::spawn(async move {
                                            let _ = crate::flight_log::touch_landing(
                                                &pool_c, id, fpm_val,
                                            )
                                            .await;
                                        });
                                    }
                                }
                            } else {
                                tracing::warn!(
                                    target: "simconnect",
                                    "STREAM-B TOUCHDOWN without valid VS (live={:.1})",
                                    vs_now
                                );
                            }
                        }
                        prev_on_ground = Some(on_ground_now);
                        // Don't process anything else for REQUEST_ID_TOUCHDOWN
                        continue;
                    }

                    // (02/11) Stage 5b — switches of the own Cockpit.
                    if request_id == REQUEST_ID_COCKPIT {
                        let base = unsafe {
                            let header_size =
                                std::mem::size_of::<sc::SIMCONNECT_RECV_SIMOBJECT_DATA>();
                            (p_data as *const u8).add(header_size - 4)
                        };
                        let n = crate::cockpit_std::sim_vars().len();
                        if !in_replay_mode && !base.is_null() && cb_data as usize >= n * 8 {
                            let values: Vec<f64> = (0..n)
                                .map(|i| unsafe { std::ptr::read_unaligned(base.add(i * 8) as *const f64) })
                                .collect();
                            crate::cockpit_std::on_snapshot(&values);
                        }
                        continue;
                    }

                    // L-vars (see `sim_lvars`): the highest brake temperature and
                    // tyre wear are stored while a flight is open, as they grow;
                    // the GSX subtitle is kept for the gate block.
                    if request_id == REQUEST_ID_LVARS {
                        if in_replay_mode {
                            continue;
                        }
                        // Only a complete sample: a refused L-var would shift every later value.
                        let n = crate::sim_lvars::names().len();
                        let header_size = std::mem::size_of::<sc::SIMCONNECT_RECV_SIMOBJECT_DATA>();
                        let evt = unsafe { &*(p_data as *const sc::SIMCONNECT_RECV_SIMOBJECT_DATA) };
                        if evt.dwDefineCount as usize != n || (cb_data as usize) < header_size - 4 + n * 8 {
                            continue;
                        }
                        let base = unsafe { (p_data as *const u8).add(header_size - 4) };
                        let values: Vec<f64> = (0..n)
                            .map(|i| unsafe { std::ptr::read_unaligned(base.add(i * 8) as *const f64) })
                            .collect();
                        let mut reading = crate::sim_lvars::read(&values);
                        // L-vars are global: an aircraft loaded earlier leaves its last
                        // values behind, so each group counts only with its own aircraft.
                        if !AIRCRAFT_IS_FBW.load(std::sync::atomic::Ordering::Relaxed) {
                            reading.max_brake_temp_c = None;
                        }
                        if !AIRCRAFT_IS_INI_A350.load(std::sync::atomic::Ordering::Relaxed) {
                            reading.max_tire_wear_pct = None;
                        }
                        latest_gsx_subtitle = reading.gsx_subtitle;
                        if reading.gsx != latest_gsx_services {
                            let before = latest_gsx_services.map(|g| g.states()).unwrap_or_default();
                            let after = reading.gsx.map(|g| g.states()).unwrap_or_default();
                            // A service just completed: its receipt is written now, so
                            // the Tech Log does not wait for the once-a-minute check.
                            if before.iter().zip(after).any(|(b, a)| a == crate::sim_lvars::GSX_COMPLETED && *b != a) {
                                crate::gsx_service_sync::check_soon();
                            }
                            latest_gsx_services = reading.gsx;
                            crate::sim_lvars::set_gsx_now(reading.gsx);
                            let _ = app.emit("gsx://services", &reading.gsx);
                        }
                        let fid = current_flight_id.lock().ok().and_then(|g| *g);
                        if fid != lvar_flight {
                            lvar_flight = fid;
                            max_brake_temp_c = None;
                            max_tire_wear_pct = None;
                        }
                        if let Some(t) = reading.max_brake_temp_c {
                            let grew = max_brake_temp_c.map_or(true, |m| t > m + 0.5);
                            if max_brake_temp_c.map_or(true, |m| t > m) {
                                max_brake_temp_c = Some(t);
                            }
                            if let Some(fid) = fid.filter(|_| grew) {
                                let pool2 = pool.clone();
                                tokio::runtime::Handle::current().spawn(async move {
                                    if let Err(e) = crate::flight_log::touch_max_brake_temp(&pool2, fid, t).await {
                                        tracing::warn!(target: "lvars", "touch_max_brake_temp failed: {e:#}");
                                    }
                                });
                            }
                        }
                        if let Some(w) = reading.max_tire_wear_pct {
                            let grew = max_tire_wear_pct.map_or(true, |m| w > m + 0.1);
                            if max_tire_wear_pct.map_or(true, |m| w > m) {
                                max_tire_wear_pct = Some(w);
                            }
                            if let Some(fid) = fid.filter(|_| grew) {
                                let pool2 = pool.clone();
                                tokio::runtime::Handle::current().spawn(async move {
                                    if let Err(e) = crate::flight_log::touch_max_tire_wear(&pool2, fid, w).await {
                                        tracing::warn!(target: "lvars", "touch_max_tire_wear failed: {e:#}");
                                    }
                                });
                            }
                        }
                        continue;
                    }

                    // (19/10) Stage 3A — data streams of the own Tech Log.
                    if request_id == REQUEST_ID_MX
                        || request_id == REQUEST_ID_MX_BRAKES
                        || request_id == REQUEST_ID_MX_WARN
                        || request_id == REQUEST_ID_FBW_PB
                    {
                        let base = unsafe {
                            let header_size =
                                std::mem::size_of::<sc::SIMCONNECT_RECV_SIMOBJECT_DATA>();
                            (p_data as *const u8).add(header_size - 4)
                        };
                        if in_replay_mode || base.is_null() {
                            continue;
                        }
                        if request_id == REQUEST_ID_FBW_PB {
                            // (21/10) FBW parking brake lever (0/1).
                            let v = unsafe { std::ptr::read_unaligned(base as *const f64) };
                            if v.is_finite() {
                                FBW_PARK_BRAKE.store(
                                    i8::from(v >= 0.5),
                                    std::sync::atomic::Ordering::Relaxed,
                                );
                            }
                            continue;
                        }
                        if request_id == REQUEST_ID_MX {
                            let d = unsafe { *(base as *const MxExtraData) };
                            crate::mx::recorder::set_extra(crate::mx::recorder::Extra {
                                valid: true,
                                mach: d.mach,
                                flaps_index: d.flaps_index,
                                gear_pct: d.gear_pct,
                                rev_pct: [d.rev_pct_1, d.rev_pct_2],
                                wheel_rpm: [d.wheel_rpm_l, d.wheel_rpm_r],
                                apu_pct: d.apu_pct,
                                weight_lb: d.total_weight_lb,
                                body_vx_fps: d.body_vx_fps,
                                body_vz_fps: d.body_vz_fps,
                                on_runway: d.on_runway >= 0.5,
                                oat_c: d.oat_c,
                                spoilers_pct: d.spoilers_pct,
                            });
                        } else {
                            let d = unsafe { *(base as *const MxPairData) };
                            if request_id == REQUEST_ID_MX_BRAKES {
                                crate::mx::recorder::set_brakes([d.a, d.b]);
                            } else {
                                crate::mx::recorder::set_speed_warnings(d.a >= 0.5, d.b >= 0.5);
                            }
                        }
                        continue;
                    }

                    // (v3.5.0) Aircraft meta strings — cache +
                    // persist to DB if there is an open flight.
                    if request_id == REQUEST_ID_AIRCRAFT_META {
                        let data_ptr = unsafe {
                            let header_size =
                                std::mem::size_of::<sc::SIMCONNECT_RECV_SIMOBJECT_DATA>();
                            let base = p_data as *const u8;
                            base.add(header_size - 4) as *const AircraftMeta
                        };
                        if data_ptr.is_null() {
                            continue;
                        }
                        let meta = unsafe { *data_ptr };
                        let title = read_cstr(&meta.title);
                        let atc_type_raw = read_cstr(&meta.atc_type);
                        // (05/12) MSFS 2024 sends some types as a
                        // localization key ("ATCCOM.ATC_NAME BOEING.0.text"):
                        // the flight keeps the readable name.
                        let atc_type = atc_type_raw.as_deref().map(crate::livery_meta::readable_atc_type);
                        // (v4.23.0) SMART extraction: livery creators
                        // fill ATC AIRLINE with the dev ("Fly By
                        // Wire") and ATC ID with garbage ("'"), but the TITLE carries
                        // the real airline and registration. `livery_meta` validates
                        // the raw value and, if it is a placeholder, extracts them from the TITLE
                        // (dictionary of ~90 airlines + registration regex).
                        let raw_airline = read_cstr(&meta.atc_airline);
                        let raw_reg = read_cstr(&meta.atc_id);
                        // (19/10) Tech Log: profile (family/variant/engine).
                        crate::mx::recorder::set_aircraft(title.clone(), atc_type_raw.clone());
                        // (21/10) FlyByWire? Its parking brake goes through its own variable.
                        {
                            let t = format!(
                                "{} {}",
                                title.as_deref().unwrap_or(""),
                                atc_type_raw.as_deref().unwrap_or("")
                            )
                            .to_uppercase();
                            let fbw = ["FBW", "A32NX", "A380X", "FLYBYWIRE"].iter().any(|k| t.contains(k));
                            AIRCRAFT_IS_INI_A350.store(
                                t.contains("A350") && (t.contains("INIBUILDS") || t.contains("INI ")),
                                std::sync::atomic::Ordering::Relaxed,
                            );
                            let was = AIRCRAFT_IS_FBW.swap(fbw, std::sync::atomic::Ordering::Relaxed);
                            if was != fbw {
                                FBW_PARK_BRAKE.store(-1, std::sync::atomic::Ordering::Relaxed);
                            }
                        }
                        let airline = crate::livery_meta::smart_airline(
                            raw_airline.as_deref(),
                            title.as_deref(),
                        );
                        let registration = crate::livery_meta::smart_registration(
                            raw_reg.as_deref(),
                            title.as_deref(),
                        );
                        // We derive `model` from the TITLE — the `ATC MODEL`
                        // simvar does not exist in the SDK. Simple
                        // heuristic: we keep the first fragment
                        // before the first parenthesis or livery separator
                        // word (not perfect, but useful
                        // for grouping). The user can edit it by hand.
                        let model = title.as_ref().map(|t| {
                            t.split(['(', '|', '-']).next().unwrap_or(t).trim().to_string()
                        });
                        // (v3.4.15) Log throttle — before, we logged
                        // every second (with FLAG_DEFAULT). Now we only
                        // log when the TITLE (or atc_type/reg)
                        // changes relative to the previous cache. That avoids
                        // 60+ identical lines/min in the log without losing
                        // the trace of the first fetch or of an aircraft change
                        // mid-session.
                        // (v4.23.0) We compare against the cache's RAW values
                        // (not the sanitized ones) so the log throttle
                        // keeps working.
                        let changed = match &aircraft_meta_cache {
                            None => true,
                            Some(prev) => {
                                read_cstr(&prev.title) != title
                                    || read_cstr(&prev.atc_type) != atc_type_raw
                                    || read_cstr(&prev.atc_airline) != raw_airline
                                    || read_cstr(&prev.atc_id) != raw_reg
                            }
                        };
                        if changed {
                            tracing::info!(
                                target: "simconnect",
                                "AircraftMeta cambio — title={:?} atc_type={:?} model={:?} airline={:?} reg={:?}",
                                title, atc_type, model, airline, registration
                            );
                        }
                        // (v6.2.2) Publishes the REAL aircraft (registration + airline,
                        // already extracted with smart_*) to the shared status for
                        // Crew VS — the card uses this, not the SimBrief OFP.
                        // (02/11) Own Cockpit: which aircraft is loaded.
                        crate::cockpit_std::set_aircraft(registration.clone());
                        // (14/11) Own Tech Log failures on the loaded aircraft.
                        crate::mx::failures::aircraft_seen(title.as_deref(), registration.as_deref());
                        if let Ok(mut guard) = state.try_lock() {
                            guard.status.aircraft_registration = registration.clone();
                            guard.status.aircraft_airline = airline.clone();
                            guard.status.aircraft_title =
                                model.clone().or_else(|| title.clone());
                        }
                        aircraft_meta_cache = Some(meta);

                        // If there is an open flight, persist it. The
                        // async task runs in its own thread
                        // because this block is synchronous (spawn_blocking).
                        if let Ok(g) = current_flight_id.lock() {
                            if let Some(id) = *g {
                                let pool_c = pool.clone();
                                std::thread::spawn(move || {
                                    let rt = tokio::runtime::Builder::new_current_thread()
                                        .enable_all()
                                        .build()
                                        .ok();
                                    if let Some(rt) = rt {
                                        let _ = rt.block_on(
                                            crate::flight_log::update_aircraft_meta(
                                                &pool_c, id,
                                                title.as_deref(),
                                                atc_type.as_deref(),
                                                model.as_deref(),
                                                airline.as_deref(),
                                                registration.as_deref(),
                                            ),
                                        );
                                    }
                                });
                            }
                        }
                        continue;
                    }

                    if request_id != REQUEST_ID_AIRCRAFT {
                        continue;
                    }
                    let data_ptr = unsafe {
                        let header_size =
                            std::mem::size_of::<sc::SIMCONNECT_RECV_SIMOBJECT_DATA>();
                        let base = p_data as *const u8;
                        // The dwData offset is that size minus the
                        // `[DWORD;1]` marker (4 bytes).
                        base.add(header_size - 4) as *const AircraftData
                    };
                    if data_ptr.is_null() {
                        continue;
                    }
                    let data = unsafe { *data_ptr };

                    // (v4.23.0) SMART RESTORE CHECK — a single attempt with the
                    // first real sample. If the aircraft appeared far from the
                    // last point of the restored flight (>20 nm) or the last
                    // tick is old (>6 h), the previous flight was left orphaned
                    // (PC turned off / sim closed mid-flight): it is closed
                    // as 'partial' and the state is reset to start
                    // clean. Before, that flight was falsely "completed" on
                    // detecting engines-off at the new spawn (reported bug).
                    // (#11) Not on the loading position: the aircraft is
                    // not in its place yet.
                    let restore_check_now = if crate::flight_log::is_limbo(
                        data.latitude_deg,
                        data.longitude_deg,
                    ) {
                        None
                    } else {
                        restore_check.take()
                    };
                    if let Some((rid, rlat, rlon, rts)) = restore_check_now {
                        let dist = crate::flight_log::haversine_nm(
                            rlat, rlon, data.latitude_deg, data.longitude_deg,
                        );
                        let stale_by_time = rts
                            .as_deref()
                            .and_then(|ts| {
                                chrono::NaiveDateTime::parse_from_str(
                                    ts, "%Y-%m-%d %H:%M:%S",
                                )
                                .or_else(|_| {
                                    chrono::NaiveDateTime::parse_from_str(
                                        ts.trim_end_matches('Z'),
                                        "%Y-%m-%dT%H:%M:%S",
                                    )
                                })
                                .ok()
                            })
                            .map(|dt| {
                                chrono::Utc::now()
                                    .signed_duration_since(dt.and_utc())
                                    .num_seconds()
                                    > 6 * 60 * 60
                            })
                            .unwrap_or(false);
                        // (v5.0.0 M1) We only orphan by real TIME (>6h):
                        // a restart mid-flight in cruise leaves the
                        // aircraft tens/hundreds of NM from the last point —
                        // that is EXPECTED (the app was off), NOT a different
                        // flight. Before, `dist > 20` closed the flight
                        // and opened a new one (CYYZ -> ?), losing
                        // continuity. Now we RESUME the same flight and the
                        // gap is left without track (the render segments it, it does not
                        // interpolate it). `dist` is kept only for the log.
                        // (#11) A flight cut short by the sim ending only
                        // resumes where it was left (an autosave reload);
                        // anywhere else it is a new session.
                        // (#22) Loading one of this flight's saves is the pilot
                        // continuing it, however far or late.
                        let reloaded = crate::flight_autosave::reloading_flight(std::time::Instant::now())
                            == Some(rid);
                        let interrupted_far = !reloaded
                            && restore_interrupted
                            && dist > super::INTERRUPTED_RESUME_NM;
                        let stale_by_time = stale_by_time && !reloaded;
                        if restore_interrupted {
                            let pool_c = pool.clone();
                            let _ = std::thread::spawn(move || {
                                tokio::runtime::Builder::new_current_thread()
                                    .enable_all()
                                    .build()
                                    .ok()
                                    .map(|rt| rt.block_on(crate::flight_log::clear_interrupted(&pool_c)))
                            })
                            .join();
                            let _ = app.emit("flightlog://incomplete", ());
                        }
                        if stale_by_time || interrupted_far {
                            tracing::warn!(
                                target: "simconnect",
                                "restore ORPHANED: flight {} at {:.1} nm from the last point (>6h without data or interrupted far away) — closing as 'partial'",
                                rid, dist
                            );
                            if let Ok(mut g) = current_flight_id.lock() {
                                *g = None;
                            }
                            phase = if data.on_ground >= 0.5 {
                                FlightPhase::OnGround
                            } else {
                                FlightPhase::Airborne
                            };
                            max_alt_ft = 0;
                            max_gs_kt = 0;
                            max_tas_kt = 0;
                            max_sim_rate = 1.0;
                            engines_seen_running = false;
                            let pool_c = pool.clone();
                            let app_c = app.clone();
                            std::thread::spawn(move || {
                                let rt = tokio::runtime::Builder::new_current_thread()
                                    .enable_all()
                                    .build()
                                    .ok();
                                if let Some(rt) = rt {
                                    let _ = rt.block_on(
                                        crate::flight_log::close_flight_as_partial(
                                            &pool_c, rid,
                                        ),
                                    );
                                    // (19/10) Tech Log: applies what was recorded.
                                    rt.block_on(crate::mx::flight_closed(&pool_c, &app_c, rid, None));
                                    let _ = app_c.emit("flightlog://changed", ());
                                    let _ = app_c.emit("flightlog://incomplete", ());
                                }
                            });
                        } else {
                            tracing::info!(
                                target: "simconnect",
                                "restore VALIDATED: flight {} at {:.1} nm from the last point — resuming the flight",
                                rid, dist
                            );
                            // (v4.29.0) FIX: after recovering a flight in
                            // progress on restart (e.g. the user
                            // updated the app mid-flight), we
                            // notify the frontend so it RELOADS the
                            // list. Without this, the FlightBook kept the old list
                            // (without the open flight), didn't recognize it as "live"
                            // and drew a straight projection instead of the real track.
                            // The user had to switch tabs manually to force the reload.
                            let _ = app.emit("flightlog://changed", ());
                        }
                    }

                    let prev_phase = phase;
                    // (#22) What the autosave needs from this tick.
                    let autosave_pos = (
                        data.latitude_deg,
                        data.longitude_deg,
                        data.altitude_ft,
                        data.alt_above_ground_ft,
                        data.on_ground >= 0.5,
                    );
                    handle_aircraft_data(
                        data,
                        pool,
                        app,
                        state,
                        &mut phase,
                        &current_flight_id,
                        &mut max_alt_ft,
                        &mut max_gs_kt,
                        &mut max_tas_kt,
                        &mut max_sim_rate,
                        &mut recent_vs,
                        &mut ticks_since_persist,
                        &mut ticks_since_emit,
                        &mut captured_landing_fpm,
                        &mut post_touchdown_ticks_remaining,
                        &mut engines_seen_running,
                        &mut n2_seen_running,
                        &mut idle_ticks_in_landed,
                        &mut engines_off_ticks,
                        &mut flight_just_ended,
                        &mut flight_ended_at,
                        &mut initial_fuel_lb,
                        &mut paused_seconds_total,
                        &mut passed_taxi_threshold,
                        &mut in_replay_mode,
                        &mut replay_stable_ticks_normal,
                        &mut prev_absolute_time_s,
                        &mut predeparture_buffer,
                        &mut osd_emitted,
                        &mut osd_touch_fpm,
                        &mut osd_bounced,
                        &mut airborne_confirmed,
                    );
                    autosave_tick(
                        lib,
                        handle,
                        app,
                        pool,
                        state,
                        &current_flight_id,
                        &mut autosave_ticker,
                        &mut autosave_unavailable_logged,
                        autosave_pos,
                        paused_since.is_some(),
                        in_replay_mode,
                    );
                    // (v4.1.1 FIX) Gate detection uses the GSX INI
                    // on disk (`gsx_parking::find_nearest_parking`), which
                    // does NOT depend on SimConnect Facility Data. Before, this whole
                    // block was wrapped in `if facility_def_ok`,
                    // so if the Facility Data API failed —
                    // exactly what happens in MSFS 2020, the reason
                    // we abandoned it — ALL gate detection died
                    // silently even though the GSX INI existed. Decoupled:
                    // the triggers always run; the INI does the work.
                    let _ = facility_def_ok;

                    // (v4.6.3 FIX) On TAKEOFF (edge to Airborne):
                    //   1. If the DEPARTURE gate was not persisted but
                    //      we detected it in preflight (SharedState.current_gate),
                    //      we save it NOW to departure_gate — so it is not
                    //      lost even if the OUT trigger didn't write it
                    //      (e.g. the aircraft moved >75 m away from the parking during
                    //      pushback before the OUT).
                    //   2. We clear current_gate and the GSX menu cache. The
                    //      departure gate must NOT reappear as the ARRIVAL gate
                    //      at the destination — that was the bug: since
                    //      current_gate (of the departure) was never cleared,
                    //      finish_flight reused it as a fallback for arrival.
                    //      v4.5.0 only cleared the MENU cache; this was missing.
                    if !matches!(prev_phase, FlightPhase::Airborne)
                        && matches!(phase, FlightPhase::Airborne)
                    {
                        last_menu_gate = None;
                        last_applied_menu_gate = None;
                        let fid =
                            current_flight_id.lock().ok().and_then(|g| *g);
                        let state_c = state.clone();
                        let pool_c = pool.clone();
                        let app_c = app.clone();
                        tokio::spawn(async move {
                            // Take (and clear) the departure gate from
                            // SharedState so it doesn't contaminate the arrival.
                            let dep_gate = {
                                let mut guard = state_c.lock().await;
                                guard.status.current_gate.take()
                            };
                            if let (Some(id), Some(g)) = (fid, dep_gate) {
                                // Only fills in if departure_gate is empty
                                // (doesn't overwrite a value already saved from the INI).
                                let r = sqlx::query(
                                    "UPDATE flight_log SET departure_gate = ?1 \
                                     WHERE id = ?2 AND (departure_gate IS NULL OR departure_gate = '')",
                                )
                                .bind(g)
                                .bind(id)
                                .execute(&pool_c)
                                .await;
                                if matches!(r, Ok(res) if res.rows_affected() > 0) {
                                    let _ = app_c.emit("flightlog://changed", ());
                                }
                            }
                        });
                    }

                    // (v4.3.0) Read the gate that GSX shows in its in-sim
                    // menu (file on disk; does NOT touch the
                    // simulator's API). Covers airports WITHOUT a GSX profile.
                    // While the aircraft is stopped on the ground we read the
                    // file about every ~1 s; on seeing a NEW gate we fire the
                    // detection with the right role (preflight at departure,
                    // arrival at arrival). `request_gate_facility` gives
                    // priority to the GSX INI, so this NEVER
                    // overwrites a GSX profile.
                    {
                        let m_lat = data.latitude_deg;
                        let m_lon = data.longitude_deg;
                        let m_pos_real = !crate::flight_log::is_limbo(m_lat, m_lon);
                        let m_stationary = m_pos_real
                            && data.ground_velocity_kt < 1.0
                            && (matches!(phase, FlightPhase::OnGround)
                                || matches!(phase, FlightPhase::Landed));
                        if m_stationary
                            && last_menu_read_at.elapsed()
                                >= Duration::from_secs(1)
                        {
                            last_menu_read_at = std::time::Instant::now();
                            if let Some(menu_g) = crate::gsx_menu::gate_from_menu(
                                latest_gsx_subtitle.as_deref(),
                            ) {
                                last_menu_gate = Some((
                                    menu_g.clone(),
                                    std::time::Instant::now(),
                                ));
                                if last_applied_menu_gate.as_deref()
                                    != Some(menu_g.as_str())
                                {
                                    last_applied_menu_gate =
                                        Some(menu_g.clone());
                                    let role = if matches!(
                                        phase,
                                        FlightPhase::Landed
                                    ) {
                                        "arrival"
                                    } else {
                                        "preflight"
                                    };
                                    tracing::info!(
                                        target: "simconnect",
                                        "GSX menu shows gate \"{}\" → trigger {} (fallback without GSX profile)",
                                        menu_g, role
                                    );
                                    let seq = if role == "arrival" {
                                        &mut next_gate_seq_arr
                                    } else {
                                        &mut next_gate_seq_pre
                                    };
                                    request_gate_facility(
                                        lib,
                                        handle,
                                        pool,
                                        app,
                                        state,
                                        role,
                                        m_lat,
                                        m_lon,
                                        &current_flight_id,
                                        seq,
                                        &mut pending_gates,
                                        Some(menu_g.as_str()),
                                    );
                                }
                            }
                        }
                    }
                    // Most recent GSX menu gate that is still fresh
                    // (≤30 min). It is passed to the gate triggers below
                    // as a fallback when the INI doesn't match — e.g. at
                    // OUT, with the menu already closed, we reuse the one we saw
                    // while the user was requesting services in preflight.
                    let menu_gate_fresh: Option<String> = last_menu_gate
                        .as_ref()
                        .filter(|(_, t)| {
                            t.elapsed() < Duration::from_secs(30 * 60)
                        })
                        .map(|(g, _)| g.clone());

                    {
                        if prev_phase == FlightPhase::OnGround
                            && phase == FlightPhase::BlockOut
                        {
                            request_gate_facility(
                                lib,
                                handle,
                                pool,
                                app,
                                state,
                                "departure",
                                data.latitude_deg,
                                data.longitude_deg,
                                &current_flight_id,
                                &mut next_gate_seq_dep,
                                &mut pending_gates,
                                menu_gate_fresh.as_deref(),
                            );
                        } else if prev_phase == FlightPhase::Airborne
                            && phase == FlightPhase::Landed
                        {
                            request_gate_facility(
                                lib,
                                handle,
                                pool,
                                app,
                                state,
                                "arrival",
                                data.latitude_deg,
                                data.longitude_deg,
                                &current_flight_id,
                                &mut next_gate_seq_arr,
                                &mut pending_gates,
                                menu_gate_fresh.as_deref(),
                            );
                        }

                        // (v3.0.0) Preflight gate — we detect the gate
                        // before the OUT so the UI can show it
                        // while the user is loading fuel,
                        // pax, ATC, etc. Trigger:
                        //   · phase = OnGround
                        //   · gs < 1 kt (aircraft stopped)
                        //   · real position (not the loading one)
                        //   · we haven't requested yet for this airport
                        //     (or >15min have passed since the last one)
                        let lat = data.latitude_deg;
                        let lon = data.longitude_deg;
                        let gs = data.ground_velocity_kt;
                        let pos_real = !crate::flight_log::is_limbo(lat, lon);
                        if matches!(phase, FlightPhase::OnGround)
                            && gs < 1.0
                            && pos_real
                            && last_airport_check_at.elapsed()
                                >= Duration::from_secs(10)
                        {
                            last_airport_check_at = std::time::Instant::now();
                            // Resolve the nearest airport to know whether it
                            // changed since the last request.
                            let nearest_icao = std::thread::scope(|s| {
                                let h = s.spawn(|| {
                                    let rt = tokio::runtime::Builder::new_current_thread()
                                        .enable_all()
                                        .build()
                                        .ok()?;
                                    rt.block_on(
                                        crate::flight_log::nearest_airport_with_coords(
                                            pool, lat, lon,
                                        ),
                                    )
                                    .ok()
                                    .flatten()
                                    .map(|n| n.icao)
                                });
                                h.join().ok().flatten()
                            });
                            if let Some(icao) = nearest_icao.as_ref() {
                                let last = last_known_airport_icao.as_ref();
                                if last != Some(icao) {
                                    last_known_airport_icao =
                                        Some(icao.clone());
                                    // Update SharedState.current_airport_icao
                                    // — the frontend uses it for the SimBrief match.
                                    if let Ok(mut g) = state.try_lock() {
                                        g.status.current_airport_icao =
                                            Some(icao.clone());
                                    }
                                }
                                // (v3.4.11) Re-fire the detection if:
                                //   · the airport changed, OR
                                //   · >15min have passed (periodic fallback
                                //     in case the first detection
                                //     returned a wrong gate), OR
                                //   · **the aircraft moved >50m since the
                                //     last request** — this resolves
                                //     the case "spawned at an initial gate
                                //     and then taxied to another gate at the same
                                //     airport". Before, the watcher stayed
                                //     at the old gate.
                                let stale = preflight_gate_at
                                    .map(|t| t.elapsed() > Duration::from_secs(15 * 60))
                                    .unwrap_or(true);
                                let new_airport = preflight_gate_airport.as_ref()
                                    != Some(icao);
                                let moved_significantly = last_gate_request_pos
                                    .map(|(plat, plon)| {
                                        let m_per_deg_lat = 111_320.0_f64;
                                        let m_per_deg_lon = 111_320.0_f64
                                            * (lat.to_radians().cos()).abs();
                                        let dlat_m = (lat - plat) * m_per_deg_lat;
                                        let dlon_m = (lon - plon) * m_per_deg_lon;
                                        (dlat_m.powi(2) + dlon_m.powi(2)).sqrt() > 50.0
                                    })
                                    .unwrap_or(false);
                                if new_airport || stale || moved_significantly {
                                    preflight_gate_airport = Some(icao.clone());
                                    preflight_gate_at = Some(std::time::Instant::now());
                                    last_gate_request_pos = Some((lat, lon));
                                    if moved_significantly {
                                        tracing::info!(
                                            target: "simconnect",
                                            "preflight gate re-detect: aircraft moved >50m → re-trigger at {}",
                                            icao
                                        );
                                    }
                                    request_gate_facility(
                                        lib,
                                        handle,
                                        pool,
                                        app,
                                        state,
                                        "preflight",
                                        lat,
                                        lon,
                                        &current_flight_id,
                                        &mut next_gate_seq_pre,
                                        &mut pending_gates,
                                        menu_gate_fresh.as_deref(),
                                    );
                                }
                            }
                        }

                        // (v3.4.11) **Arrival gate post-taxi**.
                        // The touchdown trigger (Airborne→Landed,
                        // above in the match) fires on the runway
                        // — far from the gate, no parking within
                        // 75m, → None. Now we also fire
                        // while `phase == Landed` every time the
                        // aircraft is stopped (`gs<1`) and moved >50m
                        // since the last detection. That captures the
                        // "I'm now at the destination gate" moment.
                        if matches!(phase, FlightPhase::Landed)
                            && gs < 1.0
                            && pos_real
                            && last_arrival_check_at.elapsed()
                                >= Duration::from_secs(10)
                        {
                            last_arrival_check_at = std::time::Instant::now();
                            let moved_significantly = last_gate_request_pos
                                .map(|(plat, plon)| {
                                    let m_per_deg_lat = 111_320.0_f64;
                                    let m_per_deg_lon = 111_320.0_f64
                                        * (lat.to_radians().cos()).abs();
                                    let dlat_m = (lat - plat) * m_per_deg_lat;
                                    let dlon_m = (lon - plon) * m_per_deg_lon;
                                    (dlat_m.powi(2) + dlon_m.powi(2)).sqrt() > 50.0
                                })
                                .unwrap_or(true); // first arrival check after touchdown
                            if moved_significantly {
                                last_gate_request_pos = Some((lat, lon));
                                tracing::info!(
                                    target: "simconnect",
                                    "arrival gate re-detect post-taxi (gs<1, position changed) → trigger"
                                );
                                request_gate_facility(
                                    lib,
                                    handle,
                                    pool,
                                    app,
                                    state,
                                    "arrival",
                                    lat,
                                    lon,
                                    &current_flight_id,
                                    &mut next_gate_seq_arr,
                                    &mut pending_gates,
                                    menu_gate_fresh.as_deref(),
                                );
                            }
                        }
                    }
                }
                SIMCONNECT_RECV_ID_FACILITY_DATA => {
                    // (v0.1.26) A node of the AIRPORT hierarchy.
                    // We only care about TAXI_PARKING.
                    let evt = unsafe {
                        &*(p_data as *const sc::SIMCONNECT_RECV_FACILITY_DATA)
                    };
                    let req_id = evt.UserRequestId;
                    let ntype = evt.Type;
                    let is_list = evt.IsListItem;
                    let item_idx = evt.ItemIndex;
                    let list_size = evt.ListSize;
                    // (v2.0.0) We log every event to diagnose
                    // why we sometimes don't collect parkings. The
                    // user reported "Stand · X° Ym from ICAO" (fallback)
                    // even at large airports — if we see types
                    // other than 15 (TAXI_PARKING) we'll have clues.
                    tracing::debug!(
                        target: "simconnect",
                        "FACILITY_DATA req={} type={} is_list={} item={} list_size={}",
                        req_id, ntype, is_list, item_idx, list_size
                    );
                    // (v3.4.5) Parse AIRPORT (center of the airport) and
                    // TAXI_PARKING (bias offsets in meters) separately.
                    let base = unsafe {
                        (p_data as *const u8).add(
                            std::mem::size_of::<sc::SIMCONNECT_RECV_FACILITY_DATA>() - 4,
                        )
                    };
                    if ntype == sc::SIMCONNECT_FACILITY_DATA_AIRPORT {
                        // Layout AIRPORT en nuestra def:
                        //   [f64 LATITUDE] [f64 LONGITUDE]
                        let lat = unsafe {
                            std::ptr::read_unaligned(base as *const f64)
                        };
                        let lon = unsafe {
                            std::ptr::read_unaligned(base.add(8) as *const f64)
                        };
                        if let Some(p) = pending_gates.get_mut(&req_id) {
                            p.airport_lat = Some(lat);
                            p.airport_lon = Some(lon);
                            tracing::debug!(
                                target: "simconnect",
                                "RECV_FACILITY_DATA req={} AIRPORT center=({:.4},{:.4})",
                                req_id, lat, lon
                            );
                        }
                    } else if ntype == sc::SIMCONNECT_FACILITY_DATA_TAXI_PARKING {
                        // Layout TAXI_PARKING en nuestra def (v3.4.5):
                        //   [i32 TYPE] [i32 NAME] [u32 NUMBER] [i32 SUFFIX]
                        //   [f32 BIAS_X] [f32 BIAS_Z]  (SDK types)
                        // unaligned reads — the bytes are packed(4).
                        let type_id = unsafe {
                            std::ptr::read_unaligned(base as *const u32)
                        };
                        let name_id = unsafe {
                            std::ptr::read_unaligned(base.add(4) as *const u32)
                        };
                        let number = unsafe {
                            std::ptr::read_unaligned(base.add(8) as *const u32)
                        };
                        let suffix = unsafe {
                            std::ptr::read_unaligned(base.add(12) as *const u32)
                        };
                        let bias_x = unsafe {
                            std::ptr::read_unaligned(base.add(16) as *const f32)
                        } as f64;
                        let bias_z = unsafe {
                            std::ptr::read_unaligned(base.add(20) as *const f32)
                        } as f64;
                        if let Some(p) = pending_gates.get_mut(&req_id) {
                            p.parkings.push(ParkingSpot {
                                type_id,
                                name_id,
                                number,
                                suffix,
                                bias_x,
                                bias_z,
                            });
                        }
                    }
                }
                SIMCONNECT_RECV_ID_FACILITY_DATA_END => {
                    let evt = unsafe {
                        &*(p_data as *const sc::SIMCONNECT_RECV_FACILITY_DATA_END)
                    };
                    let req_id = evt.RequestId;
                    // (v3.4.4) Diagnostic log — if we get here but
                    // pending_gates doesn't have the entry, we know
                    // the RequestId doesn't match. Before, this branch was
                    // silent and left us blind when something failed.
                    if let Some(pending) = pending_gates.remove(&req_id) {
                        tracing::info!(
                            target: "simconnect",
                            "RECV_FACILITY_DATA_END req={} → processing {} parkings",
                            req_id,
                            pending.parkings.len()
                        );
                        process_pending_gate(pool, app, state, pending);
                    } else {
                        tracing::warn!(
                            target: "simconnect",
                            "RECV_FACILITY_DATA_END req={} but there was no entry in pending_gates (orphan response?)",
                            req_id
                        );
                    }
                }
                SIMCONNECT_RECV_ID_CLIENT_DATA => {
                    // (v3.4.7) GSX Client Data Area dispatch — discovery
                    // mode with MULTIPLE candidates. Each one
                    // has a different request_id (100..103), so
                    // we know which CDA emitted it.
                    let evt = unsafe {
                        &*(p_data as *const sc::SIMCONNECT_RECV_CLIENT_DATA)
                    };
                    let request_id = evt.dwRequestID;

                    let cda_name = match request_id {
                        100 => Some("FSDT_GSX_AIRCRAFT_DATA"),
                        101 => Some("FSDT_GSX_MENU"),
                        102 => Some("FSDT_GSX_PIPE_TO_PLANE"),
                        103 => Some("FSDT_GSX_BYPASS_PIN"),
                        _ => None,
                    };
                    if let Some(name) = cda_name {
                        let base = unsafe {
                            (p_data as *const u8).add(
                                std::mem::size_of::<sc::SIMCONNECT_RECV_CLIENT_DATA>() - 4,
                            )
                        };
                        // Dump 128 bytes — hex in blocks of 16
                        let mut all_hex = String::with_capacity(300);
                        let mut all_ascii = String::with_capacity(140);
                        let mut nonzero = 0_usize;
                        for i in 0..128_usize {
                            let b = unsafe { *base.add(i) };
                            if b != 0 { nonzero += 1; }
                            all_hex.push_str(&format!("{:02x}", b));
                            if i % 16 == 15 { all_hex.push(' '); }
                            all_ascii.push(if (0x20..0x7F).contains(&b) {
                                b as char
                            } else {
                                '.'
                            });
                            if i % 16 == 15 { all_ascii.push(' '); }
                        }
                        // We only log when there are non-zero bytes or
                        // every 30 emissions of zeros — avoids flooding
                        // the log with endless "all zeros".
                        let should_log = nonzero > 0 || (ticks_since_emit % 30 == 0);
                        if should_log {
                            tracing::info!(
                                target: "simconnect",
                                "GSX_CDA[{}] req={} nonzero={}B hex: {}",
                                name, request_id, nonzero, all_hex.trim()
                            );
                            tracing::info!(
                                target: "simconnect",
                                "GSX_CDA[{}] req={} ascii: \"{}\"",
                                name, request_id, all_ascii.trim()
                            );
                        }
                    }
                }
                _ => {
                    // Other messages (OPEN, EVENT, etc.) we
                    // ignore — we only care about SIMOBJECT_DATA.
                }
            }
        }
    }

    /// (#22) Asks the sim to save the flight when the autosave is due.
    /// Runs on the watcher thread, which owns the SimConnect handle; the
    /// file work continues in `flight_autosave::after_save`.
    #[allow(clippy::too_many_arguments)]
    /// (#22) Sends a queued load to the sim. A load of a SimFleet flight
    /// continues that flight: it becomes the current one again (an
    /// interrupted flight is resumed) and the jump is not a takeoff, a
    /// landing or a new flight (see `flight_autosave::reloading`).
    fn apply_pending_load(
        lib: &sc::SimConnectLib,
        handle: sc::HANDLE,
        app: &AppHandle,
        pool: &SqlitePool,
        current_flight_id: &std::sync::Arc<std::sync::Mutex<Option<i64>>>,
        phase: &mut FlightPhase,
    ) {
        use crate::flight_autosave as fa;
        let Some(req) = fa::take_pending_load() else { return };
        let done = |ok: bool, reason: &str| {
            let _ = app.emit(
                fa::EVENT_LOADED,
                serde_json::json!({ "ok": ok, "reason": reason, "flightId": req.flight_id }),
            );
        };
        let Some(load) = lib.FlightLoad else {
            tracing::warn!(target: "autosave", "this SimConnect.dll has no SimConnect_FlightLoad");
            return done(false, "unsupported");
        };
        let current = current_flight_id.lock().ok().and_then(|g| *g);
        if let (Some(want), Some(cur)) = (req.flight_id, current) {
            if want != cur {
                tracing::warn!(target: "autosave", "load of flight {want} refused: flight {cur} is in progress");
                return done(false, "other_flight");
            }
        }
        let c_path = sc::cstr(&req.path.to_string_lossy());
        let hr = unsafe { load(handle, c_path.as_ptr()) };
        note_sent(lib, handle, "FlightLoad");
        if !sc::succeeded(hr) {
            tracing::warn!(target: "autosave", "FlightLoad failed (0x{:08x}) for {}", hr as u32, req.path.display());
            return done(false, "sim_refused");
        }
        fa::begin_reload(req.flight_id, std::time::Instant::now());
        tracing::info!(target: "autosave", "loading {} (flight {:?})", req.path.display(), req.flight_id);
        if let (Some(fid), None) = (req.flight_id, current) {
            // The flight is open but not current (the sim was restarted):
            // it becomes current again, already flown.
            if let Ok(mut g) = current_flight_id.lock() {
                *g = Some(fid);
            }
            *phase = FlightPhase::Airborne;
            let pool_c = pool.clone();
            let _ = std::thread::spawn(move || {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .ok()
                    .map(|rt| rt.block_on(crate::flight_log::clear_interrupted(&pool_c)))
            })
            .join();
            let _ = app.emit("flightlog://changed", ());
            let _ = app.emit("flightlog://incomplete", ());
        } else if req.flight_id.is_some() {
            // (05/12) Resuming the current flight (the sim was left at its
            // menu): the resume notice is answered.
            clear_interrupted_blocking(pool);
            let _ = app.emit("flightlog://incomplete", ());
        }
        done(true, "loading");
    }

    /// (05/12) Marks the open flight as interrupted (the sim closed or went
    /// back to its menu mid-flight) and tells the interface, which then
    /// offers to resume it from a save, keep it or delete it.
    fn mark_open_flight_interrupted(
        pool: &SqlitePool,
        app: &AppHandle,
        current_flight_id: &std::sync::Arc<std::sync::Mutex<Option<i64>>>,
        why: &str,
    ) {
        let Some(fid) = current_flight_id.lock().ok().and_then(|g| *g) else { return };
        let pool_c = pool.clone();
        let marked = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok()
                .map(|rt| rt.block_on(crate::flight_log::mark_interrupted(&pool_c, fid)))
        })
        .join();
        if let Ok(Some(Ok(()))) = marked {
            tracing::info!(target: "simconnect", "flight {fid} interrupted: {why}");
            let _ = app.emit("flightlog://incomplete", ());
        }
    }

    /// How long the aircraft must sit at a loading position, outside a
    /// reload, before an open flight counts as interrupted.
    const LIMBO_INTERRUPTS_AFTER: Duration = Duration::from_secs(15);
    /// (first loading-position sample, already reported)
    static LIMBO: std::sync::Mutex<Option<(std::time::Instant, bool)>> = std::sync::Mutex::new(None);

    /// One sample at a loading position: true once, when it has lasted
    /// [`LIMBO_INTERRUPTS_AFTER`] (a reload in progress never counts).
    fn limbo_tick(now: std::time::Instant, reloading: bool) -> bool {
        let Ok(mut g) = LIMBO.lock() else { return false };
        if reloading {
            *g = None;
            return false;
        }
        let (since, reported) = g.get_or_insert((now, false));
        if !*reported && now.duration_since(*since) >= LIMBO_INTERRUPTS_AFTER {
            *reported = true;
            return true;
        }
        false
    }

    fn limbo_clear() {
        if let Ok(mut g) = LIMBO.lock() {
            *g = None;
        }
    }

    fn clear_interrupted_blocking(pool: &SqlitePool) {
        let pool_c = pool.clone();
        let _ = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok()
                .map(|rt| rt.block_on(crate::flight_log::clear_interrupted(&pool_c)))
        })
        .join();
    }

    fn autosave_tick(
        lib: &sc::SimConnectLib,
        handle: sc::HANDLE,
        app: &AppHandle,
        pool: &SqlitePool,
        state: &SharedState,
        current_flight_id: &std::sync::Arc<std::sync::Mutex<Option<i64>>>,
        ticker: &mut crate::flight_autosave::Ticker,
        unavailable_logged: &mut bool,
        (lat, lon, alt_ft, agl_ft, on_ground): (f64, f64, f64, f64, bool),
        paused: bool,
        replay: bool,
    ) {
        use crate::flight_autosave as fa;
        let flight_id = current_flight_id.lock().ok().and_then(|g| *g);
        let sample = fa::Sample { flight_id, on_ground, agl_ft, paused, replay };
        let now = std::time::Instant::now();
        // (05/12) «Save now»: any height, only refused with no flight open
        // or while a replay or a reload freezes the flight.
        let manual = fa::take_manual_save();
        if manual && (flight_id.is_none() || replay) {
            let reason = if flight_id.is_none() { "no_flight" } else { "replay" };
            tracing::info!(target: "autosave", "manual save refused: {reason}");
            let _ = app.emit(
                fa::EVENT_SAVED,
                serde_json::json!({ "flightId": flight_id, "ok": false, "manual": true, "reason": reason }),
            );
            return;
        }
        if !manual && !ticker.due(&sample, &fa::config(), now) {
            return;
        }
        let Some(fid) = flight_id else { return };
        ticker.sent(now);
        let Some(save) = lib.FlightSave else {
            if !*unavailable_logged {
                *unavailable_logged = true;
                tracing::warn!(target: "autosave", "this SimConnect.dll has no SimConnect_FlightSave: autosave unavailable");
            }
            return;
        };
        let Some(data_dir) = fa::data_dir(app) else { return };
        let path = match fa::new_save_path(&data_dir, fid) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(target: "autosave", "cannot create the saves folder: {e}");
                return;
            }
        };
        let (title, phase) = state
            .try_lock()
            .map(|g| {
                let s = &g.status;
                let route = match (&s.origin_icao, &s.destination_icao) {
                    (Some(o), Some(d)) => format!("{o}-{d}"),
                    (Some(o), None) => o.clone(),
                    _ => format!("#{fid}"),
                };
                (format!("SimFleet {route}"), s.phase_label.clone())
            })
            .unwrap_or_else(|_| (format!("SimFleet #{fid}"), None));
        let c_path = sc::cstr(&path.to_string_lossy());
        let c_title = sc::cstr(&title);
        let c_desc = sc::cstr("SimFleet autosave");
        // Flags 1, as MSFS_Autosave sends it.
        let hr = unsafe { save(handle, c_path.as_ptr(), c_title.as_ptr(), c_desc.as_ptr(), 1) };
        note_sent(lib, handle, "FlightSave");
        if !sc::succeeded(hr) {
            tracing::warn!(target: "autosave", "FlightSave failed (0x{:08x}) for flight {fid}", hr as u32);
            return;
        }
        tracing::info!(target: "autosave", "flight {fid}: save requested at {:.0} ft AGL -> {}", agl_ft, path.display());
        fa::after_save(
            app.clone(),
            pool.clone(),
            fid,
            path,
            fa::SaveContext {
                lat: Some(lat),
                lon: Some(lon),
                alt_ft: Some(alt_ft.round() as i64),
                agl_ft: Some(agl_ft.round() as i64),
                phase,
                manual,
            },
        );
    }

    fn handle_aircraft_data(
        data: AircraftData,
        pool: &SqlitePool,
        app: &AppHandle,
        state: &SharedState,
        phase: &mut FlightPhase,
        current_flight_id: &std::sync::Arc<std::sync::Mutex<Option<i64>>>,
        max_alt_ft: &mut i64,
        max_gs_kt: &mut i64,
        max_tas_kt: &mut i64,
        max_sim_rate: &mut f64,
        recent_vs: &mut std::collections::VecDeque<f64>,
        ticks_since_persist: &mut u32,
        ticks_since_emit: &mut u32,
        captured_landing_fpm: &mut Option<i64>,
        post_touchdown_ticks_remaining: &mut u32,
        engines_seen_running: &mut bool,
        n2_seen_running: &mut bool,
        idle_ticks_in_landed: &mut u32,
        engines_off_ticks: &mut u32,
        flight_just_ended: &mut bool,
        flight_ended_at: &mut Option<std::time::Instant>,
        initial_fuel_lb: &mut Option<f64>,
        paused_seconds_total: &mut u64,
        passed_taxi_threshold: &mut bool,
        in_replay_mode: &mut bool,
        replay_stable_ticks_normal: &mut u32,
        prev_absolute_time_s: &mut Option<f64>,
        predeparture_buffer: &mut std::collections::VecDeque<(
            String,
            crate::flight_log::TrackPointInsert,
        )>,
        osd_emitted: &mut bool,
        osd_touch_fpm: &mut Option<i64>,
        osd_bounced: &mut bool,
        airborne_confirmed: &mut bool,
    ) {
        // (v4.0.0 P7.7) Replay/Slew detection FIRST — before
        // processing any other state machine logic.
        //
        // Three signals:
        //   1. SIMULATION RATE != 1.0 (forward/backward replay or
        //      accelerated time). Tolerance: 0.95..1.05 normal.
        //   2. IS SLEW ACTIVE == 1 (Q14: slew counts as replay).
        //   3. ABSOLUTE TIME goes backwards vs the previous sample.
        //      → the strongest signal; with forward replay it can be
        //      confused with a blip but going backwards is indisputable.
        //
        // Entering replay mode: instantaneous (1 tick is enough).
        // Leaving replay mode: 20 ticks (~5s at 4Hz) sustained
        //   of normal conditions. Without this, we could leave
        //   prematurely on an isolated tick of SIMULATION RATE=1.
        let sim_rate = data.simulation_rate;
        let slew_active = data.is_slew_active >= 0.5;
        let abs_time = data.absolute_time_s;
        let time_regressed = match *prev_absolute_time_s {
            Some(prev) if abs_time.is_finite() && prev.is_finite() => {
                abs_time + 0.001 < prev
            }
            _ => false,
        };
        *prev_absolute_time_s = if abs_time.is_finite() { Some(abs_time) } else { None };
        // (#32) Time acceleration (rate > 1) is a real flight flown faster:
        // it is recorded normally and the flight is marked as accelerated.
        // Only a slowed or reversed rate (replay scrubbing) is a replay
        // signal; a fast rate only keeps an ongoing replay (fast-forward).
        let rate_slow = sim_rate.is_finite() && sim_rate < 0.95;
        let rate_fast = sim_rate.is_finite() && sim_rate > 1.05;
        // (v4.0.0 P7.7 iter 2) External replay detection.
        let lat_lon_frozen = data.is_lat_lon_freeze >= 0.5;
        let altitude_frozen = data.is_altitude_freeze >= 0.5;
        let attitude_frozen = data.is_attitude_freeze >= 0.5;
        // (v3.20.0) GSX does the pushback by freezing the aircraft's lat/lon + altitude +
        // attitude ON THE GROUND, and some handlers also briefly activate
        // slew. That triggered a FALSE "replay/slew" on every
        // pushback. A real replay (Flight Recorder, MSFS native replay)
        // reproduces the flight IN THE AIR. That's why the
        // freeze and slew signals only count as replay when the aircraft is
        // IN FLIGHT. On the ground, freeze/slew = normal ops (GSX, jetway,
        // repositioning) and are ignored. `sim_rate` and `time_regress` still
        // always count (GSX doesn't cause them).
        let on_ground = data.on_ground >= 0.5;
        let airborne = !on_ground;

        // (v6 #2b) INSTANT landing OSD. Uses `osd_touch_fpm` (FPM of the
        // CURRENT touch, set by STREAM-B on EACH touch — not the "most negative of
        // the session" of `captured_landing_fpm`, which repeated the same value between
        // landings). Emits at the touch (not on braking). The re-arm uses height
        // AGL > 150ft to NOT confuse a bounce (still low) with a go-around
        // (climbing): so a bounce re-emits with the bounced flag instead of resetting.
        let agl_ft = data.alt_above_ground_ft;
        if airborne && agl_ft > 150.0 {
            *osd_emitted = false;
            *osd_touch_fpm = None;
            *osd_bounced = false;
        } else if on_ground && !*osd_emitted && data.ground_velocity_kt >= 30.0 {
            // (v6.2.9) Anti-false-positive guard: a REAL landing touches the runway
            // rolling fast (>=30 kt). In the MSFS 2024 MENU (changing aircraft)
            // the aircraft appears STOPPED (0 kt) and triggered a spurious OSD
            // "0 fpm / 1.00 G" over the menu — now it is ignored.
            if let Some(td_fpm) = *osd_touch_fpm {
                let g = data.g_force;
                let pitch_rad = data.pitch_radians;
                let bank_rad = data.bank_radians;
                let wind_dir = data.ambient_wind_dir_deg;
                let wind_kt = data.ambient_wind_vel_kt;
                let hdg = data.heading_deg;
                let payload = serde_json::json!({
                    "fpm": td_fpm,
                    "grade": crate::flight_log::landing_grade(td_fpm),
                    "gForce": g,
                    "pitch": pitch_rad.to_degrees(),
                    "roll": bank_rad.to_degrees(),
                    "windDir": wind_dir,
                    "windKt": wind_kt,
                    "headingDeg": hdg,
                    "bounced": *osd_bounced,
                });
                let _ = app.emit("landing://osd", payload);
                *osd_emitted = true;
                tracing::info!(
                    target: "simconnect",
                    "OSD aterrizaje emitido (fpm={td_fpm} bounce={})", *osd_bounced
                );
            }
        }

        let any_freeze = lat_lon_frozen || altitude_frozen || attitude_frozen;
        // (v3.29.0 #1) HYSTERESIS entering/staying in replay.
        //
        // "Hard" signals (abnormal sim rate, time going backwards) are
        // caused ONLY by a replay/slew — GSX never produces them. They always
        // count, in the air or on the ground.
        //
        // "Soft" signals (lat-lon/alt/attitude freeze, active slew):
        //   · To ENTER we require `airborne`. GSX does the pushback
        //     by freezing the aircraft ON THE GROUND; without the gate, every pushback
        //     would give a false "replay".
        //   · To STAY we do NOT require airborne. A replay (native or
        //     Flight Recorder) that ALREADY landed stays frozen on the ground.
        //     The previous bug: on touching the runway the aircraft went on_ground,
        //     `airborne` fell to false, the soft signals were nullified and
        //     the watcher LEFT replay right at touchdown → it processed
        //     a FALSE landing. By keeping the soft signals active
        //     on the ground while we are already in replay, the replay stays
        //     detected during and after the landing.
        // (#22) A save being loaded: the aircraft jumps and the sim rebuilds
        // the flight. Treated like a replay until it settles.
        crate::flight_autosave::note_reload_position(
            data.latitude_deg,
            data.longitude_deg,
            any_freeze,
            std::time::Instant::now(),
        );
        let reloading = crate::flight_autosave::reloading(std::time::Instant::now());
        let hard_signal = rate_slow || time_regressed || reloading;
        let soft_signal = any_freeze || slew_active;
        let is_replay_enter = hard_signal || (airborne && soft_signal);
        let is_replay_stay = hard_signal || soft_signal || rate_fast;
        let is_replay_now = if *in_replay_mode {
            is_replay_stay
        } else {
            is_replay_enter
        };

        // Determine the primary cause for the UI payload. On the ground we only
        // label freeze/slew as the cause if we are ALREADY in replay
        // (consistent with the hysteresis above).
        let soft_counts = airborne || *in_replay_mode;
        let cause = if reloading {
            "reload"
        } else if any_freeze && soft_counts {
            "external_replay"
        } else if slew_active && soft_counts {
            "slew"
        } else if time_regressed {
            "time_regress"
        } else if rate_slow || (rate_fast && *in_replay_mode) {
            "sim_rate"
        } else {
            "normal"
        };

        if is_replay_now {
            if !*in_replay_mode {
                tracing::warn!(
                    target: "simconnect",
                    "REPLAY/SLEW DETECTADO — cause={} sim_rate={:.2} slew={} time_regressed={} ll_freeze={} alt_freeze={} att_freeze={} — freezing state machine",
                    cause, sim_rate, slew_active, time_regressed,
                    lat_lon_frozen, altitude_frozen, attitude_frozen
                );
                *in_replay_mode = true;
                // (v4.0.0 P7.7 iter 3) Reset captured_landing_fpm.
                // If Stream B had captured an FPM before the replay
                // and it was not yet persisted in finish, we don't want
                // a dispatch during the replay to reuse that value.
                // The next REAL touchdown (post-cooldown) will have
                // to capture again from 0.
                *captured_landing_fpm = None;
                *post_touchdown_ticks_remaining = 0;
                #[derive(serde::Serialize, Clone)]
                #[serde(rename_all = "camelCase")]
                struct ReplayPayload {
                    active: bool,
                    sim_rate: f64,
                    is_slew: bool,
                    is_external_replay: bool,
                    cause: String,
                }
                let _ = app.emit(
                    "flight://replay",
                    ReplayPayload {
                        active: true,
                        sim_rate,
                        is_slew: slew_active,
                        is_external_replay: any_freeze,
                        cause: cause.to_string(),
                    },
                );
            }
            *replay_stable_ticks_normal = 0;
        } else if *in_replay_mode {
            *replay_stable_ticks_normal = replay_stable_ticks_normal.saturating_add(1);
            // (v4.0.0 P7.7 iter 3) Widened threshold: 20→60 ticks
            // (5s→15s) of sustained normal operation. Motivation:
            // after an external replay (Flight Recorder), the aircraft may
            // be left in a strange physical state (air+vs=0 on the runway, or
            // ground+engines OFF). With only 5s the state machine
            // resumed and fired spurious transitions (false
            // touchdowns, engine shutdowns that closed the open flight).
            // 15s gives margin for the aircraft to "settle" or for
            // the user to start/finish manually.
            // (05/12) After a resumed save the reload window already
            // covered the settling: 2 s are enough.
            let calm_ticks =
                if crate::flight_autosave::reload_recently_ended(std::time::Instant::now()) { 8 } else { 60 };
            if *replay_stable_ticks_normal >= calm_ticks {
                tracing::info!(
                    target: "simconnect",
                    "REPLAY/SLEW disabled — normal operation sustained for {}s, resuming state machine",
                    *replay_stable_ticks_normal / 4
                );
                *in_replay_mode = false;
                *replay_stable_ticks_normal = 0;
                #[derive(serde::Serialize, Clone)]
                #[serde(rename_all = "camelCase")]
                struct ReplayPayload {
                    active: bool,
                    sim_rate: f64,
                    is_slew: bool,
                    is_external_replay: bool,
                    cause: String,
                }
                let _ = app.emit(
                    "flight://replay",
                    ReplayPayload {
                        active: false,
                        sim_rate,
                        is_slew: false,
                        is_external_replay: false,
                        cause: "normal".to_string(),
                    },
                );
            }
        }

        // While we are in replay, we process NOTHING. We exit.
        // This prevents:
        //   · Persisting track samples with the replay's coords.
        //   · False OOOI transitions (OUT/OFF/ON/IN).
        //   · Updates of max_altitude / max_gs with re-lived values.
        //   · Touchdown FPM capture during replay (Stream B continues
        //     but doesn't write because captured_landing_fpm is read
        //     from Stream A, which does not execute this path).
        if *in_replay_mode {
            return;
        }

        // (05/12) The aircraft at a loading position: MSFS is loading a
        // flight or is back at its menu. Nothing flies there (a real test
        // went Airborne → pushback at 0,90 on exiting to the menu), so the
        // state machine skips it. A flight left open there for a while is
        // offered to resume.
        if crate::flight_log::is_limbo(data.latitude_deg, data.longitude_deg) {
            if limbo_tick(std::time::Instant::now(), crate::flight_autosave::reloading(std::time::Instant::now())) {
                mark_open_flight_interrupted(pool, app, current_flight_id, "the sim went back to its menu mid-flight");
            }
            return;
        }
        limbo_clear();

        // (19/10) Stage 3A — own Tech Log: every real sample (not replay)
        // feeds the open flight's maintenance recorder.
        // Note: in SimConnect, pitch with the nose UP is negative.
        crate::mx::recorder::feed(crate::mx::recorder::WatcherSample {
            sim_time_s: data.absolute_time_s,
            on_ground: data.on_ground >= 0.5,
            ias: data.indicated_airspeed_kt,
            gs: data.ground_velocity_kt,
            alt_ft: data.altitude_ft,
            agl_ft: data.alt_above_ground_ft,
            vs_fpm: data.vertical_speed_fpm,
            pitch_up_deg: -data.pitch_radians.to_degrees(),
            bank_deg: data.bank_radians.to_degrees(),
            g: data.g_force,
            flaps_pct: data.flaps_handle_pct,
            gear_handle_down: data.gear_handle >= 0.5,
            eng_running: [data.eng_combustion_1 >= 0.5, data.eng_combustion_2 >= 0.5],
            n1: [data.eng_n1_1, data.eng_n1_2],
            egt: [data.eng_egt_1, data.eng_egt_2],
            overspeed_warning: data.overspeed_warning >= 0.5,
            stall_warning: data.stall_warning >= 0.5,
            precip_state: data.ambient_precip_state,
        });

        let lat = data.latitude_deg;
        let lon = data.longitude_deg;
        let alt = data.altitude_ft;
        let gs = data.ground_velocity_kt;
        let on_ground = data.on_ground >= 0.5;
        let vs = data.vertical_speed_fpm;
        let tas = data.true_airspeed_kt;
        // (21/10) On the FBW, its lever (the standard simvar doesn't change).
        let parking_brake_set = effective_parking_brake(data.parking_brake);
        // Sum of the 4 ENG COMBUSTION slots. >= 0.5 in ANY
        // slot means that engine is on. "All off"
        // = no slot ≥ 0.5. For aircraft with < 4 engines
        // the unused slots are constant 0.0, so there is no
        // need to know NUMBER OF ENGINES.
        let engine_slots = [
            data.eng_combustion_1,
            data.eng_combustion_2,
            data.eng_combustion_3,
            data.eng_combustion_4,
        ];
        let any_engine_running = engine_slots.iter().any(|v| *v >= 0.5);
        let all_engines_off = !any_engine_running;
        // (v4.32.0) N2 (core RPM) per engine. We use it as the flight-END
        // trigger on jets: N2 drops SLOWLY after cutting fuel
        // (from ~60% to <5% in ~30s), unlike ENG COMBUSTION which
        // goes off instantly. That gives the pilot time to complete the
        // shutdown + set the parking brake BEFORE the flight
        // closes and stops recording (user request + fixes the
        // false "parking brake not applied").
        let n2_slots = [
            data.eng_n2_1,
            data.eng_n2_2,
            data.eng_n2_3,
            data.eng_n2_4,
        ];
        let any_n2_high = n2_slots.iter().any(|v| *v >= 50.0);
        let all_n2_below_5 = n2_slots.iter().all(|v| *v < 5.0);
        // (v2.2.0) PUSHBACK STATE enum 0..3 — local copy of the packed field.
        let pushback_raw = data.pushback_state;
        let in_pushback = pushback_raw >= 0.5 && pushback_raw < 2.5;

        // Basic validation — SimConnect occasionally emits NaN
        // while the flight is loading.
        if !(lat.is_finite() && lon.is_finite()) {
            return;
        }

        // One-shot marker: once an engine is seen on during
        // this flight, we remember it. Without this the "all engines
        // off" check would be trivially true when loading the sim before
        // turning engines on — and would trigger a spurious finish. It counts during
        // all phases with an active flight (BlockOut/Airborne/Landed).
        if matches!(
            *phase,
            FlightPhase::BlockOut | FlightPhase::Airborne | FlightPhase::Landed
        ) && any_engine_running
        {
            *engines_seen_running = true;
        }
        // (v4.32.0) One-shot N2 marker: once high N2 is seen in
        // this flight, the aircraft is a jet and we use the N2<5% trigger.
        if matches!(
            *phase,
            FlightPhase::BlockOut | FlightPhase::Airborne | FlightPhase::Landed
        ) && any_n2_high
        {
            *n2_seen_running = true;
        }

        // Update max altitude tracking (only in phases with an active flight;
        // loading/menu samples can give unrealistic altitudes).
        let alt_int = alt as i64;
        if matches!(*phase, FlightPhase::BlockOut | FlightPhase::Airborne | FlightPhase::Landed)
            && alt_int > *max_alt_ft
        {
            let prev = *max_alt_ft;
            *max_alt_ft = alt_int;
            // (fix) Write throttle: we only persist when CROSSING each 100 ft
            // band, not on every tick. Before, at ~4 Hz, a climb triggered
            // thousands of UPDATE flight_log (pool contention + disk
            // wear). The in-memory max stays exact; the DB stays within ±100 ft, which
            // is plenty for a "max altitude" datum.
            if alt_int / 100 > prev / 100 {
                let id_opt = current_flight_id.lock().ok().and_then(|g| *g);
                if let Some(id) = id_opt {
                    let pool_c = pool.clone();
                    let alt_c = *max_alt_ft;
                    tokio::spawn(async move {
                        let _ = crate::flight_log::touch_max_altitude(&pool_c, id, alt_c).await;
                    });
                }
            }
        }

        // (#32) The highest time acceleration of the open flight, outside
        // replays (a replay's fast-forward is not the flight's).
        if rate_fast && !*in_replay_mode && sim_rate > *max_sim_rate {
            if let Some(id) = current_flight_id.lock().ok().and_then(|g| *g) {
                tracing::info!(target: "simconnect", "Flight {id} accelerated: sim rate {:.1}x", sim_rate);
                *max_sim_rate = sim_rate;
                let pool_c = pool.clone();
                tokio::spawn(async move {
                    if let Err(e) = crate::flight_log::note_sim_rate(&pool_c, id, sim_rate).await {
                        tracing::warn!(target: "simconnect", "sim rate of flight {id}: {e:#}");
                    }
                });
            }
        }

        // Track max GS / TAS only while a flight is open
        // (we avoid counting the pre-takeoff taxi as "max").
        if matches!(*phase, FlightPhase::Airborne | FlightPhase::Landed) {
            let gs_int = gs as i64;
            if gs_int > *max_gs_kt {
                *max_gs_kt = gs_int;
            }
            let tas_int = tas as i64;
            if tas_int > *max_tas_kt {
                *max_tas_kt = tas_int;
            }
        }

        // VS window — capacity 24 (~6s at 4Hz) to capture
        // the touchdown VS without missing the peak.
        if recent_vs.len() >= 24 {
            recent_vs.pop_front();
        }
        recent_vs.push_back(vs);

        // Track idle ticks in Landed — used as a fallback timeout
        // if the engines are never shut down (gliders, electrics,
        // a user who left the app open after parking).
        if matches!(*phase, FlightPhase::Landed) {
            if gs < 1.0 {
                *idle_ticks_in_landed = idle_ticks_in_landed.saturating_add(1);
            } else {
                *idle_ticks_in_landed = 0;
            }
        } else {
            *idle_ticks_in_landed = 0;
        }

        // (v5.3.4) Counts ticks with engines off in Landed — starts at
        // the fuel cutoff. Gives the grace for the spool-down before
        // closing (see `engines_shutdown`).
        if matches!(*phase, FlightPhase::Landed) && all_engines_off {
            *engines_off_ticks = engines_off_ticks.saturating_add(1);
        } else {
            *engines_off_ticks = 0;
        }
        // (v5.3.4) If the engines start again, it is no longer "post-arrival".
        if any_engine_running {
            *flight_just_ended = false;
            *flight_ended_at = None;
        }

        // (v4.0.0 P7.5) Post-touchdown observation window. The
        // Airborne→Landed transition sets `post_touchdown_ticks_remaining`
        // to 12 (3s @ 4Hz). While it is > 0 and we are still in Landed,
        // we re-read the `PLANE TOUCHDOWN NORMAL VELOCITY` simvar and
        // `vs` on EVERY tick, keeping the MIN (most negative) if it
        // improves the captured value. This covers the case where the
        // simvar was not yet ready on the first post-touch tick
        // (Fenix A319, FBW A380, other third-party aircraft that
        // update the simvar 1-3 frames later).
        //
        // We persist to the DB only when the MIN drops (no touch_landing
        // spam). On leaving Landed (touch-and-go or
        // IN/OnGround), we don't need an explicit reset — the state
        // machine transition does it.
        if matches!(*phase, FlightPhase::Landed) && *post_touchdown_ticks_remaining > 0 {
            *post_touchdown_ticks_remaining -= 1;
            // Read the simvar again.
            let live_simvar = data.touchdown_normal_velocity_fps;
            let live_simvar_fpm = if live_simvar.is_finite() && live_simvar < -0.01 {
                Some((live_simvar * 60.0) as i64)
            } else {
                None
            };
            // Live vs (instantaneous).
            let live_vs_fpm = if vs.is_finite() && vs < -1.0 {
                Some(vs as i64)
            } else {
                None
            };
            let candidate = match (live_simvar_fpm, live_vs_fpm) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            };
            if let Some(new_fpm) = candidate {
                let improved = match *captured_landing_fpm {
                    None => true,
                    Some(prev) => new_fpm < prev,
                };
                if improved {
                    tracing::info!(
                        target: "simconnect",
                        "POST-TOUCHDOWN obs: landing_fpm {:?} → {} (simvar={:.3}fps vs={:.1}fpm ticks_left={})",
                        *captured_landing_fpm,
                        new_fpm,
                        live_simvar,
                        vs,
                        *post_touchdown_ticks_remaining,
                    );
                    *captured_landing_fpm = Some(new_fpm);
                    let id_opt = current_flight_id.lock().ok().and_then(|g| *g);
                    if let Some(id) = id_opt {
                        let pool_c = pool.clone();
                        tokio::spawn(async move {
                            let _ = crate::flight_log::touch_landing(&pool_c, id, new_fpm).await;
                        });
                    }
                }
            }
        }

        // (v1.1.1) Position guard — MSFS reports the aircraft at a
        // loading position during the splash/menu/loading before the
        // scenery loads. Without this, the watcher fired OUT with
        // that origin and logged a "ghost flight" every time
        // you opened the sim. See `flight_log::is_limbo`.
        let position_seems_real = !crate::flight_log::is_limbo(lat, lon);

        // Full OOOI state machine (v0.1.23):
        //
        //   OnGround  ──!parking_brake & engines_running──> BlockOut    (OUT: block time start)
        //   BlockOut  ──gs≥30 & !on_ground──>               Airborne    (OFF: takeoff)
        //   Airborne  ──gs<50 & on_ground──>                Landed      (ON: touchdown, captures FPM)
        //   Landed    ──gs≥30 & !on_ground──>               Airborne    (touch-and-go)
        //   Landed    ──all_engines_off──>                  OnGround    (IN: close with real gate)
        //   Landed    ──gs<1 for ~90s──>                    OnGround    (fallback timeout)
        //
        // Fallbacks (compat):
        //   OnGround  ──gs≥30 & !on_ground──>               Airborne    (spawn-in-air / no pushback)
        //   BlockOut  ──parking_brake & engines_off──>      OnGround    (cancel departure)
        // (v4.32.0) Flight close trigger:
        //   · JET (we saw high N2): close when ALL N2 < 5%.
        //     N2 drops slowly after cutting fuel, so the pilot has
        //     time to complete the shutdown + parking brake before
        //     the flight closes. Before we used ENG COMBUSTION, which
        //     goes off instantly and cut the recording too
        //     early (parking brake went unrecorded).
        //   · GA/piston/electric (never saw high N2): we stay with
        //     ENG COMBUSTION — N2 can be 0 always and would close wrongly.
        //   · Idle timeout fallback for any stuck case.
        // (v5.3.4) Close = engines really off + minimum grace since
        // the fuel cutoff. "Really off" = combustion off AND,
        // if the aircraft reports N2, N2 < 5%. The grace (`engines_off_ticks`)
        // avoids closing at the exact instant of the fuel cutoff even if the addon
        // (PMDG) doesn't expose N2 or drops it to 0 at once — it gives time for the
        // spool-down and the parking brake.
        let engines_fully_off =
            all_engines_off && (!*n2_seen_running || all_n2_below_5);
        let engines_shutdown = *engines_seen_running
            && engines_fully_off
            && *engines_off_ticks >= ENGINES_OFF_GRACE_TICKS;
        let landed_should_finish = matches!(*phase, FlightPhase::Landed)
            && (engines_shutdown
                || (*idle_ticks_in_landed >= LANDED_IDLE_TIMEOUT_TICKS && parking_brake_set));
        // Cancel BlockOut: if the user releases the brake by mistake
        // and then brakes again + shuts down the engines without having taken off,
        // we go back to OnGround without having closed the row (it closes as an
        // empty flight with destination=origin, which is OK).
        let blockout_should_cancel = matches!(*phase, FlightPhase::BlockOut)
            && parking_brake_set
            && all_engines_off;
        // (v6.2.35 fix) Arms "really flew" on exceeding 100ft AGL in the air;
        // re-arms (deactivates) on settling on the ground at low speed. Blocks
        // the false Landed during the takeoff roll (bumps at 30-50kt that never
        // climb >100ft).
        if !on_ground && agl_ft > 100.0 {
            *airborne_confirmed = true;
        } else if on_ground && gs < 5.0 {
            *airborne_confirmed = false;
        }
        let new_phase = match (*phase, on_ground, gs) {
            (FlightPhase::Disconnected, ground, _) => phase_on_connect(ground, position_seems_real),
            // (v2.2.0) OUT — Flight Time starts when the aircraft MOVES
            // with engines on. This distinguishes it from GSX towing
            // (engines off + movement = do NOT count) and from pushback
            // with engines running (counts as the start of the block).
            // The "brake released" condition is relaxed — some pilots start
            // engines with the brake released and that is no longer blocking.
            // Conditions: on the ground + engines ON + gs > 0.5 kt + real
            // position + no active flight.
            (FlightPhase::OnGround, true, gs)
                if any_engine_running
                    && gs > 0.5
                    && position_seems_real
                    && current_flight_id.lock().ok().and_then(|g| *g).is_none() =>
            {
                FlightPhase::BlockOut
            }
            // OFF — takeoff from BlockOut (normal path).
            (FlightPhase::BlockOut, false, gs) if gs >= 30.0 => FlightPhase::Airborne,
            // OFF — takeoff without a previous BlockOut (spawn-in-air,
            // teleport, app opened mid-flight). Compat fallback
            // with v0.1.22: fires start_flight. Same position guard
            // as the main OUT.
            (FlightPhase::OnGround, false, gs)
                if gs >= 30.0 && position_seems_real =>
            {
                FlightPhase::Airborne
            }
            // ON — REAL touchdown: only if the aircraft actually flew (>100ft AGL)
            // and the position is not limbo (menu/loading).
            (FlightPhase::Airborne, true, gs)
                if gs < 50.0 && *airborne_confirmed && position_seems_real =>
            {
                FlightPhase::Landed
            }
            // (v6.2.35 fix) Bump in the takeoff roll: the aircraft left the ground for an
            // instant at 30-50kt WITHOUT having flown (airborne_confirmed=false).
            // It is NOT a landing — we go back to BlockOut (flight open, on the runway);
            // the real takeoff will re-fire BlockOut→Airborne.
            (FlightPhase::Airborne, true, gs) if gs < 50.0 => FlightPhase::BlockOut,
            // Touch-and-go.
            (FlightPhase::Landed, false, gs) if gs >= 30.0 => FlightPhase::Airborne,
            // Cancel BlockOut without taking off.
            _ if blockout_should_cancel => FlightPhase::OnGround,
            // IN — engine shutdown completo o timeout idle.
            _ if landed_should_finish => FlightPhase::OnGround,
            _ => *phase,
        };

        if new_phase != *phase {
            tracing::info!(
                target: "simconnect",
                "phase {:?} → {:?} (lat={:.4} lon={:.4} alt={:.0}ft gs={:.0}kt onGround={} engines_off={})",
                *phase, new_phase, lat, lon, alt, gs, on_ground, all_engines_off
            );
            match (*phase, new_phase) {
                (FlightPhase::OnGround, FlightPhase::BlockOut) => {
                    // OUT — pushback / brake released. Block time
                    // starts HERE. (v2.0.0) We call `start_flight`
                    // SYNCHRONOUSLY via block_on before continuing
                    // — before, we did it in an async `tokio::spawn`, which
                    // left `current_flight_id = None` when the
                    // main loop fired `request_gate_facility`
                    // right afterwards. Result: the departure gate was
                    // never updated and the fallback
                    // "Stand · X° Ym from ICAO" remained. Blocking ~10 ms here is
                    // acceptable; the watcher samples at 4 Hz, so a lost
                    // tick is invisible.
                    let fuel_lb = data.fuel_total_weight_lb;
                    *initial_fuel_lb = Some(fuel_lb);
                    tracing::info!(
                        target: "simconnect",
                        "OUT — fuel inicial capturado: {:.0} lb",
                        fuel_lb
                    );
                    let pool_c = pool.clone();
                    let lat_c = lat;
                    let lon_c = lon;
                    let id_slot = current_flight_id.clone();
                    let app_c = app.clone();
                    // Note: we pass `None, None` for aircraft meta —
                    // at OUT the meta dispatch may not have arrived
                    // yet. `populate_simbrief_async` (which runs
                    // afterwards and reads aircraft_atc from the DB after
                    // update_aircraft_meta) does the real matching with
                    // aircraft validation (P7.6).
                    let start_result = std::thread::scope(|s| {
                        let h = s.spawn(|| {
                            let rt = tokio::runtime::Builder::new_current_thread()
                                .enable_all()
                                .build()
                                .ok()?;
                            rt.block_on(crate::flight_log::start_flight(
                                &pool_c, lat_c, lon_c, None, None,
                            ))
                            .ok()
                        });
                        h.join().ok().flatten()
                    });
                    if let Some(id) = start_result {
                        tracing::info!(
                            target: "simconnect",
                            "OUT — flight_log id={} pushback en ({:.4}, {:.4})",
                            id, lat_c, lon_c
                        );
                        crate::mx::recorder::flight_opened(id);
                        if let Ok(mut g) = id_slot.lock() {
                            *g = Some(id);
                        }
                        let _ = app_c.emit("flightlog://changed", ());
                        // (v2.0.0) Pre-populate SimBrief in the BACKGROUND —
                        // doesn't block the watcher. 7-day window (it was 48h,
                        // which the user reported as too strict;
                        // old OFPs should count too).
                        // (v4.0.0 P7.5b) populate_simbrief_async does
                        // multi-factor scoring: reg + aircraft + fuel +
                        // freshness. We pass the fuel_lb captured AT OUT
                        // (just above) to use it as a discriminator.
                        let pool_b = pool_c.clone();
                        let app_b = app_c.clone();
                        let fuel_lb_at_out = fuel_lb;
                        tokio::spawn(async move {
                            // 2s delay so update_aircraft_meta has
                            // time to populate aircraft_atc_type and
                            // aircraft_registration in the DB. The meta dispatch
                            // typically arrives 1-3s after the OUT
                            // (FLAG_DEFAULT = 1s polling).
                            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                            populate_simbrief_async(
                                &pool_b,
                                &app_b,
                                id,
                                lat_c,
                                lon_c,
                                Some(fuel_lb_at_out),
                                false, // OUT: classic pre-populate (live badge)
                            ).await;
                        });
                    } else {
                        tracing::error!(
                            target: "simconnect",
                            "start_flight (OUT) failed — block_on returned None"
                        );
                    }
                }
                (FlightPhase::BlockOut, FlightPhase::Airborne) => {
                    // OFF — the flight was already open since the OUT;
                    // we only log the transition. start_flight was
                    // already called.
                    tracing::info!(
                        target: "simconnect",
                        "OFF — takeoff (flight already open since OUT)"
                    );
                }
                (FlightPhase::OnGround, FlightPhase::Airborne)
                | (FlightPhase::Disconnected, FlightPhase::Airborne) => {
                    // Fallback: takeoff without a previous BlockOut (spawn
                    // in air, teleport, app opened mid-flight).
                    // We keep the v0.1.22 behavior:
                    // start_flight with origin = current position.
                    let pool_c = pool.clone();
                    let lat_c = lat;
                    let lon_c = lon;
                    let id_slot = current_flight_id.clone();
                    let app_c = app.clone();
                    tokio::spawn(async move {
                        match crate::flight_log::start_flight(
                            &pool_c, lat_c, lon_c, None, None,
                        )
                        .await
                        {
                            Ok(id) => {
                                tracing::info!(
                                    target: "simconnect",
                                    "OFF (fallback without OUT) — flight_log id={} at ({:.4}, {:.4})",
                                    id, lat_c, lon_c
                                );
                                crate::mx::recorder::flight_opened(id);
                                if let Ok(mut g) = id_slot.lock() {
                                    *g = Some(id);
                                }
                                let _ = app_c.emit("flightlog://changed", ());
                            }
                            Err(e) => {
                                tracing::error!(
                                    target: "simconnect",
                                    "start_flight (fallback OFF) failed: {e:#}"
                                );
                            }
                        }
                    });
                }
                (FlightPhase::BlockOut, FlightPhase::OnGround) => {
                    // (v4.6.0) Departure cancelled WITHOUT taking off: the user
                    // left the gate (engines + movement) but braked again
                    // and shut down the engines without flying. This is NOT a
                    // flight — it's typical after watching a replay or repositioning
                    // the aircraft at the gate to switch aircraft or
                    // start another flight.
                    let id_opt = current_flight_id
                        .lock()
                        .ok()
                        .and_then(|mut g| g.take());
                    if let Some(id) = id_opt {
                        let pool_c = pool.clone();
                        let app_c = app.clone();
                        if *max_alt_ft > 0 {
                            // Flight restored after reconnection that DID fly:
                            // close as partial instead of deleting.
                            tokio::spawn(async move {
                                let r = sqlx::query(
                                    "UPDATE flight_log SET ended_at = COALESCE(last_position_at, datetime('now')), \
                                     status = 'partial', partial_ack = 0 WHERE id = ?1 AND ended_at IS NULL"
                                )
                                .bind(id)
                                .execute(&pool_c)
                                .await;
                                match r {
                                    Ok(_) => {
                                        tracing::info!(
                                            target: "simconnect",
                                            "BLOCK-OUT after restore — flight_log id={} closed as PARTIAL (max_alt > 0)",
                                            id
                                        );
                                        let _ = app_c.emit("flightlog://changed", ());
                                    }
                                    Err(e) => tracing::error!(
                                        target: "simconnect",
                                        "close partial (restore) failed: {e:#}"
                                    ),
                                }
                            });
                        } else {
                            // Never flew — delete the ghost row.
                            tokio::spawn(async move {
                                if let Err(e) =
                                    crate::flight_log::delete_entry(&pool_c, id).await
                                {
                                    tracing::error!(
                                        target: "simconnect",
                                        "delete_entry (cancel OUT without takeoff) failed: {e:#}"
                                    );
                                } else {
                                    tracing::info!(
                                        target: "simconnect",
                                        "BLOCK-OUT CANCELLED — flight_log id={} DELETED (never took off)",
                                        id
                                    );
                                    let _ = app_c.emit("flightlog://changed", ());
                                }
                            });
                        }
                        *engines_seen_running = false;
                    }
                }
                (FlightPhase::Airborne, FlightPhase::Landed) => {
                    // Touchdown — captures landing_fpm but does NOT close
                    // the row. The flight stays open during the
                    // taxi-in; the real close is at engine shutdown.
                    //
                    // (v3.6.7 N2) PRIORITIZE the dedicated simvar
                    // PLANE TOUCHDOWN NORMAL VELOCITY (ft/s × 60 = fpm).
                    // MSFS updates it AT the moment of touchdown at
                    // frame resolution (60Hz). It's what LandingToast
                    // and the VA platforms use to report the
                    // exact landing rate.
                    //
                    // The simvar comes NEGATIVE on descent (SimConnect
                    // convention: Y positive up). We multiply × 60
                    // to convert ft/s → ft/min.
                    //
                    // (v4.0.0 — P6.3 fix) **Only accept NEGATIVE values**
                    // of the simvar. The `PLANE
                    // TOUCHDOWN NORMAL VELOCITY` simvar reports the VS of the
                    // touchdown — for a real landing it is always
                    // negative (descent). Cases where it comes out positive:
                    //   · Aircraft bouncing (`bounce`) — second contact
                    //     from below, net velocity positive.
                    //   · Third-party aircraft with dubious modeling that
                    //     don't update the sign correctly.
                    //   · The simvar was not updated (~0) → we consider it
                    //     not a valid touchdown.
                    //
                    // If the simvar gives anything non-negative, **we fall back
                    // to** the min(recent_vs) fallback, which DOES filter
                    // by sign. Without this check, the watcher persisted positive
                    // values and the frontend filtered them at render → the FPM
                    // appeared in logs but "wasn't drawn in the app" (reported bug P6.3).
                    let touchdown_fps_raw = data.touchdown_normal_velocity_fps;
                    let touchdown_fpm = if touchdown_fps_raw.is_finite()
                        && touchdown_fps_raw < -0.01
                    {
                        Some((touchdown_fps_raw * 60.0) as i64)
                    } else {
                        None
                    };
                    let fallback_fpm = {
                        let landing_vs = recent_vs
                            .iter()
                            .copied()
                            .fold(f64::INFINITY, f64::min);
                        if landing_vs.is_finite() && landing_vs < 0.0 {
                            Some(landing_vs as i64)
                        } else {
                            None
                        }
                    };
                    let fpm = touchdown_fpm.or(fallback_fpm);
                    if let Some(v) = fpm {
                        tracing::info!(
                            target: "simconnect",
                            "STREAM-A TOUCHDOWN candidate={} (simvar_fps={:.3} → {} fpm) (fallback_min_vs={:?})",
                            v,
                            touchdown_fps_raw,
                            touchdown_fpm.unwrap_or(0),
                            fallback_fpm
                        );
                    }
                    // (v4.0.0 P7.6b iter 2) Do NOT overwrite if Stream B
                    // already captured something more negative. Stream B runs at
                    // SIM_FRAME interval=1 (60Hz) and is frame-exact.
                    // Stream A runs at interval=15 (~4Hz) and can
                    // fire 19s after the REAL touchdown (when
                    // gs<50 — end of the landing roll). If we get here
                    // with captured_landing_fpm already set by Stream B,
                    // that value is already the true one.
                    let should_update_from_a = match (*captured_landing_fpm, fpm) {
                        (None, Some(_)) => true,
                        (Some(prev), Some(new_v)) => new_v < prev,
                        _ => false,
                    };
                    if should_update_from_a {
                        *captured_landing_fpm = fpm;
                        let id_opt = current_flight_id.lock().ok().and_then(|g| *g);
                        if let Some(id) = id_opt {
                            if let Some(fpm_val) = fpm {
                                let pool_c = pool.clone();
                                tokio::spawn(async move {
                                    let _ = crate::flight_log::touch_landing(
                                        &pool_c, id, fpm_val,
                                    )
                                    .await;
                                });
                            }
                        }
                    }
                    // (v4.0.0 P7.5) Open the post-touchdown observation
                    // window — 12 ticks ≈ 3s at 4Hz. During that
                    // window we keep reading the simvar and `vs` on
                    // each tick (in the `else` branch of Landed
                    // below) and update `captured_landing_fpm`
                    // with the MIN observed. Covers cases where the
                    // simvar was not yet ready on entering
                    // Landed (Fenix A319 / third-party aircraft).
                    *post_touchdown_ticks_remaining = 12;
                    tracing::info!(
                        target: "simconnect",
                        "TOUCHDOWN (phase transition Airborne→Landed) — captured_landing_fpm={:?} (stream_a_proposed={:?} updated={})",
                        *captured_landing_fpm, fpm, should_update_from_a
                    );
                    *idle_ticks_in_landed = 0;
                }
                (FlightPhase::Landed, FlightPhase::Airborne) => {
                    // Touch-and-go or forced takeoff after Landed
                    // (rare but possible). We reset idle, leave
                    // captured_landing_fpm as is — if the user
                    // does several touch-and-gos, we keep only the
                    // first FPM. Acceptable: the "real" one is usually
                    // that one; the following ones are re-approaches.
                    tracing::info!(
                        target: "simconnect",
                        "TOUCH-AND-GO — fpm kept, flight stays open"
                    );
                    *idle_ticks_in_landed = 0;
                }
                (FlightPhase::Landed, FlightPhase::OnGround) => {
                    // (v5.3.4) The flight just closed → the badge/card must
                    // show "deboarding", NOT "preflight" (which would look like a
                    // new flight). It is cleared when the engines start again.
                    *flight_just_ended = true;
                    *flight_ended_at = Some(std::time::Instant::now());
                    // OOOI on-block — the real close of the flight. The lat/lon
                    // here is the current position = gate / parking
                    // where the user shut down the engines (or where it has been
                    // stopped for 90s).
                    let id_opt = current_flight_id
                        .lock()
                        .ok()
                        .and_then(|mut g| g.take());
                    if let Some(id) = id_opt {
                        // Fuel used (kg) = (initial_lb - final_lb) / 2.2046.
                        // If SimConnect connected after the OUT,
                        // initial_fuel_lb is None and we don't report
                        // consumption (better no data than misleading data).
                        let final_fuel_lb = data.fuel_total_weight_lb;
                        let fuel_used = match *initial_fuel_lb {
                            Some(init) if init > final_fuel_lb => {
                                Some(((init - final_fuel_lb) / 2.2046_f64) as i64)
                            }
                            _ => None,
                        };
                        // (v3.1.0) Fallback arrival_gate from SharedState.
                        // If the IN's facility data request hasn't resolved
                        // yet (or failed due to scenery without TAXI_PARKING),
                        // we use current_gate as a backup. If Facility
                        // Data already populated arrival_gate in the row, COALESCE
                        // in finish_flight keeps it.
                        let fallback_gate = state
                            .try_lock()
                            .ok()
                            .and_then(|g| g.status.current_gate.clone());
                        let metrics = crate::flight_log::FlightFinishMetrics {
                            max_altitude_ft: Some(*max_alt_ft),
                            landing_fpm: *captured_landing_fpm,
                            max_ground_speed_kt: if *max_gs_kt > 0 {
                                Some(*max_gs_kt)
                            } else {
                                None
                            },
                            max_true_airspeed_kt: if *max_tas_kt > 0 {
                                Some(*max_tas_kt)
                            } else {
                                None
                            },
                            fuel_used_kg: fuel_used,
                            paused_seconds: (*paused_seconds_total) as i64,
                            fallback_arrival_gate: fallback_gate,
                        };
                        let reason = if all_engines_off {
                            "ENGINE SHUTDOWN"
                        } else {
                            "IDLE TIMEOUT"
                        };
                        let pool_c = pool.clone();
                        let lat_c = lat;
                        let lon_c = lon;
                        let app_c = app.clone();
                        let metrics_c = metrics.clone();
                        let reason_c = reason.to_string();
                        tokio::spawn(async move {
                            match crate::flight_log::finish_flight(
                                &pool_c, id, lat_c, lon_c, metrics_c.clone(),
                            )
                            .await
                            {
                                Ok(()) => {
                                    tracing::info!(
                                        target: "simconnect",
                                        "FLIGHT CLOSED ({}) — flight_log id={} at ({:.4}, {:.4}) max_alt={:?}ft landing_fpm={:?} max_gs={:?}kt max_tas={:?}kt",
                                        reason_c,
                                        id,
                                        lat_c,
                                        lon_c,
                                        metrics_c.max_altitude_ft,
                                        metrics_c.landing_fpm,
                                        metrics_c.max_ground_speed_kt,
                                        metrics_c.max_true_airspeed_kt
                                    );
                                    // (v2.2.0) We retry the SimBrief
                                    // pre-populate at the IN — if the user
                                    // planned the OFP AFTER the OUT,
                                    // it may now be available and the
                                    // pax/cargo/fuel get completed.
                                    // update_entry ignores None, so it
                                    // only writes the new ones.
                                    // (v4.0.0 P7.5b) We pass None for fuel
                                    // — by the IN the fuel has changed due to consumption,
                                    // it's not comparable with plan_ramp. The
                                    // scorer falls back to the match by reg+type+
                                    // freshness, which is already robust.
                                    // confirm_mode=true: at engine shutdown the
                                    // pilot's own OFP for this origin is linked
                                    // (see `populate_simbrief_async`).
                                    populate_simbrief_async(&pool_c, &app_c, id, lat_c, lon_c, None, true).await;
                                    let _ = app_c.emit("flightlog://changed", ());
                                    // (19/10) Own Tech Log: applies the
                                    // flight's maintenance record.
                                    crate::mx::flight_closed(&pool_c, &app_c, id, metrics_c.landing_fpm).await;

                                    // (v3.6.0 Phase H — H13) Closes the
                                    // last pending flight_log_phase
                                    // (exited_at = NULL), then runs
                                    // scoring + auto-upload to the cloud
                                    // (Q15 of the kickoff). Does NOT block —
                                    // if the cloud fails, the flight stays
                                    // local OK and the events emit the
                                    // detail to the frontend.
                                    let _ = sqlx::query(
                                        r#"
                                        UPDATE flight_log_phase
                                        SET exited_at = ?1
                                        WHERE flight_id = ?2 AND exited_at IS NULL
                                        "#,
                                    )
                                    .bind(chrono::Utc::now()
                                        .format("%Y-%m-%dT%H:%M:%SZ")
                                        .to_string())
                                    .bind(id)
                                    .execute(&pool_c)
                                    .await;

                                    crate::scoring::finalize_after_finish(
                                        &pool_c, &app_c, id,
                                    )
                                    .await;
                                }
                                Err(e) => {
                                    tracing::error!(
                                        target: "simconnect",
                                        "finish_flight failed: {e:#}"
                                    );
                                }
                            }
                        });
                        *max_alt_ft = 0;
                        *max_gs_kt = 0;
                        *max_tas_kt = 0;
                        *max_sim_rate = 1.0;
                        recent_vs.clear();
                        *captured_landing_fpm = None;
                        *engines_seen_running = false;
                        *idle_ticks_in_landed = 0;
                        *initial_fuel_lb = None;
                        *paused_seconds_total = 0;
                    }
                }
                _ => {}
            }
            *phase = new_phase;
        }

        // **Persist live position every 10 ticks** (≈10s) if there is an
        // open flight. Dual purpose:
        //   1. ACARS-like: if the app closes mid-flight, on
        //      reopening we can restore the state from the last
        //      known position (last_position_*).
        //   2. (v0.1.23) Track polyline: it also inserts a point into
        //      `flight_log_track` on every sampling. A query
        //      ORDER BY ts reconstructs the real trace of the flight —
        //      what the FlightBook detail map draws.
        *ticks_since_persist = ticks_since_persist.saturating_add(1);
        // (v4.18.0) Adaptive cadence: rolling on the ground (gs ≥ 2 kt) one
        // point every 2 s so the track follows the taxiways precisely;
        // in the air or stopped, the usual 10 s.
        let persist_interval = if on_ground && gs >= 2.0 {
            GROUND_MOVING_PERSIST_TICKS
        } else {
            PERSIST_INTERVAL_TICKS
        };
        if *ticks_since_persist >= persist_interval {
            *ticks_since_persist = 0;
            let id_opt = current_flight_id.lock().ok().and_then(|g| *g);
            // (v3.30.0 #2) Captura/flush PRE-DEPARTURE (cold-and-dark).
            match id_opt {
                None => {
                    // No flight yet. We buffer a MINIMAL snapshot
                    // (what the pre-departure rules read) ONLY on the ground
                    // and with a plausible position (avoids junk from menus /
                    // lat-lon 0,0). Creates no DB rows — memory only.
                    if on_ground
                        && !crate::flight_log::is_limbo(lat, lon)
                    {
                        const PREDEP_BUFFER_CAP: usize = 240; // ~40min @ 10s
                        let now_ts = chrono::Utc::now()
                            .format("%Y-%m-%dT%H:%M:%SZ")
                            .to_string();
                        let n1_max = [
                            data.eng_n1_1,
                            data.eng_n1_2,
                            data.eng_n1_3,
                            data.eng_n1_4,
                        ]
                        .into_iter()
                        .filter(|v| v.is_finite())
                        .fold(None, |acc: Option<f64>, v| {
                            Some(acc.map_or(v, |a| a.max(v)))
                        });
                        let pt = crate::flight_log::TrackPointInsert {
                            lat,
                            lon,
                            alt_ft: Some(alt as i64),
                            gs_kt: Some(gs as i64),
                            parking_brake: Some(effective_parking_brake(data.parking_brake)),
                            flaps_pct: Some(
                                (data.flaps_handle_pct * 100.0).round() as i64,
                            ),
                            spoilers_pct: Some(
                                (data.spoilers_handle_pct * 100.0).round() as i64,
                            ),
                            eng_n1: [n1_max, None, None, None],
                            scoring_phase: Some("pre_departure".to_string()),
                            ..Default::default()
                        };
                        crate::simconnect_watcher::push_predeparture(predeparture_buffer, now_ts, pt, PREDEP_BUFFER_CAP);
                    }
                }
                Some(id) => {
                    // There is now a flight_id (post-OUT). We flush the
                    // cold-and-dark buffer keeping the ORIGINAL ts and
                    // register ONE closed pre_departure phase range
                    // (for the "ample pre-departure time" rule). drain()
                    // guarantees it is done only once.
                    if !predeparture_buffer.is_empty() {
                        let drained: Vec<(String, crate::flight_log::TrackPointInsert)> =
                            predeparture_buffer.drain(..).collect();
                        let pool_f = pool.clone();
                        tokio::spawn(async move {
                            let first_ts = drained.first().map(|(t, _)| t.clone());
                            let last_ts = drained.last().map(|(t, _)| t.clone());
                            let n = drained.len();
                            for (ts, pt) in drained {
                                if let Err(e) =
                                    crate::flight_log::insert_track_point_full_at(
                                        &pool_f, id, &ts, pt,
                                    )
                                    .await
                                {
                                    tracing::warn!(
                                        target: "simconnect",
                                        "flush pre-departure: insert failed: {e:#}"
                                    );
                                }
                            }
                            if let (Some(a), Some(b)) = (first_ts, last_ts) {
                                if let Err(e) = sqlx::query(
                                    "INSERT INTO flight_log_phase (flight_id, phase, entered_at, exited_at) VALUES (?1, 'pre_departure', ?2, ?3)",
                                )
                                .bind(id)
                                .bind(&a)
                                .bind(&b)
                                .execute(&pool_f)
                                .await
                                {
                                    tracing::warn!(
                                        target: "simconnect",
                                        "flush pre-departure: phase range failed: {e:#}"
                                    );
                                }
                            }
                            tracing::info!(
                                target: "simconnect",
                                "pre-departure: flushed {} cold-and-dark samples to flight {}",
                                n, id
                            );
                        });
                    }
                }
            }
            if let Some(id) = id_opt {
                let pool_c = pool.clone();
                let lat_c = lat;
                let lon_c = lon;
                // (v4.0.0 P7.8c) We compute the scoring_phase of THIS
                // sample and write it IN the track point — not in a
                // separate table. This eliminates the timestamp race that
                // caused "No data to evaluate" in short phases.
                let scoring_phase_c = derive_scoring_phase(
                    *phase,
                    on_ground,
                    gs,
                    data.alt_above_ground_ft,
                    data.altitude_ft,
                    vs,
                    any_engine_running,
                    *passed_taxi_threshold,
                    in_pushback,
                    *engines_seen_running,
                );
                // (v4.0.0 P7.9) AMBIENT weather snapshot from the sim. NaN
                // guard: SimConnect occasionally emits NaN during
                // loading; we convert it to None so as not to write junk.
                // (v6.2.7) Weather/clouds REMOVED: the ambient simvars are no longer read
                // and Open-Meteo (cloud_for_position) is no longer queried — the
                // weather feature was removed from the app. The sample's fields go
                // to None (below).
                // (v3.21.0) Sim stall warning (bool) for scoring.
                let stall_warning_c = data.stall_warning >= 0.5;
                // (v3.26.0 P7.10) Damage/overstress warnings (bool).
                let overspeed_warning_c = data.overspeed_warning >= 0.5;
                let oil_press_warning_c = data.oil_press_warning >= 0.5;
                let alt_c = alt as i64;
                let gs_c = gs as i64;
                // (v3.7.0 — Phase O) Snapshot of all the
                // VAS-aligned simvars to persist along with the point. Some
                // need unit conversion — radians→degrees,
                // fraction→pct, f64→bool.
                let pitch_deg_c = data.pitch_radians.to_degrees();
                let bank_deg_c = data.bank_radians.to_degrees();
                let g_force_c = data.g_force;
                let ias_kt_c = data.indicated_airspeed_kt as i64;
                let vs_fpm_c = vs as i64;
                let flaps_pct_c = (data.flaps_handle_pct * 100.0).round() as i64;
                let spoilers_pct_c = (data.spoilers_handle_pct * 100.0).round() as i64;
                let gear_down_c = data.gear_handle >= 0.5;
                let light_nav_c = data.light_nav >= 0.5;
                let light_beacon_c = data.light_beacon >= 0.5;
                let light_taxi_c = data.light_taxi >= 0.5;
                let light_landing_c = data.light_landing >= 0.5;
                let light_strobe_c = data.light_strobe >= 0.5;
                let parking_brake_c = parking_brake_set;
                // (fix) `TRANSPONDER CODE:1` is BCD16 (0x7000 = squawk 7000),
                // not an integer — before, 28672 was saved instead of 7000.
                let raw_xpdr = data.transponder_code as i64;
                let transponder_c = ((raw_xpdr >> 12) & 0xF) * 1000
                    + ((raw_xpdr >> 8) & 0xF) * 100
                    + ((raw_xpdr >> 4) & 0xF) * 10
                    + (raw_xpdr & 0xF);
                // (v4.0.0 — P4) Engine snapshot per slot 1..4. For
                // aircraft with fewer engines the spare slots read
                // ~0 from SimConnect — the frontend (P5) discards them
                // if all the slot's samples are 0/NULL.
                let eng_n1_c = [
                    data.eng_n1_1,
                    data.eng_n1_2,
                    data.eng_n1_3,
                    data.eng_n1_4,
                ];
                let eng_n2_c = [
                    data.eng_n2_1,
                    data.eng_n2_2,
                    data.eng_n2_3,
                    data.eng_n2_4,
                ];
                let eng_egt_c = [
                    data.eng_egt_1,
                    data.eng_egt_2,
                    data.eng_egt_3,
                    data.eng_egt_4,
                ];
                let eng_ff_pph_c = [
                    data.eng_ff_pph_1,
                    data.eng_ff_pph_2,
                    data.eng_ff_pph_3,
                    data.eng_ff_pph_4,
                ];
                let eng_oil_temp_c = [
                    data.eng_oil_temp_1,
                    data.eng_oil_temp_2,
                    data.eng_oil_temp_3,
                    data.eng_oil_temp_4,
                ];
                let eng_oil_press_c = [
                    data.eng_oil_press_1,
                    data.eng_oil_press_2,
                    data.eng_oil_press_3,
                    data.eng_oil_press_4,
                ];
                tokio::spawn(async move {
                    if let Err(e) = crate::flight_log::touch_live_position(
                        &pool_c, id, lat_c, lon_c, alt_c, gs_c,
                    )
                    .await
                    {
                        tracing::warn!(
                            target: "simconnect",
                            "touch_live_position failed: {e:#}"
                        );
                    }
                    // Append to the trace — independent of the
                    // last_position update because we want to keep ALL
                    // the points. Includes ALL the VAS-aligned simvars
                    // so the scoring engine reads them per phase.
                    let pt = crate::flight_log::TrackPointInsert {
                        lat: lat_c,
                        lon: lon_c,
                        alt_ft: Some(alt_c),
                        gs_kt: Some(gs_c),
                        ias_kt: Some(ias_kt_c),
                        vs_fpm: Some(vs_fpm_c),
                        pitch_deg: Some(pitch_deg_c),
                        bank_deg: Some(bank_deg_c),
                        g_force: Some(g_force_c),
                        flaps_pct: Some(flaps_pct_c),
                        gear_down: Some(gear_down_c),
                        spoilers_pct: Some(spoilers_pct_c),
                        light_nav: Some(light_nav_c),
                        light_beacon: Some(light_beacon_c),
                        light_taxi: Some(light_taxi_c),
                        light_landing: Some(light_landing_c),
                        light_strobe: Some(light_strobe_c),
                        parking_brake: Some(parking_brake_c),
                        transponder_code: Some(transponder_c),
                        eng_n1: eng_n1_c.map(Some),
                        eng_n2: eng_n2_c.map(Some),
                        eng_egt: eng_egt_c.map(Some),
                        eng_ff_pph: eng_ff_pph_c.map(Some),
                        eng_oil_temp: eng_oil_temp_c.map(Some),
                        eng_oil_press: eng_oil_press_c.map(Some),
                        scoring_phase: scoring_phase_c,
                        // (v6.2.7) Weather/clouds REMOVED — no longer captured or
                        // shown (the weather feature was removed from the app).
                        wind_dir_deg: None,
                        wind_speed_kt: None,
                        oat_c: None,
                        baro_hpa: None,
                        visibility_m: None,
                        precip_state: None,
                        cloud_cover_pct: None,
                        cloud_low_pct: None,
                        cloud_mid_pct: None,
                        cloud_high_pct: None,
                        stall_warning: Some(stall_warning_c),
                        overspeed_warning: Some(overspeed_warning_c),
                        oil_press_warning: Some(oil_press_warning_c),
                    };
                    if let Err(e) = crate::flight_log::insert_track_point_full(
                        &pool_c, id, pt,
                    )
                    .await
                    {
                        tracing::warn!(
                            target: "simconnect",
                            "insert_track_point_full failed: {e:#}"
                        );
                    }
                });
            }
        }

        // (v3.6.0 Phase H — H11) Persist phase transitions to
        // `flight_log_phase` so the scoring engine has
        // time windows per phase. The query is idempotent: it closes the
        // previous open phase if it differs from the new one, and creates the new one
        // only if there isn't already an open row with the same phase.
        //
        // It runs together with the track persist (every ~10s) — that
        // resolution covers the case "phase changes and lasts seconds"
        // (pushback → taxi → takeoff usually take several seconds each,
        // so the sampling is enough).
        //
        // (v4.0.0 P7.8) We persist the SCORING phase (rubric
        // names, AGL bands) — NOT the UI badge label. Before
        // we persisted `phase_label` ("climbing"/"approach") which the
        // rubric didn't recognize → "No data to evaluate" in Cruise /
        // Final Approach. Now derive_scoring_phase generates
        // initial_climb / final_approach / pre_departure / etc.
        if *ticks_since_persist == 0 {
            let id_opt = current_flight_id.lock().ok().and_then(|g| *g);
            let scoring_phase = derive_scoring_phase(
                *phase,
                on_ground,
                gs,
                data.alt_above_ground_ft,
                data.altitude_ft,
                vs,
                any_engine_running,
                *passed_taxi_threshold,
                in_pushback,
                *engines_seen_running,
            );
            if let (Some(id), Some(label)) = (id_opt, scoring_phase) {
                let pool_c = pool.clone();
                let label_c = label.clone();
                tokio::spawn(async move {
                    let now = chrono::Utc::now()
                        .format("%Y-%m-%dT%H:%M:%SZ")
                        .to_string();
                    if let Err(e) = sqlx::query(
                        r#"
                        UPDATE flight_log_phase
                        SET exited_at = ?1
                        WHERE flight_id = ?2
                          AND exited_at IS NULL
                          AND phase != ?3
                        "#,
                    )
                    .bind(&now)
                    .bind(id)
                    .bind(&label_c)
                    .execute(&pool_c)
                    .await
                    {
                        tracing::warn!(
                            target: "simconnect",
                            "flight_log_phase close failed: {e:#}"
                        );
                    }
                    if let Err(e) = sqlx::query(
                        r#"
                        INSERT INTO flight_log_phase
                            (flight_id, phase, entered_at)
                        SELECT ?2, ?3, ?1
                        WHERE NOT EXISTS (
                            SELECT 1 FROM flight_log_phase
                            WHERE flight_id = ?2
                              AND phase = ?3
                              AND exited_at IS NULL
                        )
                        "#,
                    )
                    .bind(&now)
                    .bind(id)
                    .bind(&label_c)
                    .execute(&pool_c)
                    .await
                    {
                        tracing::warn!(
                            target: "simconnect",
                            "flight_log_phase insert failed: {e:#}"
                        );
                    }
                });
            }
        }

        // (v1.1.4) Sticky tracking to tell pushback apart from taxi.
        // Real pushback rarely exceeds 2-3 kt; as soon as the
        // aircraft rolls on its own engines it crosses 4-5 kt sustained.
        // Threshold at 3 kt → the label changes quickly to real taxi.
        // Sticky: once crossed, the label is "taxi_out" even if it
        // drops to 0 (waiting for ATC, backtrack, etc.).
        // (v3.4.13) Threshold raised from 3 → 8 kt. Before, the pushback
        // truck easily exceeded 3 kt and made
        // `passed_taxi_threshold` sticky, which made phase_label
        // jump to "taxi_out" during the pushback. 8 kt is the typical
        // real taxi limit (pushback trucks rarely
        // exceed 5-6 kt) — that keeps "pushback" while you are
        // being pushed and only changes to "taxi_out" when you
        // start rolling on your own engines.
        if matches!(*phase, FlightPhase::BlockOut) && gs > 8.0 {
            *passed_taxi_threshold = true;
        }
        // Reset on closing the flight (Landed → OnGround is handled in
        // the transition already — we add the reset here when we leave
        // the active phases).
        if matches!(*phase, FlightPhase::OnGround | FlightPhase::Disconnected)
            && current_flight_id.lock().ok().and_then(|g| *g).is_none()
        {
            *passed_taxi_threshold = false;
        }

        // (v0.1.25) Granular phase label for a professional UI.
        // Derived from the current state + simvars. The frontend maps it
        // to a translated string for the "Flying now" badge.
        // (v6.2.7) "deboarding" only within ~10 min of the close; after that
        // it is treated as preflight (avoids "deboarding" during the boarding of the
        // next flight, with engines still off).
        let deboarding_recent = *flight_just_ended
            && (*flight_ended_at)
                .map(|t| t.elapsed() < std::time::Duration::from_secs(600))
                .unwrap_or(false);
        let phase_label = derive_phase_label(
            *phase,
            on_ground,
            gs,
            alt,
            vs,
            parking_brake_set,
            any_engine_running,
            *passed_taxi_threshold,
            in_pushback,
            deboarding_recent,
        );

        // (v1.1.4) Update shared state ALWAYS (readers read
        // from the state directly for FFI with the frontend), but
        // we only emit to the frontend every `EMIT_INTERVAL_TICKS`
        // (~1s at 4Hz) so as not to flood the UI with 4Hz events.
        *ticks_since_emit = ticks_since_emit.saturating_add(1);
        if let Ok(mut guard) = state.try_lock() {
            let st = &mut guard.status;
            st.simconnect_connected = true;
            st.sim_running = true;
            st.current_lat = Some(lat);
            st.current_lon = Some(lon);
            // (v1.1.4) We use INDICATED ALTITUDE for the visible
            // reading — the user reported "FL400 showed 41,619 ft"
            // because before we used PLANE ALTITUDE (geometric MSL).
            // Local copy of the packed field to avoid the
            // unaligned reference warning.
            let indicated_alt = data.indicated_alt_ft;
            st.current_alt_ft = Some(indicated_alt as i64);
            st.current_ground_speed_kt = Some(gs as i64);
            // (v1.1.4) Heading 0..360 — local copy of the packed field.
            let heading = data.heading_deg;
            // Normalizes to the range [0, 360) — SimConnect occasionally
            // returns out-of-range values during init.
            let heading_norm = ((heading % 360.0) + 360.0) % 360.0;
            st.current_heading_deg = Some(heading_norm as i64);
            // (29/11) Squawk from the transponder (BCD16 → decimal, like the
            // Tech Log reading). 0 means not set yet.
            let raw_xpdr = data.transponder_code as i64;
            let squawk = ((raw_xpdr >> 12) & 0xF) * 1000 + ((raw_xpdr >> 8) & 0xF) * 100 + ((raw_xpdr >> 4) & 0xF) * 10 + (raw_xpdr & 0xF);
            st.squawk = (squawk > 0).then_some(squawk);
            st.on_ground = Some(on_ground);
            st.phase_label = Some(phase_label);
            st.last_checked_at = chrono::Utc::now()
                .format("%Y-%m-%dT%H:%M:%SZ")
                .to_string();
            let should_emit = *ticks_since_emit >= EMIT_INTERVAL_TICKS;
            if should_emit {
                let snapshot = st.clone();
                drop(guard);
                // (v4.5.1) Log the emit ONLY when the summary changes
                // (sim/conn/gate/phase). Before, it wrote every ~10s even if
                // there was nothing new, bloating the log. The emit to the UI
                // still goes out every interval; only the log is silenced.
                static LAST_EMIT_SIG: std::sync::OnceLock<std::sync::Mutex<Option<String>>> =
                    std::sync::OnceLock::new();
                let sig = format!(
                    "{} {} {:?} {:?}",
                    snapshot.sim_running,
                    snapshot.simconnect_connected,
                    snapshot.current_gate,
                    snapshot.phase_label
                );
                let cell = LAST_EMIT_SIG.get_or_init(|| std::sync::Mutex::new(None));
                if let Ok(mut last) = cell.lock() {
                    if last.as_deref() != Some(sig.as_str()) {
                        tracing::info!(
                            target: "simconnect",
                            "emit flight://current sim_running={} sc_connected={} gate={:?} phase={:?}",
                            snapshot.sim_running,
                            snapshot.simconnect_connected,
                            snapshot.current_gate,
                            snapshot.phase_label
                        );
                        *last = Some(sig);
                    }
                }
                let _ = app.emit("flight://current", &snapshot);
                crate::diagnostics::note_simconnect_emit(snapshot.simconnect_connected);
                *ticks_since_emit = 0;
            }
        }
    }

    /// (v4.5.0) Logs the gate detection result ONLY when
    /// it changes relative to the last one logged — avoids repeating the same line
    /// every time the periodic trigger (preflight every ~15 min, etc.)
    /// re-evaluates the same gate unchanged. Global dedup by the text.
    fn log_gate_outcome_once(msg: &str) {
        use std::sync::Mutex;
        static LAST: Mutex<Option<String>> = Mutex::new(None);
        if let Ok(mut g) = LAST.lock() {
            if g.as_deref() == Some(msg) {
                return;
            }
            *g = Some(msg.to_string());
        }
        tracing::info!(target: "simconnect", "{}", msg);
    }

    /// (v0.1.26) Fires a `RequestFacilityData` for the airport
    /// nearest to the player and registers the request as pending.
    /// When the `FACILITY_DATA_END` events arrive we'll process the
    /// list and pick the nearest parking.
    ///
    /// The ICAO is resolved via `nearest_airport_with_coords` (same
    /// helper as the fallback). If there is no nearby airport, the
    /// request is not launched (it's no use to us).
    /// (v3.4.8) **Rewritten** — instead of requesting TAXI_PARKING via
    /// SimConnect Facility Data (5 consecutive hotfixes showed
    /// the bundled DLL rejects critical fields) we now read the
    /// GSX INI directly from disk. It's local file IO +
    /// math: 100% deterministic, zero SDK fragility.
    ///
    /// `lib`, `handle`, `next_seq` and `pending_gates` are still
    /// received to keep the callsite signature the same (I
    /// didn't want to touch 3 callsites to clean up one) but `lib` and
    /// `handle` are no longer used inside the function — and `pending_gates`
    /// is left untouched.
    #[allow(unused_variables)]
    fn request_gate_facility(
        lib: &sc::SimConnectLib,
        handle: sc::HANDLE,
        pool: &SqlitePool,
        app: &AppHandle,
        state: &SharedState,
        role: &'static str,
        player_lat: f64,
        player_lon: f64,
        current_flight_id: &std::sync::Arc<std::sync::Mutex<Option<i64>>>,
        next_seq: &mut u32,
        pending_gates: &mut std::collections::HashMap<u32, PendingGate>,
        // (v4.3.0) Gate that GSX shows in its in-sim menu (read from disk
        // by `crate::gsx_menu`). Only used as a FALLBACK when the GSX INI
        // doesn't match — it NEVER overwrites a GSX profile.
        menu_gate: Option<&str>,
    ) {
        // "preflight" doesn't require an active flight — it only updates SharedState.
        // "departure"/"arrival" do require a flight_id.
        let flight_id = current_flight_id.lock().ok().and_then(|g| *g);
        if role != "preflight" && flight_id.is_none() {
            return;
        }

        // Resolve the ICAO of the nearest airport.
        let icao_opt = std::thread::scope(|s| {
            let h = s.spawn(|| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .ok()?;
                rt.block_on(crate::flight_log::nearest_airport_with_coords(
                    pool, player_lat, player_lon,
                ))
                .ok()
                .flatten()
                .map(|n| n.icao)
            });
            h.join().ok().flatten()
        });
        let Some(icao) = icao_opt else {
            tracing::debug!(
                target: "simconnect",
                "request_gate_facility ({}): no airport near ({:.4}, {:.4}); skip",
                role, player_lat, player_lon
            );
            return;
        };

        *next_seq = next_seq.wrapping_add(1);

        // Local helper: applies an ALREADY resolved gate — emits to the UI
        // (SharedState.current_gate) and, for departure/arrival, persists it
        // to the DB. Reused by the GSX INI and by the GSX menu.
        let apply_gate = |name: String, source: &'static str| {
            log_gate_outcome_once(&format!(
                "gate {} {} → \"{}\" ({})",
                role, icao, name, source
            ));
            // 1) SharedState + immediate emit (includes preflight, so that
            //    the "Flying now" chip draws the gate BEFORE the OUT).
            {
                let state_c = state.clone();
                let app_c = app.clone();
                let name_c = name.clone();
                tokio::spawn(async move {
                    let mut guard = state_c.lock().await;
                    guard.status.current_gate = Some(name_c.clone());
                    let snapshot = guard.status.clone();
                    drop(guard);
                    let _ = app_c.emit("flight://current", &snapshot);
                });
            }
            // 2) Persist to the DB for departure/arrival. Preflight doesn't
            //    need it: the gate travels via SharedState.current_gate;
            //    finish_flight uses it as fallback_arrival_gate and the OUT's
            //    "departure" trigger persists it to departure_gate.
            if let Some(fid) = flight_id {
                let pool_c = pool.clone();
                let role_owned = role;
                let name_for_db = name.clone();
                tokio::spawn(async move {
                    let input = match role_owned {
                        "departure" => crate::flight_log::UpdateEntryInput {
                            departure_gate: Some(name_for_db),
                            ..Default::default()
                        },
                        "arrival" => crate::flight_log::UpdateEntryInput {
                            arrival_gate: Some(name_for_db),
                            ..Default::default()
                        },
                        _ => return,
                    };
                    let _ =
                        crate::flight_log::update_entry(&pool_c, fid, &input)
                            .await;
                });
            }
        };

        // **PRIORITY: GSX INI parser on disk (precise).** If there is a match, we
        // use it and finish — the fallback does NOT run, so it never
        // overwrites the gate of a GSX profile.
        if let Some(parking) = crate::gsx_parking::find_nearest_parking(
            &icao, player_lat, player_lon,
        ) {
            apply_gate(parking.name.clone(), "GSX INI");
            return;
        }

        // (v4.3.0) FALLBACK without a GSX profile → we use the gate that GSX shows
        // in its in-sim MENU (read from disk by `crate::gsx_menu`). GSX
        // ALWAYS knows the gate even without a profile. We do NOT use the simulator's
        // Facility Data API (TAXI_PARKING): in MSFS 2020 it returns
        // nothing — confirmed by the user. This NEVER overwrites
        // a GSX gate because the INI has priority and already did `return`.
        if let Some(gate) = menu_gate {
            apply_gate(gate.to_string(), "GSX menu");
            return;
        }

        log_gate_outcome_once(&format!(
            "gate {} {}: no GSX profile and no GSX menu open → empty gate (editable by hand)",
            role, icao
        ));
    }

    /// (v0.1.26) Processes a completed gate request — picks the
    /// parking nearest to the saved player and updates the row in
    /// flight_log. Called on the `FACILITY_DATA_END` event.
    /// (v2.0.0) Pre-populate pax/cargo/fuel from the latest SimBrief
    /// OFP for the detected origin. Before it lived inline in the
    /// OUT handler but is now called from the async spawn after the
    /// synchronous start_flight.
    ///
    /// 7-day window — before it was 48h, but the user reported
    /// flights without values when the OFP was at a different time.
    pub(crate) async fn populate_simbrief_async(
        pool: &SqlitePool,
        app: &AppHandle,
        flight_id: i64,
        lat: f64,
        lon: f64,
        fuel_loaded_lb: Option<f64>,
        // (v4.17.0) `true` when invoked at the flight CLOSE (engine
        // shutdown): in that mode it NEVER auto-links — the candidate
        // OFPs are emitted so the user confirms in the modal (shared
        // SimBrief account). `false` at OUT: classic behavior
        // (pre-populate of the live badge).
        confirm_mode: bool,
    ) {
        // (v4.0.0 P7.5b) We read the flight's meta including
        // aircraft_registration, which update_aircraft_meta populated from the
        // SimConnect dispatch (ATC ID simvar).
        let row: Option<(
            Option<String>,    // origin_icao
            Option<String>,    // aircraft_atc_type
            Option<String>,    // aircraft_registration
            Option<String>,    // simbrief_ofp_id
        )> = sqlx::query_as(
            "SELECT origin_icao, aircraft_atc_type, aircraft_registration, simbrief_ofp_id FROM flight_log WHERE id = ?1"
        )
        .bind(flight_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();
        let (origin_from_db, aircraft_atc_from_db, aircraft_reg_from_db, ofp_id_from_db) = match row {
            Some((a, b, c, d)) => (a, b, c, d),
            None => (None, None, None, None),
        };

        // (v4.0.0 P7.5b) If there is already a linked OFP, we re-score
        // (not just aircraft type) — if the score doesn't reach viable,
        // we unlink it. This covers the case of a pre-v3.11 start_flight
        // that may have linked via legacy matching.
        // (v4.17.0) In confirm_mode this block is SKIPPED entirely
        // (filter !confirm_mode): at close the user decides in the modal;
        // we don't re-validate or unlink on our own.
        if let Some(linked_ofp_id) =
            ofp_id_from_db.as_deref().filter(|s| !s.is_empty() && !confirm_mode)
        {
            // We re-validate: if the initial decision is still the top
            // winner of the current scorer, we respect it. If not, we unlink.
            let candidates_result = crate::simbrief::score_simbrief_candidates(
                pool,
                origin_from_db.as_deref().unwrap_or(""),
                aircraft_atc_from_db.as_deref(),
                aircraft_reg_from_db.as_deref(),
                fuel_loaded_lb,
                7 * 24,
                Some(flight_id),
            ).await;
            let still_valid = match &candidates_result {
                Ok(crate::simbrief::MatchResult::Auto { ofp, .. }) => {
                    ofp.ofp_id == linked_ofp_id
                }
                Ok(crate::simbrief::MatchResult::Ambiguous { candidates }) => {
                    candidates.iter().any(|c| c.ofp.ofp_id == linked_ofp_id)
                }
                _ => false,
            };
            if still_valid {
                tracing::info!(
                    target: "simbrief",
                    "linked ofp_id={} validated for flight_id={} — keeping link",
                    linked_ofp_id, flight_id
                );
                return;
            }
            tracing::warn!(
                target: "simbrief",
                "linked ofp_id={} does not pass current scoring for flight_id={} — unlinking",
                linked_ofp_id, flight_id
            );
            let _ = sqlx::query(
                "UPDATE flight_log SET simbrief_ofp_id = NULL, flight_number = NULL, callsign = NULL, airline_icao = NULL WHERE id = ?1"
            )
            .bind(flight_id)
            .execute(pool)
            .await;
        }

        // Resolve the origin for the query.
        let icao = match origin_from_db.clone() {
            Some(s) if !s.is_empty() => s,
            _ => {
                match crate::flight_log::nearest_airport_with_coords(pool, lat, lon)
                    .await
                {
                    Ok(Some(n)) => n.icao,
                    _ => return,
                }
            }
        };

        // Score multi-factor (P7.5b).
        let scored = match crate::simbrief::score_simbrief_candidates(
            pool,
            &icao,
            aircraft_atc_from_db.as_deref(),
            aircraft_reg_from_db.as_deref(),
            fuel_loaded_lb,
            7 * 24,
            Some(flight_id),
        )
        .await
        {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(
                    target: "simbrief",
                    "score_simbrief_candidates failed: {e:#}"
                );
                return;
            }
        };

        // Engine shutdown (shared SimBrief account): the candidate OFPs —
        // best scored first, then the rest of the local cache — are narrowed
        // to the pilot's own OFPs from this flight's origin, and the newest
        // one is linked.
        if confirm_mode {
            let mut ordered: Vec<crate::simbrief::SimBriefFlight> = Vec::new();
            match scored {
                crate::simbrief::MatchResult::Auto { ofp, .. } => ordered.push(ofp),
                crate::simbrief::MatchResult::Ambiguous { candidates } => {
                    ordered.extend(candidates.into_iter().map(|c| c.ofp));
                }
                crate::simbrief::MatchResult::NoMatch => {}
            }
            if let Ok(all) = crate::simbrief::list_flights(pool).await {
                for f in all {
                    if !ordered.iter().any(|o| o.ofp_id == f.ofp_id) {
                        ordered.push(f);
                    }
                }
            }

            // (v5.0.0 M3) DEDUP BY CALLSIGN: an edited OFP keeps its
            // callsign but gets a new ofp_id. We keep the
            // MOST RECENT per callsign — so the modal shows each
            // CallSign only once (not 10 dangling OFPs / edits).
            let recency = |f: &crate::simbrief::SimBriefFlight| -> String {
                f.generated_at
                    .clone()
                    .unwrap_or_else(|| f.fetched_at.clone())
            };
            {
                use std::collections::HashMap;
                let mut by_cs: HashMap<String, crate::simbrief::SimBriefFlight> =
                    HashMap::new();
                let mut no_cs: Vec<crate::simbrief::SimBriefFlight> = Vec::new();
                for f in ordered.drain(..) {
                    let cs = f
                        .callsign
                        .clone()
                        .unwrap_or_default()
                        .trim()
                        .to_uppercase();
                    if cs.is_empty() {
                        no_cs.push(f);
                        continue;
                    }
                    match by_cs.get(&cs) {
                        Some(prev) if recency(prev) >= recency(&f) => {}
                        _ => {
                            by_cs.insert(cs, f);
                        }
                    }
                }
                ordered = by_cs.into_values().collect();
                ordered.sort_by(|a, b| recency(b).cmp(&recency(a)));
                ordered.extend(no_cs);
            }

            // (v5.3.0) AUTOMATIC OWNERSHIP (shared account): the app knows
            // who I am from the email of the connected Google Drive. It keeps
            // only MY OFPs (Jose → excludes Hector's 357; Hector →
            // only 357). What remains is mine; if it is a single CallSign it is
            // AUTO-LINKED without a modal.
            let owner = crate::simbrief::ownership_filter(pool).await;
            let before_owner = ordered.len();
            // (19/10) AIRPORT LOCK: only my OFPs whose origin is
            // the flight's. Before, if none matched, the MOST RECENT
            // of all was linked — Hector's when he forgot the 357. Now, with no
            // match, nothing is linked.
            ordered.retain(|f| crate::simbrief::ofp_eligible(f, &owner, Some(icao.as_str())));
            tracing::info!(
                target: "simbrief",
                "confirm: ownership filter {:?} — {} → {} of my OFPs (flight {})",
                owner, before_owner, ordered.len(), flight_id
            );

            if ordered.is_empty() {
                tracing::info!(
                    target: "simbrief",
                    "confirm: OFP cache empty for flight {} — nothing to confirm",
                    flight_id
                );
                return;
            }

            // (v5.3.3) Of MY OFPs (the friend's already discarded by the
            // ownership filter), prefer those matching the ORIGIN of the
            // current flight; of those, auto-link the MOST RECENT — which is the
            // plan for THIS flight (the one the pilot just generated). WITHOUT a
            // modal: with identity by email we already know all the
            // remaining ones are theirs, so the newest is the right one.
            let origin_hits: Vec<crate::simbrief::SimBriefFlight> = ordered
                .iter()
                .filter(|f| f.origin_icao.eq_ignore_ascii_case(&icao))
                .cloned()
                .collect();
            if !origin_hits.is_empty() {
                ordered = origin_hits;
            }
            // `ordered` comes sorted by recency desc → [0] is the newest.
            let ofp = &ordered[0];
            let derived_airline =
                crate::flight_log::derive_airline_icao(ofp.callsign.as_deref());
            let res = sqlx::query(
                r#"
                UPDATE flight_log
                SET simbrief_ofp_id  = ?1,
                    flight_number    = COALESCE(flight_number, ?2),
                    callsign         = COALESCE(callsign, ?3),
                    airline_icao     = COALESCE(airline_icao, ?4),
                    passengers       = COALESCE(passengers, ?5),
                    cargo_kg         = COALESCE(cargo_kg, ?6),
                    fuel_used_kg     = COALESCE(fuel_used_kg, ?7),
                    route_fixes      = COALESCE(NULLIF(route_fixes, '[]'), ?9)
                WHERE id = ?8
                "#,
            )
            .bind(&ofp.ofp_id)
            .bind(ofp.flight_number.as_deref())
            .bind(ofp.callsign.as_deref())
            .bind(derived_airline.as_deref())
            .bind(ofp.pax_count)
            .bind(ofp.cargo_kg)
            .bind(ofp.fuel_burn_kg)
            .bind(flight_id)
            .bind(
                serde_json::to_string(&ofp.route_fixes)
                    .unwrap_or_else(|_| "[]".to_string()),
            )
            .execute(pool)
            .await;
            match res {
                Ok(_) => tracing::info!(
                    target: "simbrief",
                    "confirm: AUTO-LINK most recent of mine ({:?}) ofp_id={} → flight {} ({} candidates)",
                    ofp.callsign, ofp.ofp_id, flight_id, ordered.len()
                ),
                Err(e) => {
                    // (v6.2.18) Duplicate of the dedup index → minimal link
                    // (without flight_number/airline) instead of losing the link.
                    let msg = format!("{e:#}");
                    if msg.contains("uq_flight_log_va_dedup_completed") {
                        match link_ofp_minimal(pool, ofp, flight_id).await {
                            Ok(()) => tracing::info!(
                                target: "simbrief",
                                "confirm: duplicate dedup (same flight number already completed today) — minimal link ofp_id={} flight {}",
                                ofp.ofp_id, flight_id
                            ),
                            Err(e2) => tracing::warn!(
                                target: "simbrief",
                                "confirm: minimal link also failed ofp_id={} flight {}: {e2:#}",
                                ofp.ofp_id, flight_id
                            ),
                        }
                    } else {
                        tracing::warn!(
                            target: "simbrief",
                            "confirm: auto-link failed ofp_id={} flight {}: {e:#}",
                            ofp.ofp_id, flight_id
                        );
                    }
                }
            }
            let _ = app.emit("flightlog://changed", ());
            return;
        }

        match scored {
            crate::simbrief::MatchResult::Auto { ofp, score, breakdown } => {
                let derived_airline = crate::flight_log::derive_airline_icao(ofp.callsign.as_deref());
                let res = sqlx::query(
                    r#"
                    UPDATE flight_log
                    SET simbrief_ofp_id  = ?1,
                        flight_number    = COALESCE(flight_number, ?2),
                        callsign         = COALESCE(callsign, ?3),
                        airline_icao     = COALESCE(airline_icao, ?4),
                        passengers       = COALESCE(passengers, ?5),
                        cargo_kg         = COALESCE(cargo_kg, ?6),
                        fuel_used_kg     = COALESCE(fuel_used_kg, ?7),
                        route_fixes      = COALESCE(NULLIF(route_fixes, '[]'), ?9)
                    WHERE id = ?8
                    "#,
                )
                .bind(&ofp.ofp_id)
                .bind(ofp.flight_number.as_deref())
                .bind(ofp.callsign.as_deref())
                .bind(derived_airline.as_deref())
                .bind(ofp.pax_count)
                .bind(ofp.cargo_kg)
                .bind(ofp.fuel_burn_kg)
                .bind(flight_id)
                .bind(
                    serde_json::to_string(&ofp.route_fixes)
                        .unwrap_or_else(|_| "[]".to_string()),
                )
                .execute(pool)
                .await;
                match res {
                    Ok(_) => {
                        tracing::info!(
                            target: "simbrief",
                            "AUTO-LINK ofp_id={} → flight_id={} score={} breakdown={:?} reg_sim={:?} ac_sim={:?} fuel_sim_lb={:?} fn={:?} cs={:?}",
                            ofp.ofp_id, flight_id, score, breakdown,
                            aircraft_reg_from_db, aircraft_atc_from_db, fuel_loaded_lb,
                            ofp.flight_number, ofp.callsign
                        );
                        let _ = app.emit("flightlog://changed", ());
                    }
                    Err(e) => {
                        // (v6.2.18) Same dedup fallback as in confirm.
                        let msg = format!("{e:#}");
                        if msg.contains("uq_flight_log_va_dedup_completed") {
                            match link_ofp_minimal(pool, &ofp, flight_id).await {
                                Ok(()) => {
                                    tracing::info!(
                                        target: "simbrief",
                                        "AUTO-LINK: duplicate dedup — minimal link ofp_id={} flight_id={}",
                                        ofp.ofp_id, flight_id
                                    );
                                    let _ = app.emit("flightlog://changed", ());
                                }
                                Err(e2) => tracing::warn!(
                                    target: "simbrief",
                                    "AUTO-LINK: minimal link also failed ofp_id={} flight_id={}: {e2:#}",
                                    ofp.ofp_id, flight_id
                                ),
                            }
                        } else {
                            tracing::warn!(
                                target: "simbrief",
                                "AUTO-LINK UPDATE failed for ofp_id={} flight_id={}: {e:#}",
                                ofp.ofp_id, flight_id
                            );
                        }
                    }
                }
            }
            crate::simbrief::MatchResult::Ambiguous { candidates } => {
                // (v4.19.1) `simbrief://ambiguous` is NO longer emitted and the
                // choice toast mid-flight no longer exists — the user decided
                // that the ONLY attribution flow is the confirmation
                // modal on engine shutdown (confirm_mode above).
                // The flight stays unattributed until then.
                tracing::info!(
                    target: "simbrief",
                    "AMBIGUOUS — {} viable candidates for flight_id={} reg_sim={:?} ac_sim={:?} — will be resolved in the confirmation modal at close",
                    candidates.len(), flight_id, aircraft_reg_from_db, aircraft_atc_from_db
                );
            }
            crate::simbrief::MatchResult::NoMatch => {
                tracing::info!(
                    target: "simbrief",
                    "NO MATCH for flight_id={} icao={} reg_sim={:?} ac_sim={:?} — VA meta stays NULL",
                    flight_id, icao, aircraft_reg_from_db, aircraft_atc_from_db
                );
            }
        }
    }

    /// (v6.2.18) Fallback of the auto-link when the full UPDATE hits the
    /// dedup index `uq_flight_log_va_dedup_completed` (ANOTHER completed
    /// flight already exists with the same airline+number+day — typical when repeating
    /// a plan or with the shared SimBrief account). Links the OFP WITHOUT touching the
    /// index fields (flight_number/airline_icao) so as not to lose pax/fuel/route.
    async fn link_ofp_minimal(
        pool: &SqlitePool,
        ofp: &crate::simbrief::SimBriefFlight,
        flight_id: i64,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            r#"
            UPDATE flight_log
            SET simbrief_ofp_id = ?1,
                callsign        = COALESCE(callsign, ?2),
                passengers      = COALESCE(passengers, ?3),
                cargo_kg        = COALESCE(cargo_kg, ?4),
                fuel_used_kg    = COALESCE(fuel_used_kg, ?5),
                route_fixes     = COALESCE(NULLIF(route_fixes, '[]'), ?7)
            WHERE id = ?6
            "#,
        )
        .bind(&ofp.ofp_id)
        .bind(ofp.callsign.as_deref())
        .bind(ofp.pax_count)
        .bind(ofp.cargo_kg)
        .bind(ofp.fuel_burn_kg)
        .bind(flight_id)
        .bind(serde_json::to_string(&ofp.route_fixes).unwrap_or_else(|_| "[]".to_string()))
        .execute(pool)
        .await
        .map(|_| ())
    }

    fn process_pending_gate(
        pool: &SqlitePool,
        app: &AppHandle,
        state: &SharedState,
        pending: PendingGate,
    ) {
        if pending.parkings.is_empty() {
            tracing::info!(
                target: "simconnect",
                "gate request {} ({}) — {} parkings collected, keeping the fallback",
                pending.airport_icao, pending.role, 0
            );
            return;
        }
        // (v3.4.5) Compute the absolute coordinates of each parking
        // as airport_center + bias_offset (converting meters to
        // degrees). If the `AIRPORT` facility data didn't arrive (it
        // shouldn't happen, but for safety) we fall back to `player_lat/lon`
        // as an approximation of the center — the biases are still
        // consistent relative offsets.
        let airport_lat = pending.airport_lat.unwrap_or(pending.player_lat);
        let airport_lon = pending.airport_lon.unwrap_or(pending.player_lon);
        if pending.airport_lat.is_none() {
            tracing::warn!(
                target: "simconnect",
                "gate request {} ({}) — AIRPORT facility data did not arrive; using player as center",
                pending.airport_icao, pending.role
            );
        }

        // Meters → degrees conversion, local approximation.
        let m_per_deg_lat = 111_320.0_f64;
        let m_per_deg_lon = 111_320.0_f64 * airport_lat.to_radians().cos().abs().max(1e-6);

        let mut best: Option<(f64, &ParkingSpot)> = None;
        for p in &pending.parkings {
            let p_lat = airport_lat + (p.bias_z / m_per_deg_lat);
            let p_lon = airport_lon + (p.bias_x / m_per_deg_lon);
            let dlat = p_lat - pending.player_lat;
            let dlon = p_lon - pending.player_lon;
            let d = dlat * dlat + dlon * dlon;
            if best.map(|(b, _)| d < b).unwrap_or(true) {
                best = Some((d, p));
            }
        }
        let Some((_, picked)) = best else { return };
        let name = picked.display_name();
        tracing::info!(
            target: "simconnect",
            "gate request {} ({}) → \"{}\" (parking #{} among {} candidates)",
            pending.airport_icao,
            pending.role,
            name,
            picked.number,
            pending.parkings.len()
        );

        // (v3.0.0) For "preflight" we only populate SharedState — there is
        // no flight_log row yet. For "departure"/"arrival" we update
        // the DB AND also refresh the SharedState so
        // the badge shows the gate while on the ground.
        let pool_c = pool.clone();
        let app_c = app.clone();
        let state_c = state.clone();
        let flight_id_opt = pending.flight_id;
        let role = pending.role;
        let name_c = name.clone();
        tokio::spawn(async move {
            // 1) Update SharedState (immediately visible in the UI).
            {
                let mut guard = state_c.lock().await;
                guard.status.current_gate = Some(name_c.clone());
                let snapshot = guard.status.clone();
                drop(guard);
                let _ = app_c.emit("flight://current", &snapshot);
            }
            // 2) If there is a flight_id, also persist to the DB.
            if let Some(flight_id) = flight_id_opt {
                let input = match role {
                    "departure" => crate::flight_log::UpdateEntryInput {
                        departure_gate: Some(name_c),
                        ..Default::default()
                    },
                    "arrival" => crate::flight_log::UpdateEntryInput {
                        arrival_gate: Some(name_c),
                        ..Default::default()
                    },
                    _ => return,
                };
                if let Err(e) =
                    crate::flight_log::update_entry(&pool_c, flight_id, &input).await
                {
                    tracing::warn!(
                        target: "simconnect",
                        "process_pending_gate: update_entry failed: {e:#}"
                    );
                } else {
                    let _ = app_c.emit("flightlog://changed", ());
                }
            }
        });
    }

    /// Maps (phase + simvars + progress flag) → short string.
    /// Keys (not localized):
    ///   · preflight       — sim open, no active flight, engines off
    ///   · engine_running  — engines on, at gate, brake set, no flight yet
    ///   · pushback        — BlockOut, before crossing 10 kt (sticky)
    ///   · taxi_out        — BlockOut, already past pushback, typical taxi gs
    ///   · takeoff         — BlockOut or Airborne with gs ≥ 60 kt (takeoff roll)
    ///   · climbing        — Airborne, vs > 500
    ///   · cruise          — Airborne, |vs| ≤ 500, alt > 10000
    ///   · descent         — Airborne, vs < -500, alt > 8000
    ///   · approach        — Airborne, alt ≤ 3000 (or vs<-500 & alt<8000)
    ///   · landed_rollout  — Landed, gs ≥ 30 (post-touchdown)
    ///   · taxi_in         — Landed, gs < 30 with or without passing threshold
    ///   · parking         — Landed, gs < 3, engines still on
    ///   · deboarding      — engines off after a recent IN
    ///
    /// (v1.1.2) `passed_taxi_threshold` avoids the bug of labelling
    /// "pushback" when the user is stopped on the runway waiting for
    /// ATC or doing a backtrack — once we pass 10 kt it is taxi
    /// forever within the same block.
    fn derive_phase_label(
        phase: FlightPhase,
        on_ground: bool,
        gs: f64,
        alt_ft: f64,
        vs_fpm: f64,
        parking_brake_set: bool,
        any_engine_running: bool,
        passed_taxi_threshold: bool,
        in_pushback: bool,
        flight_just_ended: bool,
    ) -> String {
        // (v4.24.0) Landing ROLLOUT: if we come from the air (enum still
        // Airborne) and are already ON THE GROUND, that is a landing — never
        // "takeoff". The bug (seen on flight 150 at SBGR): the takeoff's on_ground
        // branch caught the rollout (gs 139→69
        // decelerating) because the enum takes a few ticks to switch to Landed,
        // and the badge showed TAKEOFF right at touching the runway.
        if matches!(phase, FlightPhase::Airborne) && on_ground {
            return if gs >= 30.0 {
                "landed_rollout".to_string()
            } else {
                "taxi_in".to_string()
            };
        }

        // Takeoff roll: ONLY from BlockOut on the ground (real takeoff
        // run), or just lifted off with POSITIVE VS (v4.22.0 —
        // the short final descending doesn't count; a touch-and-go does).
        if gs >= 60.0
            && ((matches!(phase, FlightPhase::BlockOut) && on_ground)
                || (matches!(phase, FlightPhase::BlockOut | FlightPhase::Airborne)
                    && !on_ground
                    && alt_ft < 500.0
                    && vs_fpm > 100.0))
        {
            return "takeoff".to_string();
        }

        // (v2.2.0 → v3.0.0) More robust pushback detection. Three
        // signals converge on the "pushback" label:
        //
        //   1. PUSHBACK STATE simvar = 1 or 2 (MSFS internal ATC).
        //   2. GSX towing: on the ground + engines OFF + moving
        //      (gs > 0.3 kt) + brake released + we're not waiting for ATC
        //      with engines off (parking + gs ≈ 0). GSX shuts down the engines
        //      during the tow and moves the aircraft with its own script;
        //      this is what triggers the user's case "it skips
        //      pushback and goes straight to taxi out".
        //   3. Before the taxi threshold in BlockOut (normal path with
        //      engines ON: pilots who start at the gate and push back with
        //      engines running, or in-sim ATC pushback).
        let gsx_towing = matches!(phase, FlightPhase::OnGround)
            && on_ground
            && !any_engine_running
            && gs > 0.3
            && !parking_brake_set;
        if (in_pushback || gsx_towing)
            && matches!(
                phase,
                FlightPhase::OnGround | FlightPhase::BlockOut
            )
        {
            return "pushback".to_string();
        }

        match phase {
            FlightPhase::Disconnected => "preflight".to_string(),
            FlightPhase::OnGround => {
                if !any_engine_running {
                    // (v5.3.4) If the flight JUST ended, it is "deboarding"
                    // (arrival), not "preflight" — which would look like a new flight.
                    if flight_just_ended {
                        "deboarding".to_string()
                    } else {
                        "preflight".to_string()
                    }
                } else if parking_brake_set {
                    "engine_running".to_string()
                } else if flight_just_ended {
                    // Engines on, brake released, but we're not in a formal
                    // BlockOut: right after an IN this is the arrival.
                    "deboarding".to_string()
                } else {
                    // (05/12) Before the OUT (engines started, brake
                    // released at the gate) it is the departure, not an
                    // arrival: a real flight showed «deboarding» before its
                    // pushback.
                    "engine_running".to_string()
                }
            }
            FlightPhase::BlockOut => {
                // (v2.2.0) If we passed the taxi threshold → taxi_out.
                // If not, we assume pushback (compat with cases where
                // PUSHBACK STATE isn't reported or GSX doesn't expose it).
                if passed_taxi_threshold {
                    "taxi_out".to_string()
                } else {
                    "pushback".to_string()
                }
            }
            FlightPhase::Airborne => {
                // (v1.1.4) Order fixed: FIRST we check VS (the
                // pilot's intent), THEN the altitude. The user
                // reported that right after takeoff (alt < 3000ft, large positive
                // VS) it said "approach" — because the
                // alt <= 3000 branch won before looking at VS. Now:
                //   1. Strong positive VS → climbing (regardless of alt)
                //   2. Strong negative VS → descent or approach depending on alt
                //   3. VS ≈ 0 → cruise if high, approach if descending, climbing if just took off
                if vs_fpm > 500.0 {
                    "climbing".to_string()
                } else if vs_fpm < -500.0 {
                    if alt_ft > 8000.0 {
                        "descent".to_string()
                    } else {
                        "approach".to_string()
                    }
                } else if alt_ft <= 3000.0 {
                    // VS ≈ 0 and low: usually a steady final approach.
                    "approach".to_string()
                } else if alt_ft > 10_000.0 {
                    "cruise".to_string()
                } else {
                    // 3000-10000 with vs close to 0 — transition.
                    "cruise".to_string()
                }
            }
            FlightPhase::Landed => {
                if gs >= 30.0 {
                    "landed_rollout".to_string()
                } else if gs >= 3.0 {
                    "taxi_in".to_string()
                } else if !any_engine_running {
                    // (v6.2.7) Stopped + engines OFF = really at the gate.
                    "parking".to_string()
                } else {
                    // (v6.2.7) Stopped with engines ON = merely halted
                    // (waiting for traffic, crossing, etc.) — NOT "at gate".
                    "taxi_in".to_string()
                }
            }
        }
    }

    /// (v4.0.0 P7.8) Derives the SCORING phase — the EXACT names
    /// the rubric (`scoring::rubric::Phase::as_str`) looks for, using
    /// AGL altitude bands.
    ///
    /// This is DIFFERENT from `derive_phase_label` (which feeds the UI
    /// badge with friendly labels "climbing"/"approach"). The bug this
    /// fixes: the watcher persisted the badge label to
    /// `flight_log_phase`, but the rubric looks for different names
    /// (`initial_climb`, `final_approach`, `pre_departure`, etc.) and by
    /// AGL bands — result: "No data to evaluate" in Cruise / Final
    /// Approach / etc.
    ///
    /// Names generated (must match `Phase::as_str` 1:1):
    ///   pre_departure | pushback | taxi_out | takeoff | takeoff_accel |
    ///   initial_climb | climb | cruise | descent | initial_approach |
    ///   final_approach | landing | taxi_in | arrived
    ///
    /// AGL bands (from the rubric):
    ///   takeoff_accel    0..1000 ft AGL  (climbing)
    ///   initial_climb    1000..10000 ft AGL (climbing)
    ///   final_approach   < 1800 ft AGL (descending)
    ///   initial_approach 1800..10000 ft AGL (descending)
    ///
    /// (21/10) The 10,000 ft limit (250 kt, lights) is ALTITUDE above sea level:
    /// `msl_ft` decides initial_climb/climb and initial_approach/descent; height
    /// above the terrain still rules for 1,000 and 1,800 ft.
    #[allow(clippy::too_many_arguments)]
    fn derive_scoring_phase(
        phase: FlightPhase,
        on_ground: bool,
        gs: f64,
        agl_ft: f64,
        msl_ft: f64,
        vs_fpm: f64,
        any_engine_running: bool,
        passed_taxi_threshold: bool,
        in_pushback: bool,
        engines_seen_running: bool,
    ) -> Option<String> {
        // (v4.24.0) Landing ROLLOUT: coming from the air (enum still
        // Airborne) + on the ground = "landing" phase (high gs) or taxi_in.
        // Before, the takeoff's on_ground branch labelled the rollout
        // as "takeoff" (flight 150 at SBGR: 23 s of rollout stolen from
        // the landing phase — it affected the deployed spoilers rule).
        if matches!(phase, FlightPhase::Airborne) && on_ground {
            return Some(if gs >= 40.0 {
                "landing".to_string()
            } else {
                "taxi_in".to_string()
            });
        }

        // Takeoff roll: ONLY from BlockOut on the ground, or just
        // lifted off with positive VS (v4.22.0).
        if gs >= 60.0
            && ((matches!(phase, FlightPhase::BlockOut) && on_ground)
                || (!on_ground && agl_ft < 50.0 && vs_fpm > 100.0))
        {
            return Some("takeoff".to_string());
        }

        let gsx_towing = matches!(phase, FlightPhase::OnGround)
            && on_ground
            && !any_engine_running
            && gs > 0.3;
        if (in_pushback || gsx_towing)
            && matches!(phase, FlightPhase::OnGround | FlightPhase::BlockOut)
        {
            return Some("pushback".to_string());
        }

        match phase {
            // Before takeoff: pre_departure (includes preflight,
            // engine start, gate). The rubric groups everything prior to
            // pushback here.
            FlightPhase::Disconnected => None,
            FlightPhase::OnGround => {
                // If it already flew (engines_seen + Landed before) → arrived.
                if engines_seen_running && !any_engine_running {
                    Some("arrived".to_string())
                } else {
                    Some("pre_departure".to_string())
                }
            }
            FlightPhase::BlockOut => {
                if passed_taxi_threshold {
                    Some("taxi_out".to_string())
                } else {
                    Some("pushback".to_string())
                }
            }
            FlightPhase::Airborne => {
                let climbing = vs_fpm > 300.0;
                let descending = vs_fpm < -300.0;
                if climbing {
                    if agl_ft < 1000.0 {
                        Some("takeoff_accel".to_string())
                    } else if msl_ft < 10_000.0 {
                        Some("initial_climb".to_string())
                    } else {
                        Some("climb".to_string())
                    }
                } else if descending {
                    if agl_ft < 1800.0 {
                        Some("final_approach".to_string())
                    } else if msl_ft < 10_000.0 {
                        Some("initial_approach".to_string())
                    } else {
                        Some("descent".to_string())
                    }
                } else {
                    // vs ≈ 0
                    if agl_ft < 1800.0 {
                        // Level and low = final approach (steady glide).
                        Some("final_approach".to_string())
                    } else if msl_ft >= 10_000.0 {
                        Some("cruise".to_string())
                    } else {
                        // 1800..10000 level — transition, the most
                        // useful for scoring is initial_approach if
                        // we were descending, but with no history we
                        // leave it as cruise (intermediate band).
                        Some("cruise".to_string())
                    }
                }
            }
            FlightPhase::Landed => {
                if gs >= 40.0 {
                    // Rollout right after touchdown.
                    Some("landing".to_string())
                } else if gs >= 3.0 {
                    Some("taxi_in".to_string())
                } else {
                    Some("arrived".to_string())
                }
            }
        }
    }

    fn update_connected(state: &SharedState, app: &AppHandle, connected: bool) {
        for _ in 0..50 {
            if let Ok(mut guard) = state.try_lock() {
                guard.status.simconnect_connected = connected;
                guard.status.sim_running = guard.status.sim_running || connected;
                let snapshot = guard.status.clone();
                drop(guard);
                tracing::info!(
                    target: "simconnect",
                    "emit flight://current (update_connected) sim_running={} sc_connected={} gate={:?}",
                    snapshot.sim_running, snapshot.simconnect_connected, snapshot.current_gate
                );
                let _ = app.emit("flight://current", &snapshot);
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    // We need the `TokioMutex` re-export so the types resolve
    // without changing the external call site.
    #[allow(dead_code)]
    fn _force_imports(_a: &TokioMutex<()>, _b: *mut c_void) {}

    #[cfg(test)]
    mod phase_label_tests {
        use super::*;

        #[test]
        fn engines_on_at_the_gate_is_not_an_arrival() {
            // Engines running, brake released, no OUT yet: the departure.
            let before = derive_phase_label(FlightPhase::OnGround, true, 0.0, 200.0, 0.0, false, true, false, false, false);
            assert_eq!(before, "engine_running");
            // The same right after an IN: the arrival.
            let after = derive_phase_label(FlightPhase::OnGround, true, 0.0, 200.0, 0.0, false, true, false, false, true);
            assert_eq!(after, "deboarding");
        }
    }

    #[cfg(test)]
    mod connect_tests {
        use super::*;

        #[test]
        fn a_real_position_starts_where_the_plane_is() {
            assert_eq!(phase_on_connect(true, true), FlightPhase::OnGround);
            assert_eq!(phase_on_connect(false, true), FlightPhase::Airborne);
        }

        /// The real-test case: in the air, 533 kt, at the loading position.
        #[test]
        fn the_loading_position_never_opens_a_flight() {
            assert_eq!(phase_on_connect(false, false), FlightPhase::Disconnected);
        }

        #[test]
        fn on_the_ground_it_stays_as_before_even_while_loading() {
            assert_eq!(phase_on_connect(true, false), FlightPhase::OnGround);
        }
    }
}

/// Farther than this from the last buffered point, the aircraft was moved
/// (MSFS 2024 keeps it "on the ground" at its menu airport, KBFI, or at the
/// previous flight's airport until the flight loads): what was buffered
/// belongs to another place.
const PREDEP_TELEPORT_NM: f64 = 3.0;

/// Buffers a pre-departure point. A jump to another place empties the buffer
/// first: those points ended up at the start of the flight's track and drew a
/// straight line from the menu airport to the gate on the «En vuelo» map.
fn push_predeparture(
    buffer: &mut std::collections::VecDeque<(String, crate::flight_log::TrackPointInsert)>,
    ts: String,
    pt: crate::flight_log::TrackPointInsert,
    cap: usize,
) {
    if let Some((_, last)) = buffer.back() {
        if crate::flight_log::haversine_nm(last.lat, last.lon, pt.lat, pt.lon) > PREDEP_TELEPORT_NM {
            buffer.clear();
        }
    }
    if buffer.len() >= cap {
        buffer.pop_front();
    }
    buffer.push_back((ts, pt));
}

#[cfg(test)]
mod predeparture_tests {
    use super::push_predeparture;

    #[test]
    fn a_teleport_empties_the_predeparture_buffer() {
        let mut buf = std::collections::VecDeque::new();
        let at = |lat: f64, lon: f64| crate::flight_log::TrackPointInsert { lat, lon, ..Default::default() };
        // MSFS 2024 menu airport (KBFI), then the gate at CYYC.
        push_predeparture(&mut buf, "t1".into(), at(47.519, -122.295), 10);
        push_predeparture(&mut buf, "t2".into(), at(47.519, -122.295), 10);
        push_predeparture(&mut buf, "t3".into(), at(51.129, -114.0), 10);
        push_predeparture(&mut buf, "t4".into(), at(51.1291, -114.0002), 10);
        assert_eq!(buf.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>(), ["t3", "t4"]);
        for i in 0..12 {
            push_predeparture(&mut buf, format!("g{i}"), at(51.129, -114.0), 10);
        }
        assert_eq!(buf.len(), 10, "the cap still holds");
    }
}

#[cfg(test)]
mod ofp_tests {
    use super::*;

    /// (04/11) With a recent OFP the read must work: without rows nothing
    /// gets decoded and a missing column goes unnoticed.
    #[tokio::test]
    async fn a_recent_ofp_can_be_read() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO simbrief_flights (ofp_id, pilot_id, origin_icao, origin_lat, origin_lon,
                 destination_icao, destination_lat, destination_lon, generated_at, fetched_at, alternate_icaos)
             VALUES ('1', '7', 'KJFK', 40.6, -73.8, 'CYYZ', 43.7, -79.6,
                 CAST(strftime('%s', 'now') AS TEXT), datetime('now'), '[\"CYOW\"]')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let ofp = latest_recent_simbrief(&pool, Some("KJFK")).await.unwrap().expect("OFP");
        assert_eq!(ofp.alternate_icaos, vec!["CYOW"]);
    }
}
