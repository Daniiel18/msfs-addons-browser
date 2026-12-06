//! Google Drive synchronization (v2.0.0).
//!
//! ## Flow
//!
//! 1. **Credentials**: the user pastes their Client ID + Client Secret of
//!    an OAuth client of type "Desktop app" created in Google Cloud Console.
//!    We cannot ship them because Google does not allow distributing
//!    credentials of an unverified project — the user creates
//!    their own (instructions in the UI).
//! 2. **Auth start**: we generate a PKCE code_verifier + code_challenge,
//!    open a TCP listener on `127.0.0.1:RANDOM_PORT` and
//!    return Google's authorization URL to the frontend. The
//!    user opens it in their browser.
//! 3. **Callback**: Google redirects to `http://127.0.0.1:PORT/?code=...`.
//!    The listener parses the code, exchanges it for tokens at the
//!    `/token` endpoint, stores the refresh_token + email in `settings` and emits
//!    the `cloud://oauth-completed` event to the frontend with success or
//!    error.
//! 4. **Sync**: with a fresh access_token (refreshed on demand),
//!    we read/write in Drive's private `appDataFolder` —
//!    invisible to the user and isolated per application.
//!
//! ## What we sync
//!
//! A single "snapshot" as JSON in `msfs-addons-data.json`:
//!   · `flight_log` (real flights).
//!   · `flight_log_track` (track points).
//!   · `settings` with the `pref_` prefix.
//!
//! After reformatting the PC + reinstalling the app + logging into Google, you get
//! your logbook and preferences back.
//!
//! ## Conflict resolution
//!
//! Last write wins. It is deliberate (each user usually has a
//! single PC running MSFS at a time); we do not complicate things with per-row
//! timestamp merges.

use std::time::Duration;

use anyhow::{anyhow, Context};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;


// =============================================================================
// (v4.14.0 #2) Cloud transfer progress — bar + speed + ETA.
//
// We emit `cloud://progress` while the snapshot is uploaded/downloaded. The
// speed (MB/s) and the ETA are computed by the frontend from the byte deltas
// between consecutive events, so the backend only reports bytes.
//
// IMPORTANT: the byte count reflects the throughput of OUR transfer
// (bytes delivered to the socket on upload / read from the response on download),
// not Google's internal processing — but it gives correct %, MB/s and ETA.
// =============================================================================

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TransferProgress {
    /// "upload" | "download".
    phase: &'static str,
    /// Bytes transferred so far (compressed / as they go over the wire).
    transferred: u64,
    /// Total size in bytes. 0 = unknown (download without Content-Length).
    total: u64,
    /// true on the last event of the phase.
    done: bool,
}

/// Emits a progress event if there is an `AppHandle` (the UI-less paths —
/// daily auto-sync, purge — pass `None` and emit nothing).
fn emit_transfer_progress(
    app: Option<&AppHandle>,
    phase: &'static str,
    transferred: u64,
    total: u64,
    done: bool,
) {
    if let Some(app) = app {
        let _ = app.emit(
            "cloud://progress",
            TransferProgress {
                phase,
                transferred,
                total,
                done,
            },
        );
    }
}
const SCOPE: &str = "https://www.googleapis.com/auth/drive.appdata https://www.googleapis.com/auth/userinfo.email";

// (v3.1.0 / v3.1.1) OAuth credentials embedded in the binary at
// compile time. They do NOT go into git for two reasons:
//   1. GitHub secret scanning blocks the push if it detects a Google
//      OAuth secret in plain text.
//   2. Even if the repo is private today, it could become public and
//      leak the secret.
//
// The flow is:
//   · `build.rs` reads `secrets.local.toml` (gitignored) if it exists and
//     re-exports the values as `cargo:rustc-env=…`.
//   · `option_env!` inserts them as `Some("...")` in the binary.
//   · If the file does not exist (e.g. cloning fresh without access to the
//     secret), the consts fall to `None` and the OAuth flow is rejected
//     with a clear message asking to configure the file.
const HARDCODED_CLIENT_ID: Option<&str> =
    option_env!("SIMFLEET_GOOGLE_CLIENT_ID");
const HARDCODED_CLIENT_SECRET: Option<&str> =
    option_env!("SIMFLEET_GOOGLE_CLIENT_SECRET");

// (v7.4.0) The allowlist of emails authorized to sync is NO longer in the clear
// here (the repo is public): their SHA-256 hashes are in `crate::owner_ids`.
// Comparing by hash preserves the same behavior without exposing the
// addresses. Adding an account = adding its hash there and recompiling.

const KEY_CLIENT_ID: &str = "google_client_id";
const KEY_CLIENT_SECRET: &str = "google_client_secret";
const KEY_REFRESH_TOKEN: &str = "google_refresh_token";
const KEY_USER_EMAIL: &str = "google_user_email";
const KEY_LAST_SYNC_AT: &str = "google_last_sync_at";
/// (v7.4.2) Flag for "Google revoked/expired the refresh token" (`invalid_grant`).
/// While it exists, the UI asks to reconnect and the auto-uploads do not retry.
const KEY_SESSION_EXPIRED: &str = "google_session_expired";

/// (v3.1.0) Returns `(client_id, client_secret)` consulting the
/// hardcoded build values first, then the DB as a fallback (compat with
/// v2.x users who configured via the UI).
async fn resolve_credentials(
    pool: &SqlitePool,
) -> anyhow::Result<(Option<String>, Option<String>)> {
    if let (Some(cid), Some(secret)) =
        (HARDCODED_CLIENT_ID, HARDCODED_CLIENT_SECRET)
    {
        if !cid.is_empty() && !secret.is_empty() {
            return Ok((Some(cid.to_string()), Some(secret.to_string())));
        }
    }
    let cid = crate::settings_kv::try_get(pool, KEY_CLIENT_ID).await?;
    let secret = crate::settings_kv::try_get(pool, KEY_CLIENT_SECRET).await?;
    Ok((cid, secret))
}

/// (04/12) SimFleet's embedded Google client (`secrets.local.toml`). The
/// licence sign-in uses it too, so one Google sign-in also connects Drive
/// (a refresh token only works with the client that issued it).
pub(crate) fn embedded_client() -> Option<(&'static str, &'static str)> {
    match (HARDCODED_CLIENT_ID, HARDCODED_CLIENT_SECRET) {
        (Some(id), Some(secret)) if !id.is_empty() && !secret.is_empty() => Some((id, secret)),
        _ => None,
    }
}

/// (04/12) The licence sign-in also granted Drive: the sync is connected
/// with that Google account, no second sign-in. Every pilot syncs with his
/// own Drive (its app folder), so there is no list of allowed accounts.
pub async fn adopt_login_grant(app: &tauri::AppHandle, pool: &SqlitePool, refresh_token: &str, email: &str) -> anyhow::Result<()> {
    crate::settings_kv::set(pool, KEY_REFRESH_TOKEN, refresh_token).await?;
    crate::settings_kv::set(pool, KEY_USER_EMAIL, email).await?;
    delete_setting(pool, KEY_SESSION_EXPIRED).await?;
    tracing::info!(target: "cloud", "Drive connected with the licence sign-in");
    let _ = app.emit(
        "cloud://oauth-completed",
        OauthCompletedEvent { ok: true, user_email: Some(email.to_string()), error: None },
    );
    Ok(())
}

/// (v2.0.1) Folder sync — a simple alternative to OAuth. Points to a
/// OneDrive/Google Drive Desktop/Dropbox/iCloud folder and that cloud's
/// client takes care of uploading/downloading the JSON. The app
/// remembers this path to repeat the sync without re-choosing each time.
const KEY_FOLDER_SYNC_PATH: &str = "cloud_folder_sync_path";
const KEY_FOLDER_SYNC_LAST_AT: &str = "cloud_folder_sync_last_at";

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudConfig {
    pub connected: bool,
    pub has_credentials: bool,
    /// (v7.4.2) Google rejected the refresh token (`invalid_grant`: revoked,
    /// password changed or expired — e.g. OAuth app in "Testing" mode,
    /// whose tokens expire after 7 days). You have to Connect again.
    pub session_expired: bool,
    pub user_email: Option<String>,
    pub last_sync_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OauthStart {
    pub auth_url: String,
    pub redirect_uri: String,
    pub port: u16,
}

/// Event emitted to the frontend when the OAuth flow ends.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OauthCompletedEvent {
    pub ok: bool,
    pub user_email: Option<String>,
    pub error: Option<String>,
}

// =============================================================================
// Settings helpers
// =============================================================================

async fn delete_setting(pool: &SqlitePool, key: &str) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM settings WHERE key = ?1")
        .bind(key)
        .execute(pool)
        .await?;
    Ok(())
}

// =============================================================================
// Public API
// =============================================================================

pub async fn get_config(pool: &SqlitePool) -> anyhow::Result<CloudConfig> {
    let (client_id, client_secret) = resolve_credentials(pool).await?;
    let refresh_token = crate::settings_kv::try_get(pool, KEY_REFRESH_TOKEN).await?;
    let user_email = crate::settings_kv::try_get(pool, KEY_USER_EMAIL).await?;
    let last_sync_at = crate::settings_kv::try_get(pool, KEY_LAST_SYNC_AT).await?;
    let has_credentials = client_id.as_deref().filter(|s| !s.is_empty()).is_some()
        && client_secret.as_deref().filter(|s| !s.is_empty()).is_some();
    let connected = has_credentials
        && refresh_token.as_deref().filter(|s| !s.is_empty()).is_some();
    let session_expired = crate::settings_kv::try_get(pool, KEY_SESSION_EXPIRED).await?.is_some();
    Ok(CloudConfig {
        connected,
        has_credentials,
        session_expired,
        user_email,
        last_sync_at,
    })
}

pub async fn disconnect(pool: &SqlitePool) -> anyhow::Result<()> {
    delete_setting(pool, KEY_REFRESH_TOKEN).await?;
    delete_setting(pool, KEY_USER_EMAIL).await?;
    delete_setting(pool, KEY_LAST_SYNC_AT).await?;
    delete_setting(pool, KEY_SESSION_EXPIRED).await?;
    Ok(())
}

// =============================================================================
// OAuth flow — listener task that does the WHOLE cycle
// =============================================================================

pub async fn start_oauth(
    pool: SqlitePool,
    http: reqwest::Client,
    app: AppHandle,
) -> anyhow::Result<OauthStart> {
    // (v3.1.0) Credentials from build env > DB fallback.
    let (client_id_opt, client_secret_opt) = resolve_credentials(&pool).await?;
    let client_id = client_id_opt
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("{}", crate::tr!("cloudSync.credsNotEmbedded")))?;
    let client_secret = client_secret_opt
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("{}", crate::tr!("cloudSync.credsNotEmbeddedShort")))?;

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .context(crate::tr!("cloudSync.listenerOpenFailed"))?;
    let port = listener.local_addr()?.port();
    let redirect_uri = format!("http://127.0.0.1:{}/", port);

    let code_verifier = random_url_safe_string(64);
    let code_challenge = base64_urlsafe_no_pad(&sha256(code_verifier.as_bytes()));
    let state = random_url_safe_string(32);

    let auth_url = format!(
        "https://accounts.google.com/o/oauth2/v2/auth?\
         client_id={cid}&\
         redirect_uri={redir}&\
         response_type=code&\
         scope={scope}&\
         code_challenge={chal}&\
         code_challenge_method=S256&\
         state={state}&\
         access_type=offline&\
         prompt=consent",
        cid = urlencoding::encode(&client_id),
        redir = urlencoding::encode(&redirect_uri),
        scope = urlencoding::encode(SCOPE),
        chal = urlencoding::encode(&code_challenge),
        state = urlencoding::encode(&state),
    );

    // Spawn of the task that receives the callback and completes the flow.
    let redirect_for_task = redirect_uri.clone();
    tokio::spawn(async move {
        let result = handle_callback(
            listener,
            state,
            code_verifier,
            client_id,
            client_secret,
            redirect_for_task,
            pool.clone(),
            http.clone(),
        )
        .await;
        let payload = match result {
            Ok(email) => OauthCompletedEvent {
                ok: true,
                user_email: email,
                error: None,
            },
            Err(e) => {
                tracing::warn!(target: "cloud", "OAuth failed: {e:#}");
                OauthCompletedEvent {
                    ok: false,
                    user_email: None,
                    error: Some(e.to_string()),
                }
            }
        };
        let _ = app.emit("cloud://oauth-completed", payload);
    });

    Ok(OauthStart {
        auth_url,
        redirect_uri,
        port,
    })
}

async fn handle_callback(
    listener: TcpListener,
    expected_state: String,
    code_verifier: String,
    client_id: String,
    client_secret: String,
    redirect_uri: String,
    pool: SqlitePool,
    http: reqwest::Client,
) -> anyhow::Result<Option<String>> {
    // 5 min timeout for the user to finish in the browser.
    let timeout = tokio::time::sleep(Duration::from_secs(300));
    tokio::pin!(timeout);

    let (mut socket, _peer) = tokio::select! {
        r = listener.accept() => r?,
        _ = &mut timeout => return Err(anyhow!("{}", crate::tr!("cloudSync.authTimeout"))),
    };

    let mut buf = [0u8; 8192];
    let mut total = 0usize;
    loop {
        let n = socket.read(&mut buf[total..]).await?;
        if n == 0 {
            break;
        }
        total += n;
        if buf[..total].windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        if total >= buf.len() {
            break;
        }
    }
    let req = String::from_utf8_lossy(&buf[..total]).to_string();
    let line1 = req.lines().next().unwrap_or("");
    let path = line1.split_whitespace().nth(1).unwrap_or("");
    let (code, state) = parse_callback_query(path);

    let success = state.as_deref() == Some(&expected_state) && code.is_some();
    let body = if !success {
        format!(
            "<!doctype html><html><body style='font-family:system-ui;padding:32px;background:#0f172a;color:#e2e8f0'><h2>❌ {title}</h2><p>{msg}</p></body></html>",
            title = crate::tr!("cloudSync.oauthPageErrorTitle"),
            msg = crate::tr!("cloudSync.oauthPageErrorBody"),
        )
    } else {
        format!(
            "<!doctype html><html><body style='font-family:system-ui;padding:32px;background:#0f172a;color:#e2e8f0'><h2>✓ {title}</h2><p>{msg}</p></body></html>",
            title = crate::tr!("cloudSync.oauthPageOkTitle"),
            msg = crate::tr!("cloudSync.oauthPageOkBody"),
        )
    };
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = socket.write_all(response.as_bytes()).await;
    let _ = socket.shutdown().await;

    if !success {
        return Err(anyhow!("{}", crate::tr!("cloudSync.callbackInvalid")));
    }
    let code = code.unwrap();

    let tokens = exchange_code_for_tokens(
        &http,
        &client_id,
        &client_secret,
        &code,
        &code_verifier,
        &redirect_uri,
    )
    .await?;

    let refresh_token = tokens.refresh_token.ok_or_else(|| {
        anyhow!("{}", crate::tr!("cloudSync.noRefreshToken"))
    })?;

    let email = fetch_user_email(&http, &tokens.access_token).await.ok();

    // (04/12) Any account may sync (each with his own Drive); the email is
    // still needed to show who is connected.
    if email.is_none() {
        return Err(anyhow!("{}", crate::tr!("cloudSync.emailFetchFailed")));
    }

    crate::settings_kv::set(&pool, KEY_REFRESH_TOKEN, &refresh_token).await?;
    if let Some(e) = &email {
        crate::settings_kv::set(&pool, KEY_USER_EMAIL, e).await?;
    }
    delete_setting(&pool, KEY_SESSION_EXPIRED).await?;
    Ok(email)
}

fn parse_callback_query(path: &str) -> (Option<String>, Option<String>) {
    let q = path.split_once('?').map(|(_, q)| q).unwrap_or("");
    let mut code = None;
    let mut state = None;
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            let decoded = urlencoding::decode(v).map(|s| s.into_owned()).unwrap_or_default();
            match k {
                "code" => code = Some(decoded),
                "state" => state = Some(decoded),
                _ => {}
            }
        }
    }
    (code, state)
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
}

async fn exchange_code_for_tokens(
    http: &reqwest::Client,
    client_id: &str,
    client_secret: &str,
    code: &str,
    code_verifier: &str,
    redirect_uri: &str,
) -> anyhow::Result<TokenResponse> {
    let resp = http
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("code", code),
            ("code_verifier", code_verifier),
            ("redirect_uri", redirect_uri),
            ("grant_type", "authorization_code"),
        ])
        .send()
        .await?;
    if !resp.status().is_success() {
        let status = resp.status();
        let txt = resp.text().await.unwrap_or_default();
        if token_error_code(&txt).as_deref() == Some("invalid_client") {
            return Err(anyhow!("{}", crate::tr!("cloudSync.invalidClient")));
        }
        return Err(anyhow!("{}", crate::tr!("cloudSync.tokenEndpointError", status = status, body = truncate_body(&txt))));
    }
    Ok(resp.json().await?)
}

#[derive(Deserialize)]
struct UserInfo {
    email: String,
}

async fn fetch_user_email(http: &reqwest::Client, access_token: &str) -> anyhow::Result<String> {
    let resp = http
        .get("https://www.googleapis.com/oauth2/v2/userinfo")
        .bearer_auth(access_token)
        .send()
        .await?
        .error_for_status()?;
    let info: UserInfo = resp.json().await?;
    Ok(info.email)
}

async fn fresh_access_token(
    pool: &SqlitePool,
    http: &reqwest::Client,
) -> anyhow::Result<String> {
    let refresh_token = crate::settings_kv::try_get(pool, KEY_REFRESH_TOKEN)
        .await?
        .ok_or_else(|| anyhow!("{}", crate::tr!("cloudSync.notConnected")))?;
    // (v3.6.3 fix I13) Use resolve_credentials so that it looks at the
    // binary's hardcoded values first (build.rs + secrets.local.toml) and
    // ONLY if they are missing falls back to the DB. Before it read only the DB and gave
    // "Client ID not configured" in step 3 of the diagnostic even though the
    // credentials were correctly embedded.
    let (cid_opt, secret_opt) = resolve_credentials(pool).await?;
    let client_id = cid_opt
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("{}", crate::tr!("cloudSync.clientIdNotEmbedded")))?;
    let client_secret = secret_opt
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("{}", crate::tr!("cloudSync.clientSecretNotEmbedded")))?;
    let resp = http
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.as_str()),
            ("refresh_token", refresh_token.as_str()),
            ("grant_type", "refresh_token"),
        ])
        .send()
        .await?;
    if !resp.status().is_success() {
        let status = resp.status();
        let txt = resp.text().await.unwrap_or_default();
        // (v7.4.2) `invalid_grant` = the refresh token is no longer valid and retrying
        // will not fix it. Before it stayed stored → the UI kept showing
        // "Connected" and EVERY flight (auto-upload) and every daily auto-sync
        // failed with Google's raw JSON in a toast. Now we
        // discard it (keeping the email for the notice) and mark the
        // session as expired: the UI asks to reconnect and nobody retries.
        // (v7.4.2) `invalid_client` = the embedded client secret is no longer valid
        // (rotated in Google Cloud). It is not the session's fault: we do not touch it.
        if token_error_code(&txt).as_deref() == Some("invalid_client") {
            return Err(anyhow!("{}", crate::tr!("cloudSync.invalidClient")));
        }
        if is_invalid_grant(&txt) {
            tracing::warn!(
                target: "cloud",
                "refresh token rejected (invalid_grant) — Google session marked as expired"
            );
            delete_setting(pool, KEY_REFRESH_TOKEN).await?;
            crate::settings_kv::set(pool, KEY_SESSION_EXPIRED, "1").await?;
            return Err(anyhow!("{}", crate::tr!("cloudSync.sessionExpired")));
        }
        return Err(anyhow!("{}", crate::tr!("cloudSync.refreshTokenRejected", status = status, body = truncate_body(&txt))));
    }
    let body: TokenResponse = resp.json().await?;
    Ok(body.access_token)
}

// =============================================================================
// Drive API
// =============================================================================

#[derive(Deserialize)]
struct DriveFile {
    id: String,
}

#[derive(Deserialize)]
struct DriveList {
    #[serde(default)]
    files: Vec<DriveFile>,
}

/// (v2.0.1 · v3.38.0 #12) Converts a Drive HTTP error (WITH a
/// response) into an actionable message, classifying by code and
/// trimming Google's body (sometimes long HTML/JSON).
async fn drive_error_for_response(resp: reqwest::Response) -> anyhow::Error {
    let status = resp.status();
    let code = status.as_u16();
    let body = truncate_body(&resp.text().await.unwrap_or_default());
    match code {
        401 => anyhow!("{}", crate::tr!("cloudSync.drive401", body = body)),
        403 => anyhow!("{}", crate::tr!("cloudSync.drive403", body = body)),
        404 => anyhow!("{}", crate::tr!("cloudSync.drive404", body = body)),
        429 => anyhow!("{}", crate::tr!("cloudSync.drive429", body = body)),
        500..=599 => anyhow!("{}", crate::tr!("cloudSync.drive5xx", code = code, body = body)),
        _ => anyhow!("Google Drive {status}: {body}"),
    }
}

/// (v3.38.0 #12) Classifies a reqwest TRANSPORT error (occurs
/// BEFORE receiving an HTTP response): timeout, connection/DNS, TLS…
/// into an actionable message. For errors WITH a response
/// `drive_error_for_response` is used.
fn transport_error(context: &str, e: reqwest::Error) -> anyhow::Error {
    let kind = if e.is_timeout() {
        crate::tr!("cloudSync.transportTimeout")
    } else if e.is_connect() {
        crate::tr!("cloudSync.transportConnect")
    } else if e.is_request() {
        crate::tr!("cloudSync.transportRequest")
    } else if e.is_body() || e.is_decode() {
        crate::tr!("cloudSync.transportDecode")
    } else {
        crate::tr!("cloudSync.transportGeneric")
    };
    anyhow!("{}", crate::tr!("cloudSync.transportWrap", context = context, kind = kind, e = e))
}

/// (v3.38.0 #12) Shortens a Drive fileId for logs/errors — it is not
/// secret but it is long noise; we show the first 8 characters.
fn sanitize_id(id: &str) -> String {
    let head: String = id.chars().take(8).collect();
    if id.chars().count() > 8 {
        format!("{head}…")
    } else {
        head
    }
}

/// (v7.4.2) `error` code of a response from Google's token endpoint
/// (`invalid_grant`, `invalid_client`…), if the body is JSON.
fn token_error_code(body: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()?
        .get("error")?
        .as_str()
        .map(str::to_string)
}

/// (v7.4.2) Is the token endpoint's response an `invalid_grant`?
fn is_invalid_grant(body: &str) -> bool {
    match token_error_code(body) {
        Some(code) => code == "invalid_grant",
        None => body.contains("invalid_grant"),
    }
}

/// (v3.38.0 #12) Trims Google's error body to something readable.
fn truncate_body(body: &str) -> String {
    let trimmed = body.trim();
    const MAX: usize = 300;
    if trimmed.chars().count() > MAX {
        let head: String = trimmed.chars().take(MAX).collect();
        format!("{head}… {suffix}", suffix = crate::tr!("cloudSync.truncatedSuffix"))
    } else {
        trimmed.to_string()
    }
}

async fn find_sync_file(
    http: &reqwest::Client,
    access_token: &str,
    // (v7.4.2) Snapshot to look for: the upload one or the download one (see `test_env`).
    name: &str,
) -> anyhow::Result<Option<String>> {
    let q = format!("name = '{}' and 'appDataFolder' in parents", name);
    let url = format!(
        "https://www.googleapis.com/drive/v3/files?spaces=appDataFolder&q={}&fields=files(id)",
        urlencoding::encode(&q)
    );
    let resp = http
        .get(&url)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| transport_error(&crate::tr!("cloudSync.ctxSearchingSnapshot"), e))?;
    if !resp.status().is_success() {
        return Err(drive_error_for_response(resp).await);
    }
    let list: DriveList = resp.json().await?;
    Ok(list.files.into_iter().next().map(|f| f.id))
}

/// Generous timeout for snapshot transfers to/from Drive.
/// The tracks DB can weigh hundreds of MB; even though we compress it with
/// gzip, a slow upload must not die because of the global client's
/// short timeout. The user reported "I hit upload and nothing happens" — the cause
/// was exactly this (operation timed out in the log).
const DRIVE_TRANSFER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

/// Compresses bytes with gzip (default level). The JSON snapshot
/// compresses ~15-20x — it turns hundreds of MB into tens, which do fit
/// in an upload with a reasonable timeout.
fn gzip_bytes(data: &[u8]) -> anyhow::Result<Vec<u8>> {
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data)?;
    Ok(enc.finish()?)
}

/// Decompresses if the bytes are gzip (magic `1f 8b`); otherwise treats them
/// as plain UTF-8 text. This gives backward compatibility with the OLD
/// snapshots that were uploaded uncompressed.
fn maybe_gunzip_to_string(bytes: Vec<u8>) -> anyhow::Result<String> {
    if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        use flate2::read::GzDecoder;
        use std::io::Read;
        let mut dec = GzDecoder::new(&bytes[..]);
        let mut out = String::new();
        dec.read_to_string(&mut out)?;
        Ok(out)
    } else {
        Ok(String::from_utf8(bytes)?)
    }
}

async fn create_sync_file(
    http: &reqwest::Client,
    access_token: &str,
    content: &str,
    app: Option<&AppHandle>,
) -> anyhow::Result<String> {
    let metadata = serde_json::json!({
        "name": crate::test_env::sync_upload_file_name(),
        "parents": ["appDataFolder"],
    });
    // (v4.0.1) We upload the payload COMPRESSED with gzip. We build the
    // multipart body as bytes (not `format!`) because the file part
    // is binary.
    let gz = gzip_bytes(content.as_bytes())?;
    let boundary = "msfs_addons_boundary_42";
    let mut body: Vec<u8> = Vec::with_capacity(gz.len() + 256);
    body.extend_from_slice(
        format!(
            "--{b}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{meta}\r\n--{b}\r\nContent-Type: application/gzip\r\n\r\n",
            b = boundary,
            meta = metadata,
        )
        .as_bytes(),
    );
    body.extend_from_slice(&gz);
    body.extend_from_slice(format!("\r\n--{b}--", b = boundary).as_bytes());
    let total = body.len() as u64;
    let resp = http
        .post("https://www.googleapis.com/upload/drive/v3/files?uploadType=multipart")
        .bearer_auth(access_token)
        .header(
            "Content-Type",
            format!("multipart/related; boundary={}", boundary),
        )
        .timeout(DRIVE_TRANSFER_TIMEOUT)
        .body(body)
        .send()
        .await
        .map_err(|e| transport_error(&crate::tr!("cloudSync.ctxCreatingSnapshot"), e))?;
    if !resp.status().is_success() {
        return Err(drive_error_for_response(resp).await);
    }
    // (v4.14.1 #2) A single final event with the real uploaded SIZE — the
    // frontend derives MB/s = bytes / duration and animates the bar ~1.5s.
    emit_transfer_progress(app, "upload", total, total, true);
    crate::diagnostics::note_cloud_upload(total);
    let file: DriveFile = resp.json().await?;
    crate::success!(
        target: "cloud_sync",
        "Snapshot created on Drive (file {})",
        sanitize_id(&file.id)
    );
    Ok(file.id)
}

async fn update_sync_file(
    http: &reqwest::Client,
    access_token: &str,
    file_id: &str,
    content: &str,
    app: Option<&AppHandle>,
) -> anyhow::Result<()> {
    // (v4.0.1) Payload compressed with gzip + long timeout. Before, the raw
    // JSON (hundreds of MB) was uploaded and the request died with
    // "operation timed out".
    let gz = gzip_bytes(content.as_bytes())?;
    let total = gz.len() as u64;
    let resp = http
        .patch(format!(
            "https://www.googleapis.com/upload/drive/v3/files/{}?uploadType=media",
            file_id
        ))
        .bearer_auth(access_token)
        .header("Content-Type", "application/gzip")
        .timeout(DRIVE_TRANSFER_TIMEOUT)
        .body(gz)
        .send()
        .await
        .map_err(|e| transport_error(&crate::tr!("cloudSync.ctxUpdatingSnapshot"), e))?;
    if !resp.status().is_success() {
        return Err(drive_error_for_response(resp).await);
    }
    // (v4.14.1 #2) Final event with the uploaded size (gz) for real MB/s.
    emit_transfer_progress(app, "upload", total, total, true);
    crate::diagnostics::note_cloud_upload(total);
    crate::success!(
        target: "cloud_sync",
        "Snapshot updated on Drive (file {})",
        sanitize_id(file_id)
    );
    Ok(())
}

/// (05/12) The account's snapshot; until it exists, the pre-profile one when
/// this account owns the PC's original data (its first sync carries it over
/// into the account's own file; the old file is left as it is).
async fn download_snapshot(
    http: &reqwest::Client,
    access_token: &str,
    app: Option<&AppHandle>,
    name: String,
    legacy: Option<String>,
) -> anyhow::Result<Option<String>> {
    if let Some(text) = download_sync_file(http, access_token, app, &name).await? {
        return Ok(Some(text));
    }
    match legacy {
        Some(old) => {
            let text = download_sync_file(http, access_token, app, &old).await?;
            if text.is_some() {
                tracing::info!(target: "cloud", "{name} not found yet: using the pre-profile snapshot {old}");
            }
            Ok(text)
        }
        None => Ok(None),
    }
}

async fn download_sync_file(
    http: &reqwest::Client,
    access_token: &str,
    app: Option<&AppHandle>,
    name: &str,
) -> anyhow::Result<Option<String>> {
    let Some(file_id) = find_sync_file(http, access_token, name).await? else {
        return Ok(None);
    };
    let resp = http
        .get(format!(
            "https://www.googleapis.com/drive/v3/files/{}?alt=media",
            file_id
        ))
        .bearer_auth(access_token)
        .timeout(DRIVE_TRANSFER_TIMEOUT)
        .send()
        .await
        .map_err(|e| transport_error(&crate::tr!("cloudSync.ctxDownloadingSnapshot"), e))?;
    if !resp.status().is_success() {
        return Err(drive_error_for_response(resp).await);
    }
    // (v4.0.1) The snapshot may come gzipped (new) or in plain text
    // (old snapshots). `maybe_gunzip_to_string` detects it by magic bytes.
    let bytes = resp.bytes().await?.to_vec();
    // (v4.14.1 #2) Final event with the downloaded size (compressed) so that
    // the frontend shows real MB/s.
    emit_transfer_progress(app, "download", bytes.len() as u64, bytes.len() as u64, true);
    Ok(Some(maybe_gunzip_to_string(bytes)?))
}

/// Deletes the snapshot file from Drive and pushes an EMPTY snapshot in its
/// place so that the next sync round does not resurrect the history
/// from a cache on another machine. Returns `(deleted_flights,
/// deleted_tracks)` — the counts seen in the remote snapshot before
/// deleting it, so the user knows what was lost.
///
/// **Important**: it does NOT touch the local tables — the user's flights
/// on this PC are preserved. It only cleans the cloud copy.
async fn purge_cloud_snapshot(
    http: &reqwest::Client,
    access_token: &str,
) -> anyhow::Result<PurgeReport> {
    let mut report = PurgeReport::default();
    // Read the remote snapshot to report what is being deleted.
    if let Some(text) = download_sync_file(http, access_token, None, &crate::test_env::sync_upload_file_name()).await? {
        if let Ok(snap) = serde_json::from_str::<Snapshot>(&text) {
            report.deleted_flights = snap.flight_log.len();
            report.deleted_tracks = snap.flight_log_track.len();
            report.deleted_settings = snap.settings.len();
        }
    }
    // Delete the Drive file if it exists.
    if let Some(file_id) = find_sync_file(http, access_token, &crate::test_env::sync_upload_file_name()).await? {
        let resp = http
            .delete(format!(
                "https://www.googleapis.com/drive/v3/files/{}",
                file_id
            ))
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(|e| transport_error(&crate::tr!("cloudSync.ctxDeletingSnapshot"), e))?;
        if !resp.status().is_success() {
            return Err(drive_error_for_response(resp).await);
        }
        report.file_deleted = true;
    }
    // Upload an empty snapshot so other machines do not resurrect data
    // from their local cache when syncing.
    let empty = serde_json::json!({
        "version": 1,
        "exported_at": chrono::Utc::now().to_rfc3339(),
        "flight_log": [],
        "flight_log_track": [],
        "settings": [],
        "flight_log_score_item": [],
        "flight_log_phase": [],
        "ledger": { "charges": [], "gsx_lines": [], "policies": [], "transfers": [] },
        "deleted": []
    });
    let content = serde_json::to_string(&empty)?;
    create_sync_file(http, access_token, &content, None).await?;
    Ok(report)
}

/// Report of the cloud purge operation.
#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PurgeReport {
    pub deleted_flights: usize,
    pub deleted_tracks: usize,
    pub deleted_settings: usize,
    /// True if we found and deleted the snapshot file from Drive.
    /// False if there was no snapshot (purge is a successful no-op).
    pub file_deleted: bool,
}

/// Public purge API — wrapper of the internal helper with auth handling.
/// (v3.5.0) After purging, it also resets the `last_sync_at` setting
/// so the UI does not show an old timestamp.
pub async fn purge(
    pool: &SqlitePool,
    http: &reqwest::Client,
) -> anyhow::Result<PurgeReport> {
    let access_token = fresh_access_token(pool, http).await?;
    let report = purge_cloud_snapshot(http, &access_token).await?;
    // Reset last_sync_at so the UI reflects "never synced".
    // (v4.19.0) Fix: the table is called `settings`, not `app_settings` —
    // the typo made the WHOLE purge fail with "no such table" right
    // after deleting the snapshot from Drive.
    sqlx::query("DELETE FROM settings WHERE key = ?1")
        .bind(KEY_LAST_SYNC_AT)
        .execute(pool)
        .await?;
    tracing::info!(
        target: "cloud",
        "cloud purged · {} flights · {} tracks · {} settings · file_deleted={}",
        report.deleted_flights,
        report.deleted_tracks,
        report.deleted_settings,
        report.file_deleted,
    );
    Ok(report)
}

// =============================================================================
// Snapshot model
// =============================================================================

/// (24/10) v3: + ledger (`ledger`) and deletions (`deleted`).
const SNAPSHOT_VERSION: u32 = 3;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    version: u32,
    exported_at: String,
    flight_log: Vec<serde_json::Value>,
    flight_log_track: Vec<serde_json::Value>,
    settings: Vec<SettingKV>,
    /// (v3.6.0 Phase H — Epic E) Rule-by-rule scoring breakdown.
    /// Synced with the cloud so the user can see the
    /// checklist from another machine without recomputing.
    #[serde(default)]
    flight_log_score_item: Vec<serde_json::Value>,
    /// (v3.6.0) Record of phase transitions per flight. Needed
    /// so that re-scoring works from any machine.
    #[serde(default)]
    flight_log_phase: Vec<serde_json::Value>,
    /// (24/10) Maintenance and finance ledger (SimFleet's Tech Log,
    /// charges, GSX lines, policies, transfers…) — `ledger_sync`.
    #[serde(default)]
    ledger: crate::ledger_sync::Ledger,
    /// (24/10) What was deleted on purpose: it does not come back and is deleted on the other PCs.
    #[serde(default)]
    deleted: Vec<crate::ledger_sync::Tombstone>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct SettingKV {
    key: String,
    value: String,
}

/// (v2.0.3) Builds the snapshot reading the schema AT RUNTIME via
/// `SELECT *`. Before we hardcoded the column names in a
/// `json_object(...)` SQL, which broke if a migration changed
/// a name (real case: `last_position_ground_speed_kt` did not exist,
/// the real column is `last_position_gs_kt`).
///
/// Now we iterate over the columns returned by SQLite and serialize
/// each value according to its type. Keys are converted to camelCase
/// so the JSON is consumable by the frontend without changes.
async fn build_snapshot(pool: &SqlitePool) -> anyhow::Result<Snapshot> {
    let flight_rows = sqlx::query("SELECT * FROM flight_log")
        .fetch_all(pool)
        .await?;
    let track_rows =
        sqlx::query("SELECT * FROM flight_log_track ORDER BY flight_id, ts")
            .fetch_all(pool)
            .await?;
    // (v3.6.0 Phase H) Scoring snapshots (rule breakdown + phase
    // transitions). The ORDER BY keeps snapshots deterministic —
    // useful for diffing/auditing the cloud.
    let score_rows =
        sqlx::query("SELECT * FROM flight_log_score_item ORDER BY flight_id, phase, rule_id")
            .fetch_all(pool)
            .await?;
    let phase_rows =
        sqlx::query("SELECT * FROM flight_log_phase ORDER BY flight_id, entered_at")
            .fetch_all(pool)
            .await?;
    let settings_rows: Vec<SettingKV> = sqlx::query_as(
        "SELECT key, value FROM settings WHERE key LIKE 'pref_%'",
    )
    .fetch_all(pool)
    .await?;
    Ok(Snapshot {
        version: SNAPSHOT_VERSION,
        exported_at: chrono::Utc::now()
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string(),
        flight_log: flight_rows.iter().map(row_to_json).collect(),
        flight_log_track: track_rows.iter().map(row_to_json).collect(),
        settings: settings_rows,
        flight_log_score_item: score_rows.iter().map(row_to_json).collect(),
        flight_log_phase: phase_rows.iter().map(row_to_json).collect(),
        ledger: crate::ledger_sync::export(pool).await?,
        deleted: crate::ledger_sync::load_tombstones(pool).await?,
    })
}

/// Converts a generic SQLite row into a `serde_json::Value`
/// object, with camelCase keys and values typed according to SQLite's `type
/// info` (INTEGER → number, REAL → number, TEXT → string,
/// NULL → null).
pub(crate) fn row_to_json(row: &sqlx::sqlite::SqliteRow) -> serde_json::Value {
    use sqlx::{Column, Row, TypeInfo, ValueRef};
    let mut obj = serde_json::Map::new();
    for (i, col) in row.columns().iter().enumerate() {
        let snake = col.name();
        let key = snake_to_camel(snake);
        let raw = match row.try_get_raw(i) {
            Ok(r) => r,
            Err(_) => {
                obj.insert(key, serde_json::Value::Null);
                continue;
            }
        };
        if raw.is_null() {
            obj.insert(key, serde_json::Value::Null);
            continue;
        }
        let type_name = raw.type_info().name().to_ascii_uppercase();
        let value: serde_json::Value = match type_name.as_str() {
            "INTEGER" | "INT" | "BIGINT" => row
                .try_get::<i64, _>(i)
                .ok()
                .map(serde_json::Value::from)
                .unwrap_or(serde_json::Value::Null),
            "REAL" | "FLOAT" | "DOUBLE" => row
                .try_get::<f64, _>(i)
                .ok()
                .and_then(|n| {
                    serde_json::Number::from_f64(n).map(serde_json::Value::Number)
                })
                .unwrap_or(serde_json::Value::Null),
            // BLOB and others are serialized as base64 if needed; for
            // now we do not use blobs in flight_log.
            "BLOB" => serde_json::Value::Null,
            // TEXT and anything unknown → string.
            _ => row
                .try_get::<String, _>(i)
                .ok()
                .map(serde_json::Value::String)
                .unwrap_or(serde_json::Value::Null),
        };
        obj.insert(key, value);
    }
    serde_json::Value::Object(obj)
}

fn snake_to_camel(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut upper_next = false;
    for c in s.chars() {
        if c == '_' {
            upper_next = true;
            continue;
        }
        if upper_next {
            out.push(c.to_ascii_uppercase());
            upper_next = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// (v7.4.2) Upsert BY ID of a snapshot flight (before, inline in
/// `restore_snapshot`). With `with_number = false` it enters without
/// flight_number/airline_icao so as not to clash with
/// `uq_flight_log_va_dedup_completed` (the callsign is kept).
fn upsert_snapshot_flight<'q>(
    row: &'q serde_json::Value,
    id: i64,
    started_at: &'q str,
    with_number: bool,
) -> sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>> {
    let (flight_number, airline_icao) = if with_number {
        (json_str(row, "flightNumber"), json_str(row, "airlineIcao"))
    } else {
        (None, None)
    };
    sqlx::query(
        r#"INSERT INTO flight_log
            (id, started_at, ended_at, origin_icao, origin_name, origin_lat, origin_lon,
             destination_icao, destination_name, destination_lat, destination_lon,
             aircraft_atc_type, aircraft_title,
             aircraft_model, aircraft_airline, aircraft_registration,
             distance_nm, flight_time_s,
             max_altitude_ft, landing_fpm, max_ground_speed_kt, max_true_airspeed_kt,
             departure_gate, arrival_gate, passengers, cargo_kg, fuel_used_kg,
             paused_seconds,
             flight_number, callsign, airline_icao, status,
             score_total, score_max, score_grade,
             metar_origin, metar_dest, max_sim_rate)
           VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
           ON CONFLICT(id) DO UPDATE SET
             started_at = excluded.started_at,
             ended_at = excluded.ended_at,
             origin_icao = excluded.origin_icao,
             origin_name = excluded.origin_name,
             origin_lat = excluded.origin_lat,
             origin_lon = excluded.origin_lon,
             destination_icao = excluded.destination_icao,
             destination_name = excluded.destination_name,
             destination_lat = excluded.destination_lat,
             destination_lon = excluded.destination_lon,
             aircraft_atc_type = excluded.aircraft_atc_type,
             aircraft_title = excluded.aircraft_title,
             aircraft_model = excluded.aircraft_model,
             aircraft_airline = excluded.aircraft_airline,
             aircraft_registration = excluded.aircraft_registration,
             distance_nm = excluded.distance_nm,
             flight_time_s = excluded.flight_time_s,
             max_altitude_ft = excluded.max_altitude_ft,
             landing_fpm = excluded.landing_fpm,
             max_ground_speed_kt = excluded.max_ground_speed_kt,
             max_true_airspeed_kt = excluded.max_true_airspeed_kt,
             departure_gate = excluded.departure_gate,
             arrival_gate = excluded.arrival_gate,
             passengers = excluded.passengers,
             cargo_kg = excluded.cargo_kg,
             fuel_used_kg = excluded.fuel_used_kg,
             paused_seconds = excluded.paused_seconds,
             flight_number = excluded.flight_number,
             callsign = excluded.callsign,
             airline_icao = excluded.airline_icao,
             status = excluded.status,
             score_total = excluded.score_total,
             score_max = excluded.score_max,
             score_grade = excluded.score_grade,
             metar_origin = COALESCE(excluded.metar_origin, flight_log.metar_origin),
             metar_dest = COALESCE(excluded.metar_dest, flight_log.metar_dest),
             max_sim_rate = COALESCE(excluded.max_sim_rate, flight_log.max_sim_rate)"#,
    )
    .bind(id)
    .bind(started_at)
    .bind(json_str(row, "endedAt"))
    .bind(json_str(row, "originIcao"))
    .bind(json_str(row, "originName"))
    .bind(json_f64(row, "originLat").unwrap_or(0.0))
    .bind(json_f64(row, "originLon").unwrap_or(0.0))
    .bind(json_str(row, "destinationIcao"))
    .bind(json_str(row, "destinationName"))
    .bind(json_f64(row, "destinationLat"))
    .bind(json_f64(row, "destinationLon"))
    .bind(json_str(row, "aircraftAtcType"))
    .bind(json_str(row, "aircraftTitle"))
    .bind(json_str(row, "aircraftModel"))
    .bind(json_str(row, "aircraftAirline"))
    .bind(json_str(row, "aircraftRegistration"))
    .bind(json_f64(row, "distanceNm"))
    .bind(json_i64(row, "flightTimeS"))
    .bind(json_i64(row, "maxAltitudeFt"))
    .bind(json_i64(row, "landingFpm"))
    .bind(json_i64(row, "maxGroundSpeedKt"))
    .bind(json_i64(row, "maxTrueAirspeedKt"))
    .bind(json_str(row, "departureGate"))
    .bind(json_str(row, "arrivalGate"))
    .bind(json_i64(row, "passengers"))
    .bind(json_i64(row, "cargoKg"))
    .bind(json_i64(row, "fuelUsedKg"))
    .bind(json_i64(row, "pausedSeconds").unwrap_or(0))
    .bind(flight_number)
    .bind(json_str(row, "callsign"))
    .bind(airline_icao)
    .bind(json_str(row, "status").unwrap_or_else(|| "completed".to_string()))
    .bind(json_i64(row, "scoreTotal"))
    .bind(json_i64(row, "scoreMax"))
    .bind(json_str(row, "scoreGrade"))
    .bind(json_str(row, "metarOrigin"))
    .bind(json_str(row, "metarDest"))
    .bind(json_f64(row, "maxSimRate"))
}

async fn restore_snapshot(pool: &SqlitePool, snap: &Snapshot) -> anyhow::Result<RestoreReport> {
    // (v7 fix) Was the DB empty before the restore? Only then is the "phantom in-flight"
    // cleanup safe: if there is local data, a global UPDATE that
    // closes ended_at=NULL would also close a LOCAL flight in progress (that
    // has not yet recorded its first point). In that case we do NOT sweep the table.
    let was_empty: bool = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM flight_log")
        .fetch_one(pool)
        .await
        .unwrap_or(0)
        == 0;
    // (24/10) What was deleted on purpose is not restored (nor its tracks/phases).
    crate::ledger_sync::apply_remote_tombstones(pool, &snap.deleted).await?;
    let tombs = crate::ledger_sync::load_tombstones(pool).await?;
    let dead = crate::ledger_sync::active_keys(&tombs, crate::ledger_sync::KIND_FLIGHT);
    let dead_ids: std::collections::HashSet<i64> = snap
        .flight_log
        .iter()
        .filter(|r| crate::ledger_sync::flight_row_dead(r, &dead))
        .filter_map(|r| r.get("id").and_then(|v| v.as_i64()))
        .collect();
    // (v7.4.2) Same problem as `merge_remote_snapshot`: the snapshot may
    // carry the same flight no. on the same day in several sessions and the
    // `uq_flight_log_va_dedup_completed` index brought down the whole restore (seen by the
    // auto-sync with an empty DB). The no. is kept by the LONGEST flight of each
    // group; if it still clashes (e.g. with a local flight), it enters without a no.
    let mut va_winner: std::collections::HashMap<String, (i64, String, i64)> =
        std::collections::HashMap::new();
    let mut va_key_by_id: std::collections::HashMap<i64, String> =
        std::collections::HashMap::new();
    for row in &snap.flight_log {
        let Some(id) = row.get("id").and_then(|v| v.as_i64()) else { continue };
        let Some(key) = cloud_va_key(pool, row).await? else { continue };
        let time_s = json_i64(row, "flightTimeS").unwrap_or(0);
        let started = json_str(row, "startedAt").unwrap_or_default();
        let better = va_winner
            .get(&key)
            .map_or(true, |(t, st, _)| time_s > *t || (time_s == *t && started < *st));
        if better {
            va_winner.insert(key.clone(), (time_s, started, id));
        }
        va_key_by_id.insert(id, key);
    }
    let mut tx = pool.begin().await?;
    let mut flights = 0;
    let mut tracks = 0;
    let mut settings = 0;
    for row in &snap.flight_log {
        let id = match row.get("id").and_then(|v| v.as_i64()) {
            Some(v) => v,
            None => continue,
        };
        if dead_ids.contains(&id) {
            continue;
        }
        let started_at = json_str(row, "startedAt").unwrap_or_default();
        // (v3.6.0 Phase H) Extended to include flight_number,
        // callsign, airline_icao, status and the scoring engine's score_*.
        // The scoring fields ARE synced to the cloud because
        // the user can consult them from any machine without
        // recomputing (kickoff decision Q15).
        let keep_number = va_key_by_id
            .get(&id)
            .map_or(true, |k| va_winner.get(k).is_some_and(|(_, _, w)| *w == id));
        let upsert = |with_number: bool| upsert_snapshot_flight(row, id, &started_at, with_number);
        if keep_number {
            match upsert(true).execute(&mut *tx).await {
                Ok(_) => {}
                Err(e) if e.to_string().contains("uq_flight_log_va_dedup_completed") => {
                    upsert(false).execute(&mut *tx).await?;
                }
                Err(e) => return Err(e.into()),
            }
        } else {
            upsert(false).execute(&mut *tx).await?;
        }
        complete_flight(&mut tx, row, id, true).await?;
        flights += 1;
    }
    for row in &snap.flight_log_track {
        let flight_id = json_i64(row, "flightId").unwrap_or(0);
        let ts = json_str(row, "ts").unwrap_or_default();
        if flight_id == 0 || ts.is_empty() || dead_ids.contains(&flight_id) {
            continue;
        }
        // (v2.2.0) FIX: the real column in the table is `gs_kt`, not
        // `ground_speed_kt`. The JSON may carry either.
        //
        // (v3.7.0 Phase O) Extended to support the VAS-aligned simvars
        // that were added to `flight_log_track`. Pre-v3.7 snapshots do not
        // have these fields → the binds fall to NULL.
        let b_bool = |key: &str| -> Option<i64> {
            json_i64(row, key).map(|v| if v != 0 { 1 } else { 0 })
        };
        // (v4.0.0 — P4) Extended with engine metrics per slot 1..4.
        // 24 extra columns. Pre-v4 snapshots do NOT carry these keys →
        // all the binds fall to NULL.
        sqlx::query(
            r#"INSERT OR IGNORE INTO flight_log_track (
                flight_id, ts, lat, lon, alt_ft, gs_kt,
                ias_kt, vs_fpm, pitch_deg, bank_deg, g_force,
                flaps_pct, gear_down, spoilers_pct,
                light_nav, light_beacon, light_taxi, light_landing, light_strobe,
                parking_brake, transponder_code,
                eng_n1_1, eng_n1_2, eng_n1_3, eng_n1_4,
                eng_n2_1, eng_n2_2, eng_n2_3, eng_n2_4,
                eng_egt_1, eng_egt_2, eng_egt_3, eng_egt_4,
                eng_ff_pph_1, eng_ff_pph_2, eng_ff_pph_3, eng_ff_pph_4,
                eng_oil_temp_1, eng_oil_temp_2, eng_oil_temp_3, eng_oil_temp_4,
                eng_oil_press_1, eng_oil_press_2, eng_oil_press_3, eng_oil_press_4
            ) VALUES (?,?,?,?,?,?, ?,?,?,?,?, ?,?,?, ?,?,?,?,?, ?,?,
                      ?,?,?,?, ?,?,?,?, ?,?,?,?, ?,?,?,?, ?,?,?,?, ?,?,?,?)"#,
        )
        .bind(flight_id)
        .bind(&ts)
        .bind(json_f64(row, "lat").unwrap_or(0.0))
        .bind(json_f64(row, "lon").unwrap_or(0.0))
        .bind(json_i64(row, "altFt"))
        .bind(
            // (v2.2.0) Compat: old snapshots use "groundSpeedKt",
            // new ones (dynamic row_to_json) use "gsKt". Accept both.
            json_i64(row, "gsKt")
                .or_else(|| json_i64(row, "groundSpeedKt")),
        )
        .bind(json_i64(row, "iasKt"))
        .bind(json_i64(row, "vsFpm"))
        .bind(json_f64(row, "pitchDeg"))
        .bind(json_f64(row, "bankDeg"))
        .bind(json_f64(row, "gForce"))
        .bind(json_i64(row, "flapsPct"))
        .bind(b_bool("gearDown"))
        .bind(json_i64(row, "spoilersPct"))
        .bind(b_bool("lightNav"))
        .bind(b_bool("lightBeacon"))
        .bind(b_bool("lightTaxi"))
        .bind(b_bool("lightLanding"))
        .bind(b_bool("lightStrobe"))
        .bind(b_bool("parkingBrake"))
        .bind(json_i64(row, "transponderCode"))
        .bind(json_f64(row, "engN11"))
        .bind(json_f64(row, "engN12"))
        .bind(json_f64(row, "engN13"))
        .bind(json_f64(row, "engN14"))
        .bind(json_f64(row, "engN21"))
        .bind(json_f64(row, "engN22"))
        .bind(json_f64(row, "engN23"))
        .bind(json_f64(row, "engN24"))
        .bind(json_f64(row, "engEgt1"))
        .bind(json_f64(row, "engEgt2"))
        .bind(json_f64(row, "engEgt3"))
        .bind(json_f64(row, "engEgt4"))
        .bind(json_f64(row, "engFfPph1"))
        .bind(json_f64(row, "engFfPph2"))
        .bind(json_f64(row, "engFfPph3"))
        .bind(json_f64(row, "engFfPph4"))
        .bind(json_f64(row, "engOilTemp1"))
        .bind(json_f64(row, "engOilTemp2"))
        .bind(json_f64(row, "engOilTemp3"))
        .bind(json_f64(row, "engOilTemp4"))
        .bind(json_f64(row, "engOilPress1"))
        .bind(json_f64(row, "engOilPress2"))
        .bind(json_f64(row, "engOilPress3"))
        .bind(json_f64(row, "engOilPress4"))
        .execute(&mut *tx)
        .await?;
        tracks += 1;
    }
    for kv in &snap.settings {
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES (?,?,datetime('now')) ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at"
        )
        .bind(&kv.key)
        .bind(&kv.value)
        .execute(&mut *tx)
        .await?;
        settings += 1;
    }

    // (v3.6.0 Phase H) Restore of score items and phase transitions.
    // INSERT OR REPLACE so that a re-restore with updated data
    // (re-scoring from another machine) overwrites the local one. The FK with CASCADE
    // guarantees these were left clean if the parent flight was deleted.
    for row in &snap.flight_log_score_item {
        let Some(flight_id) = json_i64(row, "flightId").filter(|id| !dead_ids.contains(id)) else { continue };
        let Some(phase) = json_str(row, "phase") else { continue };
        let Some(rule_id) = json_str(row, "ruleId") else { continue };
        sqlx::query(
            r#"INSERT INTO flight_log_score_item
                (flight_id, phase, rule_id, label, points_earned, points_max,
                 passed, severity, evidence, ts)
               VALUES (?,?,?,?,?,?,?,?,?,?)
               ON CONFLICT(flight_id, phase, rule_id) DO UPDATE SET
                 label         = excluded.label,
                 points_earned = excluded.points_earned,
                 points_max    = excluded.points_max,
                 passed        = excluded.passed,
                 severity      = excluded.severity,
                 evidence      = excluded.evidence,
                 ts            = excluded.ts"#,
        )
        .bind(flight_id)
        .bind(&phase)
        .bind(&rule_id)
        .bind(json_str(row, "label").unwrap_or_default())
        .bind(json_i64(row, "pointsEarned").unwrap_or(0))
        .bind(json_i64(row, "pointsMax").unwrap_or(0))
        .bind(json_i64(row, "passed").unwrap_or(0))
        .bind(json_str(row, "severity"))
        .bind(json_str(row, "evidence"))
        .bind(json_str(row, "ts"))
        .execute(&mut *tx)
        .await?;
    }

    for row in &snap.flight_log_phase {
        let Some(flight_id) = json_i64(row, "flightId").filter(|id| !dead_ids.contains(id)) else { continue };
        let Some(phase) = json_str(row, "phase") else { continue };
        let Some(entered_at) = json_str(row, "enteredAt") else { continue };
        sqlx::query(
            r#"INSERT INTO flight_log_phase
                (flight_id, phase, entered_at, exited_at)
               VALUES (?,?,?,?)
               ON CONFLICT(flight_id, phase, entered_at) DO UPDATE SET
                 exited_at = excluded.exited_at"#,
        )
        .bind(flight_id)
        .bind(&phase)
        .bind(&entered_at)
        .bind(json_str(row, "exitedAt"))
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;

    // (v3.5.0 F3) Closes any flight with ended_at = NULL that has NO
    // live position data. These are "phantom in-flight" flights
    // imported from another machine — if they never had a local
    // last_position, they are not flights we are flying NOW. Without this cleanup,
    // the FlightBook showed them as "FLYING NOW".
    if was_empty {
        let closed = sqlx::query(
            r#"UPDATE flight_log
               SET ended_at = started_at
               WHERE ended_at IS NULL
                 AND last_position_at IS NULL"#,
        )
        .execute(pool)
        .await?;
        if closed.rows_affected() > 0 {
            tracing::info!(
                target: "cloud",
                "restore cleanup: auto-closed {} phantom flights (no last_position)",
                closed.rows_affected()
            );
        }
    }

    // (24/10) The ledger (Tech Log, charges, GSX…) and what is derived from it.
    crate::ledger_sync::apply(pool, &snap.ledger, &tombs).await?;
    settle_after_sync(pool).await;

    Ok(RestoreReport {
        flights,
        tracks,
        settings,
    })
}

/// (24/10) Flight columns that the cloud's INSERTs did not carry (they were
/// added later): without them another PC computed different wear and different
/// money (brakes, tires, bounces) and lost the route and the OFP.
/// `with_source`: the restore by id did not carry the source or the external id either.
async fn complete_flight(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    row: &serde_json::Value,
    id: i64,
    with_source: bool,
) -> anyhow::Result<()> {
    const EXTRA: &[(&str, &str)] = &[
        ("simbriefOfpId", "simbrief_ofp_id"),
        ("bounced", "bounced"),
        ("maxBrakeTempC", "max_brake_temp_c"),
        ("routeFixes", "route_fixes"),
        ("partialAck", "partial_ack"),
        ("maxTireWearPct", "max_tire_wear_pct"),
        ("source", "source"),
        ("externalId", "external_id"),
    ];
    for (key, col) in EXTRA {
        if !with_source && matches!(*key, "source" | "externalId") {
            continue;
        }
        let q = format!("UPDATE flight_log SET {col} = ?1 WHERE id = ?2");
        let q = match row.get(*key) {
            Some(serde_json::Value::String(v)) => sqlx::query(&q).bind(v.clone()),
            Some(serde_json::Value::Number(n)) => match n.as_i64() {
                Some(i) => sqlx::query(&q).bind(i),
                None => sqlx::query(&q).bind(n.as_f64()),
            },
            _ => continue,
        };
        q.bind(id).execute(&mut **tx).await?;
    }
    Ok(())
}

fn json_str(v: &serde_json::Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).map(String::from)
}
fn json_f64(v: &serde_json::Value, key: &str) -> Option<f64> {
    v.get(key).and_then(|x| x.as_f64())
}
fn json_i64(v: &serde_json::Value, key: &str) -> Option<i64> {
    v.get(key).and_then(|x| x.as_i64())
}

#[derive(Debug, Default)]
struct RestoreReport {
    flights: usize,
    tracks: usize,
    settings: usize,
}

#[derive(Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub uploaded_flights: usize,
    pub uploaded_tracks: usize,
    pub uploaded_settings: usize,
    pub downloaded_flights: usize,
    pub downloaded_tracks: usize,
    pub downloaded_settings: usize,
}

/// (v2.0.2) Step-by-step diagnostic of the OAuth flow + Drive API.
/// Runs each call in order and returns `[ok|error, description]`
/// for each step so the frontend shows where the
/// chain breaks. Useful when something fails and the user does not know at which
/// specific step.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CloudTestStep {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CloudTestReport {
    pub overall_ok: bool,
    pub steps: Vec<CloudTestStep>,
    pub hint: Option<String>,
}

pub async fn test_connection(
    pool: &SqlitePool,
    http: &reqwest::Client,
) -> CloudTestReport {
    let mut steps = Vec::new();
    let mut hint: Option<String> = None;

    // Step 1 — Local credentials.
    //
    // (v3.6.2 fix I12) Use `resolve_credentials` so that it looks FIRST at
    // the build's hardcoded values (`option_env!` from build.rs +
    // secrets.local.toml) and ONLY if they are missing falls back to the DB.
    //
    // The previous bug: this step read ONLY the DB, which gave "Client ID
    // missing" even though the binary had the secrets embedded and
    // all the other flows (connect, upload, download) worked.
    // The message also mentioned a "Configure credentials" button that
    // NO LONGER exists (removed in task #85 — Cloud UI cleanup) —
    // a false lead for the user.
    let creds = resolve_credentials(pool).await;
    let (client_id, client_secret) = match creds {
        Ok(pair) => pair,
        Err(e) => {
            steps.push(CloudTestStep {
                name: crate::tr!("cloudSync.stepLocalCreds"),
                ok: false,
                detail: crate::tr!("cloudSync.credsQueryError", e = e),
            });
            return CloudTestReport {
                overall_ok: false,
                steps,
                hint: None,
            };
        }
    };
    let cid_ok = client_id.as_deref().filter(|s| !s.is_empty()).is_some();
    let secret_ok = client_secret.as_deref().filter(|s| !s.is_empty()).is_some();
    if !cid_ok || !secret_ok {
        steps.push(CloudTestStep {
            name: crate::tr!("cloudSync.stepLocalCreds"),
            ok: false,
            detail: crate::tr!("cloudSync.noClientIdSecretEmbedded"),
        });
        return CloudTestReport {
            overall_ok: false,
            steps,
            hint: Some(crate::tr!("cloudSync.hintCredsEmbedded")),
        };
    }
    let source = if HARDCODED_CLIENT_ID
        .map(|s| !s.is_empty())
        .unwrap_or(false)
    {
        crate::tr!("cloudSync.credsSourceEmbedded")
    } else {
        crate::tr!("cloudSync.credsSourceDb")
    };
    steps.push(CloudTestStep {
        name: crate::tr!("cloudSync.stepLocalCreds"),
        ok: true,
        detail: crate::tr!(
            "cloudSync.credsOkDetail",
            chars = client_id.as_ref().map(|s| s.len()).unwrap_or(0),
            source = source
        ),
    });

    // Step 2 — Refresh token
    let refresh_token = crate::settings_kv::try_get(pool, KEY_REFRESH_TOKEN).await.ok().flatten();
    if refresh_token.is_none() {
        steps.push(CloudTestStep {
            name: crate::tr!("cloudSync.stepRefreshToken"),
            ok: false,
            detail: crate::tr!("cloudSync.oauthNotCompletedDetail"),
        });
        return CloudTestReport {
            overall_ok: false,
            steps,
            hint: Some(crate::tr!("cloudSync.hintCompleteOauth")),
        };
    }
    steps.push(CloudTestStep {
        name: crate::tr!("cloudSync.stepRefreshToken"),
        ok: true,
        detail: crate::tr!("cloudSync.refreshTokenSaved"),
    });

    // Step 3 — Access token (refresh)
    let access_token = match fresh_access_token(pool, http).await {
        Ok(t) => {
            steps.push(CloudTestStep {
                name: crate::tr!("cloudSync.stepRefreshAccessToken"),
                ok: true,
                detail: crate::tr!("cloudSync.accessTokenObtained", chars = t.len()),
            });
            t
        }
        Err(e) => {
            steps.push(CloudTestStep {
                name: crate::tr!("cloudSync.stepRefreshAccessToken"),
                ok: false,
                detail: format!("{}", e),
            });
            hint = Some(crate::tr!("cloudSync.hintRefreshRejected"));
            return CloudTestReport {
                overall_ok: false,
                steps,
                hint,
            };
        }
    };

    // Step 4 — userinfo (does not require the Drive API)
    match http
        .get("https://www.googleapis.com/oauth2/v2/userinfo")
        .bearer_auth(&access_token)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            let email = resp
                .json::<UserInfo>()
                .await
                .map(|u| u.email)
                .unwrap_or_else(|_| crate::tr!("cloudSync.noEmailPlaceholder"));
            steps.push(CloudTestStep {
                name: crate::tr!("cloudSync.stepUserinfo"),
                ok: true,
                detail: crate::tr!("cloudSync.connectedAsDetail", email = email),
            });
        }
        Ok(resp) => {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            steps.push(CloudTestStep {
                name: crate::tr!("cloudSync.stepUserinfo"),
                ok: false,
                detail: format!("{}: {}", status, body),
            });
            hint = Some(crate::tr!("cloudSync.hintUserinfoFailed"));
            return CloudTestReport {
                overall_ok: false,
                steps,
                hint,
            };
        }
        Err(e) => {
            steps.push(CloudTestStep {
                name: crate::tr!("cloudSync.stepUserinfo"),
                ok: false,
                detail: crate::tr!("cloudSync.networkErrorDetail", e = e),
            });
            return CloudTestReport {
                overall_ok: false,
                steps,
                hint: Some(crate::tr!("cloudSync.hintNoInternet")),
            };
        }
    }

    // Step 5 — drive/about (requires the Drive API + drive.appdata scope)
    match http
        .get("https://www.googleapis.com/drive/v3/about?fields=user(emailAddress),storageQuota(usage,limit)")
        .bearer_auth(&access_token)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            steps.push(CloudTestStep {
                name: crate::tr!("cloudSync.stepDriveReachable"),
                ok: true,
                detail: crate::tr!("cloudSync.driveAboutOk"),
            });
        }
        Ok(resp) => {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            steps.push(CloudTestStep {
                name: crate::tr!("cloudSync.stepDriveReachable"),
                ok: false,
                detail: format!("{}: {}", status, body),
            });
            if status.as_u16() == 403 {
                hint = Some(crate::tr!("cloudSync.hintDrive403"));
            }
            return CloudTestReport {
                overall_ok: false,
                steps,
                hint,
            };
        }
        Err(e) => {
            steps.push(CloudTestStep {
                name: crate::tr!("cloudSync.stepDriveReachable"),
                ok: false,
                detail: crate::tr!("cloudSync.networkErrorDetail", e = e),
            });
            return CloudTestReport {
                overall_ok: false,
                steps,
                hint: Some(crate::tr!("cloudSync.networkErrorHint")),
            };
        }
    }

    // Step 6 — list appDataFolder (what sync_now does first)
    let q = format!("name = '{}' and 'appDataFolder' in parents", crate::test_env::sync_upload_file_name());
    let url = format!(
        "https://www.googleapis.com/drive/v3/files?spaces=appDataFolder&q={}&fields=files(id)",
        urlencoding::encode(&q)
    );
    match http.get(&url).bearer_auth(&access_token).send().await {
        Ok(resp) if resp.status().is_success() => {
            let list: DriveList = resp.json().await.unwrap_or(DriveList { files: vec![] });
            let detail = if list.files.is_empty() {
                crate::tr!("cloudSync.appDataFolderEmpty")
            } else {
                crate::tr!("cloudSync.appDataFolderFound", n = list.files.len())
            };
            steps.push(CloudTestStep {
                name: crate::tr!("cloudSync.stepListAppDataFolder"),
                ok: true,
                detail,
            });
        }
        Ok(resp) => {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            steps.push(CloudTestStep {
                name: crate::tr!("cloudSync.stepListAppDataFolder"),
                ok: false,
                detail: format!("{}: {}", status, body),
            });
            return CloudTestReport {
                overall_ok: false,
                steps,
                hint: Some(crate::tr!("cloudSync.hintScopeNotGranted")),
            };
        }
        Err(e) => {
            steps.push(CloudTestStep {
                name: crate::tr!("cloudSync.stepListAppDataFolder"),
                ok: false,
                detail: crate::tr!("cloudSync.networkErrorDetail", e = e),
            });
            return CloudTestReport {
                overall_ok: false,
                steps,
                hint: Some(crate::tr!("cloudSync.networkErrorHint")),
            };
        }
    }

    CloudTestReport {
        overall_ok: true,
        steps,
        hint: Some(crate::tr!("cloudSync.hintAllOk")),
    }
}

/// (v7 fix) GLOBAL lock for the read-modify-write operations on the cloud
/// snapshot. `sync_now` (daily auto-sync), `upload_all` (auto-upload on
/// VAS import/scoring) and `download_missing`/`load_from_folder` fire
/// as independent tokio tasks; without serializing, two overlapping uploads
/// download the same base snapshot, merge separately and the last one overwrites the
/// first (lost update). This mutex serializes them. It is NOT reentrant: take care
/// not to nest (sync_now calls download_missing/upload_all, which take it
/// themselves — sync_now does not take it on that path).
static CLOUD_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub async fn sync_now(
    pool: &SqlitePool,
    http: &reqwest::Client,
) -> anyhow::Result<SyncReport> {
    let mut report = SyncReport::default();

    // (v7 fix, data loss) Do NOT use restore_snapshot (upsert BY id) to
    // merge: the flight_log id is a LOCAL autoincrement, so id=5
    // on one machine and id=5 on another are DIFFERENT flights → the upsert overwrote
    // local flights with cloud ones that happen to share an id.
    //   · Empty DB (reinstall) → full restore by id is safe.
    //   · DB with data → merge by STABLE KEYS (download_missing), which
    //     inserts with a fresh id and remaps tracks. It is the same proven path
    //     as the "Download" button.
    let local_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM flight_log")
        .fetch_one(pool)
        .await
        .unwrap_or(0);

    if local_count == 0 {
        let _guard = CLOUD_LOCK.lock().await;
        let access_token = fresh_access_token(pool, http).await?;
        if let Some(text) = download_snapshot(http, &access_token, None, crate::test_env::sync_download_file_name(), crate::test_env::sync_download_legacy_name()).await? {
            match serde_json::from_str::<Snapshot>(&text) {
                Ok(remote) => {
                    let r = restore_snapshot(pool, &remote).await?;
                    report.downloaded_flights = r.flights;
                    report.downloaded_tracks = r.tracks;
                    report.downloaded_settings = r.settings;
                }
                Err(e) => {
                    tracing::warn!(
                        target: "cloud",
                        "remote snapshot corrupt — overwriting it with the local one: {e:#}"
                    );
                }
            }
        }
    } else {
        let dl = download_missing(pool, http, None).await?;
        report.downloaded_flights = dl.new_flights;
        report.downloaded_tracks = dl.new_tracks;
        report.downloaded_settings = dl.new_settings;
    }

    // Upload: incremental merge local → cloud (idempotent, with its own lock).
    let up = upload_all(pool, http, None).await?;
    report.uploaded_flights = up.uploaded_flights;
    report.uploaded_tracks = up.uploaded_tracks;
    report.uploaded_settings = up.uploaded_settings;

    crate::settings_kv::set(
        pool,
        KEY_LAST_SYNC_AT,
        &chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    )
    .await?;
    Ok(report)
}

// =============================================================================
// (v3.5.0 F3) Upload / download split — the user reported that the "all-in-one"
// sync is confusing: you cannot tell whether it will upload, download, or merge.
// Separate buttons with clear semantics.
// =============================================================================

#[derive(Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UploadReport {
    pub uploaded_flights: usize,
    pub uploaded_tracks: usize,
    pub uploaded_settings: usize,
}

#[derive(Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DownloadReport {
    pub cloud_flights: usize,
    pub new_flights: usize,
    pub skipped_existing: usize,
    pub new_tracks: usize,
    pub new_settings: usize,
    /// (24/10) Flights deleted here because they were deleted on another PC.
    pub deleted_flights: usize,
    /// (24/10) Ledger changes brought in (aircraft, charges, GSX lines…).
    pub ledger_changes: usize,
}

/// (24/10) After downloading flights, deletions or the ledger: what is derived is rebuilt
/// (Tech Log of flights that are no longer there, orphan P&L, economy).
async fn settle_after_sync(pool: &SqlitePool) {
    crate::flight_log::cascade_after_delete(pool).await;
}

/// (24/10) What `upload_all` uploads: the cloud (`merged`) + what is on this PC, without
/// what was deleted. Separate from the network so it can be tested.
struct UploadMerge {
    snapshot: Snapshot,
    report: UploadReport,
    /// Is there anything the cloud does not have yet?
    changed: bool,
    removed_flights: usize,
    ledger_changed: bool,
}

async fn merge_for_upload(pool: &SqlitePool, mut merged: Snapshot) -> anyhow::Result<UploadMerge> {
    use std::collections::{HashMap, HashSet};
    // 2. (24/10) Deletions: those from other PCs are applied here before uploading
    //    (otherwise this PC would upload the deleted stuff again), and flights that were
    //    reimported here after being deleted stop being deleted.
    if crate::ledger_sync::apply_remote_tombstones(pool, &merged.deleted).await? > 0 {
        settle_after_sync(pool).await;
    }
    crate::ledger_sync::revive_readded(pool).await?;

    // Local snapshot (everything that is on this PC).
    let local = build_snapshot(pool).await?;

    // What was deleted is removed from the cloud (flights with their tracks, phases and points).
    let tombs = crate::ledger_sync::union_tombstones(&merged.deleted, &local.deleted);
    let dead = crate::ledger_sync::active_keys(&tombs, crate::ledger_sync::KIND_FLIGHT);
    let dead_ids: HashSet<i64> = merged
        .flight_log
        .iter()
        .filter(|r| crate::ledger_sync::flight_row_dead(r, &dead))
        .filter_map(|r| r.get("id").and_then(|v| v.as_i64()))
        .collect();
    let removed_flights = merged.flight_log.len();
    merged.flight_log.retain(|r| !crate::ledger_sync::flight_row_dead(r, &dead));
    let removed_flights = removed_flights - merged.flight_log.len();
    if !dead_ids.is_empty() {
        let alive = |r: &serde_json::Value| !r.get("flightId").and_then(|v| v.as_i64()).is_some_and(|id| dead_ids.contains(&id));
        merged.flight_log_track.retain(alive);
        merged.flight_log_phase.retain(alive);
        merged.flight_log_score_item.retain(alive);
    }

    // Ledger: union of the cloud and this PC, without what was deleted.
    let ledger = crate::ledger_sync::merge(&merged.ledger, &local.ledger, &tombs);
    let ledger_changed = ledger != merged.ledger;
    let deleted_changed = tombs != crate::ledger_sync::union_tombstones(&merged.deleted, &[]);
    merged.ledger = ledger;
    merged.deleted = tombs;

    // 3. Index of stable keys of the flights that are ALREADY in the cloud
    //    + the maximum id used (to assign new ids without collision).
    let mut cloud_keys: HashSet<String> = HashSet::new();
    let mut max_id: i64 = 0;
    for row in &merged.flight_log {
        let (ik, sk) = snapshot_flight_keys(row);
        if let Some(k) = ik {
            cloud_keys.insert(k);
        }
        cloud_keys.insert(sk);
        if let Some(id) = row.get("id").and_then(|v| v.as_i64()) {
            max_id = max_id.max(id);
        }
    }

    // 3b. Update flights that are ALREADY in the cloud if the local version
    //     has more data (status partial→completed, endedAt, landingFpm).
    {
        let mut cloud_by_key: HashMap<String, usize> = HashMap::new();
        for (i, row) in merged.flight_log.iter().enumerate() {
            let (ik, sk) = snapshot_flight_keys(row);
            if let Some(k) = ik {
                cloud_by_key.insert(k, i);
            }
            cloud_by_key.insert(sk, i);
        }
        for frow in &local.flight_log {
            let (ik, sk) = snapshot_flight_keys(frow);
            let idx = ik.and_then(|k| cloud_by_key.get(&k)).or_else(|| cloud_by_key.get(&sk));
            let Some(&ci) = idx else { continue };
            let cloud = &merged.flight_log[ci];
            let local_status = json_str(frow, "status").unwrap_or_default();
            let cloud_status = json_str(cloud, "status").unwrap_or_default();
            let local_ended = frow.get("endedAt").and_then(|v| v.as_str()).is_some();
            let cloud_ended = cloud.get("endedAt").and_then(|v| v.as_str()).is_some();
            let local_fpm = frow.get("landingFpm").and_then(|v| v.as_i64()).is_some();
            let cloud_fpm = cloud.get("landingFpm").and_then(|v| v.as_i64()).is_some();
            let should_update =
                (local_status == "completed" && cloud_status == "partial")
                || (local_ended && !cloud_ended)
                || (local_fpm && !cloud_fpm);
            if should_update {
                let mut updated = cloud.clone();
                if let (Some(lo), Some(uo)) = (frow.as_object(), updated.as_object_mut()) {
                    for key in &["status", "endedAt", "landingFpm", "maxAltitudeFt",
                                 "maxGroundSpeedKt", "destinationIcao", "destinationLat",
                                 "destinationLon", "distanceNm", "score", "grade"] {
                        if let Some(v) = lo.get(*key) {
                            if !v.is_null() {
                                uo.insert((*key).to_string(), v.clone());
                            }
                        }
                    }
                }
                merged.flight_log[ci] = updated;
            }
        }
    }

    // 4. We add ONLY the local flights that are not in the cloud. Each
    //    new flight gets a fresh id (no collision) and its tracks /
    //    phases / score-items are remapped to that id. Flights that are already
    //    up there are NOT re-uploaded or overwritten (what comes from other machines is preserved).
    let mut next_id = max_id;
    let mut new_flights = 0usize;
    let mut new_tracks = 0usize;
    for frow in &local.flight_log {
        let (ik, sk) = snapshot_flight_keys(frow);
        let in_cloud = ik.as_ref().map(|k| cloud_keys.contains(k)).unwrap_or(false)
            || cloud_keys.contains(&sk);
        if in_cloud {
            continue;
        }
        let Some(old_id) = frow.get("id").and_then(|v| v.as_i64()) else {
            continue;
        };
        next_id += 1;
        let new_id = next_id;
        let mut f = frow.clone();
        if let Some(o) = f.as_object_mut() {
            o.insert("id".into(), serde_json::json!(new_id));
        }
        merged.flight_log.push(f);
        new_flights += 1;

        let remap = |rows: &[serde_json::Value], dst: &mut Vec<serde_json::Value>| -> usize {
            let mut n = 0;
            for r in rows {
                if r.get("flightId").and_then(|v| v.as_i64()) == Some(old_id) {
                    let mut c = r.clone();
                    if let Some(o) = c.as_object_mut() {
                        o.insert("flightId".into(), serde_json::json!(new_id));
                    }
                    dst.push(c);
                    n += 1;
                }
            }
            n
        };
        new_tracks += remap(&local.flight_log_track, &mut merged.flight_log_track);
        remap(&local.flight_log_phase, &mut merged.flight_log_phase);
        remap(&local.flight_log_score_item, &mut merged.flight_log_score_item);
    }

    // 5. Settings (pref_*): union with the local one as the authority (they are this
    //    machine's prefs). Small; they do not affect the size.
    let mut smap: HashMap<String, String> = merged
        .settings
        .iter()
        .map(|kv| (kv.key.clone(), kv.value.clone()))
        .collect();
    let settings_before = smap.len();
    for kv in &local.settings {
        smap.insert(kv.key.clone(), kv.value.clone());
    }
    let settings_changed = smap.len() != settings_before
        || local.settings.iter().any(|kv| {
            merged
                .settings
                .iter()
                .find(|m| m.key == kv.key)
                .map(|m| m.value != kv.value)
                .unwrap_or(true)
        });
    merged.settings = smap
        .into_iter()
        .map(|(key, value)| SettingKV { key, value })
        .collect();
    merged.version = SNAPSHOT_VERSION;
    merged.exported_at = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();

    let report = UploadReport {
        uploaded_flights: new_flights,
        uploaded_tracks: new_tracks,
        uploaded_settings: merged.settings.len(),
    };

    let changed = new_flights > 0 || settings_changed || removed_flights > 0 || ledger_changed || deleted_changed;
    Ok(UploadMerge { snapshot: merged, report, changed, removed_flights, ledger_changed })
}

/// **Upload** ALL the local content to the cloud (overwrites the remote
/// snapshot). Includes sim-flown flights + imports (VAS-ACARS) + tracks +
/// settings with the `pref_` prefix. Idempotent operation: re-uploading does not
/// duplicate anything because the cloud keeps a single snapshot.
pub async fn upload_all(
    pool: &SqlitePool,
    http: &reqwest::Client,
    app: Option<&AppHandle>,
) -> anyhow::Result<UploadReport> {
    // (v7 fix, race) Serializes with the other RMW operations on the cloud snapshot.
    let _cloud_guard = CLOUD_LOCK.lock().await;
    tracing::info!(target: "cloud", "upload_all: incremental merge local → cloud…");
    // (v6.2.16) Marks the "cloud" subsystem as busy for the duration of the
    // upload — the Diagnostics panel shows it live. The guard guarantees
    // the reset even if we exit through an error (`?`).
    crate::diagnostics::note_cloud_busy(true);
    struct BusyGuard;
    impl Drop for BusyGuard {
        fn drop(&mut self) {
            crate::diagnostics::note_cloud_busy(false);
        }
    }
    let _busy = BusyGuard;
    let access_token = fresh_access_token(pool, http).await?;

    // 1. Current remote snapshot (if it exists) — base of the merge. If it is
    //    corrupt, we start from empty (recovery: it is rewritten whole).
    let remote_file_id = find_sync_file(http, &access_token, &crate::test_env::sync_upload_file_name()).await?;
    // The internal download of the remote snapshot (to merge) does NOT emit
    // progress — so the "Upload" bar shows only the upload phase.
    let cloud: Snapshot = match download_snapshot(http, &access_token, None, crate::test_env::sync_upload_file_name(), crate::test_env::sync_upload_legacy_name()).await? {
        Some(t) => match serde_json::from_str(&t) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(target: "cloud", "snapshot remoto ilegible ({e}); se conserva tal cual");
                emit_transfer_progress(app, "upload", 0, 0, true);
                return Ok(UploadReport::default());
            }
        },
        None => Snapshot::default(),
    };

    let UploadMerge { snapshot: merged, report, changed, removed_flights, ledger_changed } = merge_for_upload(pool, cloud).await?;

    // 6. If there is nothing new to add and the settings did not change, and a
    //    remote snapshot already exists, we do not re-upload the whole file — it was
    //    exactly what the user did not want ("don't upload everything again").
    if !changed && remote_file_id.is_some() {
        tracing::info!(
            target: "cloud",
            "upload_all: nothing new to upload — the cloud already has all local flights"
        );
        // Nothing to upload → we emit a done with size 0 so the bar
        // closes cleanly (the frontend has its own safety net anyway).
        emit_transfer_progress(app, "upload", 0, 0, true);
        crate::settings_kv::set(
            pool,
            KEY_LAST_SYNC_AT,
            &chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        )
        .await?;
        return Ok(report);
    }

    let payload = serde_json::to_string(&merged)?;
    tracing::info!(
        target: "cloud",
        "upload_all: merge done — +{} new flights (+{} tracks), −{} deleted · ledger {} · cloud now {} flights · JSON {:.1} MB (gz)",
        report.uploaded_flights,
        report.uploaded_tracks,
        removed_flights,
        if ledger_changed { "updated" } else { "no changes" },
        merged.flight_log.len(),
        payload.len() as f64 / 1_048_576.0,
    );
    // update/create_sync_file emits the final event with the uploaded size.
    if let Some(file_id) = remote_file_id {
        update_sync_file(http, &access_token, &file_id, &payload, app).await?;
    } else {
        create_sync_file(http, &access_token, &payload, app).await?;
    }
    crate::settings_kv::set(
        pool,
        KEY_LAST_SYNC_AT,
        &chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    )
    .await?;
    tracing::info!(
        target: "cloud",
        "upload OK · +{} new flights, +{} tracks",
        report.uploaded_flights, report.uploaded_tracks,
    );
    Ok(report)
}

/// (v4.14.1) Stable keys of a flight_log row (JSON snapshot) for
/// cross-machine dedup — the same ones `download_missing` uses:
///   · import_key = `{source}|{externalId}` (only VAS-ACARS imports).
///   · sim_key    = `{startedAt}|{originLat:.2}|{originLon:.2}`.
fn snapshot_flight_keys(row: &serde_json::Value) -> (Option<String>, String) {
    let source = json_str(row, "source").unwrap_or_else(|| "simconnect".into());
    let external_id = json_str(row, "externalId");
    let started_at = json_str(row, "startedAt").unwrap_or_default();
    let origin_lat = json_f64(row, "originLat").unwrap_or(0.0);
    let origin_lon = json_f64(row, "originLon").unwrap_or(0.0);
    let import_key = external_id.as_deref().map(|eid| format!("{source}|{eid}"));
    let sim_key = format!("{started_at}|{origin_lat:.2}|{origin_lon:.2}");
    (import_key, sim_key)
}

/// **Download** the missing flights from the cloud. It does NOT overwrite the flights
/// that already exist locally — it detects them by:
///   1. `(source, external_id)` when the flight is an import (VAS-ACARS).
///   2. `(started_at, origin_icao || origin_lat::round_2)` when it is
///      sim-flown — without an external_id, the timestamp+origin
///      combination is stable.
/// New flights are inserted with an auto-assigned ID (the cloud ID is NOT used
/// to avoid cross-machine conflicts). The tracks
/// associated with new flights are also imported, mapping the cloud's old ID
/// to the new local one.
///
/// Auto-close: if a downloaded flight has `ended_at = NULL` (it was
/// in progress on another machine at upload time), we close it with
/// `ended_at = started_at` so it does not show up as a phantom "FLYING NOW"
/// on this machine.
pub async fn download_missing(
    pool: &SqlitePool,
    http: &reqwest::Client,
    app: Option<&AppHandle>,
) -> anyhow::Result<DownloadReport> {
    // (v7 fix, race) Serializes with the other RMW operations on the cloud snapshot.
    let _cloud_guard = CLOUD_LOCK.lock().await;
    let access_token = fresh_access_token(pool, http).await?;

    // download_sync_file emits the final event with the downloaded size.
    let Some(text) = download_snapshot(http, &access_token, app, crate::test_env::sync_download_file_name(), crate::test_env::sync_download_legacy_name()).await? else {
        tracing::info!(target: "cloud", "download: no remote snapshot exists yet");
        return Ok(DownloadReport::default());
    };
    let remote: Snapshot = match serde_json::from_str(&text) {
        Ok(s) => s,
        Err(e) => {
            return Err(anyhow!("{}", crate::tr!("cloudSync.remoteSnapshotCorrupt", e = format!("{e:#}"))));
        }
    };
    let report = merge_remote_snapshot(pool, &remote).await?;

    crate::settings_kv::set(
        pool,
        KEY_LAST_SYNC_AT,
        &chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    )
    .await?;

    tracing::info!(
        target: "cloud",
        "download OK · cloud={} new={} skipped={} tracks={} settings={}",
        report.cloud_flights,
        report.new_flights,
        report.skipped_existing,
        report.new_tracks,
        report.new_settings,
    );
    Ok(report)
}

/// (v7.4.2) Merges an already-downloaded snapshot into the local DB (the heart of
/// `download_missing`, separated from the network so it can be tested with real
/// data). All in ONE transaction: either the whole snapshot enters or nothing.
async fn merge_remote_snapshot(
    pool: &SqlitePool,
    remote: &Snapshot,
) -> anyhow::Result<DownloadReport> {
    // (24/10) First the deletions from other PCs: those flights leave here
    // (with their Tech Log and their money) and are not downloaded again.
    let mut report = DownloadReport {
        cloud_flights: remote.flight_log.len(),
        deleted_flights: crate::ledger_sync::apply_remote_tombstones(pool, &remote.deleted).await?,
        ..Default::default()
    };
    let tombs = crate::ledger_sync::load_tombstones(pool).await?;
    let dead = crate::ledger_sync::active_keys(&tombs, crate::ledger_sync::KIND_FLIGHT);

    // Builds an index of existing stable keys locally for
    // efficient dedup. A flight matches if:
    //  - (source, external_id) matches, or
    //  - (started_at, origin_lat round 2) matches (sim-flown without
    //    external_id)
    let mut local_keys = build_local_dedup_keys(pool).await?;

    // (v7.4.2) Dedup for the `uq_flight_log_va_dedup_completed` index (ONE single
    // completed flight per airline + flight no. + day). The keys above
    // do not cover it: the snapshot (JSON, no constraints) may carry the same
    // no. on the same day in different sessions — e.g. a real flight + aborted
    // sessions — and the 2nd INSERT brought down the WHOLE download with
    // "UNIQUE constraint failed: index 'uq_flight_log_va_dedup_completed'".
    // Same policy as SimBrief's auto-link (`link_ofp_minimal`): ALL the flights are
    // downloaded and only one keeps the no. — the one that already exists
    // locally or, otherwise, the LONGEST in the snapshot; the rest enter without
    // flight_number/airline_icao (the callsign is kept).
    let mut local_va = build_local_va_keys(pool).await?;
    let mut va_key_of: Vec<Option<String>> = Vec::with_capacity(remote.flight_log.len());
    // VA key → (flight_time_s, started_at, index in the snapshot) of the winner.
    let mut va_winner: std::collections::HashMap<String, (i64, String, usize)> =
        std::collections::HashMap::new();
    for (idx, row) in remote.flight_log.iter().enumerate() {
        let key = cloud_va_key(pool, row).await?;
        if let Some(k) = key.as_ref().filter(|k| !local_va.contains(*k)) {
            let time_s = json_i64(row, "flightTimeS").unwrap_or(0);
            let started = json_str(row, "startedAt").unwrap_or_default();
            let better = va_winner
                .get(k)
                .map_or(true, |(t, st, _)| time_s > *t || (time_s == *t && started < *st));
            if better {
                va_winner.insert(k.clone(), (time_s, started, idx));
            }
        }
        va_key_of.push(key);
    }
    let mut va_stripped = 0usize;

    // Map of cloud_flight_id → new_local_id (for tracks).
    let mut cloud_to_local_id: std::collections::HashMap<i64, i64> =
        std::collections::HashMap::new();

    let mut tx = pool.begin().await?;

    for (idx, row) in remote.flight_log.iter().enumerate() {
        let cloud_id = json_i64(row, "id");
        let source = json_str(row, "source").unwrap_or_else(|| "simconnect".into());
        let external_id = json_str(row, "externalId");
        let started_at = json_str(row, "startedAt").unwrap_or_default();
        let origin_lat = json_f64(row, "originLat").unwrap_or(0.0);
        let origin_lon = json_f64(row, "originLon").unwrap_or(0.0);

        // Dedup check
        let import_key = external_id
            .as_deref()
            .map(|eid| format!("{}|{}", source, eid));
        let sim_key = format!("{}|{:.2}|{:.2}", started_at, origin_lat, origin_lon);
        let exists = import_key
            .as_ref()
            .map(|k| local_keys.contains(k))
            .unwrap_or(false)
            || local_keys.contains(&sim_key);

        if exists {
            report.skipped_existing += 1;
            continue;
        }
        if crate::ledger_sync::flight_row_dead(row, &dead) {
            continue;
        }

        // Auto-close of ended_at if it is NULL ("in progress" flight on
        // another machine) — avoids the phantom FLYING NOW bug.
        let ended_at_cloud = json_str(row, "endedAt");
        let ended_at = match ended_at_cloud {
            Some(e) if !e.is_empty() => Some(e),
            _ => {
                // If the cloud did not close it, we close it artificially
                // with ended_at = started_at. Better than a phantom.
                Some(started_at.clone())
            }
        };

        // (v7.4.2) Does this flight keep its flight no.? Only if it does not clash with
        // the VA index (see the pre-pass above).
        let va_key = va_key_of[idx].clone();
        let keep_number = match &va_key {
            None => true,
            Some(k) => {
                !local_va.contains(k) && va_winner.get(k).is_some_and(|(_, _, w)| *w == idx)
            }
        };
        let insert = |with_number: bool| {
            insert_cloud_flight(
                row,
                &started_at,
                ended_at.as_deref(),
                origin_lat,
                origin_lon,
                &source,
                external_id.as_deref(),
                with_number,
            )
        };
        let result = if keep_number {
            match insert(true).execute(&mut *tx).await {
                Ok(r) => r,
                // Safety net: if it still clashes (e.g. an odd date
                // format), it enters without a no. instead of aborting the whole download.
                // SQLite only aborts the STATEMENT; the transaction stays alive.
                Err(e) if e.to_string().contains("uq_flight_log_va_dedup_completed") => {
                    va_stripped += 1;
                    insert(false).execute(&mut *tx).await?
                }
                Err(e) => return Err(e.into()),
            }
        } else {
            va_stripped += 1;
            insert(false).execute(&mut *tx).await?
        };
        if keep_number {
            if let Some(k) = va_key {
                local_va.insert(k);
            }
        }
        // (v7.4.2) What was just inserted counts for the dedup of the REST of the
        // snapshot: before, a flight repeated within the snapshot itself entered
        // twice.
        if let Some(k) = import_key {
            local_keys.insert(k);
        }
        local_keys.insert(sim_key);

        let new_id = result.last_insert_rowid();
        complete_flight(&mut tx, row, new_id, false).await?;
        if let Some(cid) = cloud_id {
            cloud_to_local_id.insert(cid, new_id);
        }
        report.new_flights += 1;
    }
    if va_stripped > 0 {
        tracing::info!(
            target: "cloud",
            "download: {va_stripped} flight(s) downloaded WITHOUT a flight number (same number on the same day as another completed flight)"
        );
    }

    // Imports only the tracks of the NEW flights — using the
    // cloud_id → local_id mapping we built above.
    for track in &remote.flight_log_track {
        let cloud_flight_id = match json_i64(track, "flightId") {
            Some(v) => v,
            None => continue,
        };
        let local_flight_id = match cloud_to_local_id.get(&cloud_flight_id) {
            Some(v) => *v,
            None => continue, // this track belongs to a flight we already had locally
        };
        let ts = json_str(track, "ts").unwrap_or_default();
        if ts.is_empty() {
            continue;
        }
        // (v3.7.0 Phase O) Extended for the VAS-aligned simvars.
        let b_bool = |key: &str| -> Option<i64> {
            json_i64(track, key).map(|v| if v != 0 { 1 } else { 0 })
        };
        // (v4.0.0 — P4) Extended with 24 engine columns.
        sqlx::query(
            r#"INSERT OR IGNORE INTO flight_log_track (
                flight_id, ts, lat, lon, alt_ft, gs_kt,
                ias_kt, vs_fpm, pitch_deg, bank_deg, g_force,
                flaps_pct, gear_down, spoilers_pct,
                light_nav, light_beacon, light_taxi, light_landing, light_strobe,
                parking_brake, transponder_code,
                eng_n1_1, eng_n1_2, eng_n1_3, eng_n1_4,
                eng_n2_1, eng_n2_2, eng_n2_3, eng_n2_4,
                eng_egt_1, eng_egt_2, eng_egt_3, eng_egt_4,
                eng_ff_pph_1, eng_ff_pph_2, eng_ff_pph_3, eng_ff_pph_4,
                eng_oil_temp_1, eng_oil_temp_2, eng_oil_temp_3, eng_oil_temp_4,
                eng_oil_press_1, eng_oil_press_2, eng_oil_press_3, eng_oil_press_4
            ) VALUES (?,?,?,?,?,?, ?,?,?,?,?, ?,?,?, ?,?,?,?,?, ?,?,
                      ?,?,?,?, ?,?,?,?, ?,?,?,?, ?,?,?,?, ?,?,?,?, ?,?,?,?)"#,
        )
        .bind(local_flight_id)
        .bind(&ts)
        .bind(json_f64(track, "lat").unwrap_or(0.0))
        .bind(json_f64(track, "lon").unwrap_or(0.0))
        .bind(json_i64(track, "altFt"))
        .bind(
            json_i64(track, "gsKt")
                .or_else(|| json_i64(track, "groundSpeedKt")),
        )
        .bind(json_i64(track, "iasKt"))
        .bind(json_i64(track, "vsFpm"))
        .bind(json_f64(track, "pitchDeg"))
        .bind(json_f64(track, "bankDeg"))
        .bind(json_f64(track, "gForce"))
        .bind(json_i64(track, "flapsPct"))
        .bind(b_bool("gearDown"))
        .bind(json_i64(track, "spoilersPct"))
        .bind(b_bool("lightNav"))
        .bind(b_bool("lightBeacon"))
        .bind(b_bool("lightTaxi"))
        .bind(b_bool("lightLanding"))
        .bind(b_bool("lightStrobe"))
        .bind(b_bool("parkingBrake"))
        .bind(json_i64(track, "transponderCode"))
        .bind(json_f64(track, "engN11"))
        .bind(json_f64(track, "engN12"))
        .bind(json_f64(track, "engN13"))
        .bind(json_f64(track, "engN14"))
        .bind(json_f64(track, "engN21"))
        .bind(json_f64(track, "engN22"))
        .bind(json_f64(track, "engN23"))
        .bind(json_f64(track, "engN24"))
        .bind(json_f64(track, "engEgt1"))
        .bind(json_f64(track, "engEgt2"))
        .bind(json_f64(track, "engEgt3"))
        .bind(json_f64(track, "engEgt4"))
        .bind(json_f64(track, "engFfPph1"))
        .bind(json_f64(track, "engFfPph2"))
        .bind(json_f64(track, "engFfPph3"))
        .bind(json_f64(track, "engFfPph4"))
        .bind(json_f64(track, "engOilTemp1"))
        .bind(json_f64(track, "engOilTemp2"))
        .bind(json_f64(track, "engOilTemp3"))
        .bind(json_f64(track, "engOilTemp4"))
        .bind(json_f64(track, "engOilPress1"))
        .bind(json_f64(track, "engOilPress2"))
        .bind(json_f64(track, "engOilPress3"))
        .bind(json_f64(track, "engOilPress4"))
        .execute(&mut *tx)
        .await?;
        report.new_tracks += 1;
    }

    // Settings: always merged (preserves the cloud's preferences).
    for kv in &remote.settings {
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES (?,?,datetime('now'))
             ON CONFLICT(key) DO UPDATE SET value = excluded.value,
             updated_at = excluded.updated_at",
        )
        .bind(&kv.key)
        .bind(&kv.value)
        .execute(&mut *tx)
        .await?;
        report.new_settings += 1;
    }

    // (v3.6.0 Phase H) Imports score items and phase transitions only
    // for the NEW flights — same cloud_id → local_id mapping that
    // we built above for the tracks.
    for item in &remote.flight_log_score_item {
        let cloud_flight_id = match json_i64(item, "flightId") {
            Some(v) => v,
            None => continue,
        };
        let local_flight_id = match cloud_to_local_id.get(&cloud_flight_id) {
            Some(v) => *v,
            None => continue,
        };
        let Some(phase) = json_str(item, "phase") else { continue };
        let Some(rule_id) = json_str(item, "ruleId") else { continue };
        sqlx::query(
            r#"INSERT OR IGNORE INTO flight_log_score_item
                (flight_id, phase, rule_id, label, points_earned, points_max,
                 passed, severity, evidence, ts)
               VALUES (?,?,?,?,?,?,?,?,?,?)"#,
        )
        .bind(local_flight_id)
        .bind(&phase)
        .bind(&rule_id)
        .bind(json_str(item, "label").unwrap_or_default())
        .bind(json_i64(item, "pointsEarned").unwrap_or(0))
        .bind(json_i64(item, "pointsMax").unwrap_or(0))
        .bind(json_i64(item, "passed").unwrap_or(0))
        .bind(json_str(item, "severity"))
        .bind(json_str(item, "evidence"))
        .bind(json_str(item, "ts"))
        .execute(&mut *tx)
        .await?;
    }
    for ph in &remote.flight_log_phase {
        let cloud_flight_id = match json_i64(ph, "flightId") {
            Some(v) => v,
            None => continue,
        };
        let local_flight_id = match cloud_to_local_id.get(&cloud_flight_id) {
            Some(v) => *v,
            None => continue,
        };
        let Some(phase) = json_str(ph, "phase") else { continue };
        let Some(entered_at) = json_str(ph, "enteredAt") else { continue };
        sqlx::query(
            r#"INSERT OR IGNORE INTO flight_log_phase
                (flight_id, phase, entered_at, exited_at)
               VALUES (?,?,?,?)"#,
        )
        .bind(local_flight_id)
        .bind(&phase)
        .bind(&entered_at)
        .bind(json_str(ph, "exitedAt"))
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;

    // (24/10) The ledger (Tech Log, charges, GSX…) after the flights: its
    // records are linked to the flights by stable key.
    let ledger = crate::ledger_sync::apply(pool, &remote.ledger, &tombs).await?;
    report.ledger_changes = ledger.airframes + ledger.mx_flights + ledger.maintenance + ledger.gsx_lines + ledger.other;
    if report.new_flights > 0 || report.deleted_flights > 0 || ledger.any() {
        settle_after_sync(pool).await;
    }
    Ok(report)
}

/// (v7.4.2) INSERT of a snapshot flight into `flight_log` (before, inline in
/// `download_missing`). Includes flight_number/callsign/airline_icao/status/
/// score_* to preserve the VA metadata without recomputing. With
/// `with_number = false` it enters WITHOUT flight_number/airline_icao — so it does not clash
/// with `uq_flight_log_va_dedup_completed` when there is already another completed flight
/// with the same no. that day.
#[allow(clippy::too_many_arguments)]
fn insert_cloud_flight<'q>(
    row: &'q serde_json::Value,
    started_at: &'q str,
    ended_at: Option<&'q str>,
    origin_lat: f64,
    origin_lon: f64,
    source: &'q str,
    external_id: Option<&'q str>,
    with_number: bool,
) -> sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>> {
    let (flight_number, airline_icao) = if with_number {
        (json_str(row, "flightNumber"), json_str(row, "airlineIcao"))
    } else {
        (None, None)
    };
    sqlx::query(
        r#"INSERT INTO flight_log
                (started_at, ended_at, origin_icao, origin_name, origin_lat, origin_lon,
                 destination_icao, destination_name, destination_lat, destination_lon,
                 aircraft_atc_type, aircraft_title,
                 aircraft_model, aircraft_airline, aircraft_registration,
                 distance_nm, flight_time_s,
                 max_altitude_ft, landing_fpm, max_ground_speed_kt, max_true_airspeed_kt,
                 departure_gate, arrival_gate, passengers, cargo_kg, fuel_used_kg,
                 paused_seconds, source, external_id,
                 flight_number, callsign, airline_icao, status,
                 score_total, score_max, score_grade,
                 metar_origin, metar_dest, max_sim_rate)
               VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"#,
    )
    .bind(started_at)
    .bind(ended_at)
    .bind(json_str(row, "originIcao"))
    .bind(json_str(row, "originName"))
    .bind(origin_lat)
    .bind(origin_lon)
    .bind(json_str(row, "destinationIcao"))
    .bind(json_str(row, "destinationName"))
    .bind(json_f64(row, "destinationLat"))
    .bind(json_f64(row, "destinationLon"))
    .bind(json_str(row, "aircraftAtcType"))
    .bind(json_str(row, "aircraftTitle"))
    .bind(json_str(row, "aircraftModel"))
    .bind(json_str(row, "aircraftAirline"))
    .bind(json_str(row, "aircraftRegistration"))
    .bind(json_f64(row, "distanceNm"))
    .bind(json_i64(row, "flightTimeS"))
    .bind(json_i64(row, "maxAltitudeFt"))
    .bind(json_i64(row, "landingFpm"))
    .bind(json_i64(row, "maxGroundSpeedKt"))
    .bind(json_i64(row, "maxTrueAirspeedKt"))
    .bind(json_str(row, "departureGate"))
    .bind(json_str(row, "arrivalGate"))
    .bind(json_i64(row, "passengers"))
    .bind(json_i64(row, "cargoKg"))
    .bind(json_i64(row, "fuelUsedKg"))
    .bind(json_i64(row, "pausedSeconds").unwrap_or(0))
    .bind(source)
    .bind(external_id)
    .bind(flight_number)
    .bind(json_str(row, "callsign"))
    .bind(airline_icao)
    .bind(json_str(row, "status").unwrap_or_else(|| "completed".to_string()))
    .bind(json_i64(row, "scoreTotal"))
    .bind(json_i64(row, "scoreMax"))
    .bind(json_str(row, "scoreGrade"))
    .bind(json_str(row, "metarOrigin"))
    .bind(json_str(row, "metarDest"))
    .bind(json_f64(row, "maxSimRate"))
}

/// (v7.4.2) Keys of the `uq_flight_log_va_dedup_completed` index for the
/// LOCAL flights: `airline|flight_number|date(started_at)` of the completed ones.
async fn build_local_va_keys(
    pool: &SqlitePool,
) -> anyhow::Result<std::collections::HashSet<String>> {
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT airline_icao, flight_number, date(started_at) FROM flight_log \
         WHERE airline_icao IS NOT NULL AND flight_number IS NOT NULL AND status = 'completed'",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(a, n, d)| d.map(|d| format!("{a}|{n}|{d}")))
        .collect())
}

/// (v7.4.2) VA index key of a snapshot flight (`None` if the index
/// does not apply to it). The day is computed with SQLite's `date()` — exactly
/// the same expression the index uses, also with `Z`/offset suffixes.
async fn cloud_va_key(
    pool: &SqlitePool,
    row: &serde_json::Value,
) -> anyhow::Result<Option<String>> {
    let status = json_str(row, "status").unwrap_or_else(|| "completed".to_string());
    let (Some(airline), Some(number)) = (json_str(row, "airlineIcao"), json_str(row, "flightNumber"))
    else {
        return Ok(None);
    };
    if status != "completed" {
        return Ok(None);
    }
    let started = json_str(row, "startedAt").unwrap_or_default();
    let day: Option<String> = sqlx::query_scalar("SELECT date(?)")
        .bind(&started)
        .fetch_one(pool)
        .await?;
    Ok(day.map(|d| format!("{airline}|{number}|{d}")))
}

/// Builds a set of stable keys for the LOCAL flights, to
/// dedup against the cloud's during `download_missing`. Each
/// flight contributes up to TWO keys:
///   - `source|external_id` (if it has an external_id — all imports)
///   - `started_at|origin_lat:2|origin_lon:2` (sim-flown without external_id)
async fn build_local_dedup_keys(
    pool: &SqlitePool,
) -> anyhow::Result<std::collections::HashSet<String>> {
    let rows: Vec<(String, Option<String>, String, f64, f64)> = sqlx::query_as(
        "SELECT source, external_id, started_at, origin_lat, origin_lon FROM flight_log",
    )
    .fetch_all(pool)
    .await?;
    let mut set = std::collections::HashSet::new();
    for (source, ext, started, lat, lon) in rows {
        if let Some(eid) = ext {
            set.insert(format!("{}|{}", source, eid));
        }
        set.insert(format!("{}|{:.2}|{:.2}", started, lat, lon));
    }
    Ok(set)
}

// =============================================================================
// Folder sync (v2.0.1) — alternativa simple a OAuth
// =============================================================================

/// Folder sync state — the frontend reads it to show the configured
/// path and the last sync.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSyncConfig {
    /// Absolute path to the folder the user chose. None if they never
    /// configured one. The folder does NOT have to exist yet (it is created
    /// on save) — useful when OneDrive has not downloaded the folder yet.
    pub folder_path: Option<String>,
    /// Timestamp of the last successful save (UTC ISO).
    pub last_sync_at: Option<String>,
    /// True if the path exists on disk NOW (it may have been moved).
    pub folder_exists: bool,
    /// True if the `msfs-addons-data.json` file already exists there — useful
    /// to tell "first save" from "there is already a backup to restore".
    pub data_file_exists: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSyncSaveReport {
    /// Absolute path where the file was written.
    pub output_path: String,
    pub bytes_written: u64,
    pub flights: usize,
    pub tracks: usize,
    pub settings: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSyncLoadReport {
    pub source_path: String,
    pub bytes_read: u64,
    pub restored_flights: usize,
    pub restored_tracks: usize,
    pub restored_settings: usize,
}

/// Reads `<folder>/msfs-addons-data.json` and merges it with the local DB.
/// Merge rules: id-based upsert for flight_log, (flight_id, ts)
/// INSERT-OR-IGNORE for track points, key-based upsert for settings.
/// If the file does not exist, returns a clear error.
pub async fn load_from_folder(
    pool: &SqlitePool,
    folder_path: &str,
) -> anyhow::Result<FolderSyncLoadReport> {
    let mut path = std::path::PathBuf::from(folder_path).join(crate::test_env::sync_download_file_name());
    if !path.is_file() {
        if let Some(legacy) = crate::test_env::sync_download_legacy_name() {
            path = std::path::PathBuf::from(folder_path).join(legacy);
        }
    }
    if !path.is_file() {
        return Err(anyhow!("{}", crate::tr!("cloudSync.folderBackupMissing", path = path.display())));
    }
    let text = tokio::fs::read_to_string(&path)
        .await
        .with_context(|| crate::tr!("cloudSync.folderReadFailed", path = path.display()))?;
    let bytes_read = text.len() as u64;
    let snap: Snapshot = serde_json::from_str(&text)
        .with_context(|| crate::tr!("cloudSync.fileCorruptOrIncompatible"))?;
    // (v7 fix, data loss) `restore_snapshot` does an upsert BY id, and the flight_log
    // id is a LOCAL autoincrement: id=5 on this PC and id=5 in the
    // backup are DIFFERENT flights → restoring by id over a DB with data
    // WOULD OVERWRITE local flights. It is only safe on an empty DB (reinstall). If
    // there are already flights, we do not risk it. (v7.4.2) Instead of refusing, we use the
    // same merge by stable KEYS as "Download" (`merge_remote_snapshot`):
    // it adds only what is missing and never overwrites or deletes local flights.
    let local_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM flight_log")
        .fetch_one(pool)
        .await
        .unwrap_or(0);
    let restored = if local_count > 0 {
        let r = merge_remote_snapshot(pool, &snap).await?;
        RestoreReport {
            flights: r.new_flights,
            tracks: r.new_tracks,
            settings: r.new_settings,
        }
    } else {
        restore_snapshot(pool, &snap).await?
    };
    // We mark the path as active and record last sync (even if
    // it was a load, the merge is bidirectional from the user's point
    // of view: "the app now has the data from Drive").
    crate::settings_kv::set(pool, KEY_FOLDER_SYNC_PATH, folder_path.trim()).await?;
    crate::settings_kv::set(
        pool,
        KEY_FOLDER_SYNC_LAST_AT,
        &chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    )
    .await?;
    Ok(FolderSyncLoadReport {
        source_path: path.to_string_lossy().into_owned(),
        bytes_read,
        restored_flights: restored.flights,
        restored_tracks: restored.tracks,
        restored_settings: restored.settings,
    })
}

// =============================================================================
// Crypto helpers — no new crates
// =============================================================================

fn random_url_safe_string(len: usize) -> String {
    use base64::Engine;
    // We mix UUID v4 (in existing deps) several times until filling
    // `len` bytes — UUID v4 gives 16 pseudo-random bytes per iteration.
    let mut bytes = Vec::with_capacity(len);
    while bytes.len() < len {
        bytes.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    }
    bytes.truncate(len);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&bytes)
}

fn sha256(input: &[u8]) -> [u8; 32] {
    sha256_impl::hash(input)
}

fn base64_urlsafe_no_pad(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

mod sha256_impl {
    // Pure Rust SHA-256, ~80 lines. Enough for the 32-byte hashes
    // of a code_verifier. Avoids pulling in `sha2` just for the PKCE
    // challenge.
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    const H0: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    pub fn hash(input: &[u8]) -> [u8; 32] {
        let mut msg = input.to_vec();
        let bit_len = (input.len() as u64).wrapping_mul(8);
        msg.push(0x80);
        while msg.len() % 64 != 56 {
            msg.push(0);
        }
        msg.extend_from_slice(&bit_len.to_be_bytes());
        let mut h = H0;
        for chunk in msg.chunks(64) {
            let mut w = [0u32; 64];
            for i in 0..16 {
                w[i] = u32::from_be_bytes([
                    chunk[i * 4],
                    chunk[i * 4 + 1],
                    chunk[i * 4 + 2],
                    chunk[i * 4 + 3],
                ]);
            }
            for i in 16..64 {
                let s0 = w[i - 15].rotate_right(7)
                    ^ w[i - 15].rotate_right(18)
                    ^ (w[i - 15] >> 3);
                let s1 = w[i - 2].rotate_right(17)
                    ^ w[i - 2].rotate_right(19)
                    ^ (w[i - 2] >> 10);
                w[i] = w[i - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[i - 7])
                    .wrapping_add(s1);
            }
            let mut a = h[0];
            let mut b = h[1];
            let mut c = h[2];
            let mut d = h[3];
            let mut e = h[4];
            let mut f = h[5];
            let mut g = h[6];
            let mut hh = h[7];
            for i in 0..64 {
                let s1 =
                    e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ (!e & g);
                let t1 = hh
                    .wrapping_add(s1)
                    .wrapping_add(ch)
                    .wrapping_add(K[i])
                    .wrapping_add(w[i]);
                let s0 =
                    a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                let t2 = s0.wrapping_add(maj);
                hh = g;
                g = f;
                f = e;
                e = d.wrapping_add(t1);
                d = c;
                c = b;
                b = a;
                a = t1.wrapping_add(t2);
            }
            h[0] = h[0].wrapping_add(a);
            h[1] = h[1].wrapping_add(b);
            h[2] = h[2].wrapping_add(c);
            h[3] = h[3].wrapping_add(d);
            h[4] = h[4].wrapping_add(e);
            h[5] = h[5].wrapping_add(f);
            h[6] = h[6].wrapping_add(g);
            h[7] = h[7].wrapping_add(hh);
        }
        let mut out = [0u8; 32];
        for i in 0..8 {
            out[i * 4..i * 4 + 4].copy_from_slice(&h[i].to_be_bytes());
        }
        out
    }
}

#[cfg(test)]
mod download_merge_tests {
    use super::*;
    use serde_json::json;

    async fn mem_pool() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    fn flight(id: i64, started: &str, lat: f64, time_s: i64, airline: Option<&str>, number: Option<&str>) -> serde_json::Value {
        json!({
            "id": id, "startedAt": started, "endedAt": started, "originLat": lat, "originLon": -70.0,
            "flightTimeS": time_s, "airlineIcao": airline, "flightNumber": number,
            "callsign": number.map(|n| format!("{}{}", airline.unwrap_or(""), n)),
            "status": "completed", "source": "simconnect"
        })
    }

    fn snapshot(flights: Vec<serde_json::Value>) -> Snapshot {
        serde_json::from_value(json!({
            "version": 1, "exportedAt": "2026-08-27T00:00:00Z",
            "flightLog": flights, "flightLogTrack": [], "settings": []
        }))
        .unwrap()
    }

    /// Reproduces the user's error: same flight no. on the same day (real
    /// flight + short sessions), a repeated flight inside the snapshot and a
    /// clash with a LOCAL flight. Before: "UNIQUE constraint failed: index
    /// 'uq_flight_log_va_dedup_completed'" and nothing was downloaded.
    #[tokio::test]
    async fn same_flight_number_same_day_does_not_abort_download() {
        let pool = mem_pool().await;
        sqlx::query(
            "INSERT INTO flight_log (started_at, origin_lat, origin_lon, airline_icao, flight_number, status, source) \
             VALUES ('2026-06-27T18:13:17Z', 29.9, -95.3, 'DAL', '1069', 'completed', 'simconnect')",
        )
        .execute(&pool)
        .await
        .unwrap();

        let snap = snapshot(vec![
            flight(157, "2026-06-18T22:50:04Z", 18.4, 1604, Some("DAL"), Some("384")),
            flight(158, "2026-06-18T23:58:38Z", 42.3, 22232, Some("DAL"), Some("384")),
            flight(157, "2026-06-18T22:50:04Z", 18.4, 1604, Some("DAL"), Some("384")), // repeated
            flight(169, "2026-06-27T16:08:52Z", 29.9, 120, Some("DAL"), Some("1069")), // clashes with the local one
            flight(200, "2026-07-01T10:00:00Z", 10.0, 3600, None, None),
        ]);
        let report = merge_remote_snapshot(&pool, &snap).await.expect("the download must not abort");
        assert_eq!(report.new_flights, 4);
        assert_eq!(report.skipped_existing, 1);

        // The no. is kept by the LONGEST flight; the short session enters without a no.
        let rows: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT started_at, flight_number, callsign FROM flight_log ORDER BY started_at",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        let by_start = |s: &str| rows.iter().find(|r| r.0 == s).cloned().unwrap();
        assert_eq!(by_start("2026-06-18T23:58:38Z").1.as_deref(), Some("384"));
        assert_eq!(by_start("2026-06-18T22:50:04Z").1, None);
        assert_eq!(by_start("2026-06-18T22:50:04Z").2.as_deref(), Some("DAL384"), "the callsign is kept");
        assert_eq!(by_start("2026-06-27T16:08:52Z").1, None, "the local one keeps its number");

        // Idempotent: downloading again inserts nothing.
        let again = merge_remote_snapshot(&pool, &snap).await.unwrap();
        assert_eq!(again.new_flights, 0);
    }

    /// The auto-sync with an EMPTY DB uses `restore_snapshot` (upsert by id) —
    /// same clash, same fix.
    #[tokio::test]
    async fn restore_on_empty_db_survives_same_flight_number() {
        let pool = mem_pool().await;
        let snap = snapshot(vec![
            flight(174, "2026-06-29T15:49:23Z", 33.6, 2799, Some("DAL"), Some("1905")),
            flight(175, "2026-06-29T17:07:27Z", 33.7, 179, Some("DAL"), Some("1905")),
            flight(176, "2026-06-29T20:24:54Z", 33.8, 1842, Some("DAL"), Some("1905")),
        ]);
        let r = restore_snapshot(&pool, &snap).await.expect("the restore must not abort");
        assert_eq!(r.flights, 3);
        let kept: Vec<(i64,)> = sqlx::query_as("SELECT id FROM flight_log WHERE flight_number = '1905'")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(kept, vec![(174,)], "only the longest one keeps the number");
    }

    /// Replay with a REAL snapshot (does not run by default):
    ///   SIMFLEET_SNAPSHOT=<json> [SIMFLEET_DB_COPY=<copy .db>] cargo test --lib real_snapshot -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn real_snapshot_merges_cleanly() {
        let Ok(path) = std::env::var("SIMFLEET_SNAPSHOT") else { return };
        let snap: Snapshot = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let pool = match std::env::var("SIMFLEET_DB_COPY") {
            Ok(db) => {
                let pool = SqlitePool::connect(&format!("sqlite://{db}")).await.unwrap();
                sqlx::migrate!("./migrations").run(&pool).await.unwrap();
                pool
            }
            Err(_) => mem_pool().await,
        };
        let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM flight_log").fetch_one(&pool).await.unwrap();
        let r = merge_remote_snapshot(&pool, &snap).await.expect("merge of the real snapshot");
        let after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM flight_log").fetch_one(&pool).await.unwrap();
        println!(
            "real snapshot: cloud={} new={} skipped={} tracks={} · flights in DB {} → {}",
            r.cloud_flights, r.new_flights, r.skipped_existing, r.new_tracks, before, after
        );
        let again = merge_remote_snapshot(&pool, &snap).await.unwrap();
        println!("second download: new={}", again.new_flights);
        assert_eq!(again.new_flights, 0);
        // And the auto-sync path with an empty DB (restore by id).
        let empty = mem_pool().await;
        let rr = restore_snapshot(&empty, &snap).await.expect("restore of the real snapshot");
        println!("restore into empty DB: flights={} tracks={}", rr.flights, rr.tracks);
    }
}

#[cfg(test)]
mod ledger_cloud_tests {
    //! (24/10) Two PCs and the cloud, no network: the Tech Log and finances travel,
    //! what is deleted on one PC is deleted on the other with everything that belongs to it and does not come back,
    //! and with no changes nothing is re-uploaded.
    use super::*;
    use crate::ledger_sync::{self, KIND_MAINT};
    use crate::mx::recorder::{FlightRecord, LandingRec};

    async fn pc() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    /// The cloud stores JSON: what comes down is what was serialized.
    fn via_cloud(s: &Snapshot) -> Snapshot {
        serde_json::from_str(&serde_json::to_string(s).unwrap()).unwrap()
    }

    async fn fly(pool: &SqlitePool, started: &str, sink_fpm: f64) -> i64 {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO flight_log (started_at, ended_at, origin_lat, origin_lon, origin_icao, destination_icao,
                                     aircraft_title, aircraft_atc_type, aircraft_registration, status, source, flight_time_s)
             VALUES (?1, ?1, 40.47, -3.56, 'LEMD', 'LEBL', 'iFly 737-MAX8 Test', 'B38M', 'EC-TST', 'completed', 'simconnect', 3600)
             RETURNING id",
        )
        .bind(started)
        .fetch_one(pool)
        .await
        .unwrap();
        let rec = FlightRecord {
            flight_id: id,
            block_h: 1.0,
            air_h: 0.8,
            eng_h: [1.0, 1.0],
            eng_starts: [1, 1],
            eng_ran: [true, true],
            takeoffs: 1,
            landings: vec![LandingRec { sink_fpm, peak_g: 1.3, weight_kg: 60_000.0, gs_kt: 135.0, ..Default::default() }],
            ..Default::default()
        };
        crate::mx::store::commit_flight(pool, rec, Some(-(sink_fpm as i64))).await.unwrap();
        id
    }

    /// Aircraft Tech Log without ids (each PC has its own). To 6 decimals: the
    /// cloud's JSON can move a REAL's last bit.
    async fn techlog(pool: &SqlitePool) -> (Vec<(String, String, i64, f64, f64, String)>, Vec<(String, String)>, String) {
        let comps = sqlx::query_as("SELECT key, position, serial, ROUND(wear, 6), ROUND(basis_at_install, 6), status FROM mx_component ORDER BY key, position")
            .fetch_all(pool)
            .await
            .unwrap();
        let defects = sqlx::query_as("SELECT title, status FROM mx_defect ORDER BY title, status")
            .fetch_all(pool)
            .await
            .unwrap();
        let counters = sqlx::query_scalar("SELECT counters FROM mx_airframe").fetch_one(pool).await.unwrap();
        (comps, defects, counters)
    }

    async fn count(pool: &SqlitePool, sql: &str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
    }

    #[tokio::test]
    async fn two_pcs_share_the_ledger_and_deletions() {
        // PC A: two flights (the first, a hard landing), a charge and a policy.
        let a = pc().await;
        let f1 = fly(&a, "2026-10-20T10:00:00Z", 720.0).await;
        fly(&a, "2026-10-20T14:00:00Z", 150.0).await;
        sqlx::query("INSERT INTO maintenance_log (registration, component, cost, serviced_at) VALUES ('ECTST', 'mx:part_repair:Brakes', 900, '2026-10-20T16:00:00Z')")
            .execute(&a)
            .await
            .unwrap();
        sqlx::query("INSERT INTO maintenance_log (registration, component, cost, serviced_at) VALUES ('ECTST', 'catering', 58, '2026-10-20T17:00:00Z')")
            .execute(&a)
            .await
            .unwrap();
        sqlx::query("INSERT INTO airline_policy (airline_key, maintenance_level, updated_at) VALUES ('IBE', 2, '2026-10-20T00:00:00Z')")
            .execute(&a)
            .await
            .unwrap();
        assert_eq!(count(&a, "SELECT COUNT(*) FROM mx_flight").await, 2);
        crate::airline_economy::recompute(&a).await.unwrap(); // as when closing a flight

        // A uploads to an empty cloud; uploading again with no changes uploads nothing.
        let up = merge_for_upload(&a, Snapshot::default()).await.unwrap();
        assert!(up.changed);
        let cloud1 = via_cloud(&up.snapshot);
        assert_eq!(cloud1.flight_log.len(), 2);
        assert_eq!(cloud1.ledger.airframes.len(), 1);
        assert_eq!(cloud1.ledger.mx_flights.len(), 2);
        assert_eq!(cloud1.ledger.maintenance_log.len(), 2);
        assert!(!merge_for_upload(&a, via_cloud(&cloud1)).await.unwrap().changed, "unchanged A does not re-upload");

        // PC B (new): receives flights, Tech Log, charges and policy.
        let b = pc().await;
        restore_snapshot(&b, &cloud1).await.unwrap();
        assert_eq!(count(&b, "SELECT COUNT(*) FROM flight_log").await, 2);
        assert_eq!(count(&b, "SELECT COUNT(*) FROM mx_flight").await, 2);
        assert_eq!(techlog(&b).await, techlog(&a).await, "same Tech Log on both PCs");
        assert_eq!(count(&b, "SELECT COUNT(*) FROM maintenance_log").await, 2);
        assert_eq!(count(&b, "SELECT maintenance_level FROM airline_policy WHERE airline_key = 'IBE'").await, 2);
        assert!(!merge_for_upload(&b, via_cloud(&cloud1)).await.unwrap().changed, "unchanged B does not re-upload");

        // A deletes flight 1 (and a double charge): the cloud loses them.
        let before_f1 = techlog(&a).await;
        crate::flight_log::delete_entry(&a, f1).await.unwrap();
        assert_ne!(techlog(&a).await, before_f1, "the Tech Log of flight 1 was reverted on A");
        sqlx::query("DELETE FROM maintenance_log WHERE component = 'catering'").execute(&a).await.unwrap();
        ledger_sync::record(&a, KIND_MAINT, &ledger_sync::maint_key("ECTST", "catering", "2026-10-20T17:00:00Z"))
            .await
            .unwrap();
        let up2 = merge_for_upload(&a, via_cloud(&cloud1)).await.unwrap();
        assert!(up2.changed);
        assert_eq!(up2.removed_flights, 1);
        let cloud2 = via_cloud(&up2.snapshot);
        assert_eq!(cloud2.flight_log.len(), 1);
        assert_eq!(cloud2.ledger.mx_flights.len(), 1);
        assert_eq!(cloud2.ledger.maintenance_log.len(), 1);

        // B downloads: flight 1 is deleted there too, with its Tech Log and its charge.
        let rep = merge_remote_snapshot(&b, &cloud2).await.unwrap();
        assert_eq!(rep.deleted_flights, 1);
        assert_eq!(rep.new_flights, 0);
        assert_eq!(count(&b, "SELECT COUNT(*) FROM flight_log").await, 1);
        assert_eq!(count(&b, "SELECT COUNT(*) FROM mx_flight").await, 1);
        assert_eq!(count(&b, "SELECT COUNT(*) FROM maintenance_log").await, 1);
        assert_eq!(techlog(&b).await, techlog(&a).await, "B ended up the same as A");

        // And it does not come back: not on downloading again, not on uploading from B, not from the old cloud.
        let again = merge_remote_snapshot(&b, &cloud2).await.unwrap();
        assert_eq!((again.new_flights, again.deleted_flights), (0, 0));
        assert!(!merge_for_upload(&b, via_cloud(&cloud2)).await.unwrap().changed, "unchanged B does not re-upload");
        let stale = merge_for_upload(&b, via_cloud(&cloud1)).await.unwrap();
        assert_eq!(stale.snapshot.flight_log.len(), 1, "an old cloud (another version) does not resurrect it");
        let old = merge_remote_snapshot(&b, &cloud1).await.unwrap();
        assert_eq!(old.new_flights, 0, "nor does downloading an old cloud");
    }

    /// With a real COPY (does not run by default):
    ///   LEDGER_DB=<copy .db> cargo test --lib ledger_real_copy -- --ignored --nocapture
    /// Uploads everything from the copy, restores it on an empty PC and compares.
    #[tokio::test]
    #[ignore]
    async fn ledger_real_copy() {
        let Ok(path) = std::env::var("LEDGER_DB") else { return };
        let a = SqlitePool::connect(&format!("sqlite:{path}")).await.unwrap();
        sqlx::migrate!("./migrations").run(&a).await.unwrap();
        crate::airline_economy::recompute(&a).await.unwrap(); // P&L with this version
        let up = merge_for_upload(&a, Snapshot::default()).await.unwrap();
        let l = &up.snapshot.ledger;
        println!(
            "ledger: {} aircraft · {} flight records · {} charges · {} seen · {} GSX lines · {} policies · {} ferries · {} bookings · {} days · {} settings",
            l.airframes.len(), l.mx_flights.len(), l.maintenance_log.len(), l.techlog_seen.len(), l.gsx_lines.len(),
            l.policies.len(), l.ferries.len(), l.reservations.len(), l.auto_daily.len(), l.settings.len()
        );
        println!(
            "JSON: ledger {:.0} KB · whole snapshot {:.1} MB · deleted {}",
            serde_json::to_string(&up.snapshot.ledger).unwrap().len() as f64 / 1024.0,
            serde_json::to_string(&up.snapshot).unwrap().len() as f64 / 1_048_576.0,
            up.snapshot.deleted.len()
        );
        assert!(!merge_for_upload(&a, via_cloud(&up.snapshot)).await.unwrap().changed, "no changes, no re-upload");

        let cloud = via_cloud(&up.snapshot);
        let b = pc().await;
        restore_snapshot(&b, &cloud).await.unwrap();
        for (what, sql) in [
            ("flights", "SELECT COUNT(*) FROM flight_log"),
            ("aircraft", "SELECT COUNT(*) FROM mx_airframe"),
            ("parts", "SELECT COUNT(*) FROM mx_component"),
            ("defects", "SELECT COUNT(*) FROM mx_defect"),
            ("flight records", "SELECT COUNT(*) FROM mx_flight"),
            ("charges", "SELECT COUNT(*) FROM maintenance_log"),
            ("charged GSX lines", "SELECT COUNT(*) FROM gsx_charge WHERE flight_id IS NOT NULL"),
            ("P&L", "SELECT COUNT(*) FROM flight_pnl"),
        ] {
            let (x, y) = (count(&a, sql).await, count(&b, sql).await);
            println!("{what:>22}: original {x:>6} · new PC {y:>6}");
        }
        // P&L differences per flight (stable key: each PC has its own ids).
        let pnl = |pool: SqlitePool| async move {
            let rows = sqlx::query(
                "SELECT p.*, f.started_at || '|' || printf('%.2f', f.origin_lat) || '|' || printf('%.2f', f.origin_lon) AS fkey
                   FROM flight_pnl p JOIN flight_log f ON f.id = p.flight_id",
            )
            .fetch_all(&pool)
            .await
            .unwrap();
            rows.iter().map(row_to_json).collect::<Vec<_>>()
        };
        let (pa, pb) = (pnl(a.clone()).await, pnl(b.clone()).await);
        let mut diffs = 0;
        for x in &pa {
            let k = x.get("fkey").cloned();
            let Some(y) = pb.iter().find(|y| y.get("fkey").cloned() == k) else {
                println!("P&L only in the original: {k:?}");
                diffs += 1;
                continue;
            };
            for (f, v) in x.as_object().unwrap() {
                if y.get(f) != Some(v) && !matches!(f.as_str(), "flightId" | "createdAt" | "computedAt") {
                    println!("{k:?} · {f}: original {v} · new PC {}", y.get(f).unwrap_or(&serde_json::Value::Null));
                    diffs += 1;
                }
            }
        }
        println!("P&L differences: {diffs}");
        let money = "SELECT CAST(ROUND(SUM(net)) AS INTEGER) FROM flight_pnl";
        println!("{:>22}: original {:>6} · new PC {:>6}", "net of flights (USD)", count(&a, money).await, count(&b, money).await);
        assert!(!merge_for_upload(&b, via_cloud(&cloud)).await.unwrap().changed, "the new PC does not re-upload");
    }

    /// Deleted and then reimported on purpose: it comes back on all PCs.
    #[tokio::test]
    async fn a_reimported_flight_comes_back_everywhere() {
        let flights = "SELECT COUNT(*) FROM flight_log";
        let a = pc().await;
        let f1 = fly(&a, "2026-10-20T10:00:00Z", 150.0).await;
        let cloud1 = via_cloud(&merge_for_upload(&a, Snapshot::default()).await.unwrap().snapshot);
        let b = pc().await;
        restore_snapshot(&b, &cloud1).await.unwrap();
        crate::flight_log::delete_entry(&a, f1).await.unwrap();
        let cloud2 = via_cloud(&merge_for_upload(&a, cloud1).await.unwrap().snapshot);
        merge_remote_snapshot(&b, &cloud2).await.unwrap();
        assert_eq!(count(&b, flights).await, 0);

        fly(&a, "2026-10-20T10:00:00Z", 150.0).await;
        let cloud3 = via_cloud(&merge_for_upload(&a, cloud2).await.unwrap().snapshot);
        assert_eq!(cloud3.flight_log.len(), 1);
        assert!(cloud3.deleted.iter().all(|t| !t.active()));
        let rep = merge_remote_snapshot(&b, &cloud3).await.unwrap();
        assert_eq!(rep.new_flights, 1);
        assert_eq!(count(&b, flights).await, 1);
    }
}
