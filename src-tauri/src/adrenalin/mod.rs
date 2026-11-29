//! (16/11) AMD Adrenalin fix for MSFS, inside SimFleet. It does the
//! same as `Arreglar-Adrenalin-MSFS.ps1` (version 4) in automatic mode, without
//! running the script or its scheduled task:
//!
//!   · Microphone of the recordings (`HKCU\Software\AMD\DVR`): the one Windows
//!     has, record microphone, no separate track and the shortcut moved off
//!     Ctrl+Shift+M (Discord's mute).
//!   · Steam's MSFS bound to its real executable in the library
//!     (`gmdb.blb`) and in the statistics (`RGStats.db`).
//!   · Saved graphics settings (`Documentos\Arreglo-Adrenalin\perfil-<id>`,
//!     the same folder as the script): if Adrenalin loses them, they are restored.
//!   · (28/11) The GPU's Performance › Tuning (frequency, voltage, power,
//!     VRAM, fan curve and Zero RPM, `gpu_tuning.rs`): saved with the rest and
//!     put back through AMD's API, live, without closing Adrenalin.
//!
//! While the AMD driver is being installed nothing is touched (that check is
//! skipped), and a driver update is not an error: what still matches is
//! adopted, and the GPU values are checked against the new driver's limits.
//!
//! It first checks without touching anything; only if there is something to change does it close
//! Adrenalin, make a backup, fix, reopen it and
//! verify that it did not undo anything (a second pass if needed). It runs when
//! SimFleet opens (2 min later) and every hour; never with MSFS open. Each
//! check is recorded in `adrenalin_runs`. It does not notify when it fixes; it notifies once
//! when it has gone 7 days without having to fix anything (it can be turned off now).
//!
//! Test environment: with `SIMFLEET_ADRENALIN_ROOT` it works on copies in
//! that folder (without closing Adrenalin or touching the registry); without it, it only
//! checks the real files. `SIMFLEET_ADRENALIN_REAL` allows fixing for real.
#![cfg(windows)]

pub mod adlx;
pub mod gpu_tuning;
pub mod json_text;
pub mod library;
pub mod mic;
pub mod profile;
pub mod report;
pub mod stats;
pub mod system;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use sqlx::SqlitePool;
use tauri::{AppHandle, Emitter};

use report::{Kind, Line, Report};

/// Supported Steam simulators: (name, Steam ID, executable).
pub const KNOWN_SIMS: [(&str, i64, &str); 2] = [
    ("Microsoft Flight Simulator 2024", 2537590, "FlightSimulator2024.exe"),
    ("Microsoft Flight Simulator (2020)", 1250410, "FlightSimulator.exe"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sim {
    pub name: &'static str,
    pub steam_id: i64,
    pub exe_path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// The real files and registry.
    Real,
    /// Tests on copies: it does not close Adrenalin or touch the registry.
    Sandbox,
    /// Tests without copies: only checks, never changes anything.
    ReadOnly,
}

pub struct Paths {
    /// `%LOCALAPPDATA%\AMD\CN`: library, configuration and statistics.
    pub cn: PathBuf,
    /// `%LOCALAPPDATA%\ATI\ACE\APL\User.blb`: what the driver applies.
    pub user_blb: PathBuf,
    /// `Documentos\Arreglo-Adrenalin`: saved settings and backups.
    pub fix_dir: PathBuf,
    pub radeon_exe: PathBuf,
    pub mode: Mode,
}

impl Paths {
    pub fn resolve() -> Option<Paths> {
        let program_files = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_else(|| r"C:\Program Files".into());
        let radeon_exe = program_files.join(r"AMD\CNext\CNext\RadeonSoftware.exe");
        if let Some(root) = crate::test_env::adrenalin_root() {
            return Some(Paths {
                cn: root.clone(),
                user_blb: root.join("User.blb"),
                fix_dir: root.join("Arreglo-Adrenalin"),
                radeon_exe,
                mode: Mode::Sandbox,
            });
        }
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        let mode = if crate::test_env::is_active() && !crate::test_env::adrenalin_real() { Mode::ReadOnly } else { Mode::Real };
        Some(Paths {
            cn: local.join(r"AMD\CN"),
            user_blb: local.join(r"ATI\ACE\APL\User.blb"),
            fix_dir: system::documents()?.join("Arreglo-Adrenalin"),
            radeon_exe,
            mode,
        })
    }

    pub fn installed(&self) -> bool {
        self.mode == Mode::Sandbox || self.radeon_exe.is_file()
    }
}

/// What is checked on each pass.
struct Ctx {
    mic: Option<String>,
    sims: Vec<Sim>,
    drivers: Result<Vec<String>, String>,
}

fn prepare(paths: &Paths, rep: &mut Report) -> Ctx {
    let mic = if paths.mode == Mode::Sandbox {
        None
    } else {
        match system::capture_devices() {
            Ok(list) if list.is_empty() => {
                rep.warn("adr.mic.none", &[]);
                None
            }
            Ok(list) => mic::choose(&list, mic::read().device.as_deref()),
            Err(e) => {
                rep.warn("adr.mic.error", &[("e", &format!("{e:#}"))]);
                None
            }
        }
    };
    let sims = system::find_sims();
    if sims.is_empty() {
        rep.info("adr.sims.none", &[]);
    }
    Ctx { mic, sims, drivers: system::amd_drivers() }
}

/// Invoke-Arreglo: checks (and with `apply`, fixes) everything.
fn pass(paths: &Paths, ctx: &Ctx, apply: bool) -> Report {
    let mut rep = Report::default();
    if let Some(m) = &ctx.mic {
        rep.step("adr.step.mic", &[]);
        mic::review(m, apply && paths.mode == Mode::Real, &mut rep);
    }
    for sim in &ctx.sims {
        rep.step("adr.step.detect", &[("sim", sim.name)]);
        library::review(&paths.cn.join("gmdb.blb"), sim, apply, &mut rep);
        stats::review(&paths.cn.join("RGStats.db"), sim, apply, &mut rep);
        rep.step("adr.step.graphics", &[("sim", sim.name)]);
        profile::review(paths, sim, &ctx.drivers, apply, &mut rep);
    }
    rep
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Everything was fine.
    Clean,
    /// Something was fixed and it holds.
    Changed,
    Failed,
    /// Tests without copies: there was something to change, but it is not touched.
    Pending,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Clean => "sin_cambios",
            Outcome::Changed => "cambios",
            Outcome::Failed => "fallo",
            Outcome::Pending => "pendiente",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Start,
    Hourly,
    Manual,
    /// (29/11) Right after the sim (and GSX) closed.
    SimClosed,
    /// (29/11) Before SimFleet's startup sequence opens the sim.
    BeforeLaunch,
}

impl Trigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Trigger::Start => "inicio",
            Trigger::Hourly => "hora",
            Trigger::Manual => "manual",
            Trigger::SimClosed => "cierre_sim",
            Trigger::BeforeLaunch => "lanzamiento",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    MsfsOpen,
    NotInstalled,
    OldTask,
    Busy,
    NoFolders,
    /// The AMD driver is being installed or removed.
    DriverSetup,
}

impl Skip {
    fn key(self) -> &'static str {
        match self {
            Skip::MsfsOpen => "adr.skip.msfs",
            Skip::NotInstalled => "adr.skip.notInstalled",
            Skip::OldTask => "adr.skip.oldTask",
            Skip::Busy => "adr.skip.busy",
            Skip::NoFolders => "adr.skip.noFolders",
            Skip::DriverSetup => "adr.skip.driverSetup",
        }
    }
}

pub struct Run {
    pub trigger: Trigger,
    pub started_at: String,
    pub finished_at: String,
    pub outcome: Outcome,
    pub changed: bool,
    pub lines: Vec<Line>,
}

fn now_iso() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Invoke-CorreccionCompleta: with Adrenalin closed it fixes, reopens it and,
/// when it finishes loading, verifies that it did not undo anything. If it undid something
/// (it does so when re-applying a profile whose library options changed),
/// it repeats once: on that second pass the library is already right.
fn correct(paths: &Paths, ctx: &Ctx, rep: &mut Report) -> Outcome {
    let real = paths.mode == Mode::Real;
    rep.step("adr.step.correct", &[]);
    if real && !stop(paths, rep) {
        return if rep.failed { Outcome::Failed } else { Outcome::Pending };
    }
    match system::backup(paths) {
        Ok(dir) => rep.info("adr.backup", &[("dir", &dir.display().to_string())]),
        Err(e) => {
            rep.fail("adr.backupFailed", &[("e", &format!("{e:#}"))]);
            if real {
                system::start_adrenalin(&paths.radeon_exe);
            }
            return Outcome::Failed;
        }
    }
    for round in 1..=2 {
        if round > 1 {
            rep.step("adr.step.secondPass", &[]);
            if real && !stop(paths, rep) {
                return Outcome::Failed;
            }
        }
        rep.absorb(pass(paths, ctx, true));
        if real {
            rep.step("adr.step.restart", &[]);
            let launched = SystemTime::now();
            let t = Instant::now();
            if !system::start_adrenalin(&paths.radeon_exe) {
                rep.warn("adr.startFailed", &[]);
                return Outcome::Failed;
            }
            rep.ok("adr.started", &[("s", &t.elapsed().as_secs().to_string())]);
            let waited = system::wait_loaded(paths, launched);
            rep.ok("adr.loaded", &[("s", &waited.as_secs().to_string())]);
        }
        rep.step("adr.step.verify", &[]);
        let check = pass(paths, ctx, false);
        let still = check.pending;
        rep.absorb(check);
        if !still {
            rep.ok(if real { "adr.verified" } else { "adr.verifiedCopies" }, &[]);
            return if rep.failed { Outcome::Failed } else { Outcome::Changed };
        }
        if !real {
            break;
        }
    }
    rep.fail("adr.keepsChanging", &[]);
    Outcome::Failed
}

/// The outcome of the check, with the GPU tuning's result added.
fn merge(files: Outcome, gpu: gpu_tuning::Outcome) -> Outcome {
    use gpu_tuning::Outcome as G;
    match (files, gpu) {
        (Outcome::Failed, _) => Outcome::Failed,
        (Outcome::Clean, G::Restored | G::Partial) => Outcome::Changed,
        (Outcome::Clean, G::Would) => Outcome::Pending,
        (o, _) => o,
    }
}

/// Closes Adrenalin. Without the permission it closes nothing (stays pending); if it
/// cannot close everything, it reopens what it closed.
fn stop(paths: &Paths, rep: &mut Report) -> bool {
    match system::stop_adrenalin() {
        system::Stop::Closed => true,
        system::Stop::NoPermission => {
            rep.warn("adr.needPermission", &[]);
            false
        }
        system::Stop::Failed => {
            rep.fail("adr.stopFailed", &[]);
            system::start_adrenalin(&paths.radeon_exe);
            false
        }
    }
}

/// A full check (blocking: it can take a couple of minutes if it
/// fixes). `Err` = it was not checked.
pub fn run_blocking(paths: &Paths, trigger: Trigger) -> Result<Run, Skip> {
    if paths.mode != Mode::Sandbox && system::any_running(&system::SIM_FAMILY_PROCS) {
        // (29/11) Asked by hand with the sim open: check without touching
        // anything and say what will be fixed when it closes.
        // (29/11) The hourly check too: if Adrenalin took GSX for the sim
        // during the session, the pilot is told (once) instead of nothing.
        if paths.installed() && matches!(trigger, Trigger::Manual | Trigger::Start | Trigger::Hourly) {
            return Ok(review_only(paths, trigger));
        }
        return Err(Skip::MsfsOpen);
    }
    if !paths.installed() {
        return Err(Skip::NotInstalled);
    }
    if paths.mode != Mode::Sandbox && system::driver_busy().is_some() {
        return Err(Skip::DriverSetup);
    }
    let started_at = now_iso();
    let mut rep = Report::default();
    rep.step("adr.step.review", &[]);
    let body = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let ctx = prepare(paths, &mut rep);
        let review = pass(paths, &ctx, false);
        let (pending, failed) = (review.pending, review.failed);
        rep.absorb(review);
        let files = if !pending {
            if failed {
                Outcome::Failed
            } else {
                Outcome::Clean
            }
        } else if paths.mode == Mode::ReadOnly {
            rep.info("adr.readOnly", &[]);
            Outcome::Pending
        } else {
            correct(paths, &ctx, &mut rep)
        };
        // The GPU tuning last: Adrenalin re-applies its own when it starts,
        // so it waits until its service has settled (after a restart too).
        let real = paths.mode == Mode::Real;
        if real {
            system::wait_service_settled(Duration::from_secs(60));
        }
        let gpu = gpu_tuning::review(paths, &ctx.drivers, real, &mut rep);
        merge(files, gpu)
    }));
    let outcome = body.unwrap_or_else(|_| {
        rep.fail("adr.error", &[("e", "panic")]);
        Outcome::Failed
    });
    Ok(Run { trigger, started_at, finished_at: now_iso(), outcome, changed: rep.changed, lines: rep.lines })
}

/// The check without any change (the sim is open): what is wrong is listed
/// and left for when the sim closes.
fn review_only(paths: &Paths, trigger: Trigger) -> Run {
    let started_at = now_iso();
    let mut rep = Report::default();
    rep.step("adr.step.review", &[]);
    rep.info("adr.simOpenReadOnly", &[]);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let ctx = prepare(paths, &mut rep);
        let review = pass(paths, &ctx, false);
        let (pending, failed) = (review.pending, review.failed);
        rep.absorb(review);
        if pending {
            rep.warn("adr.simOpenWillFix", &[]);
            Outcome::Pending
        } else if failed {
            Outcome::Failed
        } else {
            Outcome::Clean
        }
    }))
    .unwrap_or_else(|_| {
        rep.fail("adr.error", &[("e", "panic")]);
        Outcome::Failed
    });
    Run { trigger, started_at, finished_at: now_iso(), outcome, changed: false, lines: rep.lines }
}

// ---------------------------------------------------------------- Ajustes y registro

const SETTING: &str = "adrenalin_fix";
const IDLE_NOTICE: &str = "adrenalin_idle_notice";
const PERMISSION_NOTICE: &str = "adrenalin_permission_notice";
/// Days without having to fix anything before notifying that it can now be turned off.
pub const IDLE_DAYS: i64 = 7;
const KEEP_RUNS: i64 = 2000;

/// On unless the user turns it off.
pub async fn enabled(pool: &SqlitePool) -> bool {
    crate::settings_kv::get(pool, SETTING).await.is_none_or(|v| v != "0")
}

pub async fn set_enabled(pool: &SqlitePool, on: bool) -> anyhow::Result<()> {
    crate::settings_kv::set(pool, SETTING, if on { "1" } else { "0" }).await
}

async fn save_run(pool: &SqlitePool, run: &Run) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO adrenalin_runs (started_at, finished_at, trigger, outcome, changed, lines) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )
    .bind(&run.started_at)
    .bind(&run.finished_at)
    .bind(run.trigger.as_str())
    .bind(run.outcome.as_str())
    .bind(run.changed as i64)
    .bind(serde_json::to_string(&run.lines)?)
    .execute(pool)
    .await?;
    sqlx::query("DELETE FROM adrenalin_runs WHERE id <= (SELECT MAX(id) FROM adrenalin_runs) - ?1")
        .bind(KEEP_RUNS)
        .execute(pool)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineView {
    pub k: Kind,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunView {
    pub id: i64,
    pub started_at: String,
    pub finished_at: String,
    pub trigger: String,
    pub outcome: String,
    pub changed: bool,
    pub lines: Vec<LineView>,
}

pub fn view_lines(lines: &[Line]) -> Vec<LineView> {
    lines.iter().map(|l| LineView { k: l.k, text: l.text() }).collect()
}

pub async fn runs(pool: &SqlitePool, limit: i64) -> anyhow::Result<Vec<RunView>> {
    let rows: Vec<(i64, String, String, String, String, i64, String)> = sqlx::query_as(
        "SELECT id, started_at, finished_at, trigger, outcome, changed, lines FROM adrenalin_runs ORDER BY id DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, started_at, finished_at, trigger, outcome, changed, lines)| RunView {
            id,
            started_at,
            finished_at,
            trigger,
            outcome,
            changed: changed != 0,
            lines: view_lines(&serde_json::from_str::<Vec<Line>>(&lines).unwrap_or_default()),
        })
        .collect())
}

/// Consecutive days without having to fix anything (since the last change or, if
/// nothing ever changed, since the first check). `None` if the last
/// check was not clean or there is none yet.
async fn quiet_since(pool: &SqlitePool) -> Option<(String, i64)> {
    let last: Option<String> = sqlx::query_scalar("SELECT outcome FROM adrenalin_runs ORDER BY id DESC LIMIT 1")
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();
    if last.as_deref() != Some(Outcome::Clean.as_str()) {
        return None;
    }
    let since: Option<String> = sqlx::query_scalar(
        "SELECT COALESCE((SELECT MAX(started_at) FROM adrenalin_runs WHERE changed = 1), (SELECT MIN(started_at) FROM adrenalin_runs))",
    )
    .fetch_one(pool)
    .await
    .ok()
    .flatten();
    let since = since?;
    let t = chrono::DateTime::parse_from_rfc3339(&since).ok()?;
    let days = (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_days();
    Some((since, days))
}

/// One-time notice when it has gone 7 days without having to fix anything. It can
/// notify again if it later fixes something and another 7 days pass.
async fn maybe_idle_notice(app: &AppHandle, pool: &SqlitePool) {
    let Some((since, days)) = quiet_since(pool).await else { return };
    if days < IDLE_DAYS {
        return;
    }
    if crate::settings_kv::get(pool, IDLE_NOTICE).await.is_some_and(|at| at >= since) {
        return;
    }
    crate::desktop_notice::show(
        app,
        crate::tr!("adr.idle.title", n = days),
        Some(crate::tr!("adr.idle.body")),
        Some("info".into()),
        false,
    );
    let _ = crate::settings_kv::set(pool, IDLE_NOTICE, &now_iso()).await;
}

/// One-time notice (never repeats) when there is something to fix and the
/// permission to close Adrenalin is missing (e.g. on a PC where nobody has granted it).
async fn permission_notice_once(app: &AppHandle, pool: &SqlitePool) {
    if crate::settings_kv::get(pool, PERMISSION_NOTICE).await.is_some() {
        return;
    }
    crate::desktop_notice::show(
        app,
        crate::tr!("adr.permissionNotice.title"),
        Some(crate::tr!("adr.permissionNotice.body")),
        Some("info".into()),
        false,
    );
    let _ = crate::settings_kv::set(pool, PERMISSION_NOTICE, &now_iso()).await;
}

// ---------------------------------------------------------------- Status

static RUNNING: AtomicBool = AtomicBool::new(false);
/// (29/11) The "fixed when the sim closes" notice was shown this sim session.
static SIM_OPEN_NOTICE: AtomicBool = AtomicBool::new(false);
static LAST_SKIP: Mutex<Option<(String, Skip)>> = Mutex::new(None);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedProfile {
    pub sim: String,
    pub date: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub installed: bool,
    pub enabled: bool,
    pub running: bool,
    pub mode: Mode,
    pub old_task: bool,
    /// The SimFleet task that closes Adrenalin exists (permission to fix).
    pub can_fix: bool,
    /// Last time it was not checked and why.
    pub skipped_at: Option<String>,
    pub skipped: Option<String>,
    /// Consecutive days without having to fix anything (if the last one was clean).
    pub quiet_days: Option<i64>,
    pub idle_days: i64,
    pub fix_dir: Option<String>,
    pub profiles: Vec<SavedProfile>,
    /// (28/11) The saved GPU tuning, if any.
    pub gpu: Option<gpu_tuning::SavedInfo>,
}

pub async fn status(pool: &SqlitePool) -> Status {
    let paths = Paths::resolve();
    let (installed, old_task, can_fix, profiles, gpu) = {
        let paths_info = paths.as_ref().map(|p| (p.installed(), p.fix_dir.clone()));
        tokio::task::spawn_blocking(move || {
            let installed = paths_info.as_ref().is_some_and(|(i, _)| *i);
            let gpu = paths_info.as_ref().and_then(|(_, dir)| gpu_tuning::saved_info(dir));
            let profiles = paths_info
                .map(|(_, dir)| {
                    KNOWN_SIMS
                        .iter()
                        .filter_map(|(name, id, _)| match profile::load(&dir.join(format!("perfil-{id}"))) {
                            profile::Load::Ok(s) => Some(SavedProfile { sim: name.to_string(), date: s.date }),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            (installed, installed && system::old_task_exists(), installed && system::close_task_exists(), profiles, gpu)
        })
        .await
        .unwrap_or((false, false, false, Vec::new(), None))
    };
    let skip = LAST_SKIP.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Status {
        installed,
        enabled: enabled(pool).await,
        running: RUNNING.load(Ordering::Relaxed),
        mode: paths.as_ref().map_or(Mode::Real, |p| p.mode),
        old_task,
        can_fix,
        skipped_at: skip.as_ref().map(|(at, _)| at.clone()),
        skipped: skip.map(|(_, s)| crate::i18n::tr(s.key())),
        quiet_days: quiet_since(pool).await.map(|(_, d)| d),
        idle_days: IDLE_DAYS,
        fix_dir: paths.map(|p| p.fix_dir.display().to_string()),
        profiles,
        gpu,
    }
}

/// Checks now (and fixes if needed) and records it in the log.
/// `Err` = it was not checked (and why).
pub async fn run_and_log(app: &AppHandle, pool: &SqlitePool, trigger: Trigger) -> Result<RunView, String> {
    let skip = |s: Skip| {
        *LAST_SKIP.lock().unwrap_or_else(|e| e.into_inner()) = Some((now_iso(), s));
        crate::i18n::tr(s.key())
    };
    let Some(paths) = Paths::resolve() else { return Err(skip(Skip::NoFolders)) };
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err(crate::i18n::tr(Skip::Busy.key()));
    }
    let _ = app.emit("adrenalin://changed", 0);
    let result = tokio::task::spawn_blocking(move || run_blocking(&paths, trigger)).await;
    RUNNING.store(false, Ordering::SeqCst);
    let _ = app.emit("adrenalin://changed", 0);
    let run = match result {
        Ok(Ok(run)) => run,
        Ok(Err(s)) => return Err(skip(s)),
        Err(e) => return Err(e.to_string()),
    };
    *LAST_SKIP.lock().unwrap_or_else(|e| e.into_inner()) = None;
    tracing::info!(
        target: "adrenalin",
        "review ({}): {}{}",
        trigger.as_str(),
        run.outcome.as_str(),
        if run.changed { ", with changes" } else { "" }
    );
    if let Err(e) = save_run(pool, &run).await {
        tracing::warn!(target: "adrenalin", "could not save the review: {e:#}");
    }
    if run.outcome == Outcome::Clean {
        maybe_idle_notice(app, pool).await;
    }
    if run.lines.iter().any(|l| l.key == "adr.needPermission") {
        permission_notice_once(app, pool).await;
    }
    // (29/11) With the sim open something is wrong (usually Adrenalin took
    // GSX's Couatl for MSFS): said once per sim session.
    if run.outcome == Outcome::Pending
        && run.lines.iter().any(|l| l.key == "adr.simOpenWillFix")
        && !SIM_OPEN_NOTICE.swap(true, Ordering::SeqCst)
    {
        crate::desktop_notice::show(
            app,
            crate::tr!("adr.simOpenNotice.title"),
            Some(crate::tr!("adr.simOpenNotice.body")),
            Some("info".into()),
            false,
        );
    }
    // (28/11) The GPU crash guard acted: the pilot hears it right away.
    if let Some(l) = run.lines.iter().find(|l| GUARD_NOTICES.contains(&l.key.as_str())) {
        crate::desktop_notice::show(app, crate::tr!("adr.gpu.notice.title"), Some(l.text()), Some("info".into()), false);
    }
    let _ = app.emit("adrenalin://changed", 0);
    Ok(runs(pool, 1).await.ok().and_then(|mut r| r.pop()).unwrap_or(RunView {
        id: 0,
        started_at: run.started_at,
        finished_at: run.finished_at,
        trigger: trigger.as_str().into(),
        outcome: run.outcome.as_str().into(),
        changed: run.changed,
        lines: view_lines(&run.lines),
    }))
}

/// Report lines of the GPU crash guard that also become a desktop notice.
const GUARD_NOTICES: [&str; 3] = ["adr.gpu.stepBack", "adr.gpu.pausedPreset", "adr.gpu.pausedOwn"];

/// (28/11) Card models whose recommended tuning the pilot declined on this
/// PC (comma separated; per PC, not synced).
const GPU_OFFER_DECLINED: &str = "adrenalin_gpu_offer_declined";

/// The recommended GPU tuning to offer once on this PC, if any. Only while
/// the Adrenalin check is on: it is what keeps the tuning afterwards.
pub async fn gpu_offer(pool: &SqlitePool) -> Option<gpu_tuning::Offer> {
    if !enabled(pool).await || RUNNING.load(Ordering::SeqCst) {
        return None;
    }
    let declined = crate::settings_kv::get(pool, GPU_OFFER_DECLINED).await.unwrap_or_default();
    let paths = Paths::resolve()?;
    let offer = tokio::task::spawn_blocking(move || gpu_tuning::offer(&paths)).await.ok()??;
    (!declined.split(',').any(|m| m == offer.model)).then_some(offer)
}

/// «Don't ask again» for this card model on this PC.
pub async fn gpu_offer_decline(pool: &SqlitePool, model: &str) -> anyhow::Result<()> {
    let mut list: Vec<String> = crate::settings_kv::get(pool, GPU_OFFER_DECLINED)
        .await
        .unwrap_or_default()
        .split(',')
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .collect();
    if !list.iter().any(|m| m == model) {
        list.push(model.replace(',', " "));
    }
    crate::settings_kv::set(pool, GPU_OFFER_DECLINED, &list.join(",")).await
}

/// Applies the recommended tuning for `model` and saves it.
pub fn apply_gpu_preset_blocking(model: &str) -> (bool, Vec<Line>) {
    let mut rep = Report::default();
    let Some(paths) = Paths::resolve() else {
        rep.fail("adr.skip.noFolders", &[]);
        return (false, rep.lines);
    };
    let drivers = system::amd_drivers();
    let ok = gpu_tuning::apply_preset(&paths, model, &drivers, &mut rep);
    (ok, rep.lines)
}

/// Saves the MSFS graphics settings that Adrenalin currently has and (28/11)
/// the GPU's Performance › Tuning.
pub fn save_profiles_blocking() -> (bool, Vec<Line>) {
    let mut rep = Report::default();
    let Some(paths) = Paths::resolve() else {
        rep.fail("adr.skip.noFolders", &[]);
        return (false, rep.lines);
    };
    if paths.mode == Mode::ReadOnly {
        rep.fail("adr.save.readOnly", &[]);
        return (false, rep.lines);
    }
    let drivers = system::amd_drivers();
    let mut ok = true;
    let sims = system::find_sims();
    if sims.is_empty() {
        // The GPU tuning is saved anyway.
        rep.info("adr.save.noSims", &[]);
    }
    for sim in &sims {
        ok &= profile::save(&paths, sim, &drivers, &mut rep);
    }
    ok &= gpu_tuning::save(&paths, &drivers, &mut rep);
    if ok {
        rep.info("adr.save.after", &[]);
    }
    (ok, rep.lines)
}

/// When SimFleet opens (2 min later) and every hour, if enabled. While
/// the script's scheduled task remains, it does not check on its own (they would do the same
/// at once).
pub fn spawn(app: AppHandle, pool: SqlitePool) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(120)).await;
        let mut last: Option<SystemTime> = None;
        let mut sim_was_open = false;
        loop {
            // (29/11) The sim (and GSX) just closed: check now instead of
            // waiting up to an hour, so the next start finds Adrenalin right.
            let sim_open = tokio::task::spawn_blocking(|| system::any_running(&system::SIM_FAMILY_PROCS))
                .await
                .unwrap_or(false);
            let sim_closed = sim_was_open && !sim_open;
            sim_was_open = sim_open;
            if sim_closed {
                SIM_OPEN_NOTICE.store(false, Ordering::SeqCst);
            }
            if sim_closed && last.is_some() && enabled(&pool).await {
                // A moment for the sim's helpers to finish closing.
                tokio::time::sleep(Duration::from_secs(20)).await;
                if let Err(why) = run_and_log(&app, &pool, Trigger::SimClosed).await {
                    tracing::info!(target: "adrenalin", "not reviewed after the sim closed: {why}");
                }
                last = Some(SystemTime::now());
                tokio::time::sleep(Duration::from_secs(60)).await;
                continue;
            }
            let due = last.is_none_or(|t| t.elapsed().unwrap_or_default() >= Duration::from_secs(3600));
            if due && enabled(&pool).await {
                // With test copies they do not clash: it only counts on the real files.
                let old_task = tokio::task::spawn_blocking(|| {
                    Paths::resolve().is_some_and(|p| p.mode != Mode::Sandbox && p.installed()) && system::old_task_exists()
                })
                    .await
                    .unwrap_or(false);
                if old_task {
                    *LAST_SKIP.lock().unwrap_or_else(|e| e.into_inner()) = Some((now_iso(), Skip::OldTask));
                } else {
                    let trigger = if last.is_none() { Trigger::Start } else { Trigger::Hourly };
                    if let Err(why) = run_and_log(&app, &pool, trigger).await {
                        tracing::info!(target: "adrenalin", "not reviewed: {why}");
                    }
                }
                last = Some(SystemTime::now());
            }
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adrenalin::library::tests::{gmdb, sim};

    /// The full check on copies: fixes, verifies and the second time
    /// there is nothing left to do.
    #[test]
    fn sandbox_run_fixes_and_then_is_clean() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            cn: dir.path().to_path_buf(),
            user_blb: dir.path().join("User.blb"),
            fix_dir: dir.path().join("Arreglo-Adrenalin"),
            radeon_exe: dir.path().join("RadeonSoftware.exe"),
            mode: Mode::Sandbox,
        };
        std::fs::write(paths.cn.join("gmdb.blb"), gmdb(r"C:\\XboxGames\\FlightSimulator2024.exe", "TRUE")).unwrap();
        let ctx = Ctx { mic: None, sims: vec![sim()], drivers: Ok(vec![]) };

        let mut rep = Report::default();
        let review = pass(&paths, &ctx, false);
        assert!(review.pending);
        rep.absorb(review);
        assert_eq!(correct(&paths, &ctx, &mut rep), Outcome::Changed, "{:#?}", rep.lines);
        assert!(rep.changed);
        // Backup before touching anything.
        let copies: Vec<_> = std::fs::read_dir(paths.fix_dir.join("copias")).unwrap().flatten().collect();
        assert_eq!(copies.len(), 1);
        assert!(copies[0].path().join("gmdb.blb").is_file());

        let again = pass(&paths, &ctx, false);
        assert!(!again.pending && !again.failed, "{:#?}", again.lines);
    }

    #[test]
    fn stored_lines_come_back() {
        let mut rep = Report::default();
        rep.done("adr.lib.done", &[("exe", r"B:\x.exe")]);
        let json = serde_json::to_string(&rep.lines).unwrap();
        let back: Vec<Line> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, rep.lines);
        assert!(view_lines(&back)[0].text.contains(r"B:\x.exe"));
    }
}
