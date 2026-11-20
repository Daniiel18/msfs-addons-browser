//! (v6.2.15) Memory diagnostics — enumerates SimFleet's process TREE
//! (the main binary + the WebView2 child processes + any process
//! the app has launched) with each one's RAM (working set). Useful to
//! hunt memory leaks: Task Manager groups the WebView2s under "SimFleet",
//! so here we break them down to see WHO is consuming.
//!
//! The command also dumps the report to the log (`target: "diag"`). In the frontend
//! it is behind an access key (Diagnostics section of Settings).

use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

// ─────────────────────────────────────────────────────────────────────────
// (v6.2.16) ACTIVITY metrics of the internal subsystems. Not memory
// per subsystem (they all share the process heap), but live counters to
// see which one is working too much (or stuck). Each subsystem
// calls its `note_*` at its hot spot; the Diagnostics panel reads them.
// ─────────────────────────────────────────────────────────────────────────

static SIMCONNECT_CONNECTED: AtomicBool = AtomicBool::new(false);
static SIMCONNECT_EMITS: AtomicU64 = AtomicU64::new(0);
static SIMCONNECT_LAST_EMIT_MS: AtomicI64 = AtomicI64::new(0);
static TRACK_ROWS_WRITTEN: AtomicU64 = AtomicU64::new(0);
static CLOUD_UPLOADS: AtomicU64 = AtomicU64::new(0);
static CLOUD_LAST_BYTES: AtomicU64 = AtomicU64::new(0);
static CLOUD_LAST_MS: AtomicI64 = AtomicI64::new(0);
static CLOUD_BUSY: AtomicBool = AtomicBool::new(false);
static RECORDER_ARMED: AtomicBool = AtomicBool::new(false);

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// SimConnect emitted a state to the frontend (with its real connection flag).
pub fn note_simconnect_emit(connected: bool) {
    SIMCONNECT_CONNECTED.store(connected, Ordering::Relaxed);
    SIMCONNECT_EMITS.fetch_add(1, Ordering::Relaxed);
    SIMCONNECT_LAST_EMIT_MS.store(now_ms(), Ordering::Relaxed);
}

/// `n` track points were written to the DB.
pub fn note_track_rows(n: u64) {
    TRACK_ROWS_WRITTEN.fetch_add(n, Ordering::Relaxed);
}

/// The cloud upload started (`true`) or finished (`false`).
pub fn note_cloud_busy(busy: bool) {
    CLOUD_BUSY.store(busy, Ordering::Relaxed);
}

/// A snapshot upload of `bytes` to the cloud completed.
pub fn note_cloud_upload(bytes: u64) {
    CLOUD_UPLOADS.fetch_add(1, Ordering::Relaxed);
    CLOUD_LAST_BYTES.store(bytes, Ordering::Relaxed);
    CLOUD_LAST_MS.store(now_ms(), Ordering::Relaxed);
}

/// The landing recorder is armed (`true`) or not.
pub fn note_recorder_armed(armed: bool) {
    RECORDER_ARMED.store(armed, Ordering::Relaxed);
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppMetrics {
    pub simconnect_connected: bool,
    pub simconnect_emits: u64,
    pub simconnect_last_emit_ms: i64,
    pub track_rows_written: u64,
    pub cloud_busy: bool,
    pub cloud_uploads: u64,
    pub cloud_last_bytes: u64,
    pub cloud_last_ms: i64,
    pub recorder_armed: bool,
    pub now_ms: i64,
}

/// Reads the activity metrics of the internal subsystems (backend).
#[tauri::command]
pub fn diagnostics_app_metrics() -> AppMetrics {
    AppMetrics {
        simconnect_connected: SIMCONNECT_CONNECTED.load(Ordering::Relaxed),
        simconnect_emits: SIMCONNECT_EMITS.load(Ordering::Relaxed),
        simconnect_last_emit_ms: SIMCONNECT_LAST_EMIT_MS.load(Ordering::Relaxed),
        track_rows_written: TRACK_ROWS_WRITTEN.load(Ordering::Relaxed),
        cloud_busy: CLOUD_BUSY.load(Ordering::Relaxed),
        cloud_uploads: CLOUD_UPLOADS.load(Ordering::Relaxed),
        cloud_last_bytes: CLOUD_LAST_BYTES.load(Ordering::Relaxed),
        cloud_last_ms: CLOUD_LAST_MS.load(Ordering::Relaxed),
        recorder_armed: RECORDER_ARMED.load(Ordering::Relaxed),
        now_ms: now_ms(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcInfo {
    pub pid: u32,
    pub parent_pid: Option<u32>,
    pub name: String,
    pub memory_bytes: u64,
    /// true if it is SimFleet's main process (the Rust binary).
    pub is_main: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcReport {
    pub total_bytes: u64,
    pub count: usize,
    pub processes: Vec<ProcInfo>,
}

/// Enumerates our own process tree (current PID + all its descendants) and
/// reports each one's RAM, sorted from largest to smallest. Logs the report.
#[tauri::command]
pub fn diagnostics_process_tree() -> ProcReport {
    use std::collections::HashMap;
    use sysinfo::{get_current_pid, ProcessRefreshKind, ProcessesToUpdate, System};

    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::new().with_memory(),
    );

    let me = match get_current_pid() {
        Ok(p) => p.as_u32(),
        Err(_) => {
            return ProcReport {
                total_bytes: 0,
                count: 0,
                processes: Vec::new(),
            }
        }
    };

    // pid -> parent pid (to resolve descendants through the parent chain).
    let mut parent_of: HashMap<u32, Option<u32>> = HashMap::new();
    for (pid, proc) in sys.processes() {
        parent_of.insert(pid.as_u32(), proc.parent().map(|p| p.as_u32()));
    }
    // Is `start` the current process or a descendant of it?
    let is_ours = |start: u32| -> bool {
        if start == me {
            return true;
        }
        let mut cur = start;
        for _ in 0..64 {
            match parent_of.get(&cur).copied().flatten() {
                Some(p) if p == me => return true,
                Some(p) => cur = p,
                None => return false,
            }
        }
        false
    };

    let mut processes: Vec<ProcInfo> = Vec::new();
    let mut total = 0u64;
    for (pid, proc) in sys.processes() {
        let pu = pid.as_u32();
        if is_ours(pu) {
            let mem = proc.memory();
            total += mem;
            processes.push(ProcInfo {
                pid: pu,
                parent_pid: proc.parent().map(|p| p.as_u32()),
                name: proc.name().to_string_lossy().into_owned(),
                memory_bytes: mem,
                is_main: pu == me,
            });
        }
    }
    processes.sort_by(|a, b| b.memory_bytes.cmp(&a.memory_bytes));

    tracing::info!(
        target: "diag",
        "Árbol de procesos SimFleet: {} procesos, total {:.1} MB",
        processes.len(),
        total as f64 / 1_048_576.0
    );
    for p in &processes {
        tracing::info!(
            target: "diag",
            "  {} (pid {}, parent {:?}) -> {:.1} MB",
            p.name,
            p.pid,
            p.parent_pid,
            p.memory_bytes as f64 / 1_048_576.0
        );
    }

    ProcReport {
        total_bytes: total,
        count: processes.len(),
        processes,
    }
}
