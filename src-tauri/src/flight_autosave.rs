//! (#22) SimFleet's own flight autosave.
//!
//! While a flight is in progress and the aircraft is airborne above the
//! pilot's minimum height, the SimConnect watcher asks the sim to save the
//! flight (`SimConnect_FlightSave`) every few minutes. The `.FLT` goes to
//! `<data>\flight_saves\<flight id>\`, is listed in `flight_saves` and only
//! the newest [`KEEP`] of each flight are kept. When the flight ends normally
//! its saves are removed; an interrupted flight keeps them so it can be
//! resumed (later stages).
//!
//! The decision lives in [`Ticker`] (pure, tested); the FFI call stays in the
//! watcher thread, which owns the SimConnect handle; the file work happens
//! afterwards in [`after_save`], because the sim writes the file on its side
//! after the call returns.
//!
//! The `[Main]` fix-up mirrors MSFS_Autosave (the owner's app, analysed with
//! his permission): the saved file is marked as a free flight so the sim
//! loads it as one, not as the career/mission it may have come from.

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};

/// Saves kept per flight.
pub const KEEP: usize = 3;

const KEY_ENABLED: &str = "autosave_enabled";
const KEY_INTERVAL: &str = "autosave_interval_min";
const KEY_MIN_AGL: &str = "autosave_min_agl_ft";

pub const MIN_INTERVAL_MIN: u32 = 1;
pub const MAX_INTERVAL_MIN: u32 = 120;
pub const MAX_MIN_AGL_FT: u32 = 40_000;

/// How long the sim gets to write the file after `FlightSave`.
const WRITE_WAIT: Duration = Duration::from_secs(45);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutosaveConfig {
    pub enabled: bool,
    pub interval_min: u32,
    pub min_agl_ft: u32,
}

impl Default for AutosaveConfig {
    fn default() -> Self {
        Self { enabled: true, interval_min: 10, min_agl_ft: 1_000 }
    }
}

impl AutosaveConfig {
    fn clamped(self) -> Self {
        Self {
            enabled: self.enabled,
            interval_min: self.interval_min.clamp(MIN_INTERVAL_MIN, MAX_INTERVAL_MIN),
            min_agl_ft: self.min_agl_ft.min(MAX_MIN_AGL_FT),
        }
    }
}

static CONFIG: RwLock<AutosaveConfig> =
    RwLock::new(AutosaveConfig { enabled: true, interval_min: 10, min_agl_ft: 1_000 });

/// The settings the watcher uses right now.
pub fn config() -> AutosaveConfig {
    CONFIG.read().map(|c| *c).unwrap_or_default()
}

pub async fn load_config(pool: &SqlitePool) -> AutosaveConfig {
    let d = AutosaveConfig::default();
    let num = |v: Option<String>, def: u32| v.and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(def);
    AutosaveConfig {
        enabled: crate::settings_kv::get(pool, KEY_ENABLED)
            .await
            .map(|v| v != "0" && v != "false")
            .unwrap_or(d.enabled),
        interval_min: num(crate::settings_kv::get(pool, KEY_INTERVAL).await, d.interval_min),
        min_agl_ft: num(crate::settings_kv::get(pool, KEY_MIN_AGL).await, d.min_agl_ft),
    }
    .clamped()
}

pub async fn save_config(pool: &SqlitePool, cfg: AutosaveConfig) -> anyhow::Result<AutosaveConfig> {
    let cfg = cfg.clamped();
    crate::settings_kv::set(pool, KEY_ENABLED, if cfg.enabled { "1" } else { "0" }).await?;
    crate::settings_kv::set(pool, KEY_INTERVAL, &cfg.interval_min.to_string()).await?;
    crate::settings_kv::set(pool, KEY_MIN_AGL, &cfg.min_agl_ft.to_string()).await?;
    if let Ok(mut g) = CONFIG.write() {
        *g = cfg;
    }
    Ok(cfg)
}

// ---------------------------------------------------------------- decision

/// What the watcher knows on each aircraft data tick.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sample {
    pub flight_id: Option<i64>,
    pub on_ground: bool,
    pub agl_ft: f64,
    pub paused: bool,
    /// Replay or slew: the position is not the flight's.
    pub replay: bool,
}

/// Decides when to save. The first save comes as soon as the flight is
/// eligible (airborne above the minimum height), then one per interval.
#[derive(Debug, Default)]
pub struct Ticker {
    flight_id: Option<i64>,
    last_save: Option<Instant>,
    /// A save was asked for and the result is not known yet.
    in_flight: bool,
}

impl Ticker {
    pub fn due(&mut self, s: &Sample, cfg: &AutosaveConfig, now: Instant) -> bool {
        if s.flight_id != self.flight_id {
            self.flight_id = s.flight_id;
            self.last_save = None;
        }
        if !cfg.enabled || self.in_flight || s.flight_id.is_none() {
            return false;
        }
        if s.on_ground || s.paused || s.replay || s.agl_ft < f64::from(cfg.min_agl_ft) {
            return false;
        }
        match self.last_save {
            None => true,
            Some(t) => now.duration_since(t) >= Duration::from_secs(u64::from(cfg.interval_min) * 60),
        }
    }

    /// The save was sent to the sim (or failed to be sent): the interval
    /// restarts either way, so a failing sim is not hammered every second.
    pub fn sent(&mut self, now: Instant) {
        self.last_save = Some(now);
    }
}

/// (05/12) «Save now» from the interface: the watcher takes it on its next
/// sample (it owns SimConnect), whatever the interval and height.
static MANUAL_REQUEST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn request_manual_save() {
    MANUAL_REQUEST.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// The pending «save now», if any (taken: it is sent once).
pub fn take_manual_save() -> bool {
    MANUAL_REQUEST.swap(false, std::sync::atomic::Ordering::SeqCst)
}

// ---------------------------------------------------------------- files

/// (05/12) Where saves go. MSFS 2024 only writes a .FLT where it is allowed
/// to (it silently skips SimFleet's data folder under `%LOCALAPPDATA%`), so,
/// as MSFS_Autosave does, the default is a folder inside the sim's own user
/// folder (the one with `UserCfg.opt`; `LocalState` for Store installs). The
/// pilot can choose another one in Settings.
const KEY_DIR: &str = "autosave_dir";
static CUSTOM_DIR: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Folder name inside the sim's folder (the test environment keeps its own).
fn folder_name() -> &'static str {
    if crate::test_env::is_active() { "SimFleet Autosaves (pruebas)" } else { "SimFleet Autosaves" }
}

/// The sim's own user folder: where `UserCfg.opt` lives, or the package's
/// `LocalState` when it is a Store install (`...\LocalCache\UserCfg.opt`).
fn sim_user_dir() -> Option<PathBuf> {
    let cfg = crate::community::any_user_cfg()?;
    let dir = cfg.parent()?.to_path_buf();
    if dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("LocalCache")) {
        let state = dir.parent()?.join("LocalState");
        if state.is_dir() {
            return Some(state);
        }
    }
    Some(dir)
}

/// The default folder: inside the sim's user folder, else in Documents.
pub fn default_saves_root() -> PathBuf {
    let base = sim_user_dir()
        .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Documents")))
        .unwrap_or_else(std::env::temp_dir);
    base.join(folder_name())
}

/// The folder the pilot chose, if any.
pub fn custom_saves_root() -> Option<PathBuf> {
    CUSTOM_DIR.read().ok().and_then(|g| g.clone())
}

/// Every save, one folder per flight.
#[cfg(not(test))]
pub fn saves_root(_data_dir: &Path) -> PathBuf {
    custom_saves_root().unwrap_or_else(default_saves_root)
}

/// Tests never touch the sim's folders.
#[cfg(test)]
pub fn saves_root(data_dir: &Path) -> PathBuf {
    data_dir.join("flight_saves")
}

/// Loads the chosen folder (startup).
pub async fn load_dir(pool: &SqlitePool) {
    let dir = crate::settings_kv::get(pool, KEY_DIR).await.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if let Ok(mut g) = CUSTOM_DIR.write() {
        *g = dir.map(PathBuf::from);
    }
}

/// Stores the folder the pilot chose (`None`: back to the default).
pub async fn set_dir(pool: &SqlitePool, dir: Option<PathBuf>) -> anyhow::Result<()> {
    if let Some(d) = &dir {
        std::fs::create_dir_all(d)?;
    }
    let text = dir.as_ref().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
    crate::settings_kv::set(pool, KEY_DIR, &text).await?;
    if let Ok(mut g) = CUSTOM_DIR.write() {
        *g = dir;
    }
    Ok(())
}

pub fn new_save_path(data_dir: &Path, flight_id: i64) -> std::io::Result<PathBuf> {
    let dir = saves_root(data_dir).join(flight_id.to_string());
    std::fs::create_dir_all(&dir)?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    Ok(dir.join(format!("SimFleet_{flight_id}_{stamp}.FLT")))
}

pub fn data_dir(app: &tauri::AppHandle) -> Option<PathBuf> {
    app.try_state::<crate::AppState>().map(|s| s.data_dir.clone())
}

/// Marks the saved flight as a free flight in `[Main]`, as MSFS_Autosave
/// does: `MissionType=FreeFlight`, `MissionLocation=Custom departure`,
/// `FlightType=NORMAL` and an empty `OriginalFlight`. Only keys already
/// present are changed. The file is cp1252: it is handled byte for byte.
pub fn mark_free_flight(flt: &[u8]) -> Vec<u8> {
    // Latin-1 round trip keeps every byte as it was.
    let text: String = flt.iter().map(|&b| b as char).collect();
    let wanted = [
        ("missiontype", "FreeFlight"),
        ("missionlocation", "Custom departure"),
        ("flighttype", "NORMAL"),
        ("originalflight", ""),
    ];
    let mut in_main = false;
    let mut out = String::with_capacity(text.len() + 64);
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        let ending = &line[body.len()..];
        let trimmed = body.trim();
        if trimmed.starts_with('[') {
            in_main = trimmed.eq_ignore_ascii_case("[main]");
            out.push_str(line);
            continue;
        }
        if in_main {
            if let Some((k, _)) = body.split_once('=') {
                let key = k.trim().to_ascii_lowercase();
                if let Some((_, v)) = wanted.iter().find(|(w, _)| *w == key) {
                    out.push_str(k);
                    out.push('=');
                    out.push_str(v);
                    out.push_str(ending);
                    continue;
                }
            }
        }
        out.push_str(line);
    }
    out.chars().map(|c| c as u32 as u8).collect()
}

/// Files the sim wrote for one save: same folder, same stem (`.FLT`,
/// `.SPB`, …).
fn save_files(flt: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(stem)) = (flt.parent(), flt.file_stem().and_then(|s| s.to_str())) else {
        return vec![flt.to_path_buf()];
    };
    let stem = stem.to_ascii_lowercase();
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_file()
                        && p.file_stem()
                            .and_then(|s| s.to_str())
                            .is_some_and(|s| s.to_ascii_lowercase() == stem)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Where PMDG keeps its work folders. The real ones even in the test
/// environment: SimFleet only reads and deletes the panel states its own
/// saves produced (the test redirection protects PMDG's options files).
fn pmdg_panel_roots() -> Vec<PathBuf> {
    crate::community::addon_work_roots_all()
}

/// PMDG writes a panel state named after the flight file in
/// `<work root>\pmdg-aircraft-*\work\PanelState`. Removed with the save.
fn pmdg_panel_states(stem: &str) -> Vec<PathBuf> {
    let stem = stem.to_ascii_lowercase();
    let mut out = Vec::new();
    for root in pmdg_panel_roots() {
        let Ok(pkgs) = std::fs::read_dir(&root) else { continue };
        for pkg in pkgs.flatten() {
            let name = pkg.file_name().to_string_lossy().to_ascii_lowercase();
            if !name.starts_with("pmdg-aircraft") {
                continue;
            }
            let Ok(files) = std::fs::read_dir(pkg.path().join("work").join("PanelState")) else { continue };
            for f in files.flatten() {
                let fname = f.file_name().to_string_lossy().to_ascii_lowercase();
                if fname.starts_with(&stem) {
                    out.push(f.path());
                }
            }
        }
    }
    out
}

/// (05/12) A save of a flight that was not running: MSFS still waiting to
/// start it (`FirstFlightState=WAITING`, written while a loaded flight sits
/// on its loading or "Ready to fly" screen), or the aircraft airborne at a
/// near stop. Loading one leaves the sim half started (a real test hung with
/// the camera inside the fuselage), and keeping it would push a good save out.
/// `None` when the file looks like a flight in progress.
pub fn save_problem(flt: &[u8]) -> Option<&'static str> {
    let text: String = flt.iter().map(|&b| b as char).collect();
    let mut section = String::new();
    let (mut waiting, mut on_ground) = (false, None::<bool>);
    let mut vel = [None::<f64>; 3];
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            section = line.to_ascii_lowercase();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        if k.eq_ignore_ascii_case("FirstFlightState") && v.eq_ignore_ascii_case("WAITING") {
            waiting = true;
        }
        if section == "[simvars.0]" {
            match k {
                "SimOnGround" => on_ground = Some(v.eq_ignore_ascii_case("true")),
                "XVelBodyAxis" => vel[0] = v.parse().ok(),
                "YVelBodyAxis" => vel[1] = v.parse().ok(),
                "ZVelBodyAxis" => vel[2] = v.parse().ok(),
                _ => {}
            }
        }
    }
    if waiting {
        return Some("waiting");
    }
    if on_ground == Some(false) {
        if let [Some(x), Some(y), Some(z)] = vel {
            // ft/s; 50 ft/s is about 30 kt, far below any airliner's stall.
            if (x * x + y * y + z * z).sqrt() < 50.0 {
                return Some("stopped_in_air");
            }
        }
    }
    None
}

fn remove_save(flt: &Path) {
    for f in save_files(flt) {
        if let Err(e) = std::fs::remove_file(&f) {
            tracing::warn!(target: "autosave", "could not delete {}: {e}", f.display());
        }
    }
    if let Some(stem) = flt.file_stem().and_then(|s| s.to_str()) {
        for f in pmdg_panel_states(stem) {
            match std::fs::remove_file(&f) {
                Ok(()) => tracing::info!(target: "autosave", "PMDG panel state removed: {}", f.display()),
                Err(e) => tracing::warn!(target: "autosave", "could not delete {}: {e}", f.display()),
            }
        }
    }
}

// ---------------------------------------------------------------- database

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlightSave {
    pub id: i64,
    pub flight_id: i64,
    pub path: String,
    pub created_at: String,
    /// "auto" | "manual"
    pub trigger: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub alt_ft: Option<i64>,
    pub agl_ft: Option<i64>,
    pub phase: Option<String>,
}

/// Where the aircraft was when the save was asked for.
#[derive(Debug, Clone, Default)]
pub struct SaveContext {
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub alt_ft: Option<i64>,
    pub agl_ft: Option<i64>,
    pub phase: Option<String>,
    pub manual: bool,
}

pub async fn list(pool: &SqlitePool, flight_id: i64) -> anyhow::Result<Vec<FlightSave>> {
    let rows = sqlx::query_as::<_, (i64, i64, String, String, String, Option<f64>, Option<f64>, Option<i64>, Option<i64>, Option<String>)>(
        "SELECT id, flight_id, path, created_at, trigger, lat, lon, alt_ft, agl_ft, phase
         FROM flight_saves WHERE flight_id = ?1 ORDER BY created_at DESC, id DESC",
    )
    .bind(flight_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, flight_id, path, created_at, trigger, lat, lon, alt_ft, agl_ft, phase)| FlightSave {
            id,
            flight_id,
            path,
            created_at,
            trigger,
            lat,
            lon,
            alt_ft,
            agl_ft,
            phase,
        })
        .collect())
}

async fn insert(pool: &SqlitePool, flight_id: i64, path: &Path, ctx: &SaveContext) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO flight_saves (flight_id, path, created_at, trigger, lat, lon, alt_ft, agl_ft, phase)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )
    .bind(flight_id)
    .bind(path.to_string_lossy().to_string())
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(if ctx.manual { "manual" } else { "auto" })
    .bind(ctx.lat)
    .bind(ctx.lon)
    .bind(ctx.alt_ft)
    .bind(ctx.agl_ft)
    .bind(ctx.phase.as_deref())
    .execute(pool)
    .await?;
    Ok(())
}

async fn delete_rows(pool: &SqlitePool, saves: &[FlightSave]) {
    for s in saves {
        remove_save(Path::new(&s.path));
        let _ = sqlx::query("DELETE FROM flight_saves WHERE id = ?1").bind(s.id).execute(pool).await;
    }
}

/// Keeps the newest [`KEEP`] saves of a flight.
pub async fn rotate(pool: &SqlitePool, flight_id: i64) -> anyhow::Result<usize> {
    let all = list(pool, flight_id).await?;
    let old: Vec<FlightSave> = all.into_iter().skip(KEEP).collect();
    delete_rows(pool, &old).await;
    Ok(old.len())
}

/// Removes the saves of flights that ended normally. Flights still open
/// (in progress or interrupted) keep theirs.
pub async fn prune_closed(pool: &SqlitePool) -> anyhow::Result<usize> {
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT s.flight_id FROM flight_saves s
         LEFT JOIN flight_log f ON f.id = s.flight_id
         WHERE f.id IS NULL OR f.ended_at IS NOT NULL",
    )
    .fetch_all(pool)
    .await?;
    let mut n = 0;
    for id in ids {
        let saves = list(pool, id).await?;
        n += saves.len();
        delete_rows(pool, &saves).await;
        tracing::info!(target: "autosave", "flight {id} ended: {} save(s) removed", saves.len());
    }
    Ok(n)
}

// ---------------------------------------------------------------- after the call

/// Event for the screens (stage 3): `{ flightId, ok }`.
pub const EVENT_SAVED: &str = "autosave://saved";
/// A load was sent to the sim (or refused): `{ok, reason, flightId}`.
pub const EVENT_LOADED: &str = "autosave://loaded";

/// Waits for the sim to write the file, fixes `[Main]`, records it and
/// keeps the newest [`KEEP`]. Runs off the watcher thread.
pub fn after_save(app: tauri::AppHandle, pool: SqlitePool, flight_id: i64, flt: PathBuf, ctx: SaveContext) {
    tauri::async_runtime::spawn(async move {
        let started = Instant::now();
        let mut ready = false;
        let mut last_len = 0u64;
        while started.elapsed() < WRITE_WAIT {
            tokio::time::sleep(Duration::from_millis(500)).await;
            // The file is complete once its size stops changing.
            if let Ok(m) = std::fs::metadata(&flt) {
                if m.len() > 0 && m.len() == last_len {
                    ready = true;
                    break;
                }
                last_len = m.len();
            }
        }
        if !ready {
            tracing::warn!(
                target: "autosave",
                "flight {flight_id}: the sim did not write {} within {}s",
                flt.display(),
                WRITE_WAIT.as_secs()
            );
            let _ = app.emit(EVENT_SAVED, serde_json::json!({ "flightId": flight_id, "ok": false }));
            return;
        }
        match std::fs::read(&flt) {
            Ok(bytes) => {
                // (05/12) A save of a flight that was not running is thrown
                // away before it can count in the rotation.
                if let Some(why) = save_problem(&bytes) {
                    tracing::warn!(
                        target: "autosave",
                        "flight {flight_id}: discarded {} ({why}: the flight was not running)",
                        flt.display()
                    );
                    remove_save(&flt);
                    let _ = app.emit(
                        EVENT_SAVED,
                        serde_json::json!({ "flightId": flight_id, "ok": false, "manual": ctx.manual, "reason": "not_running" }),
                    );
                    return;
                }
                let fixed = mark_free_flight(&bytes);
                if fixed != bytes {
                    if let Err(e) = std::fs::write(&flt, &fixed) {
                        tracing::warn!(target: "autosave", "could not fix [Main] of {}: {e}", flt.display());
                    }
                }
            }
            Err(e) => tracing::warn!(target: "autosave", "could not read {}: {e}", flt.display()),
        }
        if let Err(e) = insert(&pool, flight_id, &flt, &ctx).await {
            tracing::warn!(target: "autosave", "could not record {}: {e}", flt.display());
        }
        let removed = rotate(&pool, flight_id).await.unwrap_or(0);
        tracing::info!(
            target: "autosave",
            "flight {flight_id} saved ({}) in {:.1}s: {}{}",
            if ctx.manual { "manual" } else { "auto" },
            started.elapsed().as_secs_f32(),
            flt.display(),
            if removed > 0 { format!(", {removed} older removed") } else { String::new() }
        );
        let _ = app.emit(EVENT_SAVED, serde_json::json!({ "flightId": flight_id, "ok": true }));
    });
}

// ---------------------------------------------------------------- loading

/// After a load, how long the watcher treats the jump as "not flying":
/// no takeoff, landing, track or penalty while the sim rebuilds the flight.
/// The replay hysteresis adds its own 15 s of calm on top.
pub const RELOAD_WINDOW: Duration = Duration::from_secs(90);
/// (05/12) MSFS 2024 can take well over 90 s to load (it sat at its loading
/// position for 105 s in a real test, and the reappearing aircraft counted as
/// a takeoff). While the aircraft is still at a loading position the window
/// keeps moving forward, up to this long after the load.
pub const RELOAD_MAX: Duration = Duration::from_secs(600);
/// (05/12) Once the loaded aircraft is back at its own position and moving,
/// the window ends this long after (a 90 s window plus the replay hysteresis
/// kept the "replay" banner up for almost two minutes after a resume).
pub const RELOAD_SETTLE: Duration = Duration::from_secs(20);

/// A load the pilot asked for, waiting for the watcher (it owns SimConnect).
#[derive(Debug, Clone, PartialEq)]
pub struct LoadRequest {
    pub path: PathBuf,
    /// The SimFleet flight the file belongs to (`None`: any .FLT).
    pub flight_id: Option<i64>,
}

#[derive(Debug, Clone, Copy)]
struct Reload {
    flight_id: Option<i64>,
    started: Instant,
    until: Instant,
    /// The sim showed its loading position at least once.
    seen_limbo: bool,
    /// The aircraft is back and flying: the window is down to [`RELOAD_SETTLE`].
    settled: bool,
}

static PENDING_LOAD: std::sync::Mutex<Option<LoadRequest>> = std::sync::Mutex::new(None);
static RELOAD: std::sync::Mutex<Option<Reload>> = std::sync::Mutex::new(None);
/// (05/12) The last aircraft sample, any position. From the sim's main menu
/// no samples arrive at all, and a load that starts there never shows the
/// loading position: a gap in the samples counts as a loading screen too.
static LAST_SAMPLE: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
/// A gap this long between samples is a loading screen (or the menu).
const SAMPLE_GAP: Duration = Duration::from_secs(5);

fn sample_gap(since: Option<Instant>, now: Instant) -> bool {
    since.is_none_or(|t| now.saturating_duration_since(t) >= SAMPLE_GAP)
}

/// Queues a load; the watcher sends it on its next tick.
pub fn request_load(req: LoadRequest) {
    if let Ok(mut g) = PENDING_LOAD.lock() {
        *g = Some(req);
    }
}

/// The queued load, if any (taken: it is sent once).
pub fn take_pending_load() -> Option<LoadRequest> {
    PENDING_LOAD.lock().ok().and_then(|mut g| g.take())
}

/// The sim accepted the load: the reload window starts now.
pub fn begin_reload(flight_id: Option<i64>, now: Instant) {
    if let Ok(mut g) = RELOAD.lock() {
        *g = Some(Reload {
            flight_id,
            started: now,
            until: now + RELOAD_WINDOW,
            // Loaded from the menu (no recent samples): the loading screen
            // was already there.
            seen_limbo: sample_gap(LAST_SAMPLE.lock().ok().and_then(|g| *g), now),
            settled: false,
        });
    }
}

/// Each aircraft sample during a reload. While the sim still shows its
/// loading position the window starts again from now (never past
/// [`RELOAD_MAX`] after the load). After that, while the aircraft sits frozen
/// at its own position (MSFS waits on "Ready to fly"), the window keeps at
/// least [`RELOAD_SETTLE`] ahead; the first sample with the aircraft moving
/// cuts it to [`RELOAD_SETTLE`] from then.
pub fn note_reload_position(lat: f64, lon: f64, frozen: bool, now: Instant) {
    let gap = LAST_SAMPLE
        .lock()
        .ok()
        .map(|mut g| sample_gap(g.replace(now), now))
        .unwrap_or(false);
    let Ok(mut g) = RELOAD.lock() else { return };
    let Some(r) = g.as_mut() else { return };
    if now >= r.until || r.settled {
        return;
    }
    let cap = r.started + RELOAD_MAX;
    if gap {
        r.seen_limbo = true;
    }
    if crate::flight_log::is_limbo(lat, lon) {
        r.seen_limbo = true;
        r.until = (now + RELOAD_WINDOW).min(cap).max(r.until);
    } else if r.seen_limbo {
        if frozen {
            r.until = (now + RELOAD_SETTLE).min(cap).max(r.until);
        } else {
            r.until = r.until.min(now + RELOAD_SETTLE);
            r.settled = true;
        }
    }
}

/// True for a short while after a reload window ended: the watcher then
/// leaves its replay state quickly instead of waiting out the full
/// hysteresis (the window already covered the settling).
pub fn reload_recently_ended(now: Instant) -> bool {
    RELOAD
        .lock()
        .ok()
        .and_then(|g| *g)
        .is_some_and(|r| now >= r.until && now < r.until + Duration::from_secs(60))
}

/// True while a load is settling (see [`RELOAD_WINDOW`]).
pub fn reloading(now: Instant) -> bool {
    RELOAD.lock().ok().and_then(|g| *g).is_some_and(|r| now < r.until)
}

/// The SimFleet flight being reloaded, while its window lasts.
pub fn reloading_flight(now: Instant) -> Option<i64> {
    RELOAD.lock().ok().and_then(|g| *g).filter(|r| now < r.until).and_then(|r| r.flight_id)
}

/// MSFS 2024 starts a loaded flight from its first state (`FirstFlightState`),
/// not from where it was saved: an airborne save would begin at the gate.
/// Same fix as MSFS_Autosave: for 2024 files (`AppVersion=12…`), the state
/// follows `SimOnGround` and `EngineMasterSwitch` (the last value of each
/// wins); only an existing `FirstFlightState` line is replaced. 2020 files
/// come back unchanged.
pub fn fix_first_flight_state(flt: &[u8]) -> Vec<u8> {
    let text: String = flt.iter().map(|&b| b as char).collect();
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let is_2024 = lines
        .iter()
        .find(|l| l.trim().starts_with("AppVersion="))
        .is_some_and(|l| l.contains("=12"));
    if !is_2024 {
        return flt.to_vec();
    }
    let value = |l: &str, key: &str| -> Option<bool> {
        l.contains(key).then(|| l.split_once('=').map(|(_, v)| v.trim() == "True")).flatten()
    };
    let (mut on_ground, mut engines) = (None, None);
    for l in &lines {
        if let Some(v) = value(l, "SimOnGround=") {
            on_ground = Some(v);
        }
        if let Some(v) = value(l, "EngineMasterSwitch=") {
            engines = Some(v);
        }
    }
    let state = match (on_ground, engines) {
        (Some(false), _) => "FLIGHT_CRUISE",
        (Some(true), Some(true)) => "PREFLIGHT_TAXI",
        (Some(true), Some(false)) => "PREFLIGHT_GATE",
        _ => return flt.to_vec(),
    };
    let mut out = String::with_capacity(text.len());
    let mut done = false;
    for l in lines {
        if !done && l.contains("FirstFlightState=") {
            let body = l.trim_end_matches(['\r', '\n']);
            out.push_str("FirstFlightState=");
            out.push_str(state);
            out.push_str(&l[body.len()..]);
            done = true;
        } else {
            out.push_str(l);
        }
    }
    out.chars().map(|c| c as u32 as u8).collect()
}

/// The folder for .FLT files the pilot opens from elsewhere: they are copied
/// here (with their companion files) so the original is never touched.
fn imported_dir(data_dir: &Path) -> PathBuf {
    saves_root(data_dir).join("opened")
}

/// Prepares `src` for loading and returns the file to hand to the sim. A
/// SimFleet save is fixed in place; any other .FLT is copied first (same
/// name, so PMDG finds its panel state).
pub fn prepare_for_load(data_dir: &Path, src: &Path) -> anyhow::Result<PathBuf> {
    if !src.is_file() {
        anyhow::bail!("not_found");
    }
    let ours = src.starts_with(saves_root(data_dir));
    let target = if ours {
        src.to_path_buf()
    } else {
        let dir = imported_dir(data_dir);
        std::fs::create_dir_all(&dir)?;
        for f in save_files(src) {
            if let Some(name) = f.file_name() {
                std::fs::copy(&f, dir.join(name))?;
            }
        }
        dir.join(src.file_name().ok_or_else(|| anyhow::anyhow!("not_found"))?)
    };
    let bytes = std::fs::read(&target)?;
    // (05/12) Its velocities survive the FirstFlightState fix: a save taken
    // while the flight was not running is refused instead of hanging the sim.
    if let Some(why) = save_problem(&bytes) {
        tracing::warn!(target: "autosave", "refusing to load {} ({why})", target.display());
        anyhow::bail!("bad_save");
    }
    let fixed = fix_first_flight_state(&bytes);
    if fixed != bytes {
        std::fs::write(&target, fixed)?;
    }
    Ok(target)
}

/// Folders the pilot can open from Settings.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutosaveFolders {
    pub saves: String,
    /// The default saves folder (inside the sim's folder).
    pub default_saves: String,
    /// The pilot chose `saves` himself.
    pub custom: bool,
    /// PMDG `PanelState` folders (one per installed PMDG aircraft).
    pub pmdg: Vec<PmdgFolder>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PmdgFolder {
    /// Package name, e.g. "pmdg-aircraft-77w".
    pub name: String,
    pub path: String,
}

pub fn folders(data_dir: &Path) -> AutosaveFolders {
    let saves = saves_root(data_dir);
    let _ = std::fs::create_dir_all(&saves);
    let mut pmdg = Vec::new();
    for root in pmdg_panel_roots() {
        let Ok(pkgs) = std::fs::read_dir(&root) else { continue };
        for pkg in pkgs.flatten() {
            let name = pkg.file_name().to_string_lossy().to_string();
            let dir = pkg.path().join("work").join("PanelState");
            if name.to_ascii_lowercase().starts_with("pmdg-aircraft") && dir.is_dir() {
                pmdg.push(PmdgFolder { name, path: dir.to_string_lossy().to_string() });
            }
        }
    }
    pmdg.sort_by(|a, b| a.name.cmp(&b.name));
    pmdg.dedup_by(|a, b| a.path == b.path);
    AutosaveFolders {
        saves: saves.to_string_lossy().to_string(),
        default_saves: default_saves_root().to_string_lossy().to_string(),
        custom: custom_saves_root().is_some(),
        pmdg,
    }
}

/// Loads the settings and removes the saves of flights that ended, now and
/// every 10 minutes.
pub fn spawn(pool: SqlitePool) {
    tauri::async_runtime::spawn(async move {
        let cfg = load_config(&pool).await;
        if let Ok(mut g) = CONFIG.write() {
            *g = cfg;
        }
        load_dir(&pool).await;
        tracing::info!(
            target: "autosave",
            "autosave {} — every {} min above {} ft AGL, saves in {}",
            if cfg.enabled { "on" } else { "off" },
            cfg.interval_min,
            cfg.min_agl_ft,
            saves_root(Path::new("")).display()
        );
        loop {
            if let Err(e) = prune_closed(&pool).await {
                tracing::warn!(target: "autosave", "pruning saves failed: {e}");
            }
            tokio::time::sleep(Duration::from_secs(600)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLT_2024_AIR: &str = "[Main]
FirstFlightState=PREFLIGHT_GATE
[Version]
AppVersion=12.1.282.0
[SimVars.0]
SimOnGround=False
[Engine.0]
EngineMasterSwitch=True
";

    #[test]
    fn airborne_2024_save_starts_in_cruise() {
        let out = String::from_utf8(fix_first_flight_state(FLT_2024_AIR.as_bytes())).unwrap();
        assert!(out.contains("FirstFlightState=FLIGHT_CRUISE
"));
        assert!(!out.contains("PREFLIGHT_GATE"));
    }

    #[test]
    fn ground_2024_save_follows_the_engines() {
        let taxi = FLT_2024_AIR.replace("SimOnGround=False", "SimOnGround=True");
        let out = String::from_utf8(fix_first_flight_state(taxi.as_bytes())).unwrap();
        assert!(out.contains("FirstFlightState=PREFLIGHT_TAXI"));
        let gate = taxi.replace("EngineMasterSwitch=True", "EngineMasterSwitch=False");
        let out = String::from_utf8(fix_first_flight_state(gate.as_bytes())).unwrap();
        assert!(out.contains("FirstFlightState=PREFLIGHT_GATE"));
    }

    #[test]
    fn saves_of_a_flight_not_running_are_spotted() {
        let cruise = concat!(
            "[Main]\r\nTitle=x\r\n[FreeFlight]\r\nFirstFlightState=FLIGHT_CRUISE\r\n",
            "[SimVars.0]\r\nSimOnGround=False\r\nXVelBodyAxis=2.5\r\nYVelBodyAxis=1.5\r\nZVelBodyAxis=745.2\r\n",
        );
        assert_eq!(save_problem(cruise.as_bytes()), None);
        assert_eq!(save_problem(cruise.replace("FLIGHT_CRUISE", "WAITING").as_bytes()), Some("waiting"));
        // The real failing save: airborne at about 10 ft/s.
        let stopped = cruise.replace("745.2", "10.0058");
        assert_eq!(save_problem(stopped.as_bytes()), Some("stopped_in_air"));
        // Parked on the ground is fine.
        assert_eq!(save_problem(stopped.replace("SimOnGround=False", "SimOnGround=True").as_bytes()), None);
    }

    #[test]
    fn msfs_2020_save_is_left_alone() {
        let f2020 = FLT_2024_AIR.replace("AppVersion=12.1.282.0", "AppVersion=11.0.282174.999");
        assert_eq!(fix_first_flight_state(f2020.as_bytes()), f2020.as_bytes());
    }

    #[test]
    fn reload_window_names_the_flight() {
        let t0 = Instant::now();
        begin_reload(Some(7), t0);
        assert!(reloading(t0));
        assert_eq!(reloading_flight(t0), Some(7));
        assert!(!reloading(t0 + RELOAD_WINDOW + Duration::from_secs(1)));
        assert_eq!(reloading_flight(t0 + RELOAD_WINDOW), None);
        // A slow load: still at the loading position after 80 s and 160 s.
        begin_reload(Some(7), t0);
        note_reload_position(0.0, 90.0, false, t0 + Duration::from_secs(80));
        note_reload_position(0.0, 90.0, false, t0 + Duration::from_secs(160));
        assert!(reloading(t0 + Duration::from_secs(240)));
        // Back at its own position but frozen ("Ready to fly"): still on.
        note_reload_position(53.4, -6.2, true, t0 + Duration::from_secs(200));
        assert!(reloading(t0 + Duration::from_secs(215)));
        // Moving: the window ends RELOAD_SETTLE later, and stays ended.
        note_reload_position(53.4, -6.2, false, t0 + Duration::from_secs(210));
        assert!(reloading(t0 + Duration::from_secs(229)));
        assert!(!reloading(t0 + Duration::from_secs(231)));
        assert!(reload_recently_ended(t0 + Duration::from_secs(231)));
        assert!(!reload_recently_ended(t0 + Duration::from_secs(300)));
        // A fast load in flight (samples kept coming, no loading position)
        // keeps its window.
        note_reload_position(53.4, -6.2, false, t0 + Duration::from_secs(400));
        begin_reload(Some(7), t0 + Duration::from_secs(401));
        note_reload_position(53.4, -6.2, false, t0 + Duration::from_secs(402));
        assert!(reloading(t0 + Duration::from_secs(460)));
        // Loaded from the menu (no samples before): the first real, moving
        // sample settles it.
        *LAST_SAMPLE.lock().unwrap() = None;
        begin_reload(Some(7), t0);
        note_reload_position(53.4, -6.2, false, t0 + Duration::from_secs(30));
        assert!(reloading(t0 + Duration::from_secs(49)));
        assert!(!reloading(t0 + Duration::from_secs(51)));
        // Never past RELOAD_MAX.
        begin_reload(Some(7), t0);
        let mut at = t0;
        while at < t0 + RELOAD_MAX + Duration::from_secs(120) {
            note_reload_position(0.0, 90.0, false, at);
            at += Duration::from_secs(60);
        }
        assert!(!reloading(t0 + RELOAD_MAX + Duration::from_secs(1)));
    }

    #[test]
    fn opened_flt_is_copied_not_touched() {
        let base = std::env::temp_dir().join(format!("sf-autosave-{}", std::process::id()));
        let data = base.join("data");
        let outside = base.join("mine");
        std::fs::create_dir_all(&outside).unwrap();
        let src = outside.join("Trip.FLT");
        std::fs::write(&src, FLT_2024_AIR).unwrap();
        std::fs::write(outside.join("Trip.SPB"), b"x").unwrap();
        let target = prepare_for_load(&data, &src).unwrap();
        assert_eq!(std::fs::read_to_string(&src).unwrap(), FLT_2024_AIR);
        assert!(target.starts_with(saves_root(&data)));
        assert!(target.with_extension("SPB").is_file());
        assert!(std::fs::read_to_string(&target).unwrap().contains("FLIGHT_CRUISE"));
        let _ = std::fs::remove_dir_all(&base);
    }

    fn cfg() -> AutosaveConfig {
        AutosaveConfig { enabled: true, interval_min: 10, min_agl_ft: 1000 }
    }

    fn airborne(id: i64) -> Sample {
        Sample { flight_id: Some(id), on_ground: false, agl_ft: 5000.0, paused: false, replay: false }
    }

    #[test]
    fn ticker_saves_at_once_then_per_interval() {
        let mut t = Ticker::default();
        let t0 = Instant::now();
        assert!(t.due(&airborne(1), &cfg(), t0));
        t.sent(t0);
        assert!(!t.due(&airborne(1), &cfg(), t0 + Duration::from_secs(9 * 60)));
        assert!(t.due(&airborne(1), &cfg(), t0 + Duration::from_secs(10 * 60)));
    }

    #[test]
    fn ticker_skips_ground_low_paused_replay_and_disabled() {
        let mut t = Ticker::default();
        let now = Instant::now();
        let mut s = airborne(1);
        s.on_ground = true;
        assert!(!t.due(&s, &cfg(), now));
        let mut s = airborne(1);
        s.agl_ft = 900.0;
        assert!(!t.due(&s, &cfg(), now));
        let mut s = airborne(1);
        s.paused = true;
        assert!(!t.due(&s, &cfg(), now));
        let mut s = airborne(1);
        s.replay = true;
        assert!(!t.due(&s, &cfg(), now));
        assert!(!t.due(&Sample { flight_id: None, ..airborne(1) }, &cfg(), now));
        let off = AutosaveConfig { enabled: false, ..cfg() };
        assert!(!t.due(&airborne(1), &off, now));
    }

    #[test]
    fn ticker_restarts_on_a_new_flight() {
        let mut t = Ticker::default();
        let t0 = Instant::now();
        assert!(t.due(&airborne(1), &cfg(), t0));
        t.sent(t0);
        assert!(t.due(&airborne(2), &cfg(), t0 + Duration::from_secs(5)));
    }

    #[test]
    fn free_flight_fix_touches_only_main() {
        let src = b"[Version]\r\nMissionType=Career\r\n[Main]\r\nTitle=x\r\nMissionType=Career\r\nMissionLocation=KJFK\r\nOriginalFlight=Missions\\a.FLT\r\nFlightType=MISSION\r\n[Other]\r\nFlightType=X\r\nName=\xe9\r\n";
        let out = String::from_utf8_lossy(&mark_free_flight(src)).to_string();
        assert!(out.contains("[Version]\r\nMissionType=Career\r\n"));
        assert!(out.contains("[Main]\r\nTitle=x\r\nMissionType=FreeFlight\r\nMissionLocation=Custom departure\r\nOriginalFlight=\r\nFlightType=NORMAL\r\n"));
        assert!(out.contains("[Other]\r\nFlightType=X\r\n"));
        // Non-UTF-8 bytes survive untouched.
        assert_eq!(*mark_free_flight(src).last().unwrap(), b'\n');
        assert!(mark_free_flight(src).windows(2).any(|w| w == b"=\xe9"));
    }

    #[test]
    fn config_is_clamped() {
        let c = AutosaveConfig { enabled: true, interval_min: 0, min_agl_ft: 99_999 }.clamped();
        assert_eq!(c.interval_min, MIN_INTERVAL_MIN);
        assert_eq!(c.min_agl_ft, MAX_MIN_AGL_FT);
    }

    #[tokio::test]
    async fn rotation_keeps_the_newest_and_prune_drops_ended_flights() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE flight_log (id INTEGER PRIMARY KEY, ended_at TEXT)").execute(&pool).await.unwrap();
        sqlx::raw_sql(include_str!("../migrations/091_flight_saves.sql")).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO flight_log (id, ended_at) VALUES (1, NULL), (2, '2026-12-04')").execute(&pool).await.unwrap();
        let dir = std::env::temp_dir().join(format!("sf-autosave-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (fid, n) in [(1i64, 5), (2, 2)] {
            for i in 0..n {
                let p = dir.join(format!("SimFleet_{fid}_{i}.FLT"));
                std::fs::write(&p, b"x").unwrap();
                std::fs::write(p.with_extension("SPB"), b"x").unwrap();
                sqlx::query("INSERT INTO flight_saves (flight_id, path, created_at, trigger) VALUES (?1, ?2, ?3, 'auto')")
                    .bind(fid)
                    .bind(p.to_string_lossy().to_string())
                    .bind(format!("2026-12-04T10:0{i}:00Z"))
                    .execute(&pool)
                    .await
                    .unwrap();
            }
        }
        assert_eq!(rotate(&pool, 1).await.unwrap(), 2);
        let kept: Vec<String> = list(&pool, 1).await.unwrap().into_iter().map(|s| s.path).collect();
        assert_eq!(kept.len(), KEEP);
        assert!(kept[0].ends_with("SimFleet_1_4.FLT"));
        assert!(!dir.join("SimFleet_1_0.FLT").exists() && !dir.join("SimFleet_1_0.SPB").exists());
        assert!(dir.join("SimFleet_1_4.SPB").exists());
        assert_eq!(prune_closed(&pool).await.unwrap(), 2);
        assert!(list(&pool, 2).await.unwrap().is_empty());
        assert!(!dir.join("SimFleet_2_1.FLT").exists());
        assert_eq!(list(&pool, 1).await.unwrap().len(), KEEP);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
