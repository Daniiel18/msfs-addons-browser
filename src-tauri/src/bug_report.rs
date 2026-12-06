//! (04/12) In-app problem reports (#23): bug reports, feature requests and
//! feedback sent from any screen of SimFleet.
//!
//! · What is collected (shown to the pilot before sending): system and
//!   version, the screen and the last screens visited, the open or last
//!   flight, recent errors and the tail of SimFleet's log. Personal data is
//!   removed first: user folder and name, e-mails, tokens and keys.
//! · It goes to the `report-issue` Edge Function with the pilot's licence
//!   session. The server keeps the report private (owner's admin website) and
//!   opens a public GitHub issue with the summary only
//!   (`supabase/functions/report-issue`).
//! · A report that cannot be sent (offline, server down) is kept in
//!   `<data>/bug_reports` and retried in the background.
//! · The test environment sends them too, marked as tests: they reach the
//!   admin website but never GitHub.
//! · The owner answers from the admin website; SimFleet fetches the pilot's
//!   reports with their answers ("My reports") and shows a notice when a new
//!   answer arrives.

use std::path::{Path, PathBuf};
use std::time::Duration;

use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use crate::simconnect_watcher::SharedState;

/// Log lines sent at most (newest first), and their size.
const LOG_LINES: usize = 3000;
const LOG_BYTES: usize = 500_000;
const PENDING_DIR: &str = "bug_reports";
const RETRY_FIRST: Duration = Duration::from_secs(180);
const RETRY_EVERY: Duration = Duration::from_secs(1800);
/// New answers from the developer (or a report marked done): first look,
/// then every few minutes while the pilot has reports, rarely when he has none.
const REPLIES_FIRST: Duration = Duration::from_secs(60);
const REPLIES_EVERY: Duration = Duration::from_secs(180);
const REPLIES_IDLE: Duration = Duration::from_secs(1800);

static EMAIL_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}").unwrap());
static JWT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{4,}").unwrap());
static SECRET_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(access_token|refresh_token|id_token|token|api[_-]?key|apikey|secret|password|passwd|authorization|bearer|activation[_ ]?code|client_secret)(\s*[:=]\s*|\s+)[A-Za-z0-9._\-~+/=]{8,}").unwrap()
});
static USERID_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(userid|user_id|username|pilot_id)=[^&\s]+").unwrap());

/// Removes personal data from text: user folder and name (`error_capture`),
/// e-mails, tokens, keys and account ids in URLs.
pub fn redact(text: &str) -> String {
    let out = crate::error_capture::scrub_full(text);
    let out = JWT_RE.replace_all(&out, "<jwt>");
    let out = EMAIL_RE.replace_all(&out, "<email>");
    let out = SECRET_RE.replace_all(&out, "$1$2<redacted>");
    USERID_RE.replace_all(&out, "$1=<id>").into_owned()
}

/// The newest lines of SimFleet's daily logs (`<data>/logs`), oldest first,
/// redacted.
pub fn log_tail(data_dir: &Path) -> (String, usize) {
    let dir = data_dir.join("logs");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("simfleet") && n.ends_with(".log"))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    let mut lines: Vec<String> = Vec::new();
    let mut bytes = 0usize;
    'files: for f in files.iter().rev() {
        let Ok(raw) = std::fs::read(f) else { continue };
        let text = String::from_utf8_lossy(&raw);
        for line in text.lines().rev() {
            if line.trim().is_empty() {
                continue;
            }
            let clean = redact(line);
            bytes += clean.len() + 1;
            if lines.len() >= LOG_LINES || bytes > LOG_BYTES {
                break 'files;
            }
            lines.push(clean);
        }
    }
    lines.reverse();
    let n = lines.len();
    (lines.join("\n"), n)
}

/// "Windows 11 Pro 24H2 (26100.2605)" from the registry.
fn windows_version() -> Option<String> {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_LOCAL_MACHINE;
        use winreg::RegKey;
        let k = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
            .ok()?;
        let product: String = k.get_value("ProductName").unwrap_or_else(|_| "Windows".into());
        let display: String = k.get_value("DisplayVersion").unwrap_or_default();
        let build: String = k.get_value("CurrentBuild").unwrap_or_default();
        let ubr: u32 = k.get_value("UBR").unwrap_or(0);
        // Windows 11 still says "Windows 10" in ProductName.
        let product = if build.parse::<u32>().unwrap_or(0) >= 22000 {
            product.replace("Windows 10", "Windows 11")
        } else {
            product
        };
        Some(format!("{product} {display} ({build}.{ubr})").replace("  ", " "))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn build_kind() -> &'static str {
    if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    }
}

/// The open flight, else the last one (summary, no track).
async fn flight(pool: &SqlitePool) -> Option<Value> {
    let r = sqlx::query(
        "SELECT id, started_at, ended_at, status, origin_icao, destination_icao, aircraft_title,
                aircraft_registration, callsign, flight_number, source, max_altitude_ft, landing_fpm
         FROM flight_log ORDER BY (ended_at IS NULL) DESC, started_at DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await
    .ok()??;
    Some(json!({
        "id": r.get::<i64, _>("id"),
        "open": r.get::<Option<String>, _>("ended_at").is_none(),
        "startedAt": r.get::<Option<String>, _>("started_at"),
        "endedAt": r.get::<Option<String>, _>("ended_at"),
        "status": r.get::<Option<String>, _>("status"),
        "origin": r.get::<Option<String>, _>("origin_icao"),
        "destination": r.get::<Option<String>, _>("destination_icao"),
        "aircraft": r.get::<Option<String>, _>("aircraft_title"),
        "registration": r.get::<Option<String>, _>("aircraft_registration"),
        "callsign": r.get::<Option<String>, _>("callsign"),
        "flightNumber": r.get::<Option<String>, _>("flight_number"),
        "source": r.get::<Option<String>, _>("source"),
        "maxAltitudeFt": r.try_get::<Option<i64>, _>("max_altitude_ft").ok().flatten(),
        "landingFpm": r.try_get::<Option<i64>, _>("landing_fpm").ok().flatten(),
    }))
}

/// Everything collected for a report, as the pilot reviews it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Collected {
    /// Goes into the public GitHub issue too: build, sim, Windows.
    pub public_context: Value,
    /// Private: screen, navigation, flight, sim connection, recent errors.
    pub context: Value,
    pub logs: String,
    pub log_lines: usize,
}

/// Collects the report's context for `area` (the screen it is about).
pub async fn collect(pool: &SqlitePool, data_dir: &Path, watcher: &SharedState, area: &str) -> Collected {
    let status = watcher.lock().await.status.clone();
    let sim = crate::settings_kv::get(pool, "pref_sim_version")
        .await
        .map(|s| s.trim_start_matches("msfs").to_string())
        .filter(|s| !s.is_empty());
    let locale = crate::settings_kv::get(pool, "pref_language").await;
    let (errors, _) = crate::error_capture::since(0);
    let errors: Vec<Value> = errors
        .iter()
        .rev()
        .take(50)
        .map(|e| json!({ "at": e.at, "target": e.target, "message": e.message, "count": e.count }))
        .collect();
    let (logs, log_lines) = log_tail(data_dir);
    Collected {
        public_context: json!({
            "build": build_kind(),
            "sim": sim.as_ref().map(|s| format!("MSFS {s}")),
            "windows": windows_version(),
        }),
        context: json!({
            "area": area,
            "screen": crate::live_report::active_view(),
            "navigation": crate::live_report::recent_views(),
            "locale": locale,
            "testEnvironment": crate::test_env::is_active(),
            "sim": {
                "connected": status.simconnect_connected,
                "phase": status.phase_label,
                "onGround": status.on_ground,
                "aircraft": status.aircraft_title,
            },
            "flight": flight(pool).await,
            "recentErrors": errors,
            "collectedAt": chrono::Utc::now().to_rfc3339(),
        }),
        logs,
        log_lines,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportFile {
    pub name: String,
    pub mime: String,
    /// Base64, without the data-URL prefix.
    pub data: String,
}

/// What the pilot fills in.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportInput {
    pub kind: String,
    pub area: String,
    pub title: String,
    pub description: String,
    pub steps: Option<String>,
    pub expected: Option<String>,
    pub actual: Option<String>,
    /// The pilot may leave the log out.
    pub include_logs: bool,
    #[serde(default)]
    pub files: Vec<ReportFile>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "status")]
pub enum Outcome {
    /// On the server; `issue_url` once GitHub took it. `test`: sent from the
    /// test environment (never published on GitHub).
    Sent { code: String, issue_url: Option<String>, test: bool },
    /// Kept here, retried later ("offline", "no_session", "test_env").
    Queued { reason: String },
}

/// The body for `report-issue`.
fn payload(input: &ReportInput, c: &Collected) -> Value {
    json!({
        "action": "submit",
        "kind": input.kind,
        "area": input.area,
        "title": input.title,
        "description": input.description,
        "steps": input.steps,
        "expected": input.expected,
        "actual": input.actual,
        "appVersion": env!("CARGO_PKG_VERSION"),
        "publicContext": c.public_context,
        "context": c.context,
        "logs": if input.include_logs { Some(&c.logs) } else { None },
        "files": input.files,
        "test": crate::test_env::is_active(),
    })
}

enum Post {
    Sent { code: String, issue_url: Option<String> },
    /// Worth retrying later.
    Retry(String),
    /// The server refused it for good (licence, too many, invalid).
    Refused(String),
}

/// Calls `report-issue` with the pilot's licence session.
async fn call(data_dir: &Path, body: &Value) -> Result<reqwest::Response, &'static str> {
    let Some(token) = crate::licensing::session_access_token(data_dir).await else {
        return Err("no_session");
    };
    let (url, key) = crate::licensing::supabase_project();
    reqwest::Client::new()
        .post(format!("{url}/functions/v1/report-issue"))
        .header("apikey", key)
        .bearer_auth(token)
        .timeout(Duration::from_secs(90))
        .json(body)
        .send()
        .await
        .map_err(|e| {
            tracing::warn!(target: "bug_report", "report-issue unreachable: {e}");
            "offline"
        })
}

async fn post(data_dir: &Path, body: &Value) -> Post {
    let resp = match call(data_dir, body).await {
        Err("no_session") => return Post::Retry("no_session".into()),
        Ok(r) => r,
        Err(_) => return Post::Retry("offline".into()),
    };
    let status = resp.status();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    let code = v.get("code").and_then(Value::as_str).unwrap_or("").to_string();
    if status.is_success() && !code.is_empty() {
        return Post::Sent { code, issue_url: v.get("issueUrl").and_then(Value::as_str).map(String::from) };
    }
    tracing::warn!(target: "bug_report", "report refused: {status} {code}");
    if status.is_server_error() || status.as_u16() == 401 {
        Post::Retry(if status.as_u16() == 401 { "no_session".into() } else { "offline".into() })
    } else {
        Post::Refused(if code.is_empty() { status.as_u16().to_string() } else { code })
    }
}

fn pending_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(PENDING_DIR)
}

fn keep(data_dir: &Path, body: &Value) -> anyhow::Result<()> {
    let dir = pending_dir(data_dir);
    std::fs::create_dir_all(&dir)?;
    let name = format!("report-{}.json", chrono::Utc::now().format("%Y%m%dT%H%M%S%3fZ"));
    std::fs::write(dir.join(name), serde_json::to_vec(body)?)?;
    Ok(())
}

/// Sends a report now; kept for later when it cannot go.
pub async fn send(
    pool: &SqlitePool,
    data_dir: &Path,
    watcher: &SharedState,
    input: &ReportInput,
) -> Result<Outcome, String> {
    let kind = input.kind.as_str();
    if !["bug", "feature", "feedback"].contains(&kind) {
        return Err("bad_kind".into());
    }
    if input.title.trim().is_empty() || input.description.trim().is_empty() {
        return Err("missing_text".into());
    }
    let mut input = input.clone();
    // What the pilot writes goes public: drop what identifies them.
    input.title = redact(input.title.trim());
    input.description = redact(input.description.trim());
    input.steps = input.steps.as_deref().map(|s| redact(s.trim())).filter(|s| !s.is_empty());
    input.expected = input.expected.as_deref().map(|s| redact(s.trim())).filter(|s| !s.is_empty());
    input.actual = input.actual.as_deref().map(|s| redact(s.trim())).filter(|s| !s.is_empty());
    let collected = collect(pool, data_dir, watcher, &input.area).await;
    let body = payload(&input, &collected);
    match post(data_dir, &body).await {
        Post::Sent { code, issue_url } => {
            tracing::info!(target: "bug_report", "report {code} sent");
            Ok(Outcome::Sent { code, issue_url, test: crate::test_env::is_active() })
        }
        Post::Retry(reason) => {
            keep(data_dir, &body).map_err(|e| e.to_string())?;
            Ok(Outcome::Queued { reason })
        }
        Post::Refused(code) => Err(code),
    }
}

/// Reports kept for later.
pub fn pending_count(data_dir: &Path) -> usize {
    std::fs::read_dir(pending_dir(data_dir))
        .map(|rd| rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).count())
        .unwrap_or(0)
}

/// Sends the kept reports; returns the codes that went.
pub async fn retry_pending(data_dir: &Path) -> Vec<String> {
    let mut sent = Vec::new();
    let Ok(rd) = std::fs::read_dir(pending_dir(data_dir)) else { return sent };
    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    for f in files {
        let Ok(mut body) = std::fs::read(&f).map_err(|_| ()).and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|_| ())) else {
            let _ = std::fs::remove_file(&f);
            continue;
        };
        // A report kept in the test environment stays a test (never GitHub),
        // also when it was written before the flag existed.
        if crate::test_env::is_active() {
            body["test"] = Value::Bool(true);
        }
        match post(data_dir, &body).await {
            Post::Sent { code, .. } => {
                let _ = std::fs::remove_file(&f);
                sent.push(code);
            }
            Post::Refused(code) => {
                tracing::warn!(target: "bug_report", "kept report dropped: {code}");
                let _ = std::fs::remove_file(&f);
            }
            Post::Retry(_) => break,
        }
    }
    sent
}

// ---------------------------------------------------------------- my reports

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportReply {
    pub id: i64,
    pub body: String,
    /// "dev" (the developer) | "pilot" (the pilot himself)
    #[serde(default = "dev_author")]
    pub author: String,
    pub created_at: String,
    pub seen_at: Option<String>,
}

/// One of the pilot's reports, with the developer's answers.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MyReport {
    pub id: i64,
    pub code: String,
    pub kind: String,
    pub title: String,
    /// "open" | "in_progress" | "done"
    pub status: String,
    pub issue_url: Option<String>,
    pub created_at: String,
    pub updated_at: Option<String>,
    #[serde(default)]
    pub is_test: bool,
    #[serde(default)]
    pub replies: Vec<ReportReply>,
    /// When it was marked done.
    #[serde(default)]
    pub done_at: Option<String>,
    /// The pilot's verdict once done: "satisfied" | "unsatisfied".
    #[serde(default)]
    pub rating: Option<String>,
    #[serde(default)]
    pub rating_comment: Option<String>,
    #[serde(default)]
    pub rated_at: Option<String>,
}

fn dev_author() -> String {
    "dev".into()
}

impl ReportReply {
    fn from_dev(&self) -> bool {
        self.author != "pilot"
    }
}

/// Error text of a refused call: the function's `code`, else the HTTP status.
async fn refusal(resp: reqwest::Response) -> String {
    let status = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    v.get("code").and_then(Value::as_str).map(String::from).unwrap_or_else(|| status.to_string())
}

/// The pilot writes to the developer in one of his reports.
/// Errors: "no_session" | "offline" | "missing_text" | "too_many" | "not_found" | status.
pub async fn send_message(data_dir: &Path, id: i64, body: &str) -> Result<ReportReply, String> {
    let body = body.trim();
    if body.is_empty() {
        return Err("missing_text".into());
    }
    let resp = call(data_dir, &json!({ "action": "message", "id": id, "body": body, "public": true })).await.map_err(String::from)?;
    if !resp.status().is_success() {
        return Err(refusal(resp).await);
    }
    let v: Value = resp.json().await.map_err(|_| "offline".to_string())?;
    serde_json::from_value(v.get("reply").cloned().unwrap_or(Value::Null)).map_err(|e| e.to_string())
}

/// The pilot says whether he was satisfied with a done report.
/// Errors: "no_session" | "offline" | "not_done" | "not_found" | status.
pub async fn rate(data_dir: &Path, id: i64, satisfied: bool, comment: Option<&str>) -> Result<(), String> {
    let comment = comment.map(str::trim).filter(|c| !c.is_empty());
    let resp = call(data_dir, &json!({ "action": "rate", "id": id, "satisfied": satisfied, "comment": comment }))
        .await
        .map_err(String::from)?;
    if resp.status().is_success() { Ok(()) } else { Err(refusal(resp).await) }
}

/// The pilot's reports (newest first). Errors: "no_session" | "offline" | code.
pub async fn mine(data_dir: &Path) -> Result<Vec<MyReport>, String> {
    let resp = call(data_dir, &json!({ "action": "mine" })).await.map_err(String::from)?;
    if !resp.status().is_success() {
        return Err(resp.status().as_u16().to_string());
    }
    let v: Value = resp.json().await.map_err(|_| "offline".to_string())?;
    serde_json::from_value(v.get("reports").cloned().unwrap_or(Value::Array(vec![]))).map_err(|e| e.to_string())
}

/// Marks answers as read on the server.
pub async fn mark_seen(data_dir: &Path, reply_ids: &[i64]) -> Result<(), String> {
    if reply_ids.is_empty() {
        return Ok(());
    }
    let resp = call(data_dir, &json!({ "action": "seen", "replyIds": reply_ids })).await.map_err(String::from)?;
    if resp.status().is_success() { Ok(()) } else { Err(resp.status().as_u16().to_string()) }
}

/// Answers already announced with a notice (so each one is announced once).
const NOTIFIED_FILE: &str = "bug_report_replies_notified.json";

fn notified(data_dir: &Path) -> std::collections::HashSet<i64> {
    std::fs::read(data_dir.join(NOTIFIED_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Unread answers not announced yet; remembers them as announced.
fn take_new_replies(data_dir: &Path, reports: &[MyReport]) -> Vec<(String, i64)> {
    let mut seen = notified(data_dir);
    let mut new = Vec::new();
    for r in reports {
        for x in &r.replies {
            if x.from_dev() && x.seen_at.is_none() && seen.insert(x.id) {
                new.push((r.code.clone(), x.id));
            }
        }
    }
    if !new.is_empty() {
        let _ = std::fs::write(data_dir.join(NOTIFIED_FILE), serde_json::to_vec(&seen).unwrap_or_default());
    }
    new
}

/// Reports already announced as done, as "<id>@<done_at>" (a report reopened
/// and closed again is announced again).
const DONE_NOTIFIED_FILE: &str = "bug_report_done_notified.json";

/// Reports marked done and not announced yet; remembers them. The first time
/// (no file yet) it only remembers: reports closed before this version are
/// not announced all at once.
fn take_newly_done(data_dir: &Path, reports: &[MyReport]) -> Vec<String> {
    let path = data_dir.join(DONE_NOTIFIED_FILE);
    let first = !path.exists();
    let mut seen: std::collections::HashSet<String> =
        std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut new = Vec::new();
    // (05/12) Test reports (the test environment, the admin's trials) are never announced.
    for r in reports.iter().filter(|r| r.status == "done" && r.rating.is_none() && !r.is_test) {
        let key = format!("{}@{}", r.id, r.done_at.as_deref().unwrap_or(""));
        if seen.insert(key) && !first {
            new.push(r.code.clone());
        }
    }
    if first || !new.is_empty() {
        let _ = std::fs::write(&path, serde_json::to_vec(&seen).unwrap_or_default());
    }
    new
}

/// Looks for new answers and reports marked done, and announces them.
/// Returns how many reports the pilot has (`None` when it could not look).
async fn check_replies(app: &tauri::AppHandle, data_dir: &Path) -> Option<usize> {
    let reports = mine(data_dir).await.ok()?;
    let mut answered: Vec<String> = take_new_replies(data_dir, &reports).into_iter().map(|(c, _)| c).collect();
    answered.dedup();
    let resolved = take_newly_done(data_dir, &reports);
    if answered.is_empty() && resolved.is_empty() {
        return Some(reports.len());
    }
    tracing::info!(target: "bug_report", "reports answered: [{}], done: [{}]", answered.join(", "), resolved.join(", "));
    use tauri::Emitter;
    // The interface plays a chime and refreshes the list.
    let _ = app.emit("report://replies", json!({ "replies": answered.len(), "resolved": resolved.len() }));
    if !resolved.is_empty() {
        crate::desktop_notice::show(
            app,
            crate::tr!("report.done.title"),
            Some(crate::tr!("report.done.body", codes = resolved.join(", "))),
            Some("success".into()),
            false,
        );
    }
    if !answered.is_empty() {
        crate::desktop_notice::show(
            app,
            crate::tr!("report.reply.title"),
            Some(crate::tr!("report.reply.body", codes = answered.join(", "))),
            Some("info".into()),
            false,
        );
    }
    Some(reports.len())
}

/// Background retry of kept reports and check for new answers.
pub fn spawn(app: tauri::AppHandle, data_dir: PathBuf) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(REPLIES_FIRST).await;
        let mut has_reports = check_replies(&app, &data_dir).await.is_none_or(|n| n > 0);
        let mut last_replies = std::time::Instant::now();
        let started = std::time::Instant::now();
        let mut last_retry: Option<std::time::Instant> = None;
        loop {
            tokio::time::sleep(REPLIES_EVERY).await;
            let every = if has_reports { REPLIES_EVERY } else { REPLIES_IDLE };
            if last_replies.elapsed() >= every {
                last_replies = std::time::Instant::now();
                // Unknown (offline, signed out) counts as "has reports".
                has_reports = check_replies(&app, &data_dir).await.is_none_or(|n| n > 0);
            }
            let retry_due = match last_retry {
                None => started.elapsed() + REPLIES_FIRST >= RETRY_FIRST,
                Some(t) => t.elapsed() >= RETRY_EVERY,
            };
            if !retry_due {
                continue;
            }
            last_retry = Some(std::time::Instant::now());
            if pending_count(&data_dir) > 0 {
                let sent = retry_pending(&data_dir).await;
                if !sent.is_empty() {
                    tracing::info!(target: "bug_report", "kept reports sent: {}", sent.join(", "));
                    crate::desktop_notice::show(
                        &app,
                        crate::tr!("report.sentLater.title"),
                        Some(crate::tr!("report.sentLater.body", codes = sent.join(", "))),
                        Some("success".into()),
                        false,
                    );
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_data_is_removed() {
        let line = "GET https://www.simbrief.com/api/xml.fetcher.php?userid=50956&json=1 by pilot@example.com \
                    Authorization: Bearer abcdefghijklmnop token=1234567890abcdef \
                    eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U";
        let out = redact(line);
        assert!(!out.contains("50956"), "{out}");
        assert!(!out.contains("pilot@example.com"), "{out}");
        assert!(!out.contains("abcdefghijklmnop"), "{out}");
        assert!(!out.contains("1234567890abcdef"), "{out}");
        assert!(!out.contains("eyJhbGci"), "{out}");
        assert!(out.contains("userid=<id>") && out.contains("<email>") && out.contains("<jwt>"), "{out}");
    }

    fn report(id: i64, status: &str, done_at: Option<&str>, replies: Vec<(i64, &str, bool)>) -> MyReport {
        MyReport {
            id,
            code: format!("SF-{id}"),
            kind: "bug".into(),
            title: "t".into(),
            status: status.into(),
            issue_url: None,
            created_at: "2026-12-05T10:00:00Z".into(),
            updated_at: None,
            is_test: false,
            replies: replies
                .into_iter()
                .map(|(rid, author, seen)| ReportReply {
                    id: rid,
                    body: "b".into(),
                    author: author.into(),
                    created_at: "2026-12-05T10:00:00Z".into(),
                    seen_at: seen.then(|| "2026-12-05T11:00:00Z".into()),
                })
                .collect(),
            done_at: done_at.map(String::from),
            rating: None,
            rating_comment: None,
            rated_at: None,
        }
    }

    #[test]
    fn only_the_developers_unread_answers_are_announced_once() {
        let dir = std::env::temp_dir().join(format!("sf-bugreport-replies-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let reports = vec![report(1, "open", None, vec![(10, "dev", false), (11, "pilot", false), (12, "dev", true)])];
        assert_eq!(take_new_replies(&dir, &reports), vec![("SF-1".to_string(), 10)]);
        assert!(take_new_replies(&dir, &reports).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn done_reports_are_announced_once_and_again_after_reopening() {
        let dir = std::env::temp_dir().join(format!("sf-bugreport-done-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // First look: reports already done before are only remembered.
        assert!(take_newly_done(&dir, &[report(1, "done", Some("a"), vec![])]).is_empty());
        let now = [report(1, "done", Some("a"), vec![]), report(2, "done", Some("b"), vec![]), report(3, "open", None, vec![])];
        assert_eq!(take_newly_done(&dir, &now), vec!["SF-2".to_string()]);
        assert!(take_newly_done(&dir, &now).is_empty());
        // Reopened and closed again: a new done_at.
        assert_eq!(take_newly_done(&dir, &[report(1, "done", Some("c"), vec![])]), vec!["SF-1".to_string()]);
        // A test report is never announced.
        let mut test = report(4, "done", Some("d"), vec![]);
        test.is_test = true;
        assert!(take_newly_done(&dir, &[test]).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replies_without_author_are_the_developers() {
        let r: ReportReply = serde_json::from_value(json!({ "id": 1, "body": "x", "createdAt": "z", "seenAt": null })).unwrap();
        assert!(r.from_dev());
    }

    #[test]
    fn ordinary_log_text_is_left_alone() {
        let line = "[INFO] 26/12/04 08:58:53 scan: scan_community: 102 packages, version 10.3.1, code 3875";
        assert_eq!(redact(line), line);
    }

    #[test]
    fn the_log_tail_keeps_the_newest_lines_in_order() {
        let dir = std::env::temp_dir().join(format!("sf-bugreport-{}", std::process::id()));
        let logs = dir.join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("simfleet.2026-12-03.log"), "old 1\nold 2\n").unwrap();
        std::fs::write(logs.join("simfleet.2026-12-04.log"), "new 1\n\nnew 2\n").unwrap();
        let (text, n) = log_tail(&dir);
        assert_eq!(n, 4);
        assert_eq!(text, "old 1\nold 2\nnew 1\nnew 2");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
