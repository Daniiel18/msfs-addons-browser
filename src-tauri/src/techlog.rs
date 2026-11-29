//! (19/10) Stage 2 — SimFleet synchronization with Fenix TechLog and PMDG TechLog.
//!
//! For aircraft that have TechLog, TechLog is the SOURCE OF TRUTH for
//! maintenance (the user's decision): SimFleet shows its state in the
//! Hangar, stops applying its own wear to them and charges in Finances what
//! TechLog does (services, repairs, replacements, defects, checks).
//!
//! (06/11) TechLog 1.2 merges the two apps into one (`localhost:7720`, a single
//! database with each aircraft's `family`). `TlSource` is still the family: with
//! the unified app installed all sources point to that app and each one filters
//! its own aircraft. The old apps remain as a fallback.
//!
//! Two ways of reading:
//!   · LIVE (TechLog open): its local API (`localhost:7733` Fenix,
//!     `localhost:7755` PMDG). From loopback it asks for no PIN; actions (POST)
//!     require the `X-TechLog: 1` header. The API acts on TechLog's ACTIVE
//!     aircraft, so SimFleet only offers actions for that aircraft.
//!   · WITHOUT TECHLOG: its `techlog.db` in READ-ONLY mode. We never open the
//!     original file: we copy `techlog.db` + `-wal` to a temporary folder and
//!     read the copy (zero risk of locking or corrupting its database). The
//!     derived figures (remaining life, checks) use the same formulas as
//!     TechLog (see `SimFleet-capturas/techlog-analisis/ANALISIS-TECHLOG.md`).
//!
//! Live events: one thread per app listens to `GET /api/events` (SSE) and, on
//! a `state` event, notifies the front end (`techlog://changed`) and syncs charges.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection, Row, SqliteConnection, SqlitePool};
use tauri::Emitter;

// ---------------------------------------------------------------------------
// Sources and installations
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TlSource {
    Fenix,
    Pmdg,
    /// (19/10) Stage 3: SimFleet's own Tech Log (rest of the aircraft).
    Simfleet,
    /// (06/11) Another family of the unified TechLog (FSL and any that follow).
    Other,
}

impl TlSource {
    pub const ALL: [TlSource; 3] = [TlSource::Fenix, TlSource::Pmdg, TlSource::Other];

    pub fn id(self) -> &'static str {
        match self {
            TlSource::Fenix => "fenix",
            TlSource::Pmdg => "pmdg",
            TlSource::Simfleet => "simfleet",
            TlSource::Other => "other",
        }
    }
    /// Family of a unified-TechLog aircraft (`fenix-a32x`, `pmdg-737`…).
    pub fn of_family(family: &str) -> TlSource {
        let family = family.trim().to_ascii_lowercase();
        if family.starts_with("fenix") {
            TlSource::Fenix
        } else if family.starts_with("pmdg") {
            TlSource::Pmdg
        } else {
            TlSource::Other
        }
    }
    /// Name of this family's app before they were unified.
    fn legacy_name(self) -> &'static str {
        match self {
            TlSource::Fenix => "Fenix TechLog",
            TlSource::Pmdg => "PMDG TechLog",
            TlSource::Simfleet => "SimFleet Tech Log",
            TlSource::Other => UNIFIED_NAME,
        }
    }
    pub fn app_name(self) -> &'static str {
        if unified_for(self).is_some() {
            return UNIFIED_NAME;
        }
        self.legacy_name()
    }
    pub fn port(self) -> u16 {
        if let Some(p) = test_override(self, "PORT").and_then(|p| p.parse().ok()) {
            return p;
        }
        if let Some(dir) = unified_for(self) {
            return unified_port(&dir);
        }
        match self {
            TlSource::Fenix => 7733,
            TlSource::Pmdg => 7755,
            TlSource::Simfleet | TlSource::Other => 0,
        }
    }
    pub fn base_url(self) -> String {
        format!("http://localhost:{}", self.port())
    }
    pub fn parse(s: &str) -> Option<TlSource> {
        match s {
            "fenix" => Some(TlSource::Fenix),
            "pmdg" => Some(TlSource::Pmdg),
            "simfleet" => Some(TlSource::Simfleet),
            "other" => Some(TlSource::Other),
            _ => None,
        }
    }
}

/// (20/10) Test environment only: `SIMFLEET_TECHLOG_<FENIX|PMDG>_DIR`,
/// `_PORT` and `_ARGS` point to a COPY of TechLog (another folder, another
/// port, e.g. `--offline`) to test without touching the real installation.
/// The main instance ignores them. (06/11) With the unified app in testing,
/// `SIMFLEET_TECHLOG_UNIFIED_*`.
fn test_override(source: TlSource, what: &str) -> Option<String> {
    if !crate::test_env::is_active() {
        return None;
    }
    let who = if unified_for(source).is_some() { "UNIFIED".to_string() } else { source.id().to_uppercase() };
    test_var(&who, what)
}

fn test_var(who: &str, what: &str) -> Option<String> {
    std::env::var(format!("SIMFLEET_TECHLOG_{who}_{what}"))
        .ok()
        .filter(|v| !v.trim().is_empty())
}

const UNIFIED_NAME: &str = "TechLog";
const UNIFIED_PORT: u16 = 7720;

/// Is it the unified TechLog's folder? Only it splits the catalog by
/// family, with the shared part in `catalog/common`.
fn is_unified(dir: &Path) -> bool {
    dir.join("catalog").join("common").is_dir()
}

/// (06/11) Folder of the unified TechLog, if installed. It takes precedence
/// over the old apps. Checked every minute: every `port()` and `app_name()` asks for it.
fn unified_dir() -> Option<PathBuf> {
    // Rust tests never depend on what is installed on the PC.
    if cfg!(test) {
        return None;
    }
    // In the test environment, only a COPY on another port: the real app is
    // never touched from there.
    if crate::test_env::is_active() {
        let dir = PathBuf::from(test_var("UNIFIED", "DIR")?);
        let port: u16 = test_var("UNIFIED", "PORT")?.parse().ok()?;
        return (port != UNIFIED_PORT && is_unified(&dir)).then_some(dir);
    }
    static CACHE: OnceLock<RwLock<(Option<Instant>, Option<PathBuf>)>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| RwLock::new((None, None)));
    if let Ok(g) = cell.read() {
        if g.0.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            return g.1.clone();
        }
    }
    let found = find_unified();
    if let Ok(mut g) = cell.write() {
        *g = (Some(Instant::now()), found.clone());
    }
    found
}

fn find_unified() -> Option<PathBuf> {
    #[cfg(windows)]
    if let Some(p) = registry_install_location(UNIFIED_NAME) {
        if is_unified(&p) {
            return Some(p);
        }
    }
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    let p = local.join("Programs").join(UNIFIED_NAME);
    is_unified(&p).then_some(p)
}

/// Port of the unified TechLog page and API, from its own settings
/// (`data/client.json`, `Port`); 7720 when missing.
fn unified_port(dir: &Path) -> u16 {
    std::fs::read_to_string(dir.join("data").join("client.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("Port").and_then(Value::as_u64))
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p != 0)
        .unwrap_or(UNIFIED_PORT)
}

/// The unified app, for the sources it serves (not SimFleet's Tech Log).
fn unified_for(source: TlSource) -> Option<PathBuf> {
    (source != TlSource::Simfleet).then(unified_dir).flatten()
}

/// Executable of the unified TechLog (startup sequences).
pub(crate) fn unified_exe() -> Option<PathBuf> {
    exe_path(TlSource::Fenix, &unified_dir()?)
}

/// Installation folder of a TechLog app: the one from the Windows uninstaller
/// (if the user chose another) or the default one.
pub fn install_dir(source: TlSource) -> Option<PathBuf> {
    if let Some(dir) = unified_for(source) {
        return Some(dir);
    }
    if source == TlSource::Other {
        return None;
    }
    if let Some(dir) = test_override(source, "DIR") {
        let p = PathBuf::from(dir);
        return p.join("catalog").is_dir().then_some(p);
    }
    #[cfg(windows)]
    if let Some(p) = registry_install_location(source.legacy_name()) {
        if p.join("catalog").is_dir() {
            return Some(p);
        }
    }
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    let p = local.join("Programs").join(source.legacy_name());
    p.join("catalog").is_dir().then_some(p)
}

/// `techlog.db`: in the installation folder (`data\`) or, in old builds
/// of PMDG TechLog, in `%LOCALAPPDATA%\PMDG TechLog\data`.
pub(crate) fn db_path(source: TlSource, dir: &Path) -> Option<PathBuf> {
    let p = dir.join("data").join("techlog.db");
    if p.is_file() {
        return Some(p);
    }
    if is_unified(dir) {
        return None;
    }
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    let p = local.join(source.legacy_name()).join("data").join("techlog.db");
    p.is_file().then_some(p)
}

#[cfg(windows)]
fn registry_install_location(display_name: &str) -> Option<PathBuf> {
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
        HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ,
    };
    const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

    fn read_sz(root: HKEY, subkey: &str, value: &str) -> Option<String> {
        let mut buf = [0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        let r = unsafe {
            RegGetValueW(
                root,
                &HSTRING::from(subkey),
                &HSTRING::from(value),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
                Some(&mut size),
            )
        };
        if r.is_err() {
            return None;
        }
        let len = (size as usize / 2).saturating_sub(1);
        Some(String::from_utf16_lossy(&buf[..len.min(buf.len())]))
    }

    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut hk = HKEY::default();
        if unsafe { RegOpenKeyExW(root, &HSTRING::from(UNINSTALL), Some(0), KEY_READ, &mut hk) }
            .is_err()
        {
            continue;
        }
        let mut found = None;
        for i in 0u32.. {
            let mut name = [0u16; 260];
            let mut len = name.len() as u32;
            let r = unsafe {
                RegEnumKeyExW(hk, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None)
            };
            if r.is_err() {
                break;
            }
            let sub = format!(
                r"{UNINSTALL}\{}",
                String::from_utf16_lossy(&name[..len as usize])
            );
            if read_sz(root, &sub, "DisplayName").is_some_and(|d| d.trim() == display_name) {
                if let Some(loc) = read_sz(root, &sub, "InstallLocation") {
                    let loc = loc.trim().trim_matches('"').to_string();
                    if !loc.is_empty() {
                        found = Some(PathBuf::from(loc));
                        break;
                    }
                }
            }
        }
        unsafe {
            let _ = RegCloseKey(hk);
        }
        if found.is_some() {
            return found;
        }
    }
    None
}

/// Registration key of a TechLog airframe: TechLog adds `-<type>-<engine>`
/// when two liveries share a registration, so that suffix goes before the
/// usual `airline_economy::normalize_reg` (`G-FENX-A320-CFM` → `GFENX`).
pub fn airframe_reg(reg: &str) -> String {
    let parts: Vec<&str> = reg.trim().split('-').collect();
    let engine_suffixes = [
        "CFM", "IAE", "LEAP", "PW", "GE", "RR", "GENX", "GE90",
        "TRENT", "PW1100G", "PW1500G", "CF6", "CF34", "PW4000",
    ];
    let base = if parts.len() >= 3
        && engine_suffixes.contains(&parts[parts.len() - 1].to_ascii_uppercase().as_str())
    {
        parts[..parts.len() - 2].join("-")
    } else {
        reg.to_string()
    };
    crate::airline_economy::normalize_reg(&base)
}

/// Registration to display: TechLog's without the type suffix
/// (`G-FENX-A320-CFM` → `G-FENX`).
pub fn display_reg(reg: &str) -> String {
    let parts: Vec<&str> = reg.trim().split('-').collect();
    if parts.len() >= 3 && matches!(parts[parts.len() - 1].to_ascii_uppercase().as_str(), "CFM" | "IAE") {
        parts[..parts.len() - 2].join("-")
    } else {
        reg.trim().to_string()
    }
    .to_uppercase()
}

/// (21/10) A Fenix/PMDG TechLog aircraft (for the Hangar).
#[derive(Debug, Clone)]
pub struct TlAirframeInfo {
    pub registration: String,
    pub variant: String,
    pub engine: String,
    pub last_seen_utc: Option<String>,
}

/// (21/10) All the aircraft of the TechLog apps, from their read-only
/// database: the Hangar also shows those that have no flights in SimFleet yet.
pub async fn airframe_list() -> Vec<TlAirframeInfo> {
    let mut out = Vec::new();
    for source in TlSource::ALL {
        let Some(dir) = install_dir(source) else { continue };
        let Some(db) = db_path(source, &dir) else { continue };
        if let Ok(mut conn) = open_snapshot(source, &db).await {
            if let Ok(afs) = airframes_of(&mut conn, source).await {
                out.extend(afs.into_iter().map(|a| TlAirframeInfo {
                    registration: a.registration,
                    variant: a.variant,
                    engine: a.engine,
                    last_seen_utc: a.last_seen_utc,
                }));
            }
            conn.close().await.ok();
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Catalog (only what is needed to read the database without TechLog)
// ---------------------------------------------------------------------------

/// (06/11) Data from the unified TechLog. The ones only its API provides
/// arrive with the active aircraft and TechLog open.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlExtras {
    /// "Fenix A320", "PMDG 737"…
    pub family_label: Option<String>,
    /// "pilot" | "airline".
    pub maintenance_by: Option<String>,
    pub fuel_factor_pct: Option<f64>,
    /// Code for SimBrief ("P02").
    pub simbrief_factor: Option<String>,
    pub systems_fh_per_failure: Option<f64>,
    pub cabin_fh_per_failure: Option<f64>,
    /// (13/11) TechLog 1.3.5: freighter aircraft.
    pub freighter: bool,
    /// (13/11) "new" | "used".
    pub origin: Option<String>,
    /// (13/11) Total flights of the aircraft.
    pub flight_count: Option<i64>,
    /// (13/11) Remaining cycles of life-limited parts (LLP).
    pub llp_cycles: Option<f64>,
    /// (13/11) % thrust loss per engine.
    pub thrust_loss_pct: Vec<f64>,
    /// (13/11) Active AIRAC cycle ("2611 (ends 2026-11-25)").
    pub nav_cycle: Option<String>,
    /// (13/11) Capacities of the loaded aircraft.
    pub capabilities: Vec<String>,
    /// (13/11) Active conditions (damage, engine, etc.).
    pub conditions: Vec<Value>,
    /// (13/11) Engine load.
    pub engine_load: Option<TlEngineLoad>,
}

/// (13/11) TechLog 1.3.5: engine load (wear accumulated per flight).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlEngineLoad {
    /// % of life used per engine (accumulated load).
    pub charged_pct: Vec<f64>,
    pub last_flight_id: Option<i64>,
    pub last_takeoff: Option<String>,
    /// Most heavily loaded parts of the last flight.
    pub last_flight_parts: Vec<TlEngineLoadPart>,
}

/// (13/11) A part with its wear % in the last flight.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlEngineLoadPart {
    pub item: String,
    pub pct: f64,
}

/// Name of the family with TechLog closed (when open, its API provides it).
fn family_label(family: &str) -> Option<String> {
    let f = family.to_ascii_lowercase();
    let label = match f.as_str() {
        "fenix-a32x" => "Fenix A320",
        "pmdg-737" => "PMDG 737",
        "pmdg-777" => "PMDG 777",
        "fsl-a32x" => "FSL A321neo",
        "aerosoft-a346" => "Aerosoft A346",
        "inibuilds-a350" => "iniBuilds A350",
        "inibuilds-a340" => "iniBuilds A340",
        // Families added in TechLog 2.0.
        "fbw-a320" => "FlyByWire A32NX",
        "fbw-a380x" => "FlyByWire A380X",
        "bbs-757" => "BlueBird 757",
        "ifly-737max" => "iFly 737 MAX",
        "inibuilds-a380" => "iniBuilds A380",
        "headwind-a339" => "Headwind A330neo",
        "tfdi-md11" => "TFDi MD-11",
        _ => return None,
    };
    Some(label.to_string())
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct CompDef {
    key: String,
    name: String,
    ata: i64,
    system: Option<String>,
    positions: Option<Vec<String>>,
    basis: Option<String>,
    life: f64,
    kind: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ConsDef {
    key: String,
    name: String,
    unit: String,
    positions: Option<Vec<String>>,
    capacity: Option<f64>,
    capacity_by_engine: Option<HashMap<String, f64>>,
    min_dispatch: Option<f64>,
    min_dispatch_by_engine: Option<HashMap<String, f64>>,
    low: Option<f64>,
    low_by_engine: Option<HashMap<String, f64>>,
    fills: bool,
}

impl ConsDef {
    fn pick(single: Option<f64>, by: &Option<HashMap<String, f64>>, engine: &str) -> Option<f64> {
        by.as_ref().and_then(|m| m.get(engine).copied()).or(single)
    }
    fn capacity(&self, engine: &str) -> f64 {
        Self::pick(self.capacity, &self.capacity_by_engine, engine).unwrap_or(100.0)
    }
    fn min_dispatch(&self, engine: &str) -> f64 {
        Self::pick(self.min_dispatch, &self.min_dispatch_by_engine, engine).unwrap_or(0.0)
    }
    fn low(&self, engine: &str) -> f64 {
        Self::pick(self.low, &self.low_by_engine, engine).unwrap_or(0.0)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ComponentsFile {
    components: Vec<CompDef>,
    consumables: Vec<ConsDef>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct CheckDef {
    key: String,
    name: String,
    hours: Option<f64>,
    days: Option<f64>,
    flight_hours: Option<f64>,
    cycles: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct CommonDef {
    worn_below_pct: f64,
}
impl Default for CommonDef {
    fn default() -> Self {
        Self { worn_below_pct: 25.0 }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct LimitsFile {
    checks: Vec<CheckDef>,
    common: CommonDef,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct MelItem {
    id: String,
    title: String,
    fix_hours: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct MelFile {
    items: Vec<MelItem>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SparesFile {
    common_ata: Vec<i64>,
    rare_ata: Vec<i64>,
}

#[derive(Debug, Clone, Default)]
struct Catalog {
    components: Vec<CompDef>,
    consumables: Vec<ConsDef>,
    limits: LimitsFile,
    mel: HashMap<String, MelItem>,
    spares: SparesFile,
}

impl Catalog {
    fn component(&self, key: &str) -> Option<&CompDef> {
        self.components.iter().find(|c| c.key == key)
    }
    /// ATA of a part from its visible name ("Brake 3", "Pack 1
    /// flow control"): TechLog's service records store the name.
    fn ata_by_name(&self, name: &str) -> Option<i64> {
        self.by_name(name).map(|c| c.ata)
    }
    /// (24/10) Catalog key of a part by its visible name.
    fn key_by_name(&self, name: &str) -> Option<String> {
        self.by_name(name).map(|c| c.key.clone())
    }
    fn by_name(&self, name: &str) -> Option<&CompDef> {
        let name = name.trim();
        self.components.iter().find(|c| {
            let positions = c.positions.clone().unwrap_or_else(|| vec![String::new()]);
            positions
                .iter()
                .any(|p| c.name.replace("{pos}", p).trim().eq_ignore_ascii_case(name))
        })
    }
}

/// JSON with comments (`//`, `/* */`) and trailing commas → JSON.
/// It walks BYTES and copies bytes: the delimiters are ASCII and in UTF-8 an ASCII
/// byte is never part of a multibyte character, so "°", "—" or "ñ"
/// pass through intact (before, each byte was copied as a `char` and "Â°" came out).
fn strip_jsonc(src: &str) -> String {
    let b = src.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    let mut in_str = false;
    while i < b.len() {
        let c = b[i] as char;
        if in_str {
            out.push(b[i]);
            if c == '\\' && i + 1 < b.len() {
                out.push(b[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_str = true;
            out.push(b[i]);
            i += 1;
            continue;
        }
        if c == '/' && i + 1 < b.len() && b[i + 1] == b'/' {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && i + 1 < b.len() && b[i + 1] == b'*' {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    // Only ASCII-delimited spans were removed → it is still valid
    // UTF-8 (`lossy` is only a safeguard).
    let out = String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    // Trailing commas before } or ].
    let re = regex::Regex::new(r",(\s*[}\]])").expect("regex");
    re.replace_all(&out, "$1").into_owned()
}

fn read_jsonc<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    // TechLog's .json files are UTF-8; `from_utf8_lossy` just in case: this way a
    // stray byte does not break the parse of the whole catalog.
    match std::fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            serde_json::from_str(&strip_jsonc(&text)).unwrap_or_else(|e| {
                tracing::warn!(target: "techlog", "catalog {} unreadable: {e}", path.display());
                T::default()
            })
        }
        Err(_) => T::default(),
    }
}

/// (23/10) Fenix TechLog 2.2+: Fenix itself tracks the engine oil and TechLog
/// reads it (`oil1Qt` with a dataref in its catalog); filling it in does nothing.
fn oil_follows_sim(source: TlSource, dir: &Path) -> bool {
    if source != TlSource::Fenix {
        return false;
    }
    // (06/11) The unified app keeps it in the family's folder.
    let root = dir.join("catalog");
    let path = [root.join("fenix").join("fenix-datarefs.json"), root.join("fenix-datarefs.json")]
        .into_iter()
        .find(|p| p.is_file());
    let v: Value = path.map(|p| read_jsonc(&p)).unwrap_or(Value::Null);
    v.pointer("/datarefs/oil1Qt")
        .and_then(|x| x.as_str())
        .is_some_and(|s| !s.trim().is_empty())
}

/// (25/10) Is it a 777? PMDG TechLog 0.2 carries the 777 ("777-200" … "777F").
fn is_777(variant: &str) -> bool {
    variant.trim().starts_with("777")
}

/// (06/11) Is it an A340 or an A350? TechLog 1.2 is preparing those families and
/// only ships the A350 catalog.
fn is_wide_airbus(variant: &str) -> bool {
    let v = variant.trim().to_ascii_uppercase();
    v.starts_with("A34") || v.starts_with("A35")
}

/// Catalog folder of an aircraft: PMDG TechLog 0.2 ships the 777's separately
/// (`catalog/b777`: its parts, MEL, limits and failures). (06/11) The unified app
/// has one folder per family; the old apps keep it in the root. FSL
/// has no catalog of its own in 1.2.0: it is read with the A320 family's.
fn catalog_dir(dir: &Path, source: TlSource, family: Option<&str>, variant: &str) -> PathBuf {
    let root = dir.join("catalog");
    // TechLog 2.x: one folder per family. Without it (pack not unpacked yet,
    // or an older TechLog), the type-based choice below.
    if let Some(p) = family
        .and_then(family_folder)
        .map(|f| root.join(f))
        .filter(|p| p.join("components.json").is_file())
    {
        return p;
    }
    let folders: &[&str] = if is_777(variant) {
        &["b777"]
    } else if is_wide_airbus(variant) {
        &["a350"]
    } else {
        match source {
            TlSource::Pmdg => &["pmdg737"],
            TlSource::Fenix | TlSource::Simfleet => &["fenix"],
            TlSource::Other => &["fsl", "fenix"],
        }
    };
    folders
        .iter()
        .map(|f| root.join(f))
        .find(|p| p.join("components.json").is_file())
        .unwrap_or(root)
}

/// Catalogue folder of each TechLog family (unified TechLog 2.x, family ids as
/// in its `client.json` `Aircraft` switches).
fn family_folder(family: &str) -> Option<&'static str> {
    Some(match family.trim().to_ascii_lowercase().as_str() {
        "fenix-a32x" => "fenix",
        "pmdg-737" => "pmdg737",
        "pmdg-777" => "b777",
        "fsl-a32x" => "fsl",
        "fbw-a320" => "fbw320",
        "bbs-757" => "b757",
        "ifly-737max" => "ifly737",
        "inibuilds-a350" => "a350",
        "inibuilds-a340" | "aerosoft-a346" => "a340",
        "inibuilds-a380" => "a380",
        "fbw-a380x" => "fbw380",
        "headwind-a339" => "a339",
        "tfdi-md11" => "md11",
        _ => return None,
    })
}

/// Folder of the same type whose files a family folder may lack: the iFly 737
/// MAX ships without MEL and uses the PMDG 737 one, as TechLog itself does.
fn sibling_folder(folder: &str) -> Option<&'static str> {
    match folder {
        "ifly737" => Some("pmdg737"),
        "fbw320" | "fsl" => Some("fenix"),
        _ => None,
    }
}

fn catalog_for(dir: &Path, source: TlSource, family: Option<&str>, variant: &str) -> Catalog {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (SystemTime, Catalog)>>> = OnceLock::new();
    let cat_dir = catalog_dir(dir, source, family, variant);
    let stamp = std::fs::metadata(cat_dir.join("components.json"))
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(g) = cache.lock() {
        if let Some((s, c)) = g.get(&cat_dir) {
            if *s == stamp {
                return c.clone();
            }
        }
    }
    // A file the folder lacks comes from its sibling of the same type.
    let sibling = cat_dir
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(sibling_folder)
        .map(|f| dir.join("catalog").join(f));
    let file = |name: &str| {
        [Some(cat_dir.clone()), sibling.clone()]
            .into_iter()
            .flatten()
            .map(|d| d.join(name))
            .find(|p| p.is_file())
            .unwrap_or_else(|| cat_dir.join(name))
    };
    let comps: ComponentsFile = read_jsonc(&cat_dir.join("components.json"));
    let limits: LimitsFile = read_jsonc(&file("limits.json"));
    let mel: MelFile = read_jsonc(&file("mel.json"));
    // The 777 has no spares of its own: it uses the general catalog's
    // (`catalog/common` in the unified app).
    let root = dir.join("catalog");
    let spares = [cat_dir.clone(), root.clone(), root.join("common")]
        .into_iter()
        .map(|d| d.join("spares.json"))
        .find(|p| p.is_file())
        .map(|p| read_jsonc::<SparesFile>(&p))
        .unwrap_or_default();
    let cat = Catalog {
        components: comps.components,
        consumables: comps.consumables,
        limits,
        mel: mel.items.into_iter().map(|m| (m.id.clone(), m)).collect(),
        spares,
    };
    if let Ok(mut g) = cache.lock() {
        g.insert(cat_dir, (stamp, cat.clone()));
    }
    cat
}

// ---------------------------------------------------------------------------
// Read-only copy of techlog.db
// ---------------------------------------------------------------------------

fn file_sig(p: &Path) -> Option<(u64, SystemTime)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), m.modified().ok()?))
}

async fn open_copy(copy: &Path) -> Result<SqliteConnection, sqlx::Error> {
    SqliteConnectOptions::new()
        .filename(copy)
        .create_if_missing(false)
        .disable_statement_logging()
        .connect()
        .await
}

/// Copies `techlog.db` (+ `-wal`) to `%TEMP%\simfleet-techlog\<source>\` if it
/// changed since the last copy, and opens the COPY. The `-shm` is not copied:
/// SQLite rebuilds it, so we never carry over a half-written index.
pub(crate) async fn open_snapshot(source: TlSource, db: &Path) -> Result<SqliteConnection> {
    // Current copy of each source and the database state it came from.
    static CURRENT: OnceLock<Mutex<HashMap<TlSource, (String, PathBuf)>>> = OnceLock::new();
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    // One copy at a time.
    static BUSY: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    let _busy = BUSY.get_or_init(|| tokio::sync::Mutex::new(())).lock().await;
    let wal = PathBuf::from(format!("{}-wal", db.display()));
    let sig = format!("{:?}|{:?}", file_sig(db), file_sig(&wal));
    // In tests, its own folder: do not overwrite the copy used by the open app. And one
    // per database: tests run at the same time in the same process (one with a
    // test database, another reading which registrations TechLog has).
    let base = if cfg!(test) {
        let tag = db.display().to_string().bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
        std::env::temp_dir().join(format!("simfleet-techlog-test-{}-{tag:08x}", std::process::id()))
    } else {
        std::env::temp_dir().join("simfleet-techlog")
    }
    .join(source.id());
    let current = CURRENT.get_or_init(|| Mutex::new(HashMap::new()));
    let cached = current.lock().ok().and_then(|g| {
        if let Some((_, c)) = g.get(&source).filter(|(s, c)| *s == sig && c.is_file()) {
            return Some(c.clone());
        }
        g.values().find(|(s, c)| *s == sig && c.is_file()).map(|(_, c)| c.clone())
    });
    if let Some(copy) = cached {
        return Ok(open_copy(&copy).await?);
    }
    // (07/11) Each copy goes to its own folder: the previous one may still be open
    // and overwriting it broke its reading. Also the database and its WAL are copied in
    // two steps and, if TechLog writes between them, the result is inconsistent: it is
    // checked before use and repeated.
    const TRIES: u32 = 5;
    for attempt in 1..=TRIES {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = base.join(format!("{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let copy = dir.join("techlog.db");
        std::fs::copy(db, &copy).with_context(|| format!("copiando {}", db.display()))?;
        if wal.is_file() {
            if let Err(e) = std::fs::copy(&wal, dir.join("techlog.db-wal")) {
                tracing::debug!(target: "techlog", "WAL of {}: {e}", source.id());
            }
        }
        let mut conn = open_copy(&copy).await?;
        let check: Result<String, _> = sqlx::query_scalar("PRAGMA quick_check(1)").fetch_one(&mut conn).await;
        if check.as_deref().is_ok_and(|c| c == "ok") {
            if let Ok(mut g) = current.lock() {
                g.insert(source, (sig, copy));
            }
            drop_old_copies(&base, &dir);
            return Ok(conn);
        }
        conn.close().await.ok();
        let _ = std::fs::remove_dir_all(&dir);
        tracing::debug!(target: "techlog", "copy of {} is inconsistent (attempt {attempt})", source.id());
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    Err(anyhow!("copy of {} is inconsistent", db.display()))
}

/// The previous copies. The most recent ones are kept: someone may still be
/// reading them and they get removed in a later pass.
fn drop_old_copies(base: &Path, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(base) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if path == keep || age.is_none_or(|a| a < Duration::from_secs(5)) {
            continue;
        }
        let _ = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
    }
}

// ---------------------------------------------------------------------------
// Unified view consumed by the front end (Hangar / FlightBook)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlDispatch {
    /// "GO" | "GO_MEL" | "NO_GO"
    pub status: String,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlDefect {
    pub id: i64,
    pub ata: i64,
    pub title: String,
    pub detail: Option<String>,
    /// "NoGo" | "A" | "B" | "C" | "D" | …
    pub category: String,
    /// "Open" | "Deferred"
    pub status: String,
    pub mel_id: Option<String>,
    pub position: Option<String>,
    pub raised_utc: Option<String>,
    pub deferred_until: Option<String>,
    /// Latest date it can be deferred to (live only).
    pub latest_deferral: Option<String>,
    pub can_defer: bool,
    pub failure: Option<String>,
    pub placard: Option<String>,
    pub restrictions: Option<String>,
    /// (06/11) TechLog 1.2: the defect's written report.
    pub report: Option<String>,
    /// (06/11) TechLog 1.2: when the spare part arrives (live only).
    pub parts_expected_utc: Option<String>,
    /// (13/11) TechLog 1.3.5: "Performance" | "Non-performance" | "Cabin".
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlPart {
    pub id: i64,
    pub key: String,
    pub name: String,
    pub position: Option<String>,
    pub ata: i64,
    pub system: String,
    /// "life" | "wear" | "cabin"
    pub kind: String,
    pub remaining_pct: f64,
    /// "Ok" | "Degraded" | "Failed"
    pub status: String,
    pub repairs: i64,
    /// (26/10) Below the catalog's "worn" threshold.
    pub worn: bool,
}

/// (26/10) Aircraft counters for the status view (engines and APU).
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TlStats {
    pub block_hours: f64,
    pub landings: f64,
    pub apu_hours: f64,
    pub apu_starts: f64,
    pub eng_hours: Vec<f64>,
    pub eng_cycles: Vec<f64>,
    pub eng_starts: Vec<f64>,
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

impl TlStats {
    pub fn new(block: f64, landings: f64, apu_h: f64, apu_s: f64, eh: &[f64], ec: &[f64], es: &[f64]) -> Self {
        TlStats {
            block_hours: round1(block),
            landings: landings.round(),
            apu_hours: round1(apu_h),
            apu_starts: apu_s.round(),
            eng_hours: eh.iter().map(|v| round1(*v)).collect(),
            eng_cycles: ec.iter().map(|v| v.round()).collect(),
            eng_starts: es.iter().map(|v| v.round()).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TlCondition {
    pub good: usize,
    pub low: usize,
    pub failed: usize,
    /// (20/10) Average remaining life of ALL parts (a failed one counts as 0%).
    pub avg_remaining_pct: f64,
    #[serde(skip)]
    rem_sum: f64,
}

impl TlCondition {
    /// Counts a part: its state and its remaining life for the average.
    pub fn count(&mut self, status: &str, low: bool, remaining_pct: f64) {
        if status == "Failed" {
            self.failed += 1;
        } else if low || status == "Degraded" {
            self.low += 1;
        } else {
            self.good += 1;
        }
        self.rem_sum += if status == "Failed" { 0.0 } else { remaining_pct.clamp(0.0, 100.0) };
        let n = (self.good + self.low + self.failed) as f64;
        self.avg_remaining_pct = (self.rem_sum / n * 10.0).round() / 10.0;
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlConsumable {
    pub key: String,
    pub position: Option<String>,
    pub name: String,
    pub unit: String,
    pub level: f64,
    pub capacity: f64,
    pub min_dispatch: f64,
    pub low: f64,
    pub fills: bool,
    /// "ok" | "low" | "below_min"
    pub status: String,
    /// Value for `POST /api/service`.
    pub service_kind: String,
    pub service_label: String,
    /// (23/10) The level is tracked by the sim's aircraft and TechLog only follows it
    /// (Fenix TechLog 2.2: engine oil): there is nothing to fill in.
    pub follows_sim: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlCheck {
    pub key: String,
    pub name: String,
    pub last_done_utc: Option<String>,
    pub due_utc: Option<String>,
    pub overdue: bool,
    pub hours_left: Option<f64>,
    /// (13/11) TechLog 1.3.5: it is a heavy check (A-check, C-check).
    pub heavy: bool,
    /// (13/11) Labor hours the check takes.
    pub work_hours: Option<f64>,
    /// (13/11) Interval in flight hours.
    pub interval_fh: Option<f64>,
    /// (13/11) Interval in cycles.
    pub interval_fc: Option<f64>,
    /// (13/11) Interval in days.
    pub interval_days: Option<i64>,
    /// (13/11) Due by flight hours.
    pub due_fh: Option<f64>,
    /// (13/11) Due by cycles.
    pub due_fc: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TechLogAircraft {
    pub source: TlSource,
    pub app_name: String,
    /// TechLog tablet page (open in the browser).
    pub tablet_url: String,
    /// TechLog is open (API responding).
    pub running: bool,
    /// This aircraft is the ACTIVE one in TechLog and it is open → actions possible.
    pub active: bool,
    pub airframe_id: i64,
    pub registration: String,
    pub variant: String,
    pub engine: String,
    pub maintenance: String,
    pub flight_hours: f64,
    pub cycles: f64,
    pub egt_margin_c: Vec<f64>,
    pub dispatch: TlDispatch,
    /// (29/11) The dispatch once the orders waiting for the sim are applied
    /// (only when some are queued): a NO-GO whose fixes are queued can be
    /// launched without the warning; TechLog applies them when the sim opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatch_pending: Option<TlDispatch>,
    pub defects: Vec<TlDefect>,
    /// Only worn parts (below the "worn" threshold), degraded or failed.
    pub parts: Vec<TlPart>,
    /// (26/10) All parts (status view: engines, wheels, systems).
    pub all_parts: Vec<TlPart>,
    /// (26/10) Hours, cycles and starts per engine; APU, block, landings.
    pub stats: TlStats,
    pub condition: TlCondition,
    pub consumables: Vec<TlConsumable>,
    pub checks: Vec<TlCheck>,
    pub last_seen_utc: Option<String>,
    /// (24/10) Why an order would now be queued: `sim_closed` |
    /// `not_loaded` | `not_parked`. `None`: orders go out right away.
    pub order_wait: Option<String>,
    /// (24/10) Work in progress in TechLog (realistic times): it is charged when
    /// it finishes.
    pub pending_work: Option<String>,
    /// (06/11) What the unified TechLog adds. `None` in the old apps
    /// and in SimFleet's Tech Log.
    pub extras: Option<TlExtras>,
}

// ---------------------------------------------------------------------------
// Reading from the database (TechLog closed or aircraft not active)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Counters {
    flight_hours: f64,
    block_hours: f64,
    cycles: f64,
    landings: f64,
    pax_cycles: f64,
    eng_hours: Vec<f64>,
    eng_cycles: Vec<f64>,
    eng_starts: Vec<f64>,
    apu_hours: f64,
    apu_starts: f64,
    rev_deploys: Vec<f64>,
    wear_extra: HashMap<String, f64>,
}

impl Counters {
    /// Same as TechLog's `Counters.WearValue`.
    fn wear_value(&self, basis: &str, engine: usize, now: DateTime<Utc>) -> f64 {
        let e = engine.clamp(1, 2) - 1;
        let at = |v: &Vec<f64>| v.get(e).copied().unwrap_or(0.0);
        let (value, enum_name) = match basis {
            "flightHours" => (self.flight_hours, "FlightHours"),
            "blockHours" => (self.block_hours, "BlockHours"),
            "cycles" => (self.cycles, "Cycles"),
            "landings" => (self.landings, "Landings"),
            "paxCycles" => (self.pax_cycles, "PaxCycles"),
            "engHours" => (at(&self.eng_hours), "EngHours"),
            "engCycles" => (at(&self.eng_cycles), "EngCycles"),
            "engStarts" => (at(&self.eng_starts), "EngStarts"),
            "apuHours" => (self.apu_hours, "ApuHours"),
            "apuStarts" => (self.apu_starts, "ApuStarts"),
            "revDeploys" => (at(&self.rev_deploys), "RevDeploys"),
            "days" => {
                let epoch = DateTime::parse_from_rfc3339("2000-01-01T00:00:00Z")
                    .map(|d| d.with_timezone(&Utc))
                    .unwrap_or(now);
                return (now - epoch).num_seconds() as f64 / 86_400.0;
            }
            _ => (self.flight_hours, "FlightHours"),
        };
        value
            + self
                .wear_extra
                .get(&format!("{enum_name}:{}", e + 1))
                .copied()
                .unwrap_or(0.0)
    }
}

fn engine_index(position: Option<&str>) -> usize {
    position
        .and_then(|p| p.chars().next())
        .and_then(|c| c.to_digit(10))
        .map(|d| (d as usize).clamp(1, 2))
        .unwrap_or(1)
}

pub(crate) fn opt_str(row: &sqlx::sqlite::SqliteRow, col: &str) -> Option<String> {
    row.try_get::<Option<String>, _>(col)
        .ok()
        .flatten()
        .filter(|s| !s.is_empty() && s != "null")
}

/// (29/11) What the orders waiting for the sim will fix.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PendingCover {
    /// "callMaintenance": every defect.
    pub all: bool,
    /// "deferAll": every defect that may be deferred.
    pub defer_all: bool,
    pub fixed: std::collections::HashSet<i64>,
    pub deferred: std::collections::HashSet<i64>,
    pub checks: std::collections::HashSet<String>,
}

impl PendingCover {
    pub fn is_empty(&self) -> bool {
        *self == PendingCover::default()
    }

    fn add(&mut self, action: &str, req: &serde_json::Value) {
        let id = req.get("id").and_then(serde_json::Value::as_i64);
        match action {
            "callMaintenance" => self.all = true,
            "deferAll" => self.defer_all = true,
            "fix" => self.fixed.extend(id),
            "defer" => self.deferred.extend(id),
            "check" => {
                if let Some(k) = req.get("key").and_then(serde_json::Value::as_str) {
                    self.checks.insert(k.to_string());
                }
            }
            _ => {}
        }
    }
}

/// The orders waiting for the sim for this aircraft.
pub async fn pending_cover(pool: &SqlitePool, registration: &str) -> Result<PendingCover> {
    let rows = sqlx::query("SELECT action, request FROM techlog_pending WHERE status = 'pending' AND registration = ?1")
        .bind(airframe_reg(registration))
        .fetch_all(pool)
        .await?;
    let mut cover = PendingCover::default();
    for r in &rows {
        let action: String = r.try_get("action").unwrap_or_default();
        let req: serde_json::Value =
            serde_json::from_str(&r.try_get::<String, _>("request").unwrap_or_default()).unwrap_or_default();
        cover.add(&action, &req);
    }
    Ok(cover)
}

/// The dispatch once the queued orders are applied. A "<check> overdue"
/// defect is covered by that check being queued.
pub fn dispatch_after(defects: &[TlDefect], checks: &[TlCheck], cover: &PendingCover) -> TlDispatch {
    let queued_check = |title: &str| {
        let t = title.to_lowercase();
        t.ends_with("overdue")
            && checks
                .iter()
                .filter(|c| cover.checks.contains(&c.key))
                .any(|c| !c.name.is_empty() && t.starts_with(&c.name.to_lowercase()))
    };
    let left: Vec<TlDefect> = defects
        .iter()
        .filter(|d| !(cover.all || cover.fixed.contains(&d.id) || queued_check(&d.title)))
        .map(|d| {
            let mut d = d.clone();
            if d.status == "Open" && d.category != "NoGo" && (cover.defer_all || cover.deferred.contains(&d.id)) {
                d.status = "Deferred".into();
            }
            d
        })
        .collect();
    dispatch_of(&left)
}

/// The dispatch the open and deferred defects alone give.
pub fn dispatch_of_defects(defects: &[TlDefect]) -> TlDispatch {
    dispatch_of(defects)
}

fn dispatch_of(defects: &[TlDefect]) -> TlDispatch {
    let mut reasons = Vec::new();
    for d in defects.iter().filter(|d| d.status == "Open" && d.category == "NoGo") {
        reasons.push(format!("NO-GO: {}", d.title));
    }
    for d in defects.iter().filter(|d| d.status == "Open" && d.category != "NoGo") {
        reasons.push(format!("Open, fix or defer: {}", d.title));
    }
    if !reasons.is_empty() {
        return TlDispatch { status: "NO_GO".into(), reasons };
    }
    let deferred = defects.iter().filter(|d| d.status == "Deferred").count();
    if deferred == 0 {
        TlDispatch { status: "GO".into(), reasons }
    } else {
        TlDispatch {
            status: "GO_MEL".into(),
            reasons: vec![format!("{deferred} item(s) deferred under the MEL")],
        }
    }
}

fn parse_utc(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc))
}

/// Aircraft record read from the database.
struct DbAirframe {
    id: i64,
    /// (06/11) `fenix-a32x`, `pmdg-737`… The old apps do not have it.
    family: Option<String>,
    created_utc: Option<String>,
    registration: String,
    variant: String,
    engine: String,
    maintenance: String,
    counters: Counters,
    consumables: HashMap<String, f64>,
    egt_margin: Vec<f64>,
    last_seen_utc: Option<String>,
}

async fn db_airframes(conn: &mut SqliteConnection) -> Result<Vec<DbAirframe>> {
    let rows = sqlx::query("SELECT * FROM airframe").fetch_all(&mut *conn).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let counters: Counters = opt_str(r, "counters")
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            let consumables: HashMap<String, f64> = opt_str(r, "consumables")
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            let egt_margin = opt_str(r, "health")
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| {
                    v.get("egtMarginC").and_then(|a| {
                        a.as_array()
                            .map(|a| a.iter().filter_map(|x| x.as_f64()).collect::<Vec<_>>())
                    })
                })
                .unwrap_or_default();
            DbAirframe {
                id: r.try_get("id").unwrap_or(0),
                family: opt_str(r, "family"),
                created_utc: opt_str(r, "created_utc"),
                registration: opt_str(r, "registration").unwrap_or_default(),
                variant: opt_str(r, "variant").unwrap_or_default(),
                engine: opt_str(r, "engine").unwrap_or_default(),
                maintenance: opt_str(r, "maintenance").unwrap_or_else(|| "standard".into()),
                counters,
                consumables,
                egt_margin,
                last_seen_utc: opt_str(r, "last_seen_utc"),
            }
        })
        .collect())
}

/// (06/11) Text of a defect report. TechLog stores it as JSON and does not
/// document its shape: its texts are shown, whatever the structure.
fn report_text(report: &Value) -> Option<String> {
    fn collect<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
        match v {
            Value::String(s) if !s.trim().is_empty() => out.push(s.trim()),
            Value::Array(a) => a.iter().for_each(|x| collect(x, out)),
            Value::Object(o) => o.values().for_each(|x| collect(x, out)),
            _ => {}
        }
    }
    let mut parts = Vec::new();
    collect(report, &mut parts);
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// (06/11) The aircraft of a source: the unified app stores all families
/// in one database; in an old app they are all its own.
async fn airframes_of(conn: &mut SqliteConnection, source: TlSource) -> Result<Vec<DbAirframe>> {
    let mut all = db_airframes(conn).await?;
    all.retain(|a| a.family.as_deref().is_none_or(|f| TlSource::of_family(f) == source));
    Ok(all)
}

async fn settings_json(conn: &mut SqliteConnection) -> Value {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM setting WHERE key='settings'")
        .fetch_optional(&mut *conn)
        .await
        .ok()
        .flatten();
    raw.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
}

/// Life and cabin wear rates of an airframe. TechLog 2.x keeps them per
/// airframe (`wear-rates:<id>` = "life|cabin"); older versions only have the
/// global ones.
async fn wear_rates(conn: &mut SqliteConnection, airframe_id: i64) -> (f64, f64) {
    let own: Option<String> = sqlx::query_scalar("SELECT value FROM setting WHERE key = ?1")
        .bind(format!("wear-rates:{airframe_id}"))
        .fetch_optional(&mut *conn)
        .await
        .ok()
        .flatten();
    if let Some((life, cabin)) = own.as_deref().and_then(|v| v.split_once('|')) {
        if let (Ok(life), Ok(cabin)) = (life.trim().parse::<f64>(), cabin.trim().parse::<f64>()) {
            return (life, cabin);
        }
    }
    let v = settings_json(conn).await;
    (
        v.get("wearRate").and_then(|x| x.as_f64()).unwrap_or(3.0),
        v.get("cabinWearRate").and_then(|x| x.as_f64()).unwrap_or(2.0),
    )
}

async fn aircraft_from_db(
    source: TlSource,
    dir: &Path,
    db: &Path,
    reg_norm: &str,
) -> Result<Option<TechLogAircraft>> {
    let mut conn = open_snapshot(source, db).await?;
    let airframes = airframes_of(&mut conn, source).await?;
    let Some(a) = airframes
        .into_iter()
        .find(|a| airframe_reg(&a.registration) == reg_norm)
    else {
        conn.close().await.ok();
        return Ok(None);
    };
    let cat = catalog_for(dir, source, a.family.as_deref(), &a.variant);
    let (rate, cabin_rate) = wear_rates(&mut conn, a.id).await;
    let extras = match a.family.as_deref() {
        Some(family) => Some(TlExtras {
            family_label: family_label(family),
            maintenance_by: s(&settings_json(&mut conn).await, "maintenanceBy"),
            ..TlExtras::default()
        }),
        None => None,
    };
    let now = Utc::now();

    // Open and deferred defects.
    let defect_rows = sqlx::query(
        "SELECT * FROM defect WHERE airframe_id = ?1 AND status IN ('Open','Deferred') ORDER BY raised_utc",
    )
    .bind(a.id)
    .fetch_all(&mut conn)
    .await?;
    let defects: Vec<TlDefect> = defect_rows
        .iter()
        .map(|r| {
            let category = opt_str(r, "category").unwrap_or_default();
            TlDefect {
                id: r.try_get("id").unwrap_or(0),
                ata: r.try_get("ata").unwrap_or(0),
                title: opt_str(r, "title").unwrap_or_default(),
                detail: opt_str(r, "detail"),
                can_defer: category != "NoGo",
                category,
                status: opt_str(r, "status").unwrap_or_default(),
                mel_id: opt_str(r, "mel_id"),
                position: opt_str(r, "position"),
                raised_utc: opt_str(r, "raised_utc"),
                deferred_until: opt_str(r, "deferred_until"),
                latest_deferral: None,
                failure: opt_str(r, "active_failure").or_else(|| opt_str(r, "deferred_failure")),
                placard: opt_str(r, "placard"),
                restrictions: opt_str(r, "restrictions"),
                report: opt_str(r, "report")
                    .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                    .as_ref()
                    .and_then(report_text),
                parts_expected_utc: None,
                label: opt_str(r, "label"),
            }
        })
        .collect();

    // Parts: % remaining using TechLog's formula.
    let part_rows = sqlx::query("SELECT * FROM component WHERE airframe_id = ?1")
        .bind(a.id)
        .fetch_all(&mut conn)
        .await?;
    let worn_below = cat.limits.common.worn_below_pct;
    let mut condition = TlCondition::default();
    let mut all_parts = Vec::new();
    for r in &part_rows {
        let key = opt_str(r, "key").unwrap_or_default();
        let Some(def) = cat.component(&key) else {
            continue;
        };
        let position = opt_str(r, "position");
        let status = opt_str(r, "status").unwrap_or_else(|| "Ok".into());
        let kind = def.kind.clone().unwrap_or_else(|| "life".into());
        let remaining = if kind == "wear" {
            100.0 - r.try_get::<f64, _>("wear").unwrap_or(0.0)
        } else {
            let life: f64 = r.try_get("life").unwrap_or(def.life);
            let basis_at: f64 = r.try_get("basis_at_install").unwrap_or(0.0);
            let rr = if kind == "cabin" { cabin_rate } else { rate };
            let span = life / rr.max(0.05);
            let used = a.counters.wear_value(
                def.basis.as_deref().unwrap_or("flightHours"),
                engine_index(position.as_deref()),
                now,
            ) - basis_at;
            if span <= 0.0 {
                0.0
            } else {
                100.0 * (1.0 - used / span)
            }
        }
        .clamp(0.0, 100.0);
        condition.count(&status, remaining < worn_below, remaining);
        let pos_label = position.clone().unwrap_or_default();
        all_parts.push(TlPart {
            id: r.try_get("id").unwrap_or(0),
            key: key.clone(),
            name: def.name.replace("{pos}", &pos_label).trim().to_string(),
            position,
            ata: def.ata,
            system: def.system.clone().unwrap_or_default(),
            kind,
            remaining_pct: (remaining * 10.0).round() / 10.0,
            worn: remaining < worn_below,
            status,
            repairs: r.try_get("repairs").unwrap_or(0),
        });
    }
    all_parts.sort_by(|x, y| x.remaining_pct.total_cmp(&y.remaining_pct));
    let parts: Vec<TlPart> = all_parts.iter().filter(|p| p.status != "Ok" || p.worn).cloned().collect();
    let c = &a.counters;
    let stats = TlStats::new(
        c.block_hours,
        c.landings,
        c.apu_hours,
        c.apu_starts,
        &c.eng_hours,
        &c.eng_cycles,
        &c.eng_starts,
    );

    // Consumables.
    let mut consumables = Vec::new();
    for c in &cat.consumables {
        let positions = c.positions.clone().unwrap_or_else(|| vec![String::new()]);
        for p in positions {
            let ck = if p.is_empty() { c.key.clone() } else { format!("{}:{p}", c.key) };
            let cap = c.capacity(&a.engine);
            let level = a.consumables.get(&ck).copied().unwrap_or(if c.fills { 0.0 } else { cap });
            let (min, low) = (c.min_dispatch(&a.engine), c.low(&a.engine));
            // Same thresholds as TechLog: for tanks that FILL UP
            // (waste) the NO-GO is exceeding their dispatch maximum.
            let status = if c.fills {
                if min > 0.0 && level >= min {
                    "below_min"
                } else if low > 0.0 && level >= low {
                    "low"
                } else {
                    "ok"
                }
            } else if level < min {
                "below_min"
            } else if level < low.max(min + (cap - min) * 0.25) {
                "low"
            } else {
                "ok"
            };
            consumables.push(TlConsumable {
                key: c.key.clone(),
                position: (!p.is_empty()).then(|| p.clone()),
                name: c.name.replace("{pos}", &p).trim().to_string(),
                unit: c.unit.clone(),
                level: (level * 10.0).round() / 10.0,
                capacity: cap,
                min_dispatch: min,
                low,
                fills: c.fills,
                status: status.into(),
                service_kind: ck,
                service_label: if c.fills { "Empty".into() } else { "Fill".into() },
                follows_sim: c.key == "ENG_OIL" && oil_follows_sim(source, dir),
            });
        }
    }

    // Checks.
    let check_rows = sqlx::query("SELECT * FROM check_record WHERE airframe_id = ?1")
        .bind(a.id)
        .fetch_all(&mut conn)
        .await?;
    let checks = cat
        .limits
        .checks
        .iter()
        .map(|def| {
            let row = check_rows
                .iter()
                .find(|r| opt_str(r, "key").as_deref() == Some(def.key.as_str()));
            let last = row.and_then(|r| opt_str(r, "last_done_utc"));
            let last_fh: f64 = row.and_then(|r| r.try_get("last_done_fh").ok()).unwrap_or(0.0);
            let last_fc: f64 = row.and_then(|r| r.try_get("last_done_fc").ok()).unwrap_or(0.0);
            let interval_h = def.days.map(|d| d * 24.0).or(def.hours);
            let due = last
                .as_deref()
                .and_then(parse_utc)
                .zip(interval_h)
                .map(|(t, h)| t + chrono::Duration::minutes((h * 60.0) as i64));
            let mut left: Option<f64> = due.map(|d| (d - now).num_minutes() as f64 / 60.0);
            if let Some(fh) = def.flight_hours {
                let l = last_fh + fh - a.counters.flight_hours;
                left = Some(left.map_or(l, |x| x.min(l)));
            }
            let fc_over = def
                .cycles
                .is_some_and(|fc| a.counters.cycles >= last_fc + fc);
            TlCheck {
                key: def.key.clone(),
                name: def.name.clone(),
                last_done_utc: last,
                due_utc: due.map(|d| d.to_rfc3339()),
                overdue: left.is_some_and(|l| l <= 0.0) || fc_over,
                hours_left: left.map(|l| (l * 10.0).round() / 10.0),
                heavy: false,
                work_hours: None,
                interval_fh: def.flight_hours,
                interval_fc: def.cycles,
                interval_days: def.days.map(|d| d as i64),
                due_fh: def.flight_hours.map(|fh| last_fh + fh),
                due_fc: def.cycles.map(|fc| last_fc + fc),
            }
        })
        .collect();
    conn.close().await.ok();

    Ok(Some(TechLogAircraft {
        source,
        app_name: source.app_name().into(),
        tablet_url: format!("{}/", source.base_url()),
        running: false,
        active: false,
        airframe_id: a.id,
        registration: a.registration.clone(),
        variant: a.variant,
        engine: a.engine,
        maintenance: a.maintenance,
        flight_hours: (a.counters.flight_hours * 10.0).round() / 10.0,
        cycles: a.counters.cycles,
        egt_margin_c: a.egt_margin,
        dispatch: dispatch_of(&defects),
        dispatch_pending: None,
        defects,
        parts,
        all_parts,
        stats,
        condition,
        consumables,
        checks,
        extras,
        last_seen_utc: a.last_seen_utc,
        order_wait: Some("sim_closed".into()),
        pending_work: None,
    }))
}

// ---------------------------------------------------------------------------
// Live API
// ---------------------------------------------------------------------------

fn http() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(6))
            .no_proxy()
            .build()
            .unwrap_or_default()
    })
}

pub(crate) async fn api_get(source: TlSource, path: &str) -> Result<Value> {
    let r = http()
        .get(format!("{}{path}", source.base_url()))
        .timeout(Duration::from_secs(4))
        .send()
        .await?
        .error_for_status()?;
    Ok(r.json().await?)
}

/// (01/11) Plain text from the API (a flight's log).
pub(crate) async fn api_get_text(source: TlSource, path: &str) -> Result<String> {
    let r = http()
        .get(format!("{}{path}", source.base_url()))
        .timeout(Duration::from_secs(6))
        .send()
        .await?
        .error_for_status()?;
    Ok(r.text().await?)
}

pub(crate) async fn api_post(source: TlSource, path: &str, body: Option<Value>) -> Result<(bool, String)> {
    let mut req = http()
        .post(format!("{}{path}", source.base_url()))
        .header("X-TechLog", "1");
    req = match body {
        Some(b) => req.json(&b),
        None => req.header("Content-Type", "application/json").body("{}"),
    };
    let r = req.send().await?;
    let status = r.status();
    let v: Value = r.json().await.unwrap_or(Value::Null);
    let ok = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(status.is_success());
    let msg = v
        .get("message")
        .and_then(|x| x.as_str())
        .unwrap_or_default()
        .to_string();
    Ok((ok, msg))
}

/// (06/11) The unified app's window answers `{"engine":false}` while its
/// engine has not started: without it there is no state, orders or events yet.
fn ping_ready(ping: &Value) -> bool {
    ping.get("engine").and_then(|x| x.as_bool()) != Some(false)
}

pub async fn is_running(source: TlSource) -> bool {
    api_get(source, "/api/ping").await.is_ok_and(|ping| ping_ready(&ping))
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k)
        .and_then(|x| x.as_str())
        .filter(|x| !x.is_empty())
        .map(|x| x.to_string())
}
fn f(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0)
}

/// State of the ACTIVE aircraft from the API (TechLog's exact figures).
async fn aircraft_live(source: TlSource, state: &Value) -> Result<TechLogAircraft> {
    let af = state.get("airframe").cloned().unwrap_or(Value::Null);
    let comps = api_get(source, "/api/components").await.unwrap_or(Value::Null);
    let cons = api_get(source, "/api/consumables").await.unwrap_or(Value::Null);
    let arr = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let defects: Vec<TlDefect> = arr(state.get("defects").unwrap_or(&Value::Null))
        .iter()
        .filter(|d| matches!(s(d, "status").as_deref(), Some("Open") | Some("Deferred")))
        .map(|d| TlDefect {
            id: d.get("id").and_then(|x| x.as_i64()).unwrap_or(0),
            ata: d.get("ata").and_then(|x| x.as_i64()).unwrap_or(0),
            title: s(d, "title").unwrap_or_default(),
            detail: s(d, "detail"),
            // The API gives "NO-GO" or the letter ("A".."D"); the database, "NoGo" or the letter.
            category: match s(d, "category").unwrap_or_default().as_str() {
                "NO-GO" | "NoGo" => "NoGo".to_string(),
                other => other.to_string(),
            },
            status: s(d, "status").unwrap_or_default(),
            mel_id: s(d, "melId"),
            position: s(d, "position"),
            raised_utc: s(d, "raisedUtc"),
            deferred_until: s(d, "deferredUntil"),
            latest_deferral: s(d, "latestDeferral"),
            can_defer: d.get("canDefer").and_then(|x| x.as_bool()).unwrap_or(false),
            failure: s(d, "fenixFailureName").or_else(|| s(d, "fenixFailure")),
            placard: s(d, "placard"),
            restrictions: s(d, "restrictions"),
            report: d.get("report").and_then(report_text),
            parts_expected_utc: s(d, "partsExpectedUtc"),
            label: s(d, "label"),
        })
        .collect();
    let mut condition = TlCondition::default();
    let mut all_parts: Vec<TlPart> = Vec::new();
    for c in arr(&comps) {
        let status = s(&c, "status").unwrap_or_else(|| "Ok".into());
        let remaining = f(&c, "remainingPct");
        let worn = c.get("worn").and_then(|x| x.as_bool()).unwrap_or(false);
        condition.count(&status, worn, remaining);
        all_parts.push(TlPart {
            id: c.get("id").and_then(|x| x.as_i64()).unwrap_or(0),
            key: s(&c, "key").unwrap_or_default(),
            name: s(&c, "name").unwrap_or_default(),
            position: s(&c, "position"),
            ata: c.get("ata").and_then(|x| x.as_i64()).unwrap_or(0),
            system: s(&c, "system").unwrap_or_default(),
            kind: s(&c, "kind").unwrap_or_else(|| "Life".into()).to_lowercase(),
            remaining_pct: (remaining * 10.0).round() / 10.0,
            worn,
            status,
            repairs: c.get("repairs").and_then(|x| x.as_i64()).unwrap_or(0),
        });
    }
    all_parts.sort_by(|x, y| x.remaining_pct.total_cmp(&y.remaining_pct));
    let parts: Vec<TlPart> = all_parts.iter().filter(|p| p.status != "Ok" || p.worn).cloned().collect();
    // Counters: the API's airframe carries those from the database (`counters`) or
    // loose in it; whatever is missing stays at 0.
    let counters: Counters = af
        .get("counters")
        .and_then(|c| serde_json::from_value(c.clone()).ok())
        .or_else(|| serde_json::from_value(af.clone()).ok())
        .unwrap_or_default();
    let stats = TlStats::new(
        counters.block_hours,
        counters.landings,
        counters.apu_hours,
        counters.apu_starts,
        &counters.eng_hours,
        &counters.eng_cycles,
        &counters.eng_starts,
    );
    let consumables = arr(&cons)
        .iter()
        .map(|c| {
            // TechLog: "NO-GO" | "LOW" | "SERVICE SOON" | "OK".
            let raw = s(c, "status").unwrap_or_default().to_uppercase();
            let status = if raw == "NO-GO" {
                "below_min"
            } else if raw == "LOW" || raw == "SERVICE SOON" {
                "low"
            } else {
                "ok"
            };
            TlConsumable {
                key: s(c, "key").unwrap_or_default(),
                position: s(c, "position"),
                name: s(c, "name").unwrap_or_default(),
                unit: s(c, "unit").unwrap_or_default(),
                level: (f(c, "level") * 10.0).round() / 10.0,
                capacity: f(c, "capacity"),
                min_dispatch: f(c, "minDispatch"),
                low: f(c, "low"),
                fills: c.get("fills").and_then(|x| x.as_bool()).unwrap_or(false),
                status: status.into(),
                service_kind: s(c, "serviceKind").unwrap_or_default(),
                service_label: s(c, "serviceLabel").unwrap_or_else(|| "Fill".into()),
                follows_sim: c.get("followsFenix").and_then(|x| x.as_bool()).unwrap_or_else(|| {
                    s(c, "key").as_deref() == Some("ENG_OIL")
                        && install_dir(source).is_some_and(|d| oil_follows_sim(source, &d))
                }),
            }
        })
        .collect();
    let checks = arr(state.get("checks").unwrap_or(&Value::Null))
        .iter()
        .map(|c| TlCheck {
            key: s(c, "key").unwrap_or_default(),
            name: s(c, "name").unwrap_or_default(),
            last_done_utc: s(c, "lastDoneUtc"),
            due_utc: s(c, "dueUtc"),
            overdue: c.get("overdue").and_then(|x| x.as_bool()).unwrap_or(false),
            hours_left: c.get("hoursLeft").and_then(|x| x.as_f64()),
            heavy: c.get("heavy").and_then(|x| x.as_bool()).unwrap_or(false),
            work_hours: c.get("workHours").and_then(|x| x.as_f64()),
            interval_fh: c.get("intervalFh").and_then(|x| x.as_f64()),
            interval_fc: c.get("intervalFc").and_then(|x| x.as_f64()),
            interval_days: c.get("intervalDays").and_then(|x| x.as_i64()),
            due_fh: c.get("dueFh").and_then(|x| x.as_f64()),
            due_fc: c.get("dueFc").and_then(|x| x.as_f64()),
        })
        .collect();
    let dispatch = state
        .get("dispatch")
        .map(|d| TlDispatch {
            status: s(d, "status").unwrap_or_else(|| "GO".into()),
            reasons: d
                .get("reasons")
                .and_then(|r| r.as_array())
                .map(|r| r.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default(),
        })
        .unwrap_or_else(|| dispatch_of(&defects));
    Ok(TechLogAircraft {
        source,
        app_name: source.app_name().into(),
        tablet_url: format!("{}/", source.base_url()),
        running: true,
        active: true,
        airframe_id: af.get("id").and_then(|x| x.as_i64()).unwrap_or(0),
        registration: s(&af, "registration").unwrap_or_default(),
        variant: s(&af, "variant").unwrap_or_default(),
        engine: s(&af, "engine").unwrap_or_default(),
        maintenance: s(&af, "maintenance").unwrap_or_else(|| "standard".into()),
        flight_hours: (f(&af, "flightHours") * 10.0).round() / 10.0,
        cycles: f(&af, "cycles"),
        egt_margin_c: af
            .get("egtMarginC")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_f64()).collect())
            .unwrap_or_default(),
        dispatch,
        dispatch_pending: None,
        defects,
        parts,
        all_parts,
        stats,
        condition,
        consumables,
        checks,
        extras: s(&af, "family").map(|family| {
            let engine_load = af.get("engineLoad").and_then(|el| {
                Some(TlEngineLoad {
                    charged_pct: el.get("chargedPct")
                        .and_then(|a| a.as_array())
                        .map(|a| a.iter().filter_map(|x| x.as_f64()).collect())
                        .unwrap_or_default(),
                    last_flight_id: el.get("lastFlightId").and_then(|x| x.as_i64()),
                    last_takeoff: s(el, "lastTakeoff"),
                    last_flight_parts: el.get("lastFlightParts")
                        .and_then(|a| a.as_array())
                        .map(|a| a.iter().filter_map(|p| {
                            Some(TlEngineLoadPart {
                                item: s(p, "item")?,
                                pct: p.get("pct").and_then(|x| x.as_f64()).unwrap_or(0.0),
                            })
                        }).collect())
                        .unwrap_or_default(),
                })
            });
            TlExtras {
                family_label: s(&af, "familyLabel").or_else(|| family_label(&family)),
                maintenance_by: state
                    .get("airlineMaintenance")
                    .and_then(|x| x.as_bool())
                    .map(|by_airline| if by_airline { "airline" } else { "pilot" }.to_string()),
                fuel_factor_pct: af.pointer("/performance/fuelFactorPct").and_then(|x| x.as_f64()),
                simbrief_factor: af.get("performance").and_then(|p| s(p, "simBrief")),
                systems_fh_per_failure: state.pointer("/reliability/systemsFhPerFailure").and_then(|x| x.as_f64()),
                cabin_fh_per_failure: state.pointer("/reliability/cabinFhPerFailure").and_then(|x| x.as_f64()),
                freighter: af.get("freighter").and_then(|x| x.as_bool()).unwrap_or(false),
                origin: s(&af, "origin"),
                flight_count: af.get("flightCount").and_then(|x| x.as_i64()),
                llp_cycles: af.get("llpCycles").and_then(|x| x.as_f64()),
                thrust_loss_pct: af.pointer("/performance/thrustLossPct")
                    .and_then(|a| a.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_f64()).collect())
                    .unwrap_or_default(),
                nav_cycle: s(state, "navCycle"),
                capabilities: state.get("aircraft")
                    .and_then(|a| a.get("capabilities"))
                    .and_then(|c| c.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                    .unwrap_or_default(),
                conditions: state.get("conditions")
                    .and_then(|c| c.as_array())
                    .cloned()
                    .unwrap_or_default(),
                engine_load,
            }
        }),
        last_seen_utc: None,
        order_wait: match readiness_of(state, &airframe_reg(&s(&af, "registration").unwrap_or_default())) {
            Readiness::Ready => None,
            Readiness::Waiting(why) => Some(why.into()),
        },
        pending_work: s(state, "pendingWork").filter(|w| !w.trim().is_empty()),
    })
}

/// (26/10) Counters of an aircraft from TechLog's database (read-only).
async fn db_stats(source: TlSource, dir: &Path, reg_norm: &str) -> Option<TlStats> {
    let db = db_path(source, dir)?;
    let mut conn = open_snapshot(source, &db).await.ok()?;
    let a = airframes_of(&mut conn, source)
        .await
        .ok()?
        .into_iter()
        .find(|a| airframe_reg(&a.registration) == reg_norm);
    conn.close().await.ok();
    let c = a?.counters;
    Some(TlStats::new(
        c.block_hours,
        c.landings,
        c.apu_hours,
        c.apu_starts,
        &c.eng_hours,
        &c.eng_cycles,
        &c.eng_starts,
    ))
}

/// Registration (normalized) of TechLog's active aircraft, if it belongs to this source:
/// the unified app gives a single one for all families.
fn active_reg(source: TlSource, state: &Value) -> Option<String> {
    let af = state.get("airframe")?;
    if s(af, "family").is_some_and(|f| TlSource::of_family(&f) != source) {
        return None;
    }
    s(af, "registration").map(|r| airframe_reg(&r))
}

/// TechLog state of a registration (live if it is the active aircraft of an
/// open TechLog; otherwise, from its read-only database). `None` if no
/// TechLog app knows that aircraft.
pub async fn aircraft(registration: &str) -> Result<Option<TechLogAircraft>> {
    let reg = airframe_reg(registration);
    if reg.is_empty() {
        return Ok(None);
    }
    for source in TlSource::ALL {
        let Some(dir) = install_dir(source) else { continue };
        let running = is_running(source).await;
        let mut live_state = None;
        if running {
            if let Ok(state) = api_get(source, "/api/state").await {
                if active_reg(source, &state).as_deref() == Some(reg.as_str()) {
                    let mut a = aircraft_live(source, &state).await?;
                    // (26/10) No counters in the API: use those from its database.
                    if a.stats.eng_hours.is_empty() {
                        if let Some(st) = db_stats(source, &dir, &reg).await {
                            a.stats = st;
                        }
                    }
                    return Ok(Some(a));
                }
                live_state = Some(state);
            }
        }
        if let Some(db) = db_path(source, &dir) {
            if let Some(mut a) = aircraft_from_db(source, &dir, &db, &reg).await? {
                a.running = running;
                if let Some(Readiness::Waiting(why)) = live_state.as_ref().map(|st| readiness_of(st, &reg)) {
                    a.order_wait = Some(why.into());
                }
                return Ok(Some(a));
            }
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// (23/10) Fenix cabin — "Cabin" page of Fenix TechLog 2.1
// ---------------------------------------------------------------------------

/// Cabin state that TechLog reads from the Fenix LOADED in the sim (water and
/// waste, doors and slides, lavatories, temperature, pressure, lights and
/// signs). `values` carries TechLog's keys (`cabWaterPct`,
/// `cabDoorD1L`…): booleans arrive as 0/1.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlCabin {
    /// `false` while the Fenix does not yet deliver values (~15 s after loading).
    pub live: bool,
    pub utc: Option<String>,
    /// "Bright" | "Dim1" | "Dim2" | "Off".
    pub lights: Option<String>,
    pub can_set_lights: bool,
    pub can_set_preselect: bool,
    pub values: HashMap<String, f64>,
}

fn parse_cabin(v: &Value) -> TlCabin {
    let values = v
        .get("values")
        .and_then(|x| x.as_object())
        .map(|o| {
            o.iter()
                .filter_map(|(k, x)| {
                    x.as_f64()
                        .or_else(|| x.as_bool().map(|b| if b { 1.0 } else { 0.0 }))
                        .map(|n| (k.clone(), n))
                })
                .collect()
        })
        .unwrap_or_default();
    let flag = |k: &str| v.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
    TlCabin {
        live: flag("live"),
        utc: s(v, "utc"),
        lights: s(v, "lights"),
        can_set_lights: flag("canSetLights"),
        can_set_preselect: flag("canSetPreselect"),
        values,
    }
}

/// Open TechLog app whose ACTIVE aircraft is this registration (the cabin is
/// that of the aircraft loaded in the sim: the aircraft is never switched for this).
pub(crate) async fn active_source_for(reg: &str) -> Option<TlSource> {
    for source in TlSource::ALL {
        if install_dir(source).is_none() || !is_running(source).await {
            continue;
        }
        let Ok(state) = api_get(source, "/api/state").await else { continue };
        if active_reg(source, &state).as_deref() == Some(reg) {
            return Some(source);
        }
    }
    None
}

/// Cabin of a registration. `None` if it is not the active aircraft of an open
/// TechLog or if that TechLog version does not have the page (before 2.1).
pub async fn cabin(registration: &str) -> Result<Option<TlCabin>> {
    let reg = airframe_reg(registration);
    let Some(source) = active_source_for(&reg).await else {
        return Ok(None);
    };
    match api_get(source, "/api/cabin-systems").await {
        Ok(v) => Ok(Some(parse_cabin(&v))),
        Err(e) => {
            tracing::debug!(target: "techlog", "{} has no cabin page: {e}", source.id());
            Ok(None)
        }
    }
}

/// (23/10) Live Fenix readings (TechLog 2.2, `/api/fenix-readings`):
/// groups with label, value, unit and decimals, as TechLog provides them.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlReadingItem {
    pub label: String,
    pub value: Option<f64>,
    pub unit: String,
    pub digits: u32,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlReadingGroup {
    pub name: String,
    pub items: Vec<TlReadingItem>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlReadings {
    /// `false` while the Fenix gives no value.
    pub live: bool,
    pub groups: Vec<TlReadingGroup>,
}

fn parse_readings(v: &Value) -> TlReadings {
    let groups: Vec<TlReadingGroup> = v
        .get("groups")
        .and_then(|g| g.as_array())
        .map(|gs| {
            gs.iter()
                .map(|g| TlReadingGroup {
                    name: s(g, "name").unwrap_or_default(),
                    items: g
                        .get("items")
                        .and_then(|i| i.as_array())
                        .map(|is| {
                            is.iter()
                                .map(|i| TlReadingItem {
                                    label: s(i, "label").unwrap_or_default(),
                                    value: i.get("value").and_then(|x| x.as_f64()),
                                    unit: i.get("unit").and_then(|x| x.as_str()).unwrap_or_default().to_string(),
                                    digits: i.get("digits").and_then(|x| x.as_u64()).unwrap_or(0).min(4) as u32,
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    let live = groups.iter().any(|g| g.items.iter().any(|i| i.value.is_some()));
    TlReadings { live, groups }
}

/// Readings of the loaded Fenix. `None` if that registration is not the active
/// aircraft of an open TechLog or if that version does not have the page (before 2.2).
pub async fn readings(registration: &str) -> Result<Option<TlReadings>> {
    let reg = airframe_reg(registration);
    let Some(source) = active_source_for(&reg).await else {
        return Ok(None);
    };
    match api_get(source, "/api/fenix-readings").await {
        Ok(v) => Ok(Some(parse_readings(&v))),
        Err(e) => {
            tracing::debug!(target: "techlog", "{} has no Fenix readings: {e}", source.id());
            Ok(None)
        }
    }
}

/// Cabin lights ("Bright"/"Dim1"/"Dim2"/"Off") or water pre-select
/// (0–100 in steps of 25) of the loaded Fenix. Only with that aircraft active.
pub async fn cabin_set(registration: &str, control: &str, value: &Value) -> Result<TlActionResult> {
    let reg = airframe_reg(registration);
    let source = active_source_for(&reg)
        .await
        .ok_or_else(|| anyhow!("not_active"))?;
    let (path, body) = match control {
        "lights" => {
            let text = value.as_str().filter(|t| matches!(*t, "Bright" | "Dim1" | "Dim2" | "Off"));
            let text = text.ok_or_else(|| anyhow!("invalid lights"))?;
            ("/api/cabin-systems/lights", serde_json::json!({ "text": text }))
        }
        "preselect" => {
            let n = value.as_i64().filter(|n| (0..=100).contains(n) && n % 25 == 0);
            let n = n.ok_or_else(|| anyhow!("invalid pre-select"))?;
            ("/api/cabin-systems/preselect", serde_json::json!({ "number": n }))
        }
        other => return Err(anyhow!("unknown control: {other}")),
    };
    let (ok, message) = api_post(source, path, Some(body)).await?;
    tracing::info!(target: "techlog", "{} {reg} cabin {control}={value}: ok={ok} {message}", source.id());
    Ok(TlActionResult { ok, message, queued: false })
}

// ---------------------------------------------------------------------------
// Registrations managed by TechLog ("TechLog rules")
// ---------------------------------------------------------------------------

static MANAGED: OnceLock<RwLock<(Option<Instant>, HashMap<String, TlSource>)>> = OnceLock::new();

/// Registrations (normalized) that have an aircraft in any TechLog → SimFleet does not
/// apply its own wear to them. Cached for 60 s.
pub async fn managed_registrations() -> HashMap<String, TlSource> {
    let cell = MANAGED.get_or_init(|| RwLock::new((None, HashMap::new())));
    if let Ok(g) = cell.read() {
        if g.0.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            return g.1.clone();
        }
    }
    let mut map = HashMap::new();
    for source in TlSource::ALL {
        let Some(dir) = install_dir(source) else { continue };
        let Some(db) = db_path(source, &dir) else { continue };
        if let Ok(mut conn) = open_snapshot(source, &db).await {
            if let Ok(afs) = airframes_of(&mut conn, source).await {
                for a in afs {
                    let r = airframe_reg(&a.registration);
                    if !r.is_empty() {
                        map.entry(r).or_insert(source);
                    }
                }
            }
            conn.close().await.ok();
        }
    }
    if let Ok(mut g) = cell.write() {
        *g = (Some(Instant::now()), map.clone());
    }
    map
}

fn invalidate_managed() {
    if let Some(cell) = MANAGED.get() {
        if let Ok(mut g) = cell.write() {
            g.0 = None;
        }
    }
}

// ---------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------
//
// TechLog's API acts on its ACTIVE aircraft. (24/10) An order only goes to
// TechLog with THAT aircraft loaded in the simulator and parked: with the sim
// closed TechLog recorded it in its database, the aircraft never received it and
// SimFleet charged for it anyway. Otherwise it is queued (`techlog_pending`) and goes
// out by itself when you load the aircraft. What TechLog finishes is charged (with
// realistic times, when its `pendingWork` ends). SimFleet no longer opens TechLog nor
// switches its aircraft for an order.

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TlActionRequest {
    pub registration: String,
    /// "fix" | "defer" | "partFix" | "partReplace" | "service" | "check" |
    /// "callMaintenance" | "deferAll"
    pub action: String,
    pub id: Option<i64>,
    pub ids: Option<Vec<i64>>,
    /// Date `YYYY-MM-DD` to defer until.
    pub until: Option<String>,
    /// `serviceKind` of the consumable or key of the check.
    pub key: Option<String>,
    /// (20/10) Order text for the queue ("Repair · Brake 3").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlActionResult {
    pub ok: bool,
    pub message: String,
    /// (20/10) The order was queued (the sim has another aircraft loaded).
    pub queued: bool,
}

/// The app's executable (the same one its `.bat` launches).
fn exe_path(source: TlSource, dir: &Path) -> Option<PathBuf> {
    let name = match source {
        TlSource::Simfleet => return None,
        TlSource::Pmdg if !is_unified(dir) => "PMDGTechLog.exe",
        TlSource::Fenix | TlSource::Pmdg | TlSource::Other => "TechLog.exe",
    };
    [dir.join("app").join(name), dir.join(name)].into_iter().find(|p| p.is_file())
}

/// Opens TechLog minimized and waits for its API to respond. `Ok(false)` if it was
/// already open. There can only be one: if the simulator starts it afterwards,
/// that second copy closes by itself (TechLog uses a mutex per port).
pub async fn launch(source: TlSource) -> Result<bool> {
    if is_running(source).await {
        return Ok(false);
    }
    let dir = install_dir(source).ok_or_else(|| anyhow!("not_installed"))?;
    let exe = exe_path(source, &dir).ok_or_else(|| anyhow!("not_installed"))?;
    // Like a double click: no arguments (except for the test environment's copy).
    let mut args = String::new();
    if let Some(p) = test_override(source, "PORT") {
        args.push_str(&format!(" --port {p}"));
    }
    if let Some(a) = test_override(source, "ARGS") {
        args.push(' ');
        args.push_str(&a);
    }
    spawn_minimized(&exe, &dir, &args)?;
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(45) {
        tokio::time::sleep(Duration::from_millis(700)).await;
        if is_running(source).await {
            tracing::info!(target: "techlog", "{} opened by SimFleet in {:.1} s", source.app_name(), t0.elapsed().as_secs_f32());
            invalidate_managed();
            return Ok(true);
        }
    }
    Err(anyhow!("launch_timeout"))
}

#[cfg(windows)]
fn spawn_minimized(exe: &Path, dir: &Path, args: &str) -> Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // `start /MIN` opens its console minimized; cmd's own is not even visible.
    std::process::Command::new("cmd")
        .raw_arg(format!("/C start \"\" /MIN \"{}\"{args}", exe.display()))
        .current_dir(dir)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .with_context(|| crate::tr!("techlog.openFailed"))?;
    Ok(())
}

#[cfg(not(windows))]
fn spawn_minimized(_exe: &Path, _dir: &Path, _args: &str) -> Result<()> {
    Err(anyhow!("not_installed"))
}

/// (24/10) Can TechLog already carry out an order for an aircraft?
#[derive(Debug, PartialEq)]
enum Readiness {
    Ready,
    /// Why it waits: `sim_closed` | `not_loaded` | `not_parked`.
    Waiting(&'static str),
}

/// Ready only if the simulator is connected with THAT aircraft loaded
/// (`sim.registration`: TechLog only gives it when the loaded aircraft is its own and
/// it rules over the active one) and parked, as TechLog requires for maintenance.
fn readiness_of(state: &Value, reg: &str) -> Readiness {
    let sim = state.get("sim");
    let flag = |k: &str| sim.and_then(|x| x.get(k)).and_then(|x| x.as_bool()).unwrap_or(false);
    if !flag("connected") {
        return Readiness::Waiting("sim_closed");
    }
    let norm = |v: Option<&Value>| v.and_then(|x| s(x, "registration")).map(|r| airframe_reg(&r));
    let loaded = norm(sim);
    let active = norm(state.get("airframe"));
    if loaded.as_deref() != Some(reg) || active.as_deref() != Some(reg) {
        return Readiness::Waiting("not_loaded");
    }
    if !flag("parked") {
        return Readiness::Waiting("not_parked");
    }
    Readiness::Ready
}

async fn readiness(source: TlSource, reg: &str) -> Readiness {
    if !is_running(source).await {
        return Readiness::Waiting("sim_closed");
    }
    match api_get(source, "/api/state").await {
        Ok(state) => readiness_of(&state, reg),
        Err(_) => Readiness::Waiting("sim_closed"),
    }
}

pub async fn action(pool: &SqlitePool, req: TlActionRequest) -> Result<TlActionResult> {
    let reg = airframe_reg(&req.registration);
    let source = managed_registrations()
        .await
        .get(&reg)
        .copied()
        .ok_or_else(|| anyhow!("not_techlog"))?;
    if let Readiness::Waiting(why) = readiness(source, &reg).await {
        enqueue(pool, source, &reg, &req).await?;
        tracing::info!(target: "techlog", "{} {} {}: queued ({why})", source.id(), reg, req.action);
        return Ok(TlActionResult { ok: true, message: why.into(), queued: true });
    }
    let (ok, message) = perform(source, &req).await?;
    tracing::info!(target: "techlog", "{} {} {}: ok={ok} {message}", source.id(), reg, req.action);
    // With the aircraft in the sim, while at it, whatever it had queued.
    let applied = apply_queued(pool, source, &reg).await.len();
    if ok || applied > 0 {
        // What TechLog has already finished is charged (with work in progress, when it ends).
        if let Err(e) = sync_charges(pool, source).await {
            tracing::warn!(target: "techlog", "charges after action: {e}");
        }
    }
    Ok(TlActionResult { ok, message, queued: false })
}

/// (29/11) The check behind a "<check> overdue" defect: TechLog refuses to
/// "fix" it ("Do the check on the Checks page"), the check has to be done.
pub fn overdue_check_key(title: &str, checks: &[TlCheck]) -> Option<String> {
    let t = title.trim().to_lowercase();
    if !t.ends_with("overdue") {
        return None;
    }
    checks
        .iter()
        .filter(|c| !c.name.is_empty() && t.starts_with(&c.name.to_lowercase()))
        .max_by_key(|c| c.name.len())
        .map(|c| c.key.clone())
}

/// Sends an order to TechLog's ACTIVE aircraft.
async fn perform(source: TlSource, req: &TlActionRequest) -> Result<(bool, String)> {
    let id = || req.id.ok_or_else(|| anyhow!("missing id"));
    Ok(match req.action.as_str() {
        "fix" => {
            // (29/11) "Fix" on an overdue check = do that check (also for
            // orders queued before this existed).
            let check = match aircraft(&req.registration).await {
                Ok(Some(a)) => a
                    .defects
                    .iter()
                    .find(|d| Some(d.id) == req.id)
                    .and_then(|d| overdue_check_key(&d.title, &a.checks)),
                _ => None,
            };
            match check {
                Some(key) => api_post(source, &format!("/api/checks/{key}/perform"), None).await?,
                None => api_post(source, &format!("/api/defects/{}/fix", id()?), None).await?,
            }
        }
        "defer" => {
            let until = req.until.clone().ok_or_else(|| anyhow!("missing date"))?;
            api_post(
                source,
                &format!("/api/defects/{}/defer", id()?),
                Some(serde_json::json!({ "until": until })),
            )
            .await?
        }
        "deferAll" => api_post(source, "/api/defects/defer-all", None).await?,
        "partFix" | "partReplace" => {
            let ids = req.ids.clone().or_else(|| req.id.map(|i| vec![i])).unwrap_or_default();
            api_post(
                source,
                "/api/parts/work",
                Some(serde_json::json!({
                    "action": if req.action == "partFix" { "fix" } else { "replace" },
                    "ids": ids,
                })),
            )
            .await?
        }
        "service" => {
            let kind = req.key.clone().ok_or_else(|| anyhow!("missing service"))?;
            api_post(source, "/api/service", Some(serde_json::json!({ "kind": kind }))).await?
        }
        "check" => {
            let key = req.key.clone().ok_or_else(|| anyhow!("missing check"))?;
            api_post(source, &format!("/api/checks/{key}/perform"), None).await?
        }
        "callMaintenance" => api_post(source, "/api/maintenance/call", None).await?,
        other => return Err(anyhow!("unknown action: {other}")),
    })
}

// ---------------------------------------------------------------------------
// Order queue (aircraft that TechLog does not let us pick at that moment)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlPendingOrder {
    pub id: i64,
    pub source: TlSource,
    pub registration: String,
    pub action: String,
    pub label: Option<String>,
    pub created_at: String,
}

/// An already applied order from the queue (to notify the user).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlPendingResult {
    pub registration: String,
    pub label: String,
    pub ok: bool,
    pub message: String,
}

async fn enqueue(pool: &SqlitePool, source: TlSource, reg: &str, req: &TlActionRequest) -> Result<()> {
    let json = serde_json::to_string(req)?;
    let dup: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM techlog_pending WHERE status = 'pending' AND registration = ?1 AND request = ?2",
    )
    .bind(reg)
    .bind(&json)
    .fetch_optional(pool)
    .await?;
    if dup.is_none() {
        sqlx::query(
            "INSERT INTO techlog_pending (source, registration, action, label, request, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(source.id())
        .bind(reg)
        .bind(&req.action)
        .bind(&req.label)
        .bind(&json)
        .bind(Utc::now().to_rfc3339())
        .execute(pool)
        .await?;
    }
    Ok(())
}

/// Queued orders of a registration.
pub async fn pending(pool: &SqlitePool, registration: &str) -> Result<Vec<TlPendingOrder>> {
    let rows = sqlx::query(
        "SELECT id, source, registration, action, label, created_at FROM techlog_pending
         WHERE status = 'pending' AND registration = ?1 ORDER BY id",
    )
    .bind(airframe_reg(registration))
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| TlPendingOrder {
            id: r.try_get("id").unwrap_or(0),
            source: TlSource::parse(&r.try_get::<String, _>("source").unwrap_or_default()).unwrap_or(TlSource::Fenix),
            registration: r.try_get("registration").unwrap_or_default(),
            action: r.try_get("action").unwrap_or_default(),
            label: r.try_get("label").ok().flatten(),
            created_at: r.try_get("created_at").unwrap_or_default(),
        })
        .collect())
}

pub async fn cancel_pending(pool: &SqlitePool, id: i64) -> Result<()> {
    mark(pool, id, "cancelled", "").await;
    Ok(())
}

async fn mark(pool: &SqlitePool, id: i64, status: &str, message: &str) {
    let r = sqlx::query(
        "UPDATE techlog_pending SET status = ?2, message = ?3, done_at = ?4 WHERE id = ?1 AND status = 'pending'",
    )
    .bind(id)
    .bind(status)
    .bind(message)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await;
    if let Err(e) = r {
        tracing::warn!(target: "techlog", "queue: could not mark order {id}: {e}");
    }
}

/// Applies the queue of `reg`, which must already be the active aircraft.
async fn apply_queued(pool: &SqlitePool, source: TlSource, reg: &str) -> Vec<TlPendingResult> {
    let rows = sqlx::query(
        "SELECT id, action, label, request FROM techlog_pending
         WHERE status = 'pending' AND source = ?1 AND registration = ?2 ORDER BY id",
    )
    .bind(source.id())
    .bind(reg)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let mut out = Vec::new();
    for r in rows {
        let id: i64 = r.try_get("id").unwrap_or(0);
        let action: String = r.try_get("action").unwrap_or_default();
        let label = r.try_get::<Option<String>, _>("label").ok().flatten().unwrap_or_else(|| action.clone());
        let request: String = r.try_get("request").unwrap_or_default();
        let (ok, message) = match serde_json::from_str::<TlActionRequest>(&request) {
            Ok(req) => perform(source, &req).await.unwrap_or_else(|e| (false, e.to_string())),
            Err(e) => (false, crate::tr!("techlog.orderUnreadable", e = e)),
        };
        mark(pool, id, if ok { "applied" } else { "failed" }, &message).await;
        tracing::info!(target: "techlog", "queue {} {reg} {action}: ok={ok} {message}", source.id());
        out.push(TlPendingResult { registration: reg.to_string(), label, ok, message });
    }
    out
}

/// With TechLog open: applies the queue of the aircraft that is loaded and
/// parked in the simulator (the others wait until you load them).
pub async fn process_pending(pool: &SqlitePool, source: TlSource) -> Vec<TlPendingResult> {
    let regs: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT registration FROM techlog_pending WHERE status = 'pending' AND source = ?1",
    )
    .bind(source.id())
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    if regs.is_empty() || !is_running(source).await {
        return Vec::new();
    }
    let Ok(state) = api_get(source, "/api/state").await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for reg in regs {
        if readiness_of(&state, &reg) == Readiness::Ready {
            out.extend(apply_queued(pool, source, &reg).await);
        }
    }
    if !out.is_empty() {
        if let Err(e) = sync_charges(pool, source).await {
            tracing::warn!(target: "techlog", "charges after the queue: {e}");
        }
    }
    out
}

/// Applies the queue and notifies the front end if anything was done.
async fn drain_queue(app: &tauri::AppHandle, pool: &SqlitePool, source: TlSource) {
    let done = process_pending(pool, source).await;
    if !done.is_empty() {
        let _ = app.emit("techlog://pending", &done);
        let _ = app.emit("techlog://changed", source.id());
    }
}

// ---------------------------------------------------------------------------
// Charges in Finances
// ---------------------------------------------------------------------------

// (24/10) Prices come from `maint_prices` (parts at exchange price,
// labor from the airport's region, checks by man-hours). Only the
// old per-ATA price remains here, as a fallback for parts without a table.

fn part_cost(cat: &Catalog, ata: Option<i64>) -> f64 {
    part_cost_by_ata(ata, &cat.spares.common_ata, &cat.spares.rare_ata)
}

/// (19/10) Cost of a new part according to its ATA (common / normal /
/// rare spare or engine). (24/10) Only for parts that are not in the
/// price table. Shared with the own Tech Log (`mx`).
pub(crate) fn part_cost_by_ata(ata: Option<i64>, common: &[i64], rare: &[i64]) -> f64 {
    match ata {
        Some(a) if rare.contains(&a) || a == 72 => 60_000.0,
        Some(a) if common.contains(&a) => 900.0,
        _ => 7_500.0,
    }
}

/// (24/10) Price fleet of a TechLog aircraft. (25/10) PMDG TechLog
/// 0.2 also carries the 777: widebody prices. (06/11) Likewise the A340
/// and A350 of the unified app; FSL is single-aisle, like the A320.
fn fleet_of(source: TlSource, family: Option<&str>, variant: &str) -> crate::maint_prices::Fleet {
    use crate::maint_prices::Fleet;
    // TechLog 2.x families first: the 757 and the 737 MAX price like a 737,
    // the wide bodies as wide bodies.
    match family.map(|f| f.trim().to_ascii_lowercase()).as_deref() {
        Some("pmdg-737" | "ifly-737max" | "bbs-757") => return Fleet::B737,
        Some(
            "pmdg-777" | "inibuilds-a350" | "inibuilds-a340" | "aerosoft-a346" | "inibuilds-a380" | "fbw-a380x"
            | "headwind-a339" | "tfdi-md11",
        ) => return Fleet::Widebody,
        Some("fenix-a32x" | "fbw-a320" | "fsl-a32x") => return Fleet::A320,
        _ => {}
    }
    if is_777(variant) || is_wide_airbus(variant) {
        return Fleet::Widebody;
    }
    match source {
        TlSource::Pmdg => Fleet::B737,
        TlSource::Fenix | TlSource::Simfleet | TlSource::Other => Fleet::A320,
    }
}

/// (24/10) What a charge comes from. The amount is only calculated for new items,
/// using the rate of the airport where the aircraft is.
enum Basis {
    Free,
    Part { key: Option<String>, ata: Option<i64>, repair: bool },
    Consumable { key: String, amount: f64 },
    Defect { hours: f64, material: f64 },
    Check(String),
}

impl Basis {
    /// USD, before the maintenance level multiplier.
    fn cost(&self, cat: &Catalog, fleet: crate::maint_prices::Fleet, rate: f64) -> f64 {
        use crate::maint_prices as mp;
        match self {
            Basis::Free => 0.0,
            Basis::Part { key, ata, repair } => {
                let priced = key.as_deref().and_then(|k| {
                    if *repair {
                        mp::repair_cost(k, fleet, rate)
                    } else {
                        mp::replace_cost(k, fleet, rate)
                    }
                });
                priced.unwrap_or_else(|| mp::fallback_part(part_cost(cat, *ata), *repair, rate))
            }
            Basis::Consumable { key, amount } => mp::consumable_cost(key, *amount, rate),
            Basis::Defect { hours, material } => mp::defect_cost(*hours, *material, rate),
            Basis::Check(key) => mp::check_cost(key, fleet, rate),
        }
    }
}

/// What a rectified TechLog defect charges (`None`: replaced by
/// another). If it was fixed by replacing or repairing the part, doing the check or
/// serving the consumable ("Servicing required: …"), that is already charged (the
/// part with its labor, the check or the service): it is not charged twice
/// here. A "finding" carries its material.
fn defect_basis(cat: &Catalog, r: &sqlx::sqlite::SqliteRow) -> Option<Basis> {
    let how = opt_str(r, "rectified_how").unwrap_or_default();
    if how.contains("superseded") {
        return None;
    }
    let hours = opt_str(r, "mel_id")
        .as_deref()
        .and_then(|m| cat.mel.get(m))
        .and_then(|m| m.fix_hours)
        .unwrap_or(1.0)
        .max(0.5);
    let comp = opt_str(r, "component_key").unwrap_or_default();
    Some(if how.contains("part") || comp.starts_with("CHECK:") || comp.starts_with("CONS:") {
        Basis::Free
    } else {
        let material = comp
            .strip_prefix("FINDING:")
            .map(crate::maint_prices::finding_material)
            .unwrap_or(0.0);
        Basis::Defect { hours, material }
    })
}

/// What a TechLog `servicing` record charges, and with which label.
fn servicing_charge(cat: &Catalog, kind: &str, before: f64, after: f64) -> (Basis, String) {
    for (prefix, repair, label) in [("Replaced: ", false, "part_replace"), ("Repaired: ", true, "part_repair")] {
        if let Some(name) = kind.strip_prefix(prefix) {
            let basis = Basis::Part { key: cat.key_by_name(name), ata: cat.ata_by_name(name), repair };
            return (basis, format!("techlog:{label}:{name}"));
        }
    }
    let key = kind.split(':').next().unwrap_or(kind).to_string();
    // Engine wash: one per engine (`ENGINE_WASH:1`), fixed price.
    let amount = if key == "ENGINE_WASH" { 1.0 } else { (after - before).abs() };
    (Basis::Consumable { key, amount }, format!("techlog:service:{kind}"))
}

/// (24/10) TechLog services that GSX bills with its own receipt (and
/// SimFleet charges through that): catering, potable water and lavatories ("Potable water",
/// "Lavatory service" on the handling receipt).
fn gsx_bills(kind: &str) -> bool {
    kind.split(':')
        .next()
        .is_some_and(|k| ["CATERING", "WATER", "WASTE"].iter().any(|g| k.eq_ignore_ascii_case(g)))
}

struct ChargeEvent {
    key: String,
    component: String,
    basis: Basis,
    at: String,
}

/// Reads TechLog's maintenance events and charges in Finances those that
/// SimFleet had not yet seen. The first time per aircraft it only records the
/// history (without charging). Returns how many it charged.
pub async fn sync_charges(pool: &SqlitePool, source: TlSource) -> Result<u64> {
    let Some(dir) = install_dir(source) else { return Ok(0) };
    let Some(db) = db_path(source, &dir) else { return Ok(0) };
    // (24/10) Work in progress (realistic times): it is charged when TechLog
    // finishes it, not when it starts.
    let mut busy_reg: Option<String> = None;
    if is_running(source).await {
        if let Ok(state) = api_get(source, "/api/state").await {
            if s(&state, "pendingWork").filter(|w| !w.trim().is_empty()).is_some() {
                if let Some(af) = state.get("airframe") {
                    if let Some(r) = s(af, "registration").filter(|r| !r.is_empty()) {
                        busy_reg = Some(airframe_reg(&r));
                        tracing::debug!(target: "techlog", "{}: charges postponed only for {r} (work in progress)", source.id());
                    }
                }
            }
        }
    }
    sync_charges_at(pool, source, &dir, &db, busy_reg.as_deref()).await
}

/// (24/10) An event with a future date is work that TechLog stored with its
/// end time: it is not done yet and is not charged (nor marked as seen).
fn not_done_yet(at: &str) -> bool {
    DateTime::parse_from_rfc3339(at).is_ok_and(|t| t.with_timezone(&Utc) > Utc::now() + chrono::Duration::minutes(1))
}

/// (06/11) When TechLog brought in the history of the old apps: the date
/// of its latest `data/import-done-*.json`. `None`: it never imported anything.
fn import_cutoff(dir: &Path) -> Option<DateTime<Utc>> {
    std::fs::read_dir(dir.join("data"))
        .ok()?
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            name.starts_with("import-done-") && name.ends_with(".json")
        })
        .filter_map(|e| e.metadata().ok()?.modified().ok())
        .max()
        .map(DateTime::<Utc>::from)
}

async fn sync_charges_at(pool: &SqlitePool, source: TlSource, dir: &Path, db: &Path, skip_reg: Option<&str>) -> Result<u64> {
    let mut conn = open_snapshot(source, db).await?;
    let airframes = airframes_of(&mut conn, source).await?;
    let now = Utc::now().to_rfc3339();
    let mut charged = 0u64;
    let unified = is_unified(dir);
    let tag = if unified { format!("u1-{}", source.id()) } else { source.id().to_string() };
    let cutoff = if unified { import_cutoff(dir) } else { None };
    for a in &airframes {
        let reg = airframe_reg(&a.registration);
        if reg.is_empty() {
            continue;
        }
        if skip_reg.is_some_and(|sr| sr == reg) {
            continue;
        }
        // (25/10) Each aircraft with the catalog and prices of its type (777).
        let cat = catalog_for(dir, source, a.family.as_deref(), &a.variant);
        let fleet = fleet_of(source, a.family.as_deref(), &a.variant);
        let mut events: Vec<ChargeEvent> = Vec::new();
        for r in sqlx::query("SELECT * FROM servicing WHERE airframe_id = ?1")
            .bind(a.id)
            .fetch_all(&mut conn)
            .await?
        {
            let id: i64 = r.try_get("id").unwrap_or(0);
            let kind = opt_str(&r, "kind").unwrap_or_default();
            let (basis, component) = servicing_charge(
                &cat,
                &kind,
                r.try_get("before").unwrap_or(0.0),
                r.try_get("after").unwrap_or(0.0),
            );
            let at = opt_str(&r, "utc").unwrap_or_else(|| now.clone());
            // (24/10) Catering done by GSX: it is charged by the GSX receipt (which
            // is split per flight). TechLog only records it ("%, by GSX");
            // charging it here too meant paying it twice. And any
            // double charge left from before is deleted (idempotent).
            let by_gsx = opt_str(&r, "unit").is_some_and(|u| u.to_ascii_lowercase().contains("by gsx"));
            if by_gsx && gsx_bills(&kind) {
                let removed = sqlx::query(
                    "DELETE FROM maintenance_log WHERE registration = ?1 AND component = ?2 AND serviced_at = ?3",
                )
                .bind(&reg)
                .bind(&component)
                .bind(&at)
                .execute(pool)
                .await?
                .rows_affected();
                let key = format!("svc:{tag}:{}:{id}", a.id);
                if removed > 0 {
                    sqlx::query("UPDATE techlog_seen SET cost = 0 WHERE event_key = ?1")
                        .bind(&key)
                        .execute(pool)
                        .await?;
                    // So that the cloud does not return it either.
                    let mk = crate::ledger_sync::maint_key(&reg, &component, &at);
                    if let Err(e) = crate::ledger_sync::record(pool, crate::ledger_sync::KIND_MAINT, &mk).await {
                        tracing::warn!(target: "techlog", "recording removed charge: {e:#}");
                    }
                    tracing::info!(target: "techlog", "{} {reg}: removed double charge for {component} (GSX bills it)", source.id());
                }
                events.push(ChargeEvent { key, component, basis: Basis::Free, at });
                continue;
            }
            events.push(ChargeEvent {
                key: format!("svc:{tag}:{}:{id}", a.id),
                component,
                basis,
                at,
            });
        }
        for r in sqlx::query(
            "SELECT * FROM defect WHERE airframe_id = ?1 AND rectified_utc IS NOT NULL",
        )
        .bind(a.id)
        .fetch_all(&mut conn)
        .await?
        {
            let Some(basis) = defect_basis(&cat, &r) else { continue };
            let id: i64 = r.try_get("id").unwrap_or(0);
            let title = opt_str(&r, "title").unwrap_or_default();
            let rect_at = opt_str(&r, "rectified_utc").unwrap_or_else(|| now.clone());
            events.push(ChargeEvent {
                key: format!("def:{tag}:{}:{id}:{rect_at}", a.id),
                component: format!("techlog:defect:{}", title),
                basis,
                at: rect_at,
            });
        }
        for r in sqlx::query("SELECT * FROM check_record WHERE airframe_id = ?1")
            .bind(a.id)
            .fetch_all(&mut conn)
            .await?
        {
            let key = opt_str(&r, "key").unwrap_or_default();
            let Some(done) = opt_str(&r, "last_done_utc") else { continue };
            events.push(ChargeEvent {
                key: format!("chk:{tag}:{}:{key}:{done}", a.id),
                component: format!("techlog:check:{key}"),
                basis: Basis::Check(key.clone()),
                at: done,
            });
        }

        let baseline_key = format!("baseline:{tag}:{reg}");
        let has_baseline: Option<String> =
            sqlx::query_scalar("SELECT event_key FROM techlog_seen WHERE event_key = ?1")
                .bind(&baseline_key)
                .fetch_optional(pool)
                .await?;
        let first_time = has_baseline.is_none();
        let mult = crate::aircraft_maintenance::level_mult_for_registration(pool, &reg).await;
        // (07/11) An aircraft created after the import starts its checks with its
        // creation date: that is not work done, its history extends up to there.
        let history_until = cutoff.map(|c| {
            let born = a.created_utc.as_deref().and_then(parse_utc);
            born.map_or(c, |b| c.max(b + chrono::Duration::minutes(1)))
        });
        let seen: HashSet<String> = sqlx::query_scalar("SELECT event_key FROM techlog_seen WHERE registration = ?1")
            .bind(&reg)
            .fetch_all(pool)
            .await?
            .into_iter()
            .collect();
        // Rate of the region where the aircraft is: only if there is something new.
        let mut rate: Option<f64> = None;
        for e in &events {
            // History: what the first pass records without charging. With the
            // unified app, only up to the import: anything later is real work.
            let history = first_time && history_until.is_none_or(|c| parse_utc(&e.at).is_none_or(|t| t <= c));
            if seen.contains(&e.key) || (!history && not_done_yet(&e.at)) {
                continue;
            }
            let cost = if history {
                0.0
            } else {
                let r = match rate {
                    Some(r) => r,
                    None => *rate.insert(crate::maint_prices::labor_rate(pool, &reg).await),
                };
                e.basis.cost(&cat, fleet, r) * mult
            };
            let res = sqlx::query(
                "INSERT OR IGNORE INTO techlog_seen (event_key, source, registration, cost, seen_at) VALUES (?1,?2,?3,?4,?5)",
            )
            .bind(&e.key)
            .bind(source.id())
            .bind(&reg)
            .bind(cost)
            .bind(&now)
            .execute(pool)
            .await?;
            if res.rows_affected() == 0 || history || cost <= 0.0 {
                continue;
            }
            sqlx::query(
                "INSERT INTO maintenance_log (registration, component, cost, serviced_at) VALUES (?1,?2,?3,?4)",
            )
            .bind(&reg)
            .bind(&e.component)
            .bind(cost.round())
            .bind(&e.at)
            .execute(pool)
            .await?;
            charged += 1;
            tracing::info!(
                target: "techlog",
                "charge {} {reg}: {} = {} USD",
                source.id(),
                e.component,
                cost.round() as i64
            );
        }
        if first_time {
            sqlx::query(
                "INSERT OR IGNORE INTO techlog_seen (event_key, source, registration, cost, seen_at) VALUES (?1,?2,?3,0,?4)",
            )
            .bind(&baseline_key)
            .bind(source.id())
            .bind(&reg)
            .bind(&now)
            .execute(pool)
            .await?;
            tracing::info!(
                target: "techlog",
                "{} {reg}: TechLog history recorded ({} events, not charged)",
                source.id(),
                events.len()
            );
        }
    }
    conn.close().await.ok();
    Ok(charged)
}

/// A charged defect that is no longer rectified in TechLog's database (it was
/// reopened or the aircraft was reset): it is deducted from its title and from what it
/// cost with the old rate (MEL hours × 115 USD/h × level).
fn defect_basis_from_charge(title: &str, old: f64, mult: f64) -> Basis {
    let t = title.to_ascii_lowercase();
    if t.starts_with("servicing required") || t.ends_with("check overdue") {
        return Basis::Free;
    }
    let hours = (old / (115.0 * mult.max(0.1)) * 4.0).round() / 4.0;
    Basis::Defect { hours: hours.max(0.5), material: 0.0 }
}

/// (24/10) Recalculates once, with the real prices, the charges already made for
/// Fenix/PMDG TechLog: checks, parts and defects (rate of where the aircraft
/// is today, current maintenance level). Consumable services do not
/// store the quantity served: they stay as they were.
pub async fn reprice_history(pool: &SqlitePool) -> Result<usize> {
    let rows = sqlx::query("SELECT id, registration, component, cost, serviced_at FROM maintenance_log WHERE component LIKE 'techlog:%'")
        .fetch_all(pool)
        .await?;
    if rows.is_empty() {
        return Ok(0);
    }
    let managed = managed_registrations().await;
    // Per TechLog app: its open database and each aircraft's variant (777).
    /// Open snapshot and, per registration, (family, variant).
    type Open = (Option<SqliteConnection>, HashMap<String, (Option<String>, String)>);
    let mut cats: HashMap<TlSource, Open> = HashMap::new();
    let mut rates: HashMap<String, (f64, f64)> = HashMap::new();
    let mut changed = 0;
    for r in rows {
        let id: i64 = r.try_get("id").unwrap_or(0);
        let reg: String = r.try_get("registration").unwrap_or_default();
        let component: String = r.try_get("component").unwrap_or_default();
        let old: f64 = r.try_get("cost").unwrap_or(0.0);
        let at: String = r.try_get("serviced_at").unwrap_or_default();
        let Some((label, detail)) = component.strip_prefix("techlog:").and_then(|c| c.split_once(':')) else { continue };
        let Some(&source) = managed.get(&reg) else { continue };
        let Some(dir) = install_dir(source) else { continue };
        if let std::collections::hash_map::Entry::Vacant(slot) = cats.entry(source) {
            let mut conn = match db_path(source, &dir) {
                Some(db) => open_snapshot(source, &db).await.ok(),
                None => None,
            };
            let mut variants = HashMap::new();
            if let Some(c) = conn.as_mut() {
                for a in db_airframes(c).await.unwrap_or_default() {
                    variants.insert(airframe_reg(&a.registration), (a.family, a.variant));
                }
            }
            slot.insert((conn, variants));
        }
        let (rate, mult) = match rates.get(&reg) {
            Some(v) => *v,
            None => {
                let v = (
                    crate::maint_prices::labor_rate(pool, &reg).await,
                    crate::aircraft_maintenance::level_mult_for_registration(pool, &reg).await,
                );
                *rates.entry(reg.clone()).or_insert(v)
            }
        };
        let (conn, variants) = cats.get_mut(&source).expect("database open");
        let (family, variant) = variants.get(&reg).cloned().unwrap_or_default();
        let cat = &catalog_for(&dir, source, family.as_deref(), &variant);
        let basis = match label {
            "check" => Some(Basis::Check(detail.to_string())),
            "part_replace" | "part_repair" => Some(Basis::Part {
                key: cat.key_by_name(detail),
                ata: cat.ata_by_name(detail),
                repair: label == "part_repair",
            }),
            "defect" => match conn.as_mut() {
                Some(c) => {
                    let found = sqlx::query(
                        "SELECT d.*, a.registration AS af_reg FROM defect d JOIN airframe a ON a.id = d.airframe_id
                         WHERE d.title = ?1 AND d.rectified_utc = ?2",
                    )
                    .bind(detail)
                    .bind(&at)
                    .fetch_all(&mut *c)
                    .await
                    .unwrap_or_default();
                    match found.iter().find(|d| opt_str(d, "af_reg").is_some_and(|x| airframe_reg(&x) == reg)) {
                        Some(d) => defect_basis(cat, d),
                        None => Some(defect_basis_from_charge(detail, old, mult)),
                    }
                }
                None => Some(defect_basis_from_charge(detail, old, mult)),
            },
            _ => None,
        };
        let Some(basis) = basis else { continue };
        let new = (basis.cost(cat, fleet_of(source, family.as_deref(), &variant), rate) * mult).round();
        if (new - old).abs() < 0.5 {
            continue;
        }
        if new <= 0.0 {
            // It was already charged elsewhere (service, check, part): out, and
            // so that the cloud does not return it either.
            sqlx::query("DELETE FROM maintenance_log WHERE id = ?1").bind(id).execute(pool).await?;
            let key = crate::ledger_sync::maint_key(&reg, &component, &at);
            crate::ledger_sync::record(pool, crate::ledger_sync::KIND_MAINT, &key).await?;
            tracing::info!(target: "techlog", "{reg} {component}: {old:.0} USD removed (already charged separately)");
            changed += 1;
            continue;
        }
        sqlx::query("UPDATE maintenance_log SET cost = ?2 WHERE id = ?1").bind(id).bind(new).execute(pool).await?;
        tracing::info!(target: "techlog", "{reg} {component}: {old:.0} → {new:.0} USD (real prices)");
        changed += 1;
    }
    for (_, (conn, _)) in cats {
        if let Some(c) = conn {
            c.close().await.ok();
        }
    }
    Ok(changed)
}

// ---------------------------------------------------------------------------
// TechLog flights (FlightBook)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlFlightEvent {
    pub phase: Option<String>,
    pub kind: String,
    pub severity: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlFlightWear {
    pub item: String,
    pub amount: f64,
    pub unit: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TechLogFlight {
    pub source: TlSource,
    pub app_name: String,
    pub flight_id: i64,
    pub status: String,
    pub score: Option<f64>,
    pub score_notes: Vec<String>,
    pub summary: Option<String>,
    pub events: Vec<TlFlightEvent>,
    pub wear: Vec<TlFlightWear>,
    /// (19/10) Took off with open NO-GO items (dispatch violation).
    pub dispatch_violation: bool,
}

/// TechLog flight that matches a FlightBook flight: same aircraft and
/// opening within the flight's window (±45 min).
pub async fn flight_for(
    registration: &str,
    started_at: &str,
    ended_at: Option<&str>,
) -> Result<Option<TechLogFlight>> {
    let reg = airframe_reg(registration);
    let Some(start) = parse_utc(started_at) else { return Ok(None) };
    let end = ended_at.and_then(parse_utc).unwrap_or(start + chrono::Duration::hours(18));
    let lo = start - chrono::Duration::minutes(45);
    let hi = end + chrono::Duration::minutes(45);
    for source in TlSource::ALL {
        let Some(dir) = install_dir(source) else { continue };
        let Some(db) = db_path(source, &dir) else { continue };
        let mut conn = open_snapshot(source, &db).await?;
        let afs = airframes_of(&mut conn, source).await?;
        let Some(a) = afs.iter().find(|a| airframe_reg(&a.registration) == reg) else {
            conn.close().await.ok();
            continue;
        };
        let rows = sqlx::query("SELECT * FROM flight WHERE airframe_id = ?1 ORDER BY opened_utc DESC")
            .bind(a.id)
            .fetch_all(&mut conn)
            .await?;
        let found = rows.into_iter().find(|r| {
            opt_str(r, "opened_utc")
                .as_deref()
                .and_then(parse_utc)
                .is_some_and(|t| t >= lo && t <= hi)
        });
        let Some(r) = found else {
            conn.close().await.ok();
            continue;
        };
        let fid: i64 = r.try_get("id").unwrap_or(0);
        let events = sqlx::query("SELECT * FROM flight_event WHERE flight_id = ?1 ORDER BY id")
            .bind(fid)
            .fetch_all(&mut conn)
            .await?
            .iter()
            .map(|e| TlFlightEvent {
                phase: opt_str(e, "phase"),
                kind: opt_str(e, "type").unwrap_or_default(),
                severity: opt_str(e, "severity").unwrap_or_else(|| "Info".into()),
                text: opt_str(e, "text").unwrap_or_default(),
            })
            .collect();
        let wear = sqlx::query("SELECT * FROM flight_wear WHERE flight_id = ?1")
            .bind(fid)
            .fetch_all(&mut conn)
            .await?
            .iter()
            .map(|w| TlFlightWear {
                item: opt_str(w, "item").unwrap_or_default(),
                amount: w.try_get("amount").unwrap_or(0.0),
                unit: opt_str(w, "unit").unwrap_or_default(),
            })
            .filter(|w| w.amount.abs() > 0.0001)
            .collect();
        let score_notes = opt_str(&r, "score_notes")
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default();
        // TechLog marks the violation with the "dispatch-violation" flag.
        let dispatch_violation = opt_str(&r, "flags")
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .is_some_and(|f| f.iter().any(|x| x == "dispatch-violation"));
        conn.close().await.ok();
        return Ok(Some(TechLogFlight {
            source,
            app_name: source.app_name().into(),
            flight_id: fid,
            status: opt_str(&r, "status").unwrap_or_default(),
            // SQLite may store it as an integer, real or text.
            score: r
                .try_get::<Option<f64>, _>("score")
                .ok()
                .flatten()
                .or_else(|| r.try_get::<Option<i64>, _>("score").ok().flatten().map(|v| v as f64))
                .or_else(|| opt_str(&r, "score").and_then(|v| v.parse().ok())),
            score_notes,
            summary: opt_str(&r, "summary"),
            events,
            wear,
            dispatch_violation,
        }));
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// Overall status + live listening
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TlAppStatus {
    pub source: TlSource,
    pub app_name: String,
    pub installed: bool,
    pub running: bool,
    pub tablet_url: String,
    pub airframes: usize,
}

pub async fn status() -> Vec<TlAppStatus> {
    let managed = managed_registrations().await;
    let mut out = Vec::new();
    // The unified app is a single app; the old ones, one per family.
    let unified = unified_dir().is_some();
    let sources = if unified { &TlSource::ALL[..1] } else { &TlSource::ALL[..2] };
    for &source in sources {
        let installed = install_dir(source).is_some();
        out.push(TlAppStatus {
            source,
            app_name: source.app_name().into(),
            installed,
            running: installed && is_running(source).await,
            tablet_url: format!("{}/", source.base_url()),
            airframes: managed.values().filter(|s| unified || **s == source).count(),
        });
    }
    out
}

/// Sources served by the thread of `source`: with the unified app there is only one app
/// and one `/api/events`, so the first thread handles them all and the others wait.
fn watched_by(source: TlSource) -> Vec<TlSource> {
    match unified_for(source) {
        Some(_) if source == TlSource::ALL[0] => TlSource::ALL.to_vec(),
        Some(_) => Vec::new(),
        None => vec![source],
    }
}

async fn sync_all(pool: &SqlitePool, sources: &[TlSource]) -> u64 {
    let mut charged = 0;
    for &source in sources {
        match sync_charges(pool, source).await {
            Ok(n) => charged += n,
            Err(e) => tracing::debug!(target: "techlog", "charges {}: {e}", source.id()),
        }
    }
    charged
}

/// Background thread per TechLog app: when it is open it listens to its SSE
/// (`/api/events`); on changes it notifies the front end and syncs charges. Every
/// minute (open or not) it also checks the database in case TechLog changed something
/// while SimFleet was not listening.
pub fn spawn_watchers(app: tauri::AppHandle, pool: SqlitePool) {
    for source in TlSource::ALL {
        let app = app.clone();
        let pool = pool.clone();
        tauri::async_runtime::spawn(async move {
            // First pass: records history/charges what is pending.
            tokio::time::sleep(Duration::from_secs(20)).await;
            let mut last_sync = Instant::now() - Duration::from_secs(3600);
            loop {
                let sources = watched_by(source);
                if sources.is_empty() || install_dir(source).is_none() {
                    tokio::time::sleep(Duration::from_secs(300)).await;
                    continue;
                }
                if last_sync.elapsed() >= Duration::from_secs(60) {
                    last_sync = Instant::now();
                    if sync_all(&pool, &sources).await > 0 {
                        let _ = app.emit("techlog://changed", source.id());
                    }
                }
                if !is_running(source).await {
                    tokio::time::sleep(Duration::from_secs(15)).await;
                    continue;
                }
                // TechLog open: we listen to its events until it closes.
                if let Err(e) = listen_events(&app, &pool, source, &sources, &mut last_sync).await {
                    tracing::debug!(target: "techlog", "SSE {} closed: {e}", source.id());
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }
}

async fn listen_events(
    app: &tauri::AppHandle,
    pool: &SqlitePool,
    source: TlSource,
    sources: &[TlSource],
    last_sync: &mut Instant,
) -> Result<()> {
    // No global timeout: the stream is long. Own client so as not to inherit
    // the 6 s timeout of the query client.
    let client = reqwest::Client::builder().no_proxy().build()?;
    let mut resp = client
        .get(format!("{}/api/events", source.base_url()))
        .header("Accept", "text/event-stream")
        .send()
        .await?
        .error_for_status()?;
    tracing::info!(target: "techlog", "{} open: live sync", source.app_name());
    let _ = app.emit("techlog://changed", source.id());
    invalidate_managed();
    // When it opens, whatever was queued.
    for &s in sources {
        drain_queue(app, pool, s).await;
    }
    let mut last_queue = Instant::now();
    let mut queue_due = false;
    let mut buf = String::new();
    let mut pending_change = false;
    let mut last_emit = Instant::now() - Duration::from_secs(10);
    loop {
        let chunk = tokio::time::timeout(Duration::from_secs(30), resp.chunk()).await;
        match chunk {
            Ok(Ok(Some(bytes))) => {
                buf.push_str(&String::from_utf8_lossy(&bytes));
                while let Some(idx) = buf.find("\n\n") {
                    let block: String = buf.drain(..idx + 2).collect();
                    if block.lines().any(|l| l.trim() == "event: state" || l.trim() == "event: notice") {
                        pending_change = true;
                    }
                }
            }
            Ok(Ok(None)) => return Err(anyhow!("end of stream")),
            Ok(Err(e)) => return Err(e.into()),
            // 30 s without data (not even `tick`): is it still alive?
            Err(_) => {
                if !is_running(source).await {
                    return Err(anyhow!("TechLog closed"));
                }
            }
        }
        if pending_change && last_emit.elapsed() >= Duration::from_millis(1500) {
            pending_change = false;
            last_emit = Instant::now();
            let _ = app.emit("techlog://changed", source.id());
            if last_sync.elapsed() >= Duration::from_secs(5) {
                *last_sync = Instant::now();
                sync_all(pool, sources).await;
            }
            // The active aircraft may have changed (you loaded the one from a queued order).
            queue_due = true;
        }
        if queue_due && last_queue.elapsed() >= Duration::from_secs(20) {
            queue_due = false;
            last_queue = Instant::now();
            for &s in sources {
                drain_queue(app, pool, s).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (25/10) PMDG TechLog 0.2: the 777 with its catalog and widebody prices.
    #[test]
    fn a_pmdg_777_gets_its_own_catalog_and_widebody_prices() {
        use crate::maint_prices::Fleet;
        assert!(is_777("777-300ER") && is_777("777F") && !is_777("737-800BCF"));
        assert_eq!(fleet_of(TlSource::Pmdg, None, "777-200LR"), Fleet::Widebody);
        assert_eq!(fleet_of(TlSource::Pmdg, None, "737-900ER"), Fleet::B737);
        assert_eq!(fleet_of(TlSource::Fenix, None, "A320"), Fleet::A320);
        let root = std::env::temp_dir().join(format!("simfleet-tl-b777-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("catalog/b777")).unwrap();
        std::fs::write(root.join("catalog/components.json"), r#"{"components":[{"key":"BRAKE","name":"Brake {pos}","ata":32,"positions":["1"]}],"consumables":[]}"#).unwrap();
        std::fs::write(root.join("catalog/b777/components.json"), r#"// del 777
{"components":[{"key":"RAT","name":"Ram air turbine","ata":29}],"consumables":[]}"#).unwrap();
        assert_eq!(catalog_for(&root, TlSource::Pmdg, None, "777-300ER").key_by_name("Ram air turbine").as_deref(), Some("RAT"));
        assert_eq!(catalog_for(&root, TlSource::Pmdg, None, "737-800").key_by_name("Brake 1").as_deref(), Some("BRAKE"));
        assert!(catalog_for(&root, TlSource::Pmdg, None, "737-800").key_by_name("Ram air turbine").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// With PMDG TechLog installed (it only reads its catalog): the 777's
    /// loads with its MEL and limits, and each part has a widebody price.
    #[test]
    #[ignore]
    fn pmdg_777_real_catalog() {
        use crate::maint_prices::{part, Fleet};
        // Only for the old standalone PMDG TechLog (the unified one is covered
        // by `unified_real_catalogs`).
        let Some(dir) = install_dir(TlSource::Pmdg) else {
            eprintln!("old PMDG TechLog not installed: nothing to check");
            return;
        };
        let cat = catalog_for(&dir, TlSource::Pmdg, None, "777-300ER");
        let b737 = catalog_for(&dir, TlSource::Pmdg, None, "737-800");
        println!("777: {} parts, {} consumables, {} MEL, {} checks; 737: {} parts",
            cat.components.len(), cat.consumables.len(), cat.mel.len(), cat.limits.checks.len(), b737.components.len());
        assert!(cat.components.len() > 100 && !cat.mel.is_empty() && !cat.limits.checks.is_empty());
        assert!(cat.component("RAT").is_some() && b737.component("RAT").is_none());
        let missing: Vec<&str> = cat
            .components
            .iter()
            .map(|c| c.key.as_str())
            .filter(|k| part(k, Fleet::Widebody).is_none())
            .collect();
        assert!(missing.is_empty(), "no price: {missing:?}");
    }

    #[test]
    fn an_old_defect_charge_is_repriced_from_its_title_and_old_cost() {
        let c = |title: &str, old: f64| match defect_basis_from_charge(title, old, 1.0) {
            Basis::Free => None,
            Basis::Defect { hours, .. } => Some(hours),
            _ => unreachable!(),
        };
        assert_eq!(c("Servicing required: Tyre 1 pressure", 58.0), None, "the service charges for it");
        assert_eq!(c("Daily check overdue", 115.0), None, "the check charges for it");
        assert_eq!(c("Overspeed inspection (VMO/MMO)", 345.0), Some(3.0));
        assert_eq!(c("Captain's map light dim", 58.0), Some(0.5));
    }

    /// (24/10) An order only goes out with THAT aircraft loaded and parked.
    #[test]
    fn orders_wait_for_the_aircraft_loaded_and_parked_in_the_sim() {
        let state = |connected: bool, loaded: Option<&str>, parked: bool| {
            serde_json::json!({
                "sim": { "connected": connected, "registration": loaded, "parked": parked },
                "airframe": { "registration": "PH-BCL" }
            })
        };
        let r = |st: Value| readiness_of(&st, "PHBCL");
        assert_eq!(r(state(false, None, true)), Readiness::Waiting("sim_closed"), "sim closed (the map light case)");
        assert_eq!(r(state(true, None, true)), Readiness::Waiting("not_loaded"), "sim open with another aircraft");
        assert_eq!(r(state(true, Some("C-GORP"), true)), Readiness::Waiting("not_loaded"));
        assert_eq!(r(state(true, Some("PH-BCL"), false)), Readiness::Waiting("not_parked"));
        assert_eq!(r(state(true, Some("PH-BCL"), true)), Readiness::Ready);
        assert_eq!(readiness_of(&serde_json::json!({}), "PHBCL"), Readiness::Waiting("sim_closed"));
    }

    #[test]
    fn work_saved_with_its_finish_time_is_not_charged_yet() {
        let later = (Utc::now() + chrono::Duration::hours(3)).to_rfc3339();
        assert!(not_done_yet(&later));
        assert!(!not_done_yet("2026-10-02T10:00:00Z"));
        assert!(!not_done_yet("not a date"));
    }

    #[test]
    fn normalizes_techlog_type_suffix() {
        assert_eq!(airframe_reg("G-FENX-A320-CFM"), "GFENX");
        assert_eq!(airframe_reg("N657JB"), "N657JB");
        assert_eq!(airframe_reg("G-SMOL"), "GSMOL");
        assert_eq!(airframe_reg("EC-MAX"), "ECMAX");
    }

    #[test]
    fn strips_jsonc_comments_and_trailing_commas() {
        let src = "{\n // nota\n \"a\": \"http://x\", /* b */ \"c\": [1,2,],\n}";
        let v: Value = serde_json::from_str(&strip_jsonc(src)).unwrap();
        assert_eq!(v["a"], "http://x");
        assert_eq!(v["c"], serde_json::json!([1, 2]));
    }

    #[test]
    fn strip_jsonc_keeps_non_ascii() {
        let src = "{\n // 650 °C — nota\n \"name\": \"Válvula 2 °C — ñ \\\"ü\\\"\", /* año */ \"x\": [\"日本\",],\n}";
        let v: Value = serde_json::from_str(&strip_jsonc(src)).unwrap();
        assert_eq!(v["name"], "Válvula 2 °C — ñ \"ü\"");
        assert_eq!(v["x"], serde_json::json!(["日本"]));
        // Unclosed comment at the end: it is discarded without breaking UTF-8.
        assert_eq!(strip_jsonc("{\"a\": \"°\"} /* ñ"), "{\"a\": \"°\"} ");
    }

    #[test]
    fn wear_value_matches_techlog() {
        let mut c = Counters {
            flight_hours: 100.0,
            eng_hours: vec![10.0, 20.0],
            ..Default::default()
        };
        c.wear_extra.insert("EngHours:2".into(), 1.5);
        let now = Utc::now();
        assert_eq!(c.wear_value("flightHours", 1, now), 100.0);
        assert_eq!(c.wear_value("engHours", 2, now), 21.5);
        assert_eq!(c.wear_value("engHours", 1, now), 10.0);
    }

    /// Charges: the 1st pass records the history without charging; new items are
    /// charged only once at the rate of each event type.
    #[tokio::test]
    async fn charges_once_after_baseline() {
        let root = std::env::temp_dir().join(format!("simfleet-tl-charges-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("catalog")).unwrap();
        std::fs::create_dir_all(root.join("data")).unwrap();
        std::fs::write(
            root.join("catalog/components.json"),
            r#"{ // parts
              "components": [{"key":"BRAKE","name":"Brake {pos}","ata":32,"kind":"wear","positions":["1","2"],"life":0}],
              "consumables": [{"key":"ENG_OIL","name":"Engine {pos} oil","unit":"qt","positions":["1","2"],"capacity":20}],
            }"#,
        )
        .unwrap();
        std::fs::write(
            root.join("catalog/mel.json"),
            r#"{"items":[{"id":"05-51-01","title":"Hard landing inspection","fixHours":2}]}"#,
        )
        .unwrap();
        std::fs::write(root.join("catalog/spares.json"), r#"{"commonAta":[32],"rareAta":[72]}"#).unwrap();
        std::fs::write(root.join("catalog/limits.json"), r#"{"checks":[]}"#).unwrap();
        let db = root.join("data/techlog.db");
        let mut tl = SqliteConnectOptions::new()
            .filename(&db)
            .create_if_missing(true)
            .connect()
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE airframe (id INTEGER PRIMARY KEY, registration TEXT, variant TEXT, engine TEXT, maintenance TEXT, counters TEXT, consumables TEXT, health TEXT, last_seen_utc TEXT)",
            "CREATE TABLE servicing (id INTEGER PRIMARY KEY, airframe_id INTEGER, utc TEXT, kind TEXT, before REAL, after REAL, unit TEXT)",
            "CREATE TABLE defect (id INTEGER PRIMARY KEY, airframe_id INTEGER, title TEXT, mel_id TEXT, rectified_utc TEXT, rectified_how TEXT)",
            "CREATE TABLE check_record (airframe_id INTEGER, key TEXT, last_done_utc TEXT, last_done_fh REAL, last_done_fc REAL)",
            "INSERT INTO airframe (id, registration, variant, engine) VALUES (1, 'EC-TST', 'A320', 'CFM')",
            "INSERT INTO servicing (airframe_id, utc, kind, before, after) VALUES (1, '2026-10-01T10:00:00Z', 'WASTE', 120, 0)",
            "INSERT INTO check_record VALUES (1, 'DAILY', '2026-10-01T09:00:00Z', 0, 0)",
        ] {
            sqlx::query(sql).execute(&mut tl).await.unwrap();
        }
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE techlog_seen (event_key TEXT PRIMARY KEY, source TEXT NOT NULL, registration TEXT NOT NULL, cost REAL NOT NULL DEFAULT 0, seen_at TEXT NOT NULL)",
            "CREATE TABLE maintenance_log (id INTEGER PRIMARY KEY, registration TEXT, component TEXT, cost REAL, serviced_at TEXT)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        // 1st pass: history recorded, nothing charged.
        assert_eq!(sync_charges_at(&pool, TlSource::Pmdg, &root, &db, None).await.unwrap(), 0);
        // New maintenance in TechLog.
        for sql in [
            "INSERT INTO servicing (airframe_id, utc, kind, before, after) VALUES (1, '2026-10-02T10:00:00Z', 'Replaced: Brake 2', 5, 100)",
            "INSERT INTO servicing (airframe_id, utc, kind, before, after) VALUES (1, '2026-10-02T10:05:00Z', 'ENG_OIL:1', 15, 20)",
            "INSERT INTO defect (airframe_id, title, mel_id, rectified_utc, rectified_how) VALUES (1, 'Hard landing inspection', '05-51-01', '2026-10-02T11:00:00Z', 'fixed')",
            "UPDATE check_record SET last_done_utc = '2026-10-02T12:00:00Z' WHERE key = 'DAILY'",
            // (24/10) Catering done by GSX: it is charged by the GSX receipt.
            "INSERT INTO servicing (airframe_id, utc, kind, before, after, unit) VALUES (1, '2026-10-02T10:10:00Z', 'CATERING', 100, 100, '%, by GSX')",
        ] {
            sqlx::query(sql).execute(&mut tl).await.unwrap();
        }
        tl.close().await.unwrap();
        // A double charge from before (old version) that must disappear.
        sqlx::query("INSERT INTO maintenance_log (registration, component, cost, serviced_at) VALUES ('ECTST', 'techlog:service:CATERING', 900, '2026-10-02T10:10:00Z')")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(sync_charges_at(&pool, TlSource::Pmdg, &root, &db, None).await.unwrap(), 4);
        let rows: Vec<(String, f64)> =
            sqlx::query_as("SELECT component, cost FROM maintenance_log ORDER BY component")
                .fetch_all(&pool)
                .await
                .unwrap();
        // (24/10) Real prices, default rate (110 USD/h, no location):
        // Daily 2.5 h × 1.36 material; inspection 2 h; the 737's carbon brake
        // by exchange 48,000 + 3 h; 5 qt of oil at 23.31 + 0.25 h.
        assert_eq!(
            rows,
            vec![
                ("techlog:check:DAILY".to_string(), 374.0),
                ("techlog:defect:Hard landing inspection".to_string(), 220.0),
                ("techlog:part_replace:Brake 2".to_string(), 48_330.0),
                ("techlog:service:ENG_OIL:1".to_string(), 144.0),
            ]
        );
        // 3rd pass: nothing new → nothing charged.
        assert_eq!(sync_charges_at(&pool, TlSource::Pmdg, &root, &db, None).await.unwrap(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// (06/11) Unified TechLog: one folder per family, the shared part separate, and
    /// the imported history is not charged again.
    #[test]
    fn the_unified_techlog_splits_families_and_catalogs() {
        use crate::maint_prices::Fleet;
        assert_eq!(TlSource::of_family("fenix-a32x"), TlSource::Fenix);
        assert_eq!(TlSource::of_family("PMDG-737"), TlSource::Pmdg);
        assert_eq!(TlSource::of_family("pmdg-777"), TlSource::Pmdg);
        assert_eq!(TlSource::of_family("fsl-a32x"), TlSource::Other);
        assert_eq!(TlSource::of_family("inibuilds-a350"), TlSource::Other);
        assert_eq!(family_label("fsl-a32x").as_deref(), Some("FSL A321neo"));
        assert_eq!(family_label("nueva-familia"), None);
        assert_eq!(fleet_of(TlSource::Other, None, "A321neo"), Fleet::A320);
        assert_eq!(fleet_of(TlSource::Other, None, "A350-900"), Fleet::Widebody);
        assert_eq!(fleet_of(TlSource::Other, None, "A340-600"), Fleet::Widebody);
        assert_eq!(fleet_of(TlSource::Pmdg, None, "777-300ER"), Fleet::Widebody);

        let root = std::env::temp_dir().join(format!("simfleet-tl-unified-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["common", "fenix", "pmdg737", "b777"] {
            std::fs::create_dir_all(root.join("catalog").join(dir)).unwrap();
        }
        let part = |key: &str| format!(r#"{{"components":[{{"key":"{key}","name":"{key}","ata":32}}],"consumables":[]}}"#);
        std::fs::write(root.join("catalog/fenix/components.json"), part("FENIX")).unwrap();
        std::fs::write(root.join("catalog/pmdg737/components.json"), part("B737")).unwrap();
        std::fs::write(root.join("catalog/b777/components.json"), part("B777")).unwrap();
        std::fs::write(root.join("catalog/common/spares.json"), r#"{"commonAta":[32],"rareAta":[72]}"#).unwrap();
        std::fs::write(
            root.join("catalog/fenix/fenix-datarefs.json"),
            r#"{"datarefs":{"oil1Qt":"aircraft.engines.1.oil.quantity"}}"#,
        )
        .unwrap();
        assert!(is_unified(&root));
        let key = |source, variant| catalog_for(&root, source, None, variant).components[0].key.clone();
        assert_eq!(key(TlSource::Fenix, "A320"), "FENIX");
        assert_eq!(key(TlSource::Pmdg, "737-800"), "B737");
        assert_eq!(key(TlSource::Pmdg, "777-300ER"), "B777");
        // FSL has no catalog of its own: the A320 family's.
        assert_eq!(key(TlSource::Other, "A321neo"), "FENIX");
        assert_eq!(catalog_for(&root, TlSource::Fenix, None, "A320").spares.common_ata, vec![32]);
        assert!(oil_follows_sim(TlSource::Fenix, &root));
        assert!(!oil_follows_sim(TlSource::Pmdg, &root));
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::write(root.join("app/TechLog.exe"), "").unwrap();
        assert_eq!(exe_path(TlSource::Pmdg, &root), Some(root.join("app").join("TechLog.exe")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_window_alone_is_not_a_running_techlog() {
        assert!(!ping_ready(&serde_json::json!({ "ok": true, "engine": false })));
        assert!(ping_ready(&serde_json::json!({ "ok": true, "app": "TechLog", "version": "1.2.0" })));
        assert!(ping_ready(&serde_json::json!({ "ok": true, "engine": true })));
    }

    #[test]
    fn a_defect_report_shows_its_texts_whatever_its_shape() {
        use serde_json::json;
        assert_eq!(report_text(&json!(null)), None);
        assert_eq!(report_text(&json!({})), None);
        assert_eq!(report_text(&json!({ "hours": 2 })), None);
        assert_eq!(report_text(&json!(" Vibración en rodaje ")).as_deref(), Some("Vibración en rodaje"));
        assert_eq!(
            report_text(&json!({ "lines": ["Inspeccionado", ""], "by": { "name": "Línea" } })).as_deref(),
            Some("Línea · Inspeccionado"),
        );
    }

    #[test]
    fn the_active_airframe_belongs_to_its_family() {
        let state = serde_json::json!({ "airframe": { "registration": "PH-BCL", "family": "pmdg-737" } });
        assert_eq!(active_reg(TlSource::Pmdg, &state).as_deref(), Some("PHBCL"));
        assert_eq!(active_reg(TlSource::Fenix, &state), None);
        // The old apps do not state the family: their active aircraft is their own.
        let old = serde_json::json!({ "airframe": { "registration": "G-FBIG" } });
        assert_eq!(active_reg(TlSource::Fenix, &old).as_deref(), Some("GFBIG"));
    }

    /// (06/11) On moving to the unified app: what was imported stays as history without
    /// charging even if it has new ids, what was done afterwards is charged once and each
    /// family sees only its own aircraft.
    #[tokio::test]
    async fn the_unified_techlog_charges_from_the_import_on() {
        let root = std::env::temp_dir().join(format!("simfleet-tl-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("catalog/common")).unwrap();
        std::fs::create_dir_all(root.join("catalog/fenix")).unwrap();
        std::fs::create_dir_all(root.join("catalog/pmdg737")).unwrap();
        std::fs::create_dir_all(root.join("data")).unwrap();
        let comps = r#"{"components":[{"key":"BRAKE","name":"Brake {pos}","ata":32,"kind":"wear","positions":["1","2"],"life":0}],"consumables":[]}"#;
        std::fs::write(root.join("catalog/fenix/components.json"), comps).unwrap();
        std::fs::write(root.join("catalog/pmdg737/components.json"), comps).unwrap();
        std::fs::write(root.join("catalog/common/spares.json"), r#"{"commonAta":[32],"rareAta":[72]}"#).unwrap();
        let done = root.join("data/import-done-20261010-120000.json");
        std::fs::write(&done, "{}").unwrap();
        let import: DateTime<Utc> = "2026-10-10T12:00:00Z".parse().unwrap();
        std::fs::File::options()
            .write(true)
            .open(&done)
            .unwrap()
            .set_modified(import.into())
            .unwrap();
        assert_eq!(import_cutoff(&root), Some(import));

        let db = root.join("data/techlog.db");
        let mut tl = SqliteConnectOptions::new()
            .filename(&db)
            .create_if_missing(true)
            .connect()
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE airframe (id INTEGER PRIMARY KEY, family TEXT, created_utc TEXT, registration TEXT, variant TEXT, engine TEXT, maintenance TEXT, counters TEXT, consumables TEXT, health TEXT, last_seen_utc TEXT)",
            "CREATE TABLE servicing (id INTEGER PRIMARY KEY, airframe_id INTEGER, utc TEXT, kind TEXT, before REAL, after REAL, unit TEXT)",
            "CREATE TABLE defect (id INTEGER PRIMARY KEY, airframe_id INTEGER, title TEXT, mel_id TEXT, rectified_utc TEXT, rectified_how TEXT)",
            "CREATE TABLE check_record (airframe_id INTEGER, key TEXT, last_done_utc TEXT, last_done_fh REAL, last_done_fc REAL)",
            "INSERT INTO airframe (id, family, registration, variant, engine) VALUES (1, 'fenix-a32x', 'EC-FNX', 'A320', 'CFM'), (7, 'pmdg-737', 'PH-BCL', '737-800', 'CFM')",
            // Imported: ids different from those SimFleet already saw.
            "INSERT INTO servicing (id, airframe_id, utc, kind, before, after) VALUES (40, 1, '2026-10-01T10:00:00Z', 'Replaced: Brake 1', 0, 100)",
            "INSERT INTO servicing (id, airframe_id, utc, kind, before, after) VALUES (41, 7, '2026-10-01T11:00:00Z', 'Replaced: Brake 1', 0, 100)",
            // Done after importing, before SimFleet sees it.
            "INSERT INTO servicing (id, airframe_id, utc, kind, before, after) VALUES (42, 1, '2026-10-12T10:00:00Z', 'Replaced: Brake 2', 0, 100)",
        ] {
            sqlx::query(sql).execute(&mut tl).await.unwrap();
        }
        tl.close().await.unwrap();
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE techlog_seen (event_key TEXT PRIMARY KEY, source TEXT NOT NULL, registration TEXT NOT NULL, cost REAL NOT NULL, seen_at TEXT NOT NULL)",
            "CREATE TABLE maintenance_log (id INTEGER PRIMARY KEY, registration TEXT, component TEXT, cost REAL, serviced_at TEXT)",
            // What SimFleet already had from the old app.
            "INSERT INTO techlog_seen VALUES ('baseline:fenix:ECFNX', 'fenix', 'ECFNX', 0, '2026-10-01T00:00:00Z')",
            "INSERT INTO techlog_seen VALUES ('svc:fenix:1:3', 'fenix', 'ECFNX', 48000, '2026-10-01T00:00:00Z')",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }

        assert_eq!(sync_charges_at(&pool, TlSource::Fenix, &root, &db, None).await.unwrap(), 1);
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT registration, component FROM maintenance_log").fetch_all(&pool).await.unwrap();
        assert_eq!(rows, vec![("ECFNX".to_string(), "techlog:part_replace:Brake 2".to_string())]);
        // Another pass, and the PMDG family: nothing more to charge.
        assert_eq!(sync_charges_at(&pool, TlSource::Fenix, &root, &db, None).await.unwrap(), 0);
        assert_eq!(sync_charges_at(&pool, TlSource::Pmdg, &root, &db, None).await.unwrap(), 0);
        assert_eq!(sync_charges_at(&pool, TlSource::Other, &root, &db, None).await.unwrap(), 0);
        let baselines: Vec<String> =
            sqlx::query_scalar("SELECT event_key FROM techlog_seen WHERE event_key LIKE 'baseline:u1-%' ORDER BY 1")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(baselines, vec!["baseline:u1-fenix:ECFNX", "baseline:u1-pmdg:PHBCL"]);

        // And from then on, as always: new items are charged once. An aircraft
        // created after the import starts its checks without charging them; what
        // is done to it later is charged, even if SimFleet sees it for the first time.
        let mut tl = SqliteConnectOptions::new().filename(&db).connect().await.unwrap();
        for sql in [
            "INSERT INTO servicing (id, airframe_id, utc, kind, before, after) VALUES (43, 7, '2026-10-13T10:00:00Z', 'Replaced: Brake 2', 0, 100)",
            "INSERT INTO airframe (id, family, created_utc, registration, variant, engine) VALUES (9, 'fenix-a32x', '2026-10-15T08:00:00.1234567+00:00', 'N538AV', 'A320', 'CFM')",
            "INSERT INTO check_record VALUES (9, 'DAILY', '2026-10-15T08:00:00.1234567+00:00', 0, 0)",
            "INSERT INTO check_record VALUES (9, 'C', '2026-10-15T08:00:00.1234567+00:00', 0, 0)",
            "INSERT INTO servicing (id, airframe_id, utc, kind, before, after) VALUES (44, 9, '2026-10-16T08:00:00Z', 'Replaced: Brake 1', 0, 100)",
        ] {
            sqlx::query(sql).execute(&mut tl).await.unwrap();
        }
        tl.close().await.unwrap();
        assert_eq!(sync_charges_at(&pool, TlSource::Pmdg, &root, &db, None).await.unwrap(), 1);
        assert_eq!(sync_charges_at(&pool, TlSource::Pmdg, &root, &db, None).await.unwrap(), 0);
        assert_eq!(sync_charges_at(&pool, TlSource::Fenix, &root, &db, None).await.unwrap(), 1);
        let new: Vec<String> = sqlx::query_scalar("SELECT component FROM maintenance_log WHERE registration = 'N538AV'")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(new, vec!["techlog:part_replace:Brake 1"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// (07/11) An inconsistent copy is never read: it is repeated with a healthy
    /// database and, if that is not possible, a warning is given instead of returning broken data.
    #[tokio::test]
    async fn a_torn_copy_is_not_used() {
        let root = std::env::temp_dir().join(format!("simfleet-tl-torn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let db = root.join("techlog.db");
        let mut tl = SqliteConnectOptions::new().filename(&db).create_if_missing(true).connect().await.unwrap();
        sqlx::query("CREATE TABLE airframe (id INTEGER PRIMARY KEY, registration TEXT)").execute(&mut tl).await.unwrap();
        sqlx::query("INSERT INTO airframe VALUES (1, 'EC-TST')").execute(&mut tl).await.unwrap();
        tl.close().await.unwrap();
        let mut conn = open_snapshot(TlSource::Other, &db).await.unwrap();
        let reg: String = sqlx::query_scalar("SELECT registration FROM airframe").fetch_one(&mut conn).await.unwrap();
        assert_eq!(reg, "EC-TST");
        // Renewing the copy does not affect whoever is still reading the previous one.
        let mut tl = SqliteConnectOptions::new().filename(&db).connect().await.unwrap();
        sqlx::query("UPDATE airframe SET registration = 'EC-NEW'").execute(&mut tl).await.unwrap();
        tl.close().await.unwrap();
        let mut newer = open_snapshot(TlSource::Other, &db).await.unwrap();
        let reg: String = sqlx::query_scalar("SELECT registration FROM airframe").fetch_one(&mut newer).await.unwrap();
        assert_eq!(reg, "EC-NEW");
        let reg: String = sqlx::query_scalar("SELECT registration FROM airframe").fetch_one(&mut conn).await.unwrap();
        assert_eq!(reg, "EC-TST");
        newer.close().await.unwrap();
        conn.close().await.unwrap();
        // A damaged database (header fine, pages overwritten) is not accepted as good.
        let mut bytes = std::fs::read(&db).unwrap();
        bytes[100..].fill(0xFF);
        std::fs::write(&db, bytes).unwrap();
        assert!(open_snapshot(TlSource::Other, &db).await.is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// With no import mark (fresh installation) everything is history.
    #[tokio::test]
    async fn no_import_means_everything_is_history() {
        let root = std::env::temp_dir().join(format!("simfleet-tl-noimport-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("catalog/common")).unwrap();
        std::fs::create_dir_all(root.join("catalog/fenix")).unwrap();
        std::fs::create_dir_all(root.join("data")).unwrap();
        std::fs::write(
            root.join("catalog/fenix/components.json"),
            r#"{"components":[{"key":"BRAKE","name":"Brake {pos}","ata":32,"kind":"wear","positions":["1"],"life":0}],"consumables":[]}"#,
        )
        .unwrap();
        assert_eq!(import_cutoff(&root), None);
        let db = root.join("data/techlog.db");
        let mut tl = SqliteConnectOptions::new()
            .filename(&db)
            .create_if_missing(true)
            .connect()
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE airframe (id INTEGER PRIMARY KEY, family TEXT, registration TEXT, variant TEXT, engine TEXT)",
            "CREATE TABLE servicing (id INTEGER PRIMARY KEY, airframe_id INTEGER, utc TEXT, kind TEXT, before REAL, after REAL, unit TEXT)",
            "CREATE TABLE defect (id INTEGER PRIMARY KEY, airframe_id INTEGER, title TEXT, mel_id TEXT, rectified_utc TEXT, rectified_how TEXT)",
            "CREATE TABLE check_record (airframe_id INTEGER, key TEXT, last_done_utc TEXT, last_done_fh REAL, last_done_fc REAL)",
            "INSERT INTO airframe (id, family, registration, variant, engine) VALUES (1, 'fenix-a32x', 'EC-NEW', 'A320', 'CFM')",
            "INSERT INTO servicing (airframe_id, utc, kind, before, after) VALUES (1, '2026-10-12T10:00:00Z', 'Replaced: Brake 1', 0, 100)",
        ] {
            sqlx::query(sql).execute(&mut tl).await.unwrap();
        }
        tl.close().await.unwrap();
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE techlog_seen (event_key TEXT PRIMARY KEY, source TEXT NOT NULL, registration TEXT NOT NULL, cost REAL NOT NULL, seen_at TEXT NOT NULL)",
            "CREATE TABLE maintenance_log (id INTEGER PRIMARY KEY, registration TEXT, component TEXT, cost REAL, serviced_at TEXT)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        assert_eq!(sync_charges_at(&pool, TlSource::Fenix, &root, &db, None).await.unwrap(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// With the unified TechLog installed (it only reads): its catalogs load with
    /// SimFleet's structures and each part has a price.
    #[test]
    #[ignore]
    fn unified_real_catalogs() {
        use crate::maint_prices::{part, Fleet};
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap();
        let dir = local.join("Programs").join(UNIFIED_NAME);
        assert!(is_unified(&dir), "unified TechLog installed");
        for (source, family, variant, fleet) in [
            (TlSource::Fenix, None, "A320", Fleet::A320),
            (TlSource::Pmdg, None, "737-800", Fleet::B737),
            (TlSource::Pmdg, None, "777-300ER", Fleet::Widebody),
            (TlSource::Other, None, "A350-900", Fleet::Widebody),
            (TlSource::Other, None, "A321neo", Fleet::A320),
            // TechLog 2.x families with their own folder.
            (TlSource::Other, Some("fbw-a320"), "A320", Fleet::A320),
            (TlSource::Other, Some("bbs-757"), "757-200", Fleet::B737),
            (TlSource::Other, Some("ifly-737max"), "737-8", Fleet::B737),
        ] {
            assert_eq!(fleet_of(source, family, variant), fleet);
            let cat = catalog_for(&dir, source, family, variant);
            let missing: Vec<&str> = cat
                .components
                .iter()
                .map(|c| c.key.as_str())
                .filter(|k| part(k, fleet).is_none())
                .collect();
            println!(
                "{variant}: {} parts, {} consumables, {} MEL, {} checks, spares {}/{}; unpriced {}: {:?}",
                cat.components.len(),
                cat.consumables.len(),
                cat.mel.len(),
                cat.limits.checks.len(),
                cat.spares.common_ata.len(),
                cat.spares.rare_ata.len(),
                missing.len(),
                &missing[..missing.len().min(12)],
            );
            assert!(cat.components.len() > 50 && !cat.mel.is_empty() && !cat.limits.checks.is_empty());
            assert!(!cat.spares.common_ata.is_empty());
        }
        assert!(oil_follows_sim(TlSource::Fenix, &dir));
    }

    #[test]
    fn dispatch_rules() {
        let mk = |status: &str, cat: &str| TlDefect {
            id: 1,
            ata: 0,
            title: "x".into(),
            detail: None,
            category: cat.into(),
            status: status.into(),
            mel_id: None,
            position: None,
            raised_utc: None,
            deferred_until: None,
            latest_deferral: None,
            can_defer: true,
            failure: None,
            placard: None,
            restrictions: None,
            report: None,
            parts_expected_utc: None,
            label: None,
        };
        assert_eq!(dispatch_of(&[]).status, "GO");
        assert_eq!(dispatch_of(&[mk("Deferred", "C")]).status, "GO_MEL");
        assert_eq!(dispatch_of(&[mk("Open", "C")]).status, "NO_GO");
        assert_eq!(dispatch_of(&[mk("Open", "NoGo")]).status, "NO_GO");
    }

    /// (29/11) Queued fixes: the NO-GO the launch would warn about is gone
    /// once TechLog applies them; anything not queued still counts.
    #[test]
    fn queued_orders_clear_the_no_go() {
        let mk = |id: i64, title: &str, cat: &str| TlDefect {
            id,
            ata: 0,
            title: title.into(),
            detail: None,
            category: cat.into(),
            status: "Open".into(),
            mel_id: None,
            position: None,
            raised_utc: None,
            deferred_until: None,
            latest_deferral: None,
            can_defer: cat != "NoGo",
            failure: None,
            placard: None,
            restrictions: None,
            report: None,
            parts_expected_utc: None,
            label: None,
        };
        let daily = TlCheck {
            key: "daily".into(),
            name: "Daily check".into(),
            last_done_utc: None,
            due_utc: None,
            overdue: true,
            hours_left: None,
            heavy: false,
            work_hours: None,
            interval_fh: None,
            interval_fc: None,
            interval_days: Some(1),
            due_fh: None,
            due_fc: None,
        };
        let defects = [mk(7, "Daily check overdue", "NoGo"), mk(8, "Cabin light", "C")];
        let checks = [daily];
        let cover = |f: &dyn Fn(&mut PendingCover)| {
            let mut c = PendingCover::default();
            f(&mut c);
            c
        };
        // Nothing queued: still NO-GO.
        assert_eq!(dispatch_after(&defects, &checks, &PendingCover::default()).status, "NO_GO");
        // Fix on the NO-GO item only: the cabin light is still open.
        assert_eq!(dispatch_after(&defects, &checks, &cover(&|c| { c.fixed.insert(7); })).status, "NO_GO");
        // Fix the daily check and defer the light: GO under the MEL.
        let both = cover(&|c| {
            c.fixed.insert(7);
            c.deferred.insert(8);
        });
        assert_eq!(dispatch_after(&defects, &checks, &both).status, "GO_MEL");
        // The daily check queued as a check covers its "overdue" defect.
        let check = cover(&|c| {
            c.checks.insert("daily".into());
            c.fixed.insert(8);
        });
        assert_eq!(dispatch_after(&defects, &checks, &check).status, "GO");
        // A NO-GO item can't be deferred: deferring it doesn't clear it.
        assert_eq!(dispatch_after(&defects, &checks, &cover(&|c| { c.defer_all = true; })).status, "NO_GO");
        // Call maintenance covers everything.
        assert_eq!(dispatch_after(&defects, &checks, &cover(&|c| c.all = true)).status, "GO");
        // "Fix" on an overdue check is sent as that check.
        assert_eq!(overdue_check_key("Daily check overdue", &checks).as_deref(), Some("daily"));
        assert_eq!(overdue_check_key("Cabin light", &checks), None);
        // Orders as stored in the queue.
        let mut c = PendingCover::default();
        c.add("fix", &serde_json::json!({"registration": "C-GWBU", "action": "fix", "id": 7}));
        c.add("check", &serde_json::json!({"action": "check", "key": "daily"}));
        c.add("partFix", &serde_json::json!({"action": "partFix", "ids": [3]}));
        assert!(c.fixed.contains(&7) && c.checks.contains("daily") && !c.all);
    }

    #[test]
    fn parses_fenix_readings() {
        // Real shape of GET /api/fenix-readings (TechLog 2.2.0), without and with values.
        let idle = parse_readings(&serde_json::json!({ "groups": [
            { "name": "Engine oil", "items": [{ "label": "Quantity 1", "value": null, "unit": "qt", "digits": 1 }] }
        ]}));
        assert!(!idle.live);
        assert_eq!(idle.groups[0].items[0].unit, "qt");
        let live = parse_readings(&serde_json::json!({ "groups": [
            { "name": "Hydraulics", "items": [
                { "label": "Green pressure", "value": 3012.4, "unit": "psi", "digits": 0 },
                { "label": "Blue quantity", "value": null, "unit": "L", "digits": 1 }
            ]}
        ]}));
        assert!(live.live);
        assert_eq!(live.groups[0].items[0].value, Some(3012.4));
        assert_eq!(live.groups[0].items[1].value, None);
    }

    #[test]
    fn parses_techlog_cabin_page() {
        // Real shape of GET /api/cabin-systems (TechLog 2.1.2), without and with Fenix.
        let idle = parse_cabin(&serde_json::json!({
            "live": false, "utc": null, "lights": null, "values": {},
            "canSetLights": false, "canSetPreselect": false
        }));
        assert!(!idle.live && idle.values.is_empty() && idle.lights.is_none());
        let live = parse_cabin(&serde_json::json!({
            "live": true, "utc": "2026-10-23T17:00:00Z", "lights": "Dim1",
            "values": { "cabWaterPct": 75.5, "cabDoorD1L": true, "cabSlideD1L": false, "x": "texto" },
            "canSetLights": true, "canSetPreselect": true
        }));
        assert!(live.live && live.can_set_lights && live.can_set_preselect);
        assert_eq!(live.lights.as_deref(), Some("Dim1"));
        assert_eq!(live.values.get("cabWaterPct"), Some(&75.5));
        assert_eq!(live.values.get("cabDoorD1L"), Some(&1.0));
        assert_eq!(live.values.get("cabSlideD1L"), Some(&0.0));
        assert!(!live.values.contains_key("x"));
    }
    /// TechLog 2.x: the catalogue folder, prices and name come from the
    /// airframe's family; a file the folder lacks comes from its sibling.
    #[test]
    fn techlog_2_families_get_their_own_catalogue_prices_and_name() {
        use crate::maint_prices::Fleet;
        let root = tempfile::tempdir().unwrap();
        let cat = root.path().join("catalog");
        let comp = |key: &str| format!(r#"{{"components":[{{"key":"{key}","name":"{key} part","ata":21}}],"consumables":[]}}"#);
        let mel = |id: &str| format!(r#"{{"items":[{{"id":"{id}","title":"{id} item","ata":21,"category":"C"}}]}}"#);
        for (folder, key) in [("fenix", "FENIX"), ("pmdg737", "B737"), ("fbw320", "FBW"), ("b757", "B757"), ("ifly737", "IFLY")] {
            std::fs::create_dir_all(cat.join(folder)).unwrap();
            std::fs::write(cat.join(folder).join("components.json"), comp(key)).unwrap();
        }
        std::fs::write(cat.join("pmdg737").join("mel.json"), mel("21-11-01")).unwrap();
        std::fs::write(cat.join("fbw320").join("mel.json"), mel("21-22-01")).unwrap();
        let key = |family: &str, source| catalog_for(root.path(), source, Some(family), "").components[0].key.clone();
        assert_eq!(key("fbw-a320", TlSource::Other), "FBW", "not the Fenix catalogue any more");
        assert_eq!(key("bbs-757", TlSource::Other), "B757");
        assert_eq!(key("ifly-737max", TlSource::Other), "IFLY");
        assert_eq!(key("pmdg-737", TlSource::Pmdg), "B737");
        // The iFly ships without MEL: the PMDG 737 one, like TechLog.
        let ifly = catalog_for(root.path(), TlSource::Other, Some("ifly-737max"), "737-8");
        assert!(ifly.mel.contains_key("21-11-01"));
        assert!(catalog_for(root.path(), TlSource::Other, Some("fbw-a320"), "A320").mel.contains_key("21-22-01"));
        // A pack not unpacked yet falls back to the type-based choice.
        assert_eq!(key("tfdi-md11", TlSource::Other), "FENIX");

        assert_eq!(fleet_of(TlSource::Other, Some("bbs-757"), "757-200"), Fleet::B737);
        assert_eq!(fleet_of(TlSource::Other, Some("ifly-737max"), "737-8"), Fleet::B737);
        assert_eq!(fleet_of(TlSource::Other, Some("tfdi-md11"), "MD-11"), Fleet::Widebody);
        assert_eq!(fleet_of(TlSource::Other, Some("fbw-a320"), "A320"), Fleet::A320);
        assert_eq!(fleet_of(TlSource::Other, Some("unknown-x"), "A350-900"), Fleet::Widebody);
        for family in ["fbw-a320", "fbw-a380x", "bbs-757", "ifly-737max", "inibuilds-a380", "headwind-a339", "tfdi-md11"] {
            assert!(family_label(family).is_some(), "{family}");
        }
    }

    #[test]
    fn the_unified_port_comes_from_techlog_settings() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(unified_port(root.path()), UNIFIED_PORT);
        std::fs::create_dir_all(root.path().join("data")).unwrap();
        std::fs::write(root.path().join("data").join("client.json"), r#"{"Port":7790,"Aircraft":{}}"#).unwrap();
        assert_eq!(unified_port(root.path()), 7790);
        std::fs::write(root.path().join("data").join("client.json"), r#"{"Port":0}"#).unwrap();
        assert_eq!(unified_port(root.path()), UNIFIED_PORT);
    }
}
