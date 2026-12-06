//! (v7.4.2) TEST ENVIRONMENT: 2nd SimFleet instance that runs alongside
//! the main (installed) one WITHOUT mixing data with it.
//!
//! It is activated with `SIMFLEET_SAFE_MODE=1` (set by `dev-safe.ps1`) or with the
//! `--pruebas` argument (added by the test instance's autostart,
//! which Windows launches without environment variables). Each shared resource of the
//! machine gets its OWN test space:
//!
//!   · Data (DB, logs, temp, torrents): `%LOCALAPPDATA%\SimFleet-Pruebas\data`
//!     (or `SIMFLEET_DATA_DIR`), marked with `ENTORNO_DE_PRUEBAS.txt`.
//!   · WebView2 (localStorage, cookies, sessions): `<data>\webview2`.
//!   · Google Drive: UPLOADS to `msfs-addons-data.PRUEBAS.json`; DOWNLOADS from the
//!     real snapshot (read-only). Daily auto-sync and after each active
//!     flight, as in the main one.
//!   · Supabase: `*_test` tables and `simfleet-test-vs-*` channels (frontend,
//!     see `src/lib/testEnv.ts`).
//!   · Autostart: own entry «SimFleet Pruebas» in `HKCU\…\Run`.
//!   · Best Landings clips: `Videos\SimFleet Landings - PRUEBAS`.
//!
//! What is NOT isolated (user's decision): the real Community folder and
//! SimConnect (the watcher also runs in the test environment; it can be turned off with
//! `SIMFLEET_DISABLE_WATCHER=1`). Discord RPC neither.
//!
//! Double lock on the data dir: the test instance NEVER adopts a
//! dir that already has a DB without the test mark, and the main one NEVER opens
//! a dir marked as a test one.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context};

/// Command-line argument that activates the test environment.
pub const CLI_FLAG: &str = "--pruebas";
/// Marker file that identifies a data dir as a test one.
pub const MARKER_FILE: &str = "ENTORNO_DE_PRUEBAS.txt";
/// Name of the autostart entry (different from «SimFleet»).
pub const AUTOSTART_NAME: &str = "SimFleet Pruebas";
/// DB name (same one `db::init` uses).
const DB_FILE: &str = "msfs-addons.db";

const MARKER_TEXT: &str = "This folder belongs to SimFleet's TEST ENVIRONMENT.\r\n\
The main (installed) instance refuses to open it, and the test one only\r\n\
writes here. You can delete it entirely to start testing from scratch.\r\n";

/// `true` if this process is the test instance.
pub fn is_active() -> bool {
    static ACTIVE: once_cell::sync::Lazy<bool> = once_cell::sync::Lazy::new(|| {
        std::env::var_os("SIMFLEET_SAFE_MODE").is_some()
            || std::env::args().any(|a| a == CLI_FLAG)
    });
    *ACTIVE
}

/// (03/11) Fake Community to test bulk enabling without touching the real one:
/// `SIMFLEET_COMMUNITY_DIR`, only in the test environment.
pub fn community_override() -> Option<PathBuf> {
    if !is_active() {
        return None;
    }
    std::env::var_os("SIMFLEET_COMMUNITY_DIR").map(PathBuf::from)
}

/// (06/11) Fake folder with the Optimizer's caches, only in tests:
/// `SIMFLEET_OPTIMIZER_ROOT`. Without it, the test environment empties nothing.
pub fn optimizer_root() -> Option<PathBuf> {
    if !is_active() {
        return None;
    }
    std::env::var_os("SIMFLEET_OPTIMIZER_ROOT").map(PathBuf::from)
}

/// (07/11) `SIMFLEET_CONTENT_ROOT`: fake folder with `<user>\Content.xml`.
/// Without it, in the test environment the real file is read but not written.
pub fn content_root() -> Option<PathBuf> {
    if !is_active() {
        return None;
    }
    std::env::var_os("SIMFLEET_CONTENT_ROOT").map(PathBuf::from)
}

/// (07/11) `SIMFLEET_CONTENT_REAL`: lets the real `Content.xml` be written in the test environment.
pub fn content_real() -> bool {
    std::env::var_os("SIMFLEET_CONTENT_REAL").is_some()
}

/// (06/11) `SIMFLEET_OPTIMIZER_REAL`: lets the caches be really emptied in the test environment.
pub fn optimizer_real() -> bool {
    std::env::var_os("SIMFLEET_OPTIMIZER_REAL").is_some()
}

/// (04/11) `SIMFLEET_REAL_SIM`: the startup sequence opens and watches the
/// real simulator instead of the test one.
pub fn real_sim() -> bool {
    std::env::var_os("SIMFLEET_REAL_SIM").is_some()
}

/// (14/11) `SIMFLEET_FENIX_GATEWAY`: gateway of a fake Fenix
/// (`http://127.0.0.1:<port>/fenix`) to test the failures on the aircraft without
/// the simulator. Test environment only.
pub fn fenix_gateway() -> Option<String> {
    if !is_active() {
        return None;
    }
    std::env::var("SIMFLEET_FENIX_GATEWAY").ok().filter(|v| !v.trim().is_empty())
}

/// `SIMFLEET_FAILURES_REAL`: lets the test environment put failures in a real
/// aircraft (it works on the test database, so by default it never does).
pub fn failures_real() -> bool {
    std::env::var_os("SIMFLEET_FAILURES_REAL").is_some()
}

/// (14/11) `SIMFLEET_FAKE_AIRCRAFT`: "title|registration" of an aircraft that is considered
/// loaded without a simulator (e.g. `FenixA320 IAE WF|N657JB`). Test environment only.
pub fn fake_aircraft() -> Option<(String, String)> {
    if !is_active() {
        return None;
    }
    let v = std::env::var("SIMFLEET_FAKE_AIRCRAFT").ok()?;
    let (title, reg) = v.split_once('|')?;
    Some((title.trim().to_string(), reg.trim().to_string()))
}

/// (16/11) `SIMFLEET_ADRENALIN_ROOT`: folder with copies of Adrenalin's
/// files (`gmdb.blb`, `GExDb.blb`, `RGStats.db`, `User.blb`) to test
/// its fix without touching the real ones. Test environment only.
pub fn adrenalin_root() -> Option<PathBuf> {
    if !is_active() {
        return None;
    }
    std::env::var_os("SIMFLEET_ADRENALIN_ROOT").filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// (16/11) `SIMFLEET_ADRENALIN_REAL`: lets Adrenalin be really fixed in
/// the test environment (without it, in the test environment it is only checked).
/// (29/11) `SIMFLEET_FLEET_REPORT_REAL`: lets the test environment send the
/// fleet report (it needs a licence session too).
pub fn fleet_report_real() -> bool {
    std::env::var_os("SIMFLEET_FLEET_REPORT_REAL").is_some()
}

pub fn adrenalin_real() -> bool {
    std::env::var_os("SIMFLEET_ADRENALIN_REAL").is_some()
}

/// `true` if the SimConnect watcher should start. In the test environment it is
/// ON by default (user's request); it is turned off with
/// `SIMFLEET_DISABLE_WATCHER=1`. The main instance always starts it.
pub fn watcher_enabled() -> bool {
    !is_active() || std::env::var_os("SIMFLEET_DISABLE_WATCHER").is_none()
}

/// Data dir of the test environment. It creates and marks it the first time.
/// It fails (instead of adopting it) if the dir already contains a DB without the mark:
/// that means someone pointed `SIMFLEET_DATA_DIR` at real data.
pub fn data_dir() -> anyhow::Result<PathBuf> {
    let dir = match std::env::var_os("SIMFLEET_DATA_DIR") {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => {
            let local = std::env::var_os("LOCALAPPDATA")
                .context("LOCALAPPDATA not available for the test environment")?;
            PathBuf::from(local).join("SimFleet-Pruebas").join("data")
        }
    };
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("could not create the test dir {}", dir.display()))?;
    let marker = dir.join(MARKER_FILE);
    if !marker.is_file() {
        if dir.join(DB_FILE).exists() {
            bail!(
                "TEST ENVIRONMENT: {} already contains a database that is NOT a test \
                 one ({} is missing). Refusing to use it so as not to overwrite real data.",
                dir.display(),
                MARKER_FILE
            );
        }
        std::fs::write(&marker, MARKER_TEXT)
            .with_context(|| format!("could not mark {}", dir.display()))?;
    }
    Ok(dir)
}

/// MAIN instance lock: never open a test dir.
pub fn ensure_not_test_dir(dir: &Path) -> anyhow::Result<()> {
    if dir.join(MARKER_FILE).exists() {
        bail!(
            "{} is a TEST ENVIRONMENT dir ({}). The main instance does not \
             open it so as not to mix test data with real data.",
            dir.display(),
            MARKER_FILE
        );
    }
    Ok(())
}

const REAL_SYNC_BASE: &str = "msfs-addons-data";
const TEST_SYNC_BASE: &str = "msfs-addons-data.PRUEBAS";

/// (05/12) Each SimFleet account keeps its own snapshot, even when two
/// accounts use the same Google account for Drive: `<base>.<user id>.json`.
/// Signed out (nothing syncs then) it is the pre-profile `<base>.json`.
fn account_file(base: &str) -> String {
    match crate::profiles::current_account() {
        Some(user) => format!("{base}.{user}.json"),
        None => format!("{base}.json"),
    }
}

/// The pre-profile snapshot `<base>.json`, read only by the account that
/// owns this PC's original data, until its own snapshot exists.
fn legacy_file(base: &str) -> Option<String> {
    crate::profiles::current_account()
        .filter(|u| crate::profiles::is_owner(u))
        .map(|_| format!("{base}.json"))
}

/// Cloud sync snapshot (Drive appDataFolder and local folder) where it
/// WRITES: upload, auto-upload after each flight, purge. In the test environment it goes to
/// its own file and NEVER to the real one.
pub fn sync_upload_file_name() -> String {
    account_file(if is_active() { TEST_SYNC_BASE } else { REAL_SYNC_BASE })
}

/// Snapshot that is READ on download. In the test environment it is the REAL one (user's
/// decision: test the download with their real flights); read-only: no
/// write path uses this name.
pub fn sync_download_file_name() -> String {
    account_file(REAL_SYNC_BASE)
}

/// Pre-profile counterpart of `sync_upload_file_name` (see `legacy_file`).
pub fn sync_upload_legacy_name() -> Option<String> {
    legacy_file(if is_active() { TEST_SYNC_BASE } else { REAL_SYNC_BASE })
}

/// Pre-profile counterpart of `sync_download_file_name` (see `legacy_file`).
pub fn sync_download_legacy_name() -> Option<String> {
    legacy_file(REAL_SYNC_BASE)
}

/// Default folder name of the Best Landings clips.
pub fn landings_folder_name() -> &'static str {
    if is_active() {
        "SimFleet Landings - PRUEBAS"
    } else {
        "SimFleet Landings"
    }
}

/// Script injected into ALL the test instance's webviews before
/// loading the page: the frontend reads it synchronously (without waiting for an IPC)
/// to choose test Supabase tables/channels from the first render.
/// (25/10) In a development build (`tauri dev`, the one from
/// `dev-safe.ps1`) it also skips the Windows Hello lock (user's
/// request: test environment only). A release build always asks for it, even if
/// test mode is forced.
pub fn js_init_script() -> &'static str {
    if cfg!(debug_assertions) {
        "window.__SIMFLEET_TEST_ENV__ = true; window.__SIMFLEET_NO_LOCK__ = true;"
    } else {
        "window.__SIMFLEET_TEST_ENV__ = true;"
    }
}
