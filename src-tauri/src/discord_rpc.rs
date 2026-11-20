//! (v7) **Discord Rich Presence** — shows on your Discord profile what you are
//! doing in SimFleet: "EHAM → KJFK · PMDG 737-800" with the flight
//! timer, or a generic status when you are not flying.
//!
//! Design:
//!   · Lives in its own `std::thread` (the `discord-rich-presence` client
//!     is SYNCHRONOUS) → it does not touch the async runtime or the UI thread.
//!   · Reads the watcher's live state (`SharedState`) and the settings from
//!     SQLite on every tick, so the toggle takes effect **without restarting**.
//!   · Respects Discord's rate limit (~1 update/15 s) and only sends when
//!     the text CHANGES.
//!   · If Discord is not open, it fails silently and retries later:
//!     it never blocks or bothers the user.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use discord_rich_presence::{
    activity::{Activity, Assets, Timestamps},
    DiscordIpc, DiscordIpcClient,
};
use sqlx::SqlitePool;
use tauri::Manager;

/// How often we check the state (Discord limits to ~1 update every 15 s).
const TICK: Duration = Duration::from_secs(15);
/// Wait before retrying when Discord is not available.
const RETRY: Duration = Duration::from_secs(60);
/// Key of the large image asset uploaded in the Discord portal.
const LARGE_IMAGE: &str = "simfleet";
/// SimFleet's Application ID in the Discord portal. It lives in code so that
/// it works **with no configuration** on any PC; the `discord_app_id`
/// setting still exists in case someone wants to override it someday.
const DEFAULT_APP_ID: &str = "1531802142648569926";

/// What we want to show on Discord right now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Presence {
    details: String,
    state: String,
    /// Start epoch (s), for the "X min ago" timer.
    start: Option<i64>,
}

/// Starts the Rich Presence thread. Idempotent per process.
pub fn spawn(pool: SqlitePool, app: tauri::AppHandle) {
    std::thread::Builder::new()
        .name("discord-rpc".into())
        .spawn(move || run(pool, app))
        .ok();
}

fn run(pool: SqlitePool, app: tauri::AppHandle) {
    let mut client: Option<DiscordIpcClient> = None;
    let mut current_id = String::new();
    let mut last: Option<Presence> = None;
    let mut next_retry = SystemTime::now();

    loop {
        std::thread::sleep(TICK);

        let (enabled, app_id) = read_settings(&pool);
        // Off (or no App ID) → drop the client and do nothing.
        if !enabled || app_id.trim().is_empty() {
            if let Some(mut c) = client.take() {
                let _ = c.clear_activity();
                let _ = c.close();
            }
            last = None;
            continue;
        }
        // App ID changed in Settings → reconnect with the new one.
        if app_id != current_id {
            if let Some(mut c) = client.take() {
                let _ = c.close();
            }
            current_id = app_id.clone();
            last = None;
        }
        // (Re)connect, respecting the backoff if Discord is not open.
        if client.is_none() {
            if SystemTime::now() < next_retry {
                continue;
            }
            let mut c = DiscordIpcClient::new(current_id.clone());
            match c.connect() {
                Ok(()) => {
                    tracing::info!(target: "discord", "Rich Presence connected");
                    client = Some(c);
                }
                Err(e) => {
                    tracing::debug!(target: "discord", "Discord not available: {e}");
                    next_retry = SystemTime::now() + RETRY;
                    continue;
                }
            }
        }

        let want = build_presence(&app);
        if last.as_ref() == Some(&want) {
            continue; // sin cambios → no gastamos rate-limit
        }
        let Some(c) = client.as_mut() else { continue };

        let mut activity = Activity::new()
            .details(want.details.clone())
            .state(want.state.clone())
            .assets(
                Assets::new()
                    .large_image(LARGE_IMAGE)
                    .large_text("SimFleet"),
            );
        if let Some(start) = want.start {
            activity = activity.timestamps(Timestamps::new().start(start));
        }

        match c.set_activity(activity) {
            Ok(()) => last = Some(want),
            Err(e) => {
                // Discord closed → drop it and retry later.
                tracing::debug!(target: "discord", "set_activity failed: {e}");
                let _ = c.close();
                client = None;
                last = None;
                next_retry = SystemTime::now() + RETRY;
            }
        }
    }
}

/// Reads the toggle and the App ID from the `settings` table (blocking, on this thread).
fn read_settings(pool: &SqlitePool) -> (bool, String) {
    let fetch = |key: &'static str| -> Option<String> {
        tauri::async_runtime::block_on(async {
            sqlx::query_as::<_, (String,)>("SELECT value FROM settings WHERE key = ?1")
                .bind(key)
                .fetch_optional(pool)
                .await
                .ok()
                .flatten()
                .map(|r| r.0)
        })
    };
    // (v7) OFF by default: although it does not overwrite MSFS's presence (Discord
    // stacks several activities), in the single row of the member list only
    // one is shown and the order is not controllable — the user prefers not to
    // risk it. It is turned on at will from Settings → Discord.
    let enabled = fetch("pref_discord_rpc_enabled")
        .map(|v| matches!(v.as_str(), "1" | "true" | "yes"))
        .unwrap_or(false);
    // The setting is only used if the user set one of their own; otherwise, the one in the code.
    let app_id = fetch("discord_app_id")
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_APP_ID.to_string());
    (enabled, app_id)
}

/// Builds the text to show from the sim's live state.
fn build_presence(app: &tauri::AppHandle) -> Presence {
    let status = app
        .try_state::<crate::simconnect_watcher::SharedState>()
        .map(|s| tauri::async_runtime::block_on(async { s.lock().await.status.clone() }));

    let Some(st) = status else {
        return idle();
    };
    // No sim open → generic status.
    if !st.sim_running {
        return idle();
    }

    // Route: origin → destination (from the OFP), or the current airport as a fallback.
    let route = match (st.origin_icao.as_deref(), st.destination_icao.as_deref()) {
        (Some(o), Some(d)) if !o.is_empty() && !d.is_empty() => format!("{o} → {d}"),
        _ => st
            .current_airport_icao
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|a| crate::tr!("discord.atAirport", airport = a))
            .unwrap_or_else(|| crate::tr!("discord.flying")),
    };

    // Aircraft: real sim title, or the registration/airline as a fallback.
    let aircraft = st
        .aircraft_title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or(st.aircraft_icao.as_deref().filter(|s| !s.trim().is_empty()))
        .or(st
            .aircraft_registration
            .as_deref()
            .filter(|s| !s.trim().is_empty()))
        .unwrap_or("")
        .to_string();

    // Second line: aircraft + phase (translated to something readable) + altitude.
    let mut bits: Vec<String> = Vec::new();
    if !aircraft.is_empty() {
        bits.push(aircraft);
    }
    if let Some(p) = st.phase_label.as_deref().map(phase_text) {
        bits.push(p);
    }
    if let Some(alt) = st.current_alt_ft {
        if alt > 1000 {
            bits.push(format!("FL{:03}", (alt as f64 / 100.0).round() as i64));
        }
    }

    Presence {
        details: route,
        state: bits.join(" · "),
        start: open_flight_start(app),
    }
}

/// Status when no sim is running.
fn idle() -> Presence {
    Presence {
        details: crate::tr!("discord.idleDetails"),
        state: crate::tr!("discord.idleState"),
        start: None,
    }
}

/// Epoch (s) of the open flight's start — feeds the Discord timer.
fn open_flight_start(app: &tauri::AppHandle) -> Option<i64> {
    let state = app.try_state::<crate::AppState>()?;
    let pool = state.db.clone();
    let started: Option<String> = tauri::async_runtime::block_on(async move {
        sqlx::query_as::<_, (String,)>(
            "SELECT started_at FROM flight_log WHERE status IS NULL \
             ORDER BY id DESC LIMIT 1",
        )
        .fetch_optional(&pool)
        .await
        .ok()
        .flatten()
        .map(|r| r.0)
    });
    let s = started?;
    chrono::DateTime::parse_from_rfc3339(s.trim())
        .ok()
        .map(|dt| dt.timestamp())
        .or_else(|| SystemTime::now().duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs() as i64))
}

/// Flight phase → short text for Discord.
fn phase_text(p: &str) -> String {
    match p {
        "preflight" => crate::tr!("discord.phasePreflight"),
        "engine_running" | "engine_start" => crate::tr!("discord.phaseEngineRunning"),
        "pushback" => crate::tr!("discord.phasePushback"),
        "taxi_out" => crate::tr!("discord.phaseTaxiOut"),
        "takeoff" => crate::tr!("discord.phaseTakeoff"),
        "climbing" => crate::tr!("discord.phaseClimbing"),
        "cruise" => crate::tr!("discord.phaseCruise"),
        "descent" => crate::tr!("discord.phaseDescent"),
        "approach" => crate::tr!("discord.phaseApproach"),
        "landed_rollout" | "landing" => crate::tr!("discord.phaseLanding"),
        "taxi_in" => crate::tr!("discord.phaseTaxiIn"),
        "parking" => crate::tr!("discord.phaseParking"),
        "deboarding" => crate::tr!("discord.phaseDeboarding"),
        _ => crate::tr!("discord.phaseInFlight"),
    }
}
