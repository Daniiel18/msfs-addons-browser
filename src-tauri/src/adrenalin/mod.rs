//! (16/11) Arreglo de AMD Adrenalin para MSFS, dentro de SimFleet. Hace lo
//! mismo que `Arreglar-Adrenalin-MSFS.ps1` (versión 4) en modo automático, sin
//! ejecutar el script ni su tarea programada:
//!
//!   · Micrófono de las grabaciones (`HKCU\Software\AMD\DVR`): el que tiene
//!     Windows, grabar micrófono, sin pista aparte y el atajo fuera de
//!     Ctrl+Shift+M (el silencio de Discord).
//!   · MSFS de Steam ligado a su ejecutable real en la biblioteca
//!     (`gmdb.blb`) y en las estadísticas (`RGStats.db`).
//!   · Ajustes gráficos guardados (`Documentos\Arreglo-Adrenalin\perfil-<id>`,
//!     la misma carpeta del script): si Adrenalin los pierde, se restauran.
//!
//! Primero revisa sin tocar nada; solo si hay algo que cambiar cierra
//! Adrenalin, hace una copia de seguridad, corrige, lo vuelve a abrir y
//! comprueba que no deshizo nada (una segunda pasada si hace falta). Corre al
//! abrir SimFleet (2 min después) y cada hora; nunca con MSFS abierto. Cada
//! revisión queda en `adrenalin_runs`. No avisa cuando corrige; avisa una vez
//! cuando lleva 7 días sin tener que corregir nada (ya se puede apagar).
//!
//! Entorno de pruebas: con `SIMFLEET_ADRENALIN_ROOT` trabaja sobre copias en
//! esa carpeta (sin cerrar Adrenalin ni tocar el registro); sin ella, solo
//! revisa los archivos reales. `SIMFLEET_ADRENALIN_REAL` deja corregir de verdad.
#![cfg(windows)]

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

/// Simuladores de Steam soportados: (nombre, Steam ID, ejecutable).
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
    /// Los archivos y el registro de verdad.
    Real,
    /// Pruebas sobre copias: no cierra Adrenalin ni toca el registro.
    Sandbox,
    /// Pruebas sin copias: solo revisa, nunca cambia nada.
    ReadOnly,
}

pub struct Paths {
    /// `%LOCALAPPDATA%\AMD\CN`: biblioteca, configuración y estadísticas.
    pub cn: PathBuf,
    /// `%LOCALAPPDATA%\ATI\ACE\APL\User.blb`: lo que aplica el driver.
    pub user_blb: PathBuf,
    /// `Documentos\Arreglo-Adrenalin`: ajustes guardados y copias.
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

/// Lo que se revisa en cada pasada.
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

/// Invoke-Arreglo: revisa (y con `apply`, corrige) todo.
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
    /// Todo estaba bien.
    Clean,
    /// Se corrigió algo y se mantiene.
    Changed,
    Failed,
    /// Pruebas sin copias: había algo que cambiar, pero no se toca.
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
}

impl Trigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Trigger::Start => "inicio",
            Trigger::Hourly => "hora",
            Trigger::Manual => "manual",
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
}

impl Skip {
    fn key(self) -> &'static str {
        match self {
            Skip::MsfsOpen => "adr.skip.msfs",
            Skip::NotInstalled => "adr.skip.notInstalled",
            Skip::OldTask => "adr.skip.oldTask",
            Skip::Busy => "adr.skip.busy",
            Skip::NoFolders => "adr.skip.noFolders",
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

/// Invoke-CorreccionCompleta: con Adrenalin cerrado corrige, lo reabre y,
/// cuando termina de cargar, comprueba que no deshizo nada. Si deshizo algo
/// (lo hace al reaplicar un perfil cuyas opciones de biblioteca cambiaron),
/// repite una vez: en esa segunda pasada la biblioteca ya está bien.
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

/// Cierra Adrenalin. Sin el permiso no cierra nada (queda pendiente); si no
/// logra cerrarlo todo, vuelve a abrir lo que cerró.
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

/// Una revisión completa (bloqueante: puede tardar un par de minutos si
/// corrige). `Err` = no se revisó.
pub fn run_blocking(paths: &Paths, trigger: Trigger) -> Result<Run, Skip> {
    if paths.mode != Mode::Sandbox && system::any_running(&system::MSFS_PROCS) {
        return Err(Skip::MsfsOpen);
    }
    if !paths.installed() {
        return Err(Skip::NotInstalled);
    }
    let started_at = now_iso();
    let mut rep = Report::default();
    rep.step("adr.step.review", &[]);
    let body = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let ctx = prepare(paths, &mut rep);
        let review = pass(paths, &ctx, false);
        let (pending, failed) = (review.pending, review.failed);
        rep.absorb(review);
        if !pending {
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
        }
    }));
    let outcome = body.unwrap_or_else(|_| {
        rep.fail("adr.error", &[("e", "panic")]);
        Outcome::Failed
    });
    Ok(Run { trigger, started_at, finished_at: now_iso(), outcome, changed: rep.changed, lines: rep.lines })
}

// ---------------------------------------------------------------- Ajustes y registro

const SETTING: &str = "adrenalin_fix";
const IDLE_NOTICE: &str = "adrenalin_idle_notice";
const PERMISSION_NOTICE: &str = "adrenalin_permission_notice";
/// Días sin tener que corregir nada para avisar de que ya se puede apagar.
pub const IDLE_DAYS: i64 = 7;
const KEEP_RUNS: i64 = 2000;

async fn setting(pool: &SqlitePool, key: &str) -> Option<String> {
    sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?1")
        .bind(key)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
}

async fn set_setting(pool: &SqlitePool, key: &str, value: &str) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .bind(key)
        .bind(value)
        .execute(pool)
        .await?;
    Ok(())
}

/// Encendido salvo que el usuario lo apague.
pub async fn enabled(pool: &SqlitePool) -> bool {
    setting(pool, SETTING).await.is_none_or(|v| v != "0")
}

pub async fn set_enabled(pool: &SqlitePool, on: bool) -> anyhow::Result<()> {
    set_setting(pool, SETTING, if on { "1" } else { "0" }).await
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

/// Días seguidos sin tener que corregir nada (desde el último cambio o, si
/// nunca cambió nada, desde la primera revisión). `None` si la última
/// revisión no salió limpia o aún no hay ninguna.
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

/// Aviso único cuando lleva 7 días sin tener que corregir nada. Vuelve a
/// poder avisar si después corrige algo y pasan otros 7 días.
async fn maybe_idle_notice(app: &AppHandle, pool: &SqlitePool) {
    let Some((since, days)) = quiet_since(pool).await else { return };
    if days < IDLE_DAYS {
        return;
    }
    if setting(pool, IDLE_NOTICE).await.is_some_and(|at| at >= since) {
        return;
    }
    crate::desktop_notice::show(
        app,
        crate::tr!("adr.idle.title", n = days),
        Some(crate::tr!("adr.idle.body")),
        Some("info".into()),
        false,
    );
    let _ = set_setting(pool, IDLE_NOTICE, &now_iso()).await;
}

/// Aviso único (no se repite nunca) cuando hay algo que corregir y falta el
/// permiso para cerrar Adrenalin (p. ej. en un PC donde nadie lo ha dado).
async fn permission_notice_once(app: &AppHandle, pool: &SqlitePool) {
    if setting(pool, PERMISSION_NOTICE).await.is_some() {
        return;
    }
    crate::desktop_notice::show(
        app,
        crate::tr!("adr.permissionNotice.title"),
        Some(crate::tr!("adr.permissionNotice.body")),
        Some("info".into()),
        false,
    );
    let _ = set_setting(pool, PERMISSION_NOTICE, &now_iso()).await;
}

// ---------------------------------------------------------------- Estado

static RUNNING: AtomicBool = AtomicBool::new(false);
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
    /// Existe la tarea de SimFleet que cierra Adrenalin (permiso para corregir).
    pub can_fix: bool,
    /// Última vez que no se revisó y por qué.
    pub skipped_at: Option<String>,
    pub skipped: Option<String>,
    /// Días seguidos sin tener que corregir nada (si la última salió limpia).
    pub quiet_days: Option<i64>,
    pub idle_days: i64,
    pub fix_dir: Option<String>,
    pub profiles: Vec<SavedProfile>,
}

pub async fn status(pool: &SqlitePool) -> Status {
    let paths = Paths::resolve();
    let (installed, old_task, can_fix, profiles) = {
        let paths_info = paths.as_ref().map(|p| (p.installed(), p.fix_dir.clone()));
        tokio::task::spawn_blocking(move || {
            let installed = paths_info.as_ref().is_some_and(|(i, _)| *i);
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
            (installed, installed && system::old_task_exists(), installed && system::close_task_exists(), profiles)
        })
        .await
        .unwrap_or((false, false, false, Vec::new()))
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
    }
}

/// Revisa ahora (y corrige si hace falta) y lo apunta en el registro.
/// `Err` = no se revisó (y por qué).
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
        "revisión ({}): {}{}",
        trigger.as_str(),
        run.outcome.as_str(),
        if run.changed { ", con cambios" } else { "" }
    );
    if let Err(e) = save_run(pool, &run).await {
        tracing::warn!(target: "adrenalin", "no se pudo guardar la revisión: {e:#}");
    }
    if run.outcome == Outcome::Clean {
        maybe_idle_notice(app, pool).await;
    }
    if run.lines.iter().any(|l| l.key == "adr.needPermission") {
        permission_notice_once(app, pool).await;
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

/// Guarda los ajustes gráficos de MSFS que tiene ahora Adrenalin.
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
    let sims = system::find_sims();
    if sims.is_empty() {
        rep.fail("adr.save.noSims", &[]);
        return (false, rep.lines);
    }
    let drivers = system::amd_drivers();
    let mut ok = true;
    for sim in &sims {
        ok &= profile::save(&paths, sim, &drivers, &mut rep);
    }
    if ok {
        rep.info("adr.save.after", &[]);
    }
    (ok, rep.lines)
}

/// Al abrir SimFleet (2 min después) y cada hora, si está encendido. Mientras
/// siga la tarea programada del script, no se revisa solo (harían lo mismo a
/// la vez).
pub fn spawn(app: AppHandle, pool: SqlitePool) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(120)).await;
        let mut last: Option<SystemTime> = None;
        loop {
            let due = last.is_none_or(|t| t.elapsed().unwrap_or_default() >= Duration::from_secs(3600));
            if due && enabled(&pool).await {
                // Con copias de prueba no chocan: solo cuenta con los archivos reales.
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
                        tracing::info!(target: "adrenalin", "sin revisar: {why}");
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

    /// La revisión completa sobre copias: corrige, comprueba y la segunda vez
    /// ya no hay nada que hacer.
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
        // Copia de seguridad antes de tocar nada.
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
