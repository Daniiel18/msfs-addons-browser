//! Licence check: Google sign-in through Supabase Auth and a lease signed by
//! the `license` Edge Function.
//!
//! Flow: the user signs in with Google (PKCE, the browser comes back to a
//! one-shot listener on 127.0.0.1:47321); the access token is sent to the
//! licence service with this PC's device hash; the service answers with a
//! lease signed with Ed25519. SimFleet trusts only a lease whose signature
//! matches `LEASE_PUBLIC_KEY`, whose device is this PC and that has not
//! expired, so editing local files cannot grant access. The lease allows
//! `LEASE_DAYS` without reaching the service; Google sign-in is required
//! again every 30 days (the service enforces it).
//!
//! Stored state (`<data>/license.bin`) is encrypted with Windows DPAPI for
//! the current Windows user. It holds the Supabase refresh token, the last
//! lease and the latest clock reading seen, to notice a clock turned back.
//!
//! While no valid lease is present, `lib.rs` refuses every command except the
//! ones listed in `allowed_while_locked`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD as B64URL};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const SUPABASE_URL: &str = "https://irdsvqxnomatntkwfmax.supabase.co";
/// Public (`anon`) key: meant for clients; every table it reaches is behind RLS.
const SUPABASE_ANON_KEY: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJzdXBhYmFzZSIsInJlZiI6ImlyZHN2cXhub21hdG50a3dmbWF4Iiwicm9sZSI6ImFub24iLCJpYXQiOjE3ODE5MzY5NTIsImV4cCI6MjA5NzUxMjk1Mn0.WnRtvnrvxoY4v5mDFZWnNeq9iPrmcEK2rRoQN6tW8Nw";
/// Public half of the key the licence service signs leases with.
const LEASE_PUBLIC_KEY: &str = "h9e5y31j1P2B8G7iOo6ZdQIqxOMO6YwCEYDnCQ4J6pU=";
const CALLBACK_PORT: u16 = 47321;
const CALLBACK_PATH: &str = "/auth/callback";
/// A clock that went back further than this since the last run is ignored.
const CLOCK_SLACK_SECS: i64 = 10 * 60;

static LICENSED: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<Option<Stored>> = Mutex::new(None);

/// Whether the app may be used right now (checked by the command gate).
pub fn is_licensed() -> bool {
    bypass() || LICENSED.load(Ordering::Relaxed)
}

/// Commands that work without a licence: the licence screen itself, the
/// language, error logging and app updates (a user stuck on an old build must
/// still be able to update). The splash reads the settings before the
/// licence to know whether to look for updates.
pub fn allowed_while_locked(command: &str) -> bool {
    command.starts_with("license_")
        || matches!(
            command,
            "set_backend_locale"
                | "set_active_view"
                | "get_app_settings"
                | "ui_log"
                | "check_for_update"
                | "install_update"
                | "get_update_progress"
                | "fsto_embed_hide"
                | "is_test_env"
                | "profile_id"
        )
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct Stored {
    refresh_token: Option<String>,
    /// base64url payload + signature, exactly as the service returned them.
    lease: Option<String>,
    sig: Option<String>,
    /// Latest Unix time this install saw (clock-rollback guard).
    last_seen: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Lease {
    v: u32,
    sub: String,
    email: Option<String>,
    lic: String,
    dev: String,
    iat: i64,
    exp: i64,
    reauth: i64,
    nonce: String,
}

/// What the licence screen shows.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenseStatus {
    /// ok | signed_out | pending | suspended | revoked | expired | device_limit
    /// | device_blocked | reauth_required | offline_expired | error
    pub state: String,
    pub email: Option<String>,
    /// Unix seconds: the lease runs out (offline allowance).
    pub expires_at: Option<i64>,
    /// Unix seconds: Google sign-in needed again.
    pub reauth_at: Option<i64>,
    pub message: Option<String>,
}

impl LicenseStatus {
    fn of(state: &str) -> Self {
        Self { state: state.into(), email: None, expires_at: None, reauth_at: None, message: None }
    }
    fn ok(l: &Lease) -> Self {
        Self {
            state: "ok".into(),
            email: l.email.clone(),
            expires_at: Some(l.exp),
            reauth_at: Some(l.reauth),
            message: None,
        }
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

// ------------------------------------------------------------------ storage

/// The session belongs to the PC, not to an account profile: it lives in
/// the data folder's root (`crate::profiles`), whichever profile is open.
/// (05/12) Set by "Sign out" until the next sign-in: renewals already in
/// flight must not restore the session it removed.
static SIGNED_OUT: AtomicBool = AtomicBool::new(false);

/// (05/12) The PC's data folder (where `license.bin` lives). The licence
/// commands run before the app state is ready (the splash calls them while
/// the data profile is still being chosen), so they wait for the folder
/// instead of needing `AppState`.
async fn root_dir() -> PathBuf {
    for _ in 0..300 {
        if let Some(r) = crate::profiles::root() {
            return r.to_path_buf();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    PathBuf::new()
}

/// The data folder of the profile in use, once the app state is ready.
async fn profile_dir(app: &tauri::AppHandle) -> Option<PathBuf> {
    use tauri::Manager;
    for _ in 0..600 {
        if let Some(st) = app.try_state::<crate::AppState>() {
            return Some(st.data_dir.clone());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
}

fn store_path(data: &Path) -> PathBuf {
    crate::profiles::root().unwrap_or(data).join("license.bin")
}

/// (05/12) The account of the stored lease (user id, e-mail), if genuine and
/// for this PC, whatever its expiry. Decides the data profile at startup.
pub fn stored_account() -> Option<(String, Option<String>)> {
    let s = load(Path::new(""));
    let lease = verify(s.lease.as_deref()?, s.sig.as_deref()?).ok()?;
    (lease.dev == device_hash()).then_some((lease.sub, lease.email))
}

fn load(data: &Path) -> Stored {
    let Ok(bytes) = std::fs::read(store_path(data)) else { return Stored::default() };
    match dpapi::unprotect(&bytes).ok().and_then(|plain| serde_json::from_slice(&plain).ok()) {
        Some(s) => s,
        None => {
            tracing::warn!(target: "license", "stored licence state unreadable; starting signed out");
            Stored::default()
        }
    }
}

fn save(data: &Path, s: &Stored) -> Result<()> {
    if SIGNED_OUT.load(Ordering::SeqCst) {
        return Ok(());
    }
    let plain = serde_json::to_vec(s)?;
    let sealed = dpapi::protect(&plain)?;
    let path = store_path(data);
    let tmp = path.with_extension("bin.tmp");
    std::fs::write(&tmp, sealed)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

// ------------------------------------------------------------------ device

/// Salted hash of this PC's Windows installation id. The raw id never leaves
/// the PC; reinstalling Windows gives a new device.
pub fn device_hash() -> String {
    let id = machine_guid().unwrap_or_else(|| "no-machine-guid".into());
    let mut h = Sha256::new();
    h.update(b"simfleet-device-v1:");
    h.update(id.trim().to_ascii_lowercase().as_bytes());
    format!("{:x}", h.finalize())
}

#[cfg(windows)]
fn machine_guid() -> Option<String> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};
    let key = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE\Microsoft\Cryptography", KEY_READ | KEY_WOW64_64KEY)
        .ok()?;
    key.get_value::<String, _>("MachineGuid").ok()
}

#[cfg(not(windows))]
fn machine_guid() -> Option<String> {
    std::fs::read_to_string("/etc/machine-id").ok()
}

fn device_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into())
}

// ------------------------------------------------------------------ lease

fn verify(lease_b64: &str, sig_b64: &str) -> Result<Lease> {
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};
    let payload = B64URL.decode(lease_b64).context("lease encoding")?;
    let sig = B64URL.decode(sig_b64).context("signature encoding")?;
    let pk: [u8; 32] = B64
        .decode(LEASE_PUBLIC_KEY)?
        .try_into()
        .map_err(|_| anyhow!("public key length"))?;
    let key = VerifyingKey::from_bytes(&pk)?;
    let sig = Signature::from_slice(&sig)?;
    key.verify(&payload, &sig).map_err(|_| anyhow!("lease signature does not match"))?;
    let lease: Lease = serde_json::from_slice(&payload)?;
    if lease.v != 1 {
        anyhow::bail!("lease version {}", lease.v);
    }
    Ok(lease)
}

/// The stored lease, if it is genuine, for this PC and still valid offline.
fn offline_status(s: &mut Stored) -> LicenseStatus {
    let (Some(lease), Some(sig)) = (s.lease.as_deref(), s.sig.as_deref()) else {
        return LicenseStatus::of(if s.refresh_token.is_some() { "offline_expired" } else { "signed_out" });
    };
    let lease = match verify(lease, sig) {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!(target: "license", "stored lease rejected: {e:#}");
            return LicenseStatus::of("signed_out");
        }
    };
    let t = now();
    if lease.dev != device_hash() {
        tracing::warn!(target: "license", "stored lease belongs to another device");
        return LicenseStatus::of("signed_out");
    }
    // A clock set back past the last run cannot extend a lease.
    if t + CLOCK_SLACK_SECS < s.last_seen || t + CLOCK_SLACK_SECS < lease.iat {
        tracing::warn!(target: "license", "system clock is behind the last run; online check needed");
        return LicenseStatus::of("offline_expired");
    }
    if t >= lease.reauth {
        let mut st = LicenseStatus::of("reauth_required");
        st.email = lease.email.clone();
        return st;
    }
    if t >= lease.exp {
        let mut st = LicenseStatus::of("offline_expired");
        st.email = lease.email.clone();
        return st;
    }
    s.last_seen = s.last_seen.max(t);
    LicenseStatus::ok(&lease)
}

fn apply(status: &LicenseStatus) {
    LICENSED.store(status.state == "ok", Ordering::Relaxed);
}

// ------------------------------------------------------------------ network

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("SimFleet/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("http client")
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: String,
    #[serde(default)]
    expires_in: i64,
}

/// The current access token and when to stop using it (Unix s). Supabase
/// rotates the refresh token on every refresh and refuses a reused one, so
/// every refresh goes through `access_token`, one at a time.
static SESSION: tokio::sync::Mutex<Option<(String, i64)>> = tokio::sync::Mutex::const_new(None);

enum SessionError {
    /// The refresh token was refused: the user must sign in again.
    SignedOut,
    /// No answer (no Internet, service down).
    Offline(anyhow::Error),
}

fn remember_session(cache: &mut Option<(String, i64)>, t: &TokenResponse) {
    let ttl = if t.expires_in > 0 { t.expires_in } else { 3_600 };
    *cache = Some((t.access_token.clone(), now() + ttl - 60));
}

/// (29/11) Supabase project address and public key, for the fleet report.
pub(crate) fn supabase_project() -> (&'static str, &'static str) {
    (SUPABASE_URL, SUPABASE_ANON_KEY)
}

/// (29/11) The signed-in user's access token, if this PC has a session.
pub(crate) async fn session_access_token(data: &Path) -> Option<String> {
    access_token(data).await.ok()
}

async fn access_token(data: &Path) -> std::result::Result<String, SessionError> {
    if SIGNED_OUT.load(Ordering::SeqCst) {
        return Err(SessionError::SignedOut);
    }
    let mut cache = SESSION.lock().await;
    if let Some((tok, until)) = cache.as_ref() {
        if now() < *until {
            return Ok(tok.clone());
        }
    }
    let mut s = load(data);
    let Some(refresh) = s.refresh_token.clone() else { return Err(SessionError::SignedOut) };
    match token(serde_json::json!({ "refresh_token": refresh }), "refresh_token").await {
        Ok(t) => {
            s.refresh_token = Some(t.refresh_token.clone());
            if let Err(e) = save(data, &s) {
                tracing::error!(target: "license", "saving the new session: {e:#}");
            }
            remember_session(&mut cache, &t);
            Ok(t.access_token)
        }
        Err(e) => {
            let text = format!("{e:#}");
            tracing::warn!(target: "license", "session refresh failed: {text}");
            if text.contains("HTTP 400") || text.contains("HTTP 401") {
                s.refresh_token = None;
                let _ = save(data, &s);
                *cache = None;
                Err(SessionError::SignedOut)
            } else {
                Err(SessionError::Offline(e))
            }
        }
    }
}

async fn token(body: serde_json::Value, grant: &str) -> Result<TokenResponse> {
    let resp = http()
        .post(format!("{SUPABASE_URL}/auth/v1/token?grant_type={grant}"))
        .header("apikey", SUPABASE_ANON_KEY)
        .json(&body)
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("auth {grant}: HTTP {status}: {}", text.chars().take(200).collect::<String>());
    }
    Ok(resp.json().await?)
}

enum ServiceAnswer {
    Lease { lease: String, sig: String },
    Code(String),
}

async fn call_service(access_token: &str, action: &str) -> Result<ServiceAnswer> {
    let resp = http()
        .post(format!("{SUPABASE_URL}/functions/v1/license"))
        .header("apikey", SUPABASE_ANON_KEY)
        .bearer_auth(access_token)
        .json(&serde_json::json!({
            "action": action,
            "device_hash": device_hash(),
            "device_name": device_name(),
            "app_version": env!("CARGO_PKG_VERSION"),
        }))
        .send()
        .await?;
    let http_status = resp.status();
    let v: serde_json::Value = resp.json().await.unwrap_or_default();
    let code = v.get("code").and_then(|c| c.as_str()).unwrap_or("error").to_string();
    if code == "ok" {
        let lease = v.get("lease").and_then(|x| x.as_str()).ok_or_else(|| anyhow!("no lease"))?;
        let sig = v.get("sig").and_then(|x| x.as_str()).ok_or_else(|| anyhow!("no signature"))?;
        return Ok(ServiceAnswer::Lease { lease: lease.into(), sig: sig.into() });
    }
    if http_status.as_u16() == 401 {
        return Ok(ServiceAnswer::Code("signed_out".into()));
    }
    Ok(ServiceAnswer::Code(code))
}

/// Refreshes the session and asks the service for a new lease. The caller
/// holds no lock; the result is stored and applied here.
async fn renew(data: &Path, action: &str) -> LicenseStatus {
    let st = match access_token(data).await {
        Ok(tok) => {
            let mut s = load(data);
            finish(data, &mut s, &tok, action).await
        }
        Err(SessionError::SignedOut) => LicenseStatus::of("signed_out"),
        Err(SessionError::Offline(_)) => {
            let mut s = load(data);
            let st = offline_status(&mut s);
            let _ = save(data, &s);
            st
        }
    };
    // Signed out while this renewal was running: its answer is stale.
    let st = if SIGNED_OUT.load(Ordering::SeqCst) { LicenseStatus::of("signed_out") } else { st };
    apply(&st);
    st
}

async fn finish(data: &Path, s: &mut Stored, access_token: &str, action: &str) -> LicenseStatus {
    let st = match call_service(access_token, action).await {
        Ok(ServiceAnswer::Lease { lease, sig }) => match verify(&lease, &sig) {
            Ok(l) if l.dev == device_hash() => {
                s.lease = Some(lease);
                s.sig = Some(sig);
                s.last_seen = s.last_seen.max(now());
                LicenseStatus::ok(&l)
            }
            Ok(_) => LicenseStatus::of("error"),
            Err(e) => {
                tracing::error!(target: "license", "service lease rejected: {e:#}");
                LicenseStatus::of("error")
            }
        },
        Ok(ServiceAnswer::Code(code)) => {
            tracing::info!(target: "license", "licence service: {code}");
            // A refused licence also drops the offline lease.
            if code != "error" {
                s.lease = None;
                s.sig = None;
            }
            if code == "signed_out" || code == "reauth_required" {
                s.refresh_token = if code == "signed_out" { None } else { s.refresh_token.take() };
            }
            LicenseStatus::of(&code)
        }
        Err(e) => {
            tracing::warn!(target: "license", "licence service unreachable: {e:#}");
            offline_status(s)
        }
    };
    if let Err(e) = save(data, s) {
        tracing::error!(target: "license", "saving licence state: {e:#}");
    }
    let mut st = st;
    if st.email.is_none() {
        st.email = s.lease.as_deref().zip(s.sig.as_deref()).and_then(|(l, g)| verify(l, g).ok()).and_then(|l| l.email);
    }
    st
}

// ------------------------------------------------------------------ sign-in

fn pkce_pair() -> (String, String) {
    let verifier = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    let challenge = B64URL.encode(Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

/// Waits for the browser to come back with `?code=` (or an error) on the
/// loopback port, answering with a short page.
async fn wait_for_code(listener: tokio::net::TcpListener, callback_path: &str) -> Result<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    loop {
        let (mut sock, _) = listener.accept().await?;
        let mut buf = vec![0u8; 8192];
        let n = sock.read(&mut buf).await.unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
        if !path.starts_with(callback_path) || path.starts_with("/favicon") {
            let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").await;
            continue;
        }
        let url = url::Url::parse(&format!("http://127.0.0.1{path}"))?;
        let get = |k: &str| url.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.to_string());
        let (ok, title) = match (get("code"), get("error_description").or_else(|| get("error"))) {
            (Some(_), _) => (true, crate::tr!("license.browser.done")),
            (None, Some(_)) => (false, crate::tr!("license.browser.failed")),
            _ => (false, crate::tr!("license.browser.failed")),
        };
        let html = format!(
            "<!doctype html><meta charset=utf-8><title>SimFleet</title>\
             <body style=\"font-family:Segoe UI,sans-serif;background:#0b1220;color:#e5e7eb;\
             display:flex;height:100vh;align-items:center;justify-content:center\">\
             <div style=\"text-align:center\"><h2>SimFleet</h2><p>{title}</p></div>"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
            html.len()
        );
        let _ = sock.write_all(resp.as_bytes()).await;
        let _ = sock.shutdown().await;
        return match get("code") {
            Some(c) if ok => Ok(c),
            _ => Err(anyhow!(
                "sign-in cancelled: {}",
                get("error_description").or_else(|| get("error")).unwrap_or_default()
            )),
        };
    }
}

/// SimFleet's own Google client (the Drive one, embedded at build time).
/// With it, Google's account chooser names SimFleet (the client's brand)
/// instead of the Supabase project's address, and the same sign-in connects
/// Drive.
fn google_login_client() -> Option<(&'static str, &'static str)> {
    crate::cloud_sync::embedded_client()
}

/// `SIMFLEET_LOGIN_VIA_SUPABASE=1` keeps the old browser flow (Supabase's
/// own Google page), e.g. while Supabase does not accept the client yet.
fn login_via_supabase() -> bool {
    std::env::var_os("SIMFLEET_LOGIN_VIA_SUPABASE").is_some()
}

async fn sign_in(app: &tauri::AppHandle, data: &Path) -> Result<(LicenseStatus, Option<DriveGrant>)> {
    let (tokens, drive) = match google_login_client() {
        Some((id, secret)) if !login_via_supabase() => sign_in_google(app, id, secret).await?,
        _ => (sign_in_supabase(app).await?, None),
    };
    let mut s = load(data);
    s.refresh_token = Some(tokens.refresh_token.clone());
    remember_session(&mut *SESSION.lock().await, &tokens);
    let st = finish(data, &mut s, &tokens.access_token, "activate").await;
    apply(&st);
    Ok((st, drive))
}

/// What the Google sign-in left for Drive (when the pilot granted it).
#[derive(Serialize, Deserialize)]
struct DriveGrant {
    refresh_token: String,
    email: String,
}

/// Scopes of the sign-in: who the pilot is, plus SimFleet's own folder in
/// his Drive (`drive.appdata`, the sync).
const GOOGLE_SCOPES: &str = "openid email profile https://www.googleapis.com/auth/drive.appdata";

/// The claims of a Google ID token (already checked by Supabase).
fn id_token_claims(id_token: &str) -> serde_json::Value {
    id_token
        .split('.')
        .nth(1)
        .and_then(|p| B64URL.decode(p.trim_end_matches('=')).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(serde_json::Value::Null)
}

/// (05/12) A Drive grant for a profile the app restarts into: sealed in that
/// profile's folder and connected at its next start.
fn pending_drive_path(profile: &Path) -> PathBuf {
    profile.join("pending_drive.bin")
}

fn stash_drive(profile: &Path, grant: &DriveGrant) {
    let sealed = serde_json::to_vec(grant).map_err(anyhow::Error::from).and_then(|b| dpapi::protect(&b));
    match sealed {
        Ok(bytes) => {
            if let Err(e) = std::fs::write(pending_drive_path(profile), bytes) {
                tracing::warn!(target: "license", "Drive grant not kept for the new profile: {e}");
            }
        }
        Err(e) => tracing::warn!(target: "license", "Drive grant not sealed: {e:#}"),
    }
}

/// Startup: connects the Drive grant a sign-in left for this profile.
pub fn spawn_pending_drive(app: tauri::AppHandle, profile: PathBuf) {
    let path = pending_drive_path(&profile);
    let Ok(bytes) = std::fs::read(&path) else { return };
    let _ = std::fs::remove_file(&path);
    let Some(grant) = dpapi::unprotect(&bytes).ok().and_then(|p| serde_json::from_slice::<DriveGrant>(&p).ok()) else {
        return;
    };
    tauri::async_runtime::spawn(async move { connect_drive(&app, &grant).await });
}

async fn connect_drive(app: &tauri::AppHandle, grant: &DriveGrant) {
    use tauri::Manager;
    let Some(state) = app.try_state::<crate::AppState>() else { return };
    if let Err(e) = crate::cloud_sync::adopt_login_grant(app, &state.db, &grant.refresh_token, &grant.email).await {
        tracing::warn!(target: "license", "Drive not connected after sign-in: {e:#}");
    }
}

/// Google's own sign-in page with SimFleet's client (PKCE, loopback), then
/// the Google ID token is exchanged for a Supabase session. Supabase must
/// list the client among the Google provider's authorized client IDs. When
/// the pilot also grants Drive, the refresh token connects the sync.
async fn sign_in_google(
    app: &tauri::AppHandle,
    client_id: &str,
    client_secret: &str,
) -> Result<(TokenResponse, Option<DriveGrant>)> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", CALLBACK_PORT))
        .await
        .with_context(|| format!("port {CALLBACK_PORT} is busy"))?;
    let (verifier, challenge) = pkce_pair();
    let redirect = format!("http://127.0.0.1:{CALLBACK_PORT}/");
    let url = format!(
        concat!(
            "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code",
            "&scope={}&code_challenge={}&code_challenge_method=S256",
            "&access_type=offline&prompt=select_account%20consent"
        ),
        urlencoding::encode(client_id),
        urlencoding::encode(&redirect),
        urlencoding::encode(GOOGLE_SCOPES),
        challenge
    );
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(&url, None::<&str>).map_err(|e| anyhow!("{e}"))?;
    let code = tokio::time::timeout(Duration::from_secs(300), wait_for_code(listener, "/"))
        .await
        .map_err(|_| anyhow!("sign-in timed out"))??;

    #[derive(Deserialize)]
    struct GoogleTokens {
        id_token: String,
        access_token: Option<String>,
        refresh_token: Option<String>,
        #[serde(default)]
        scope: String,
    }
    let resp = http()
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("code", code.as_str()),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("redirect_uri", redirect.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("google token: HTTP {status}: {}", text.chars().take(200).collect::<String>());
    }
    let g: GoogleTokens = resp.json().await?;
    let claims = id_token_claims(&g.id_token);
    let drive = match (g.refresh_token, claims.get("email").and_then(|v| v.as_str())) {
        (Some(rt), Some(email)) if g.scope.contains("drive.appdata") => {
            Some(DriveGrant { refresh_token: rt, email: email.to_string() })
        }
        _ => None,
    };
    let mut body = serde_json::json!({ "provider": "google", "id_token": g.id_token });
    if let Some(at) = g.access_token {
        body["access_token"] = serde_json::Value::String(at);
    }
    Ok((token(body, "id_token").await?, drive))
}

/// The original flow: Supabase's authorize page sends the pilot to Google.
async fn sign_in_supabase(app: &tauri::AppHandle) -> Result<TokenResponse> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", CALLBACK_PORT))
        .await
        .with_context(|| format!("port {CALLBACK_PORT} is busy"))?;
    let (verifier, challenge) = pkce_pair();
    let redirect = format!("http://127.0.0.1:{CALLBACK_PORT}{CALLBACK_PATH}");
    let url = format!(
        "{SUPABASE_URL}/auth/v1/authorize?provider=google&redirect_to={}&code_challenge={challenge}\
         &code_challenge_method=s256&prompt=select_account",
        urlencoding::encode(&redirect)
    );
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(&url, None::<&str>).map_err(|e| anyhow!("{e}"))?;
    let code = tokio::time::timeout(Duration::from_secs(300), wait_for_code(listener, CALLBACK_PATH))
        .await
        .map_err(|_| anyhow!("sign-in timed out"))??;
    token(serde_json::json!({ "auth_code": code, "code_verifier": verifier }), "pkce").await
}

// ------------------------------------------------------------------ commands

fn remember_email(app: &tauri::AppHandle, st: &LicenseStatus) {
    use tauri::Manager;
    if st.state != "ok" {
        return;
    }
    if let (Some(email), Some(state)) = (st.email.clone(), app.try_state::<crate::AppState>()) {
        let pool = state.db.clone();
        tauri::async_runtime::spawn(async move {
            let _ = crate::settings_kv::set(&pool, "license_email", &email).await;
        });
    }
}

/// Startup: the stored lease decides at once (works offline); an online
/// renewal follows in the background and may change the answer.
#[tauri::command]
pub async fn license_status(app: tauri::AppHandle) -> Result<LicenseStatus, String> {
    if bypass() {
        let st = LicenseStatus::of("ok");
        apply(&st);
        return Ok(st);
    }
    let data = root_dir().await;
    let mut s = load(&data);
    let st = offline_status(&mut s);
    let _ = save(&data, &s);
    apply(&st);
    remember_email(&app, &st);
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
    Ok(st)
}

/// Online check now (startup, the licence screen's "Check again", and every
/// few hours while the app runs).
#[tauri::command]
pub async fn license_refresh(app: tauri::AppHandle) -> Result<LicenseStatus, String> {
    if bypass() {
        return Ok(LicenseStatus::of("ok"));
    }
    let st = renew(&root_dir().await, "validate").await;
    remember_email(&app, &st);
    Ok(st)
}

#[tauri::command]
pub async fn license_sign_in(app: tauri::AppHandle) -> Result<LicenseStatus, String> {
    SIGNED_OUT.store(false, Ordering::SeqCst);
    let (st, drive) = sign_in(&app, &root_dir().await).await.map_err(|e| {
        tracing::warn!(target: "license", "sign-in failed: {e:#}");
        crate::tr!("license.err.signIn", e = e)
    })?;
    // (05/12) Each account has its own data: another account than the one
    // whose profile is open restarts the app into its own profile, so
    // nothing of the previous pilot (flights, name, photo, Drive) is shown
    // or written to.
    if let Some((user, email)) = stored_account() {
        if let Some(dir) = crate::profiles::after_sign_in(&user, email.as_deref()).await {
            if Some(dir.as_path()) != profile_dir(&app).await.as_deref() {
                tracing::info!(target: "license", "signed in with another account: restarting into {}", dir.display());
                if let Some(grant) = &drive {
                    stash_drive(&dir, grant);
                }
                crate::profiles::relaunch(&app);
                // The app is closing: nothing below runs for the old profile.
                return Ok(st);
            }
        }
    }
    if let Some(grant) = &drive {
        connect_drive(&app, grant).await;
    }
    remember_email(&app, &st);
    Ok(st)
}

/// (29/11) From the lock screen: asks the owner for a licence. It reaches the
/// admin website through `public.request_license`. Works while signed in even
/// without an active licence (that is exactly who needs it).
#[tauri::command]
pub async fn license_request(note: Option<String>) -> Result<bool, String> {
    let token = access_token(&root_dir().await).await.map_err(|_| "signed_out".to_string())?;
    let (url, key) = (SUPABASE_URL, SUPABASE_ANON_KEY);
    let resp = reqwest::Client::new()
        .post(format!("{url}/rest/v1/rpc/request_license"))
        .header("apikey", key)
        .bearer_auth(token)
        .timeout(Duration::from_secs(20))
        .json(&serde_json::json!({ "p_note": note, "p_app_version": env!("CARGO_PKG_VERSION") }))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("{}", resp.status()));
    }
    Ok(true)
}

/// Signs out on this PC and frees its device slot (online when possible).
#[tauri::command]
pub async fn license_sign_out(app: tauri::AppHandle) -> Result<LicenseStatus, String> {
    let data = root_dir().await;
    let token = access_token(&data).await.ok();
    // (05/12) From here on no renewal in flight may save the session back or
    // report the licence as valid: that brought the app back to the home
    // screen right after signing out.
    SIGNED_OUT.store(true, Ordering::SeqCst);
    *SESSION.lock().await = None;
    let _ = std::fs::remove_file(store_path(&data));
    if let Some(tok) = token {
        let _ = call_service(&tok, "deactivate").await;
    }
    // A save that raced the first removal is undone too.
    let _ = std::fs::remove_file(store_path(&data));
    let st = LicenseStatus::of("signed_out");
    apply(&st);
    // The open app (Settings > Account) goes back to the licence screen.
    use tauri::Emitter;
    let _ = app.emit("license://status", &st);
    Ok(st)
}

/// A current Supabase access token for the interface's own Supabase clients
/// (Crew VS, avatars, live presence), whose tables only answer licensed users.
#[tauri::command]
pub async fn license_access_token() -> Result<String, String> {
    if !is_licensed() {
        return Err("license_required".into());
    }
    match access_token(&root_dir().await).await {
        Ok(t) => Ok(t),
        Err(SessionError::SignedOut) => Err("signed_out".into()),
        Err(SessionError::Offline(e)) => Err(format!("{e:#}")),
    }
}

/// The test environment (`dev-safe.ps1`, a debug build) runs without a
/// licence, as does any debug build with `SIMFLEET_LICENSE_BYPASS=1`. Release
/// builds always require one, whatever the environment says.
fn bypass() -> bool {
    cfg!(debug_assertions)
        && (crate::test_env::is_active() || std::env::var_os("SIMFLEET_LICENSE_BYPASS").is_some())
}

/// Background renewal: re-checks the licence with the server every few minutes
/// while the app runs, so a licence suspended, revoked or edited on the admin
/// website locks the app within minutes (when online; offline it keeps working
/// on the 7-day lease). Routine re-checks are not logged as events. The signed
/// lease still only needs a fresh sign-in every 30 days.
const RECHECK_EVERY: Duration = Duration::from_secs(300);

/// Wakes the background re-check before its 5 minutes are up.
static RECHECK_NOW: once_cell::sync::Lazy<tokio::sync::Notify> = once_cell::sync::Lazy::new(tokio::sync::Notify::new);

/// (05/12) Re-check the licence now: the server refused a licensed call
/// (`license_required`), so it was probably suspended or revoked.
pub fn recheck_now() {
    RECHECK_NOW.notify_one();
}

pub fn spawn_renewal(app: tauri::AppHandle, data: PathBuf) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::select! {
                _ = tokio::time::sleep(RECHECK_EVERY) => {}
                _ = RECHECK_NOW.notified() => {}
            }
            if bypass() {
                continue;
            }
            let st = renew(&data, "validate").await;
            use tauri::Emitter;
            let _ = app.emit("license://status", &st);
        }
    });
}

// ------------------------------------------------------------------ DPAPI

#[cfg(windows)]
mod dpapi {
    use anyhow::{anyhow, Result};
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    const ENTROPY: &[u8] = b"SimFleet licence v1";

    fn blob(b: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 }
    }

    fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        // SAFETY: DPAPI returned a LocalAlloc'd buffer of `cbData` bytes.
        let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
        unsafe {
            let _ = LocalFree(Some(HLOCAL(out.pbData as _)));
        }
        v
    }

    pub fn protect(plain: &[u8]) -> Result<Vec<u8>> {
        let input = blob(plain);
        let entropy = blob(ENTROPY);
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: the blobs point at live slices for the duration of the call.
        unsafe { CryptProtectData(&input, None, Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
            .map_err(|e| anyhow!("CryptProtectData: {e}"))?;
        Ok(take(out))
    }

    pub fn unprotect(sealed: &[u8]) -> Result<Vec<u8>> {
        let input = blob(sealed);
        let entropy = blob(ENTROPY);
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: as above.
        unsafe { CryptUnprotectData(&input, None, Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
            .map_err(|e| anyhow!("CryptUnprotectData: {e}"))?;
        Ok(take(out))
    }
}

#[cfg(not(windows))]
mod dpapi {
    pub fn protect(plain: &[u8]) -> anyhow::Result<Vec<u8>> {
        Ok(plain.to_vec())
    }
    pub fn unprotect(sealed: &[u8]) -> anyhow::Result<Vec<u8>> {
        Ok(sealed.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forged_or_edited_lease_is_rejected() {
        let payload = B64URL.encode(br#"{"v":1,"sub":"x","lic":"y","dev":"z","iat":0,"exp":9999999999,"reauth":9999999999,"nonce":"n"}"#);
        let sig = B64URL.encode([0u8; 64]);
        assert!(verify(&payload, &sig).is_err());
    }

    #[test]
    fn the_device_hash_is_stable_and_not_the_raw_id() {
        let a = device_hash();
        assert_eq!(a, device_hash());
        assert_eq!(a.len(), 64);
        if let Some(raw) = machine_guid() {
            assert!(!a.contains(&raw.to_ascii_lowercase()));
        }
    }

    #[test]
    fn without_a_lease_the_app_is_locked() {
        let mut s = Stored::default();
        assert_eq!(offline_status(&mut s).state, "signed_out");
        s.refresh_token = Some("r".into());
        assert_eq!(offline_status(&mut s).state, "offline_expired");
    }

    #[test]
    fn locked_mode_only_allows_licence_and_update_commands() {
        assert!(allowed_while_locked("license_status"));
        assert!(allowed_while_locked("install_update"));
        assert!(!allowed_while_locked("list_flights"));
        assert!(!allowed_while_locked("cloud_sync_now"));
    }

    #[test]
    fn dpapi_round_trip() {
        let sealed = dpapi::protect(b"secret").unwrap();
        assert_ne!(sealed, b"secret");
        assert_eq!(dpapi::unprotect(&sealed).unwrap(), b"secret");
    }
}
