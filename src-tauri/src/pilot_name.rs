//! (04/12) Pilot name: what SimFleet calls the pilot ("Captain <name>").
//!
//! · Chosen the first time SimFleet starts signed in; left empty it is the
//!   Google account's name, and without one the e-mail's user part.
//! · Kept in the `pilot_name` setting (travels between PCs with the ledger)
//!   and on the licence server (`licensing.profiles.pilot_name`, through the
//!   `pilot_name_get` / `pilot_name_set` RPCs), so a new PC or a reinstall
//!   finds it again and the admin website shows it.
//! · When the server cannot be reached the name is saved here anyway and
//!   sent again later (`PENDING`).

use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

pub const KEY: &str = "pilot_name";
/// The name still has to reach the server.
const PENDING: &str = "pilot_name_pending";
/// (05/12) Account (user id) the local name belongs to. A name kept from
/// another account (data shared before per-account profiles) is replaced
/// by the signed-in account's own name from the server.
const OWNER: &str = "pilot_name_owner";

fn current_account() -> Option<String> {
    crate::licensing::stored_account().map(|a| a.0)
}

async fn mark_owner(pool: &SqlitePool) {
    if let Some(me) = current_account() {
        let _ = crate::settings_kv::set(pool, OWNER, &me).await;
    }
}
/// Longest name accepted (the server checks the same).
pub const MAX_CHARS: usize = 40;

/// The pilot's own name, if one was chosen.
pub async fn local(pool: &SqlitePool) -> Option<String> {
    crate::settings_kv::get(pool, KEY).await.map(|s| clean(&s)).filter(|s| !s.is_empty())
}

/// (05/12) The cached name, only when it belongs to the signed-in account.
pub async fn local_for_account(pool: &SqlitePool) -> Option<String> {
    let name = local(pool).await?;
    let me = current_account();
    let owner = crate::settings_kv::get(pool, OWNER).await;
    (me.is_none() || owner.is_some() && owner == me).then_some(name)
}

/// Collapses spaces and trims; cut to `MAX_CHARS` characters.
pub fn clean(name: &str) -> String {
    let joined = name.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(MAX_CHARS).collect::<String>().trim().to_string()
}

/// The name used when the pilot leaves the field empty: the Google name, or
/// the e-mail's user part, or nothing.
pub fn fallback(google_name: Option<&str>, email: Option<&str>) -> String {
    if let Some(g) = google_name.map(clean).filter(|s| !s.is_empty()) {
        return g;
    }
    email
        .and_then(|e| e.split('@').next())
        .map(clean)
        .filter(|s| !s.is_empty())
        .unwrap_or_default()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PilotNameState {
    /// The chosen name (None: still to ask).
    pub name: Option<String>,
    /// What to suggest when asking (the Google name, else the e-mail's user part).
    pub suggestion: String,
    /// Ask now: signed in and no name anywhere.
    pub needs_name: bool,
}

async fn email(pool: &SqlitePool) -> Option<String> {
    for key in ["license_email", "google_user_email"] {
        if let Some(e) = crate::settings_kv::get(pool, key).await.filter(|s| !s.trim().is_empty()) {
            return Some(e);
        }
    }
    None
}

pub(crate) async fn rpc(data: &Path, function: &str, body: Value) -> anyhow::Result<Value> {
    let Some(token) = crate::licensing::session_access_token(data).await else {
        anyhow::bail!("no_session");
    };
    let (url, key) = crate::licensing::supabase_project();
    let resp = reqwest::Client::new()
        .post(format!("{url}/rest/v1/rpc/{function}"))
        .header("apikey", key)
        .bearer_auth(token)
        .timeout(Duration::from_secs(15))
        .json(&body)
        .send()
        .await?;
    let status = resp.status();
    let value: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        anyhow::bail!("{status}: {}", value.get("message").and_then(Value::as_str).unwrap_or("?"));
    }
    Ok(value)
}

/// Where the name stands. (05/12) The server decides: signed in, the
/// account's name is always read from it, so switching accounts can never
/// show another pilot's name. The local copy is only a cache for offline
/// starts, and only for the account that wrote it.
pub async fn state(pool: &SqlitePool, data: &Path) -> PilotNameState {
    let email = email(pool).await;
    let mine = local(pool).await;
    let me = current_account();
    let owner = crate::settings_kv::get(pool, OWNER).await;
    let mine_is_ours = mine.is_some() && (me.is_none() || owner.is_some() && owner == me);
    // A name chosen offline that never reached the server goes first.
    if mine_is_ours && crate::settings_kv::get(pool, PENDING).await.is_some() {
        if let Some(name) = mine.clone() {
            push(pool, data, &name).await;
        }
    }
    let remote = rpc(data, "pilot_name_get", json!({})).await;
    let (remote_name, google) = match &remote {
        Ok(v) => (
            v.get("pilotName").and_then(Value::as_str).map(clean).filter(|s| !s.is_empty()),
            v.get("googleName").and_then(Value::as_str).map(str::to_string),
        ),
        Err(e) => {
            tracing::debug!(target: "pilot", "pilot name not read from the server: {e:#}");
            (None, None)
        }
    };
    if let Some(name) = remote_name {
        if mine.as_deref() != Some(name.as_str()) {
            let _ = crate::settings_kv::set(pool, KEY, &name).await;
        }
        mark_owner(pool).await;
        return PilotNameState { name: Some(name), suggestion: String::new(), needs_name: false };
    }
    if remote.is_ok() {
        // The server knows the account but has no name: this profile's own
        // name (chosen before it reached the server) is sent; else ask.
        if let Some(name) = mine.filter(|_| mine_is_ours) {
            push(pool, data, &name).await;
            return PilotNameState { name: Some(name), suggestion: String::new(), needs_name: false };
        }
        let _ = sqlx::query("DELETE FROM settings WHERE key = ?").bind(KEY).execute(pool).await;
        return PilotNameState {
            name: None,
            suggestion: fallback(google.as_deref(), email.as_deref()),
            needs_name: true,
        };
    }
    // Offline: the cached name, only if it is this account's.
    PilotNameState {
        name: mine.filter(|_| mine_is_ours),
        suggestion: fallback(None, email.as_deref()),
        needs_name: false,
    }
}

/// Saves the name here and on the server. An empty name takes the fallback.
pub async fn set(pool: &SqlitePool, data: &Path, name: &str) -> anyhow::Result<String> {
    let mut chosen = clean(name);
    if chosen.is_empty() {
        let google = rpc(data, "pilot_name_get", json!({}))
            .await
            .ok()
            .and_then(|v| v.get("googleName").and_then(Value::as_str).map(str::to_string));
        chosen = fallback(google.as_deref(), email(pool).await.as_deref());
    }
    if chosen.is_empty() {
        anyhow::bail!("empty_name");
    }
    crate::settings_kv::set(pool, KEY, &chosen).await?;
    crate::settings_kv::set(pool, PENDING, "1").await?;
    mark_owner(pool).await;
    push(pool, data, &chosen).await;
    Ok(chosen)
}

/// Sends the name to the server; clears the pending mark when it arrived.
async fn push(pool: &SqlitePool, data: &Path, name: &str) {
    match rpc(data, "pilot_name_set", json!({ "p_name": name })).await {
        Ok(_) => {
            let _ = sqlx::query("DELETE FROM settings WHERE key = ?").bind(PENDING).execute(pool).await;
            tracing::info!(target: "pilot", "pilot name saved on the server");
        }
        Err(e) => tracing::warn!(target: "pilot", "pilot name not sent yet: {e:#}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_collapses_and_cuts() {
        assert_eq!(clean("  José   Daniel  "), "José Daniel");
        assert_eq!(clean(&"a".repeat(60)).chars().count(), MAX_CHARS);
        assert_eq!(clean("   "), "");
    }

    #[test]
    fn fallback_prefers_google_then_email() {
        assert_eq!(fallback(Some("Ana López"), Some("x@y.com")), "Ana López");
        assert_eq!(fallback(Some("  "), Some("pilot.one@gmail.com")), "pilot.one");
        assert_eq!(fallback(None, None), "");
    }
}
