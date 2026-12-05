//! (04/12) Crew: the pilot's friends for Crew VS and the live presence.
//!
//! Two pilots become friends when one adds the other's friend code and the
//! other accepts. Only friends see each other's duels, avatar and live
//! position: the licence server enforces it (`supabase/migrations/
//! 20261204030000_crew_friends.sql`). The answers carry the pilot's crew
//! identity, kept in the `crew_identity` setting for the pilot profile.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::SqlitePool;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrewFriend {
    pub identity: String,
    pub name: Option<String>,
    /// "accepted" | "incoming" (asks us) | "outgoing" (we asked).
    pub status: String,
    pub since: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrewState {
    pub identity: String,
    pub code: String,
    #[serde(default)]
    pub friends: Vec<CrewFriend>,
}

/// Server error codes the interface translates (`crew.err.<code>`).
fn error_code(e: &anyhow::Error) -> String {
    let text = format!("{e:#}");
    for code in ["not_found", "self", "license_required", "no_session"] {
        if text.contains(code) {
            return code.to_string();
        }
    }
    "other".to_string()
}

async fn remember(pool: &SqlitePool, st: &CrewState) {
    if st.identity.is_empty() {
        return;
    }
    if crate::settings_kv::get(pool, "crew_identity").await.as_deref() != Some(st.identity.as_str()) {
        let _ = crate::settings_kv::set(pool, "crew_identity", &st.identity).await;
    }
}

async fn call(pool: &SqlitePool, data: &Path, function: &str, body: Value) -> Result<CrewState, String> {
    let value = crate::pilot_name::rpc(data, function, body).await.map_err(|e| {
        tracing::warn!(target: "crew", "{function}: {e:#}");
        error_code(&e)
    })?;
    let st: CrewState = serde_json::from_value(value).map_err(|e| {
        tracing::warn!(target: "crew", "{function}: unexpected answer: {e}");
        "other".to_string()
    })?;
    remember(pool, &st).await;
    Ok(st)
}

pub async fn get(pool: &SqlitePool, data: &Path) -> Result<CrewState, String> {
    call(pool, data, "crew_get", json!({})).await
}

/// Adds a friend by code; returns the crew afterwards.
pub async fn add(pool: &SqlitePool, data: &Path, code: &str) -> Result<CrewState, String> {
    crate::pilot_name::rpc(data, "crew_add", json!({ "p_code": code })).await.map_err(|e| {
        tracing::info!(target: "crew", "crew_add: {e:#}");
        error_code(&e)
    })?;
    get(pool, data).await
}

pub async fn respond(pool: &SqlitePool, data: &Path, identity: &str, accept: bool) -> Result<CrewState, String> {
    call(pool, data, "crew_respond", json!({ "p_identity": identity, "p_accept": accept })).await
}

pub async fn remove(pool: &SqlitePool, data: &Path, identity: &str) -> Result<CrewState, String> {
    call(pool, data, "crew_remove", json!({ "p_identity": identity })).await
}

/// What each accepted friend is doing: online, flying now (position, route,
/// track) and his latest finished flight. The server returns friends only.
pub async fn activity(data: &Path) -> Result<Value, String> {
    let value = crate::pilot_name::rpc(data, "crew_activity", json!({})).await.map_err(|e| {
        tracing::info!(target: "crew", "crew_activity: {e:#}");
        error_code(&e)
    })?;
    if value.is_array() {
        Ok(value)
    } else {
        tracing::warn!(target: "crew", "crew_activity: unexpected answer");
        Err("other".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_errors_become_codes() {
        assert_eq!(error_code(&anyhow::anyhow!("400 Bad Request: not_found")), "not_found");
        assert_eq!(error_code(&anyhow::anyhow!("no_session")), "no_session");
        assert_eq!(error_code(&anyhow::anyhow!("boom")), "other");
    }

    #[test]
    fn crew_answer_parses() {
        let st: CrewState = serde_json::from_value(json!({
            "identity": "daniel", "code": "ABCD2345",
            "friends": [{ "identity": "hector", "name": "Hector", "status": "accepted", "since": "2026-12-04T19:05:38Z" }]
        }))
        .unwrap();
        assert_eq!(st.friends[0].status, "accepted");
    }
}
