//! (v6.2.3) Aircraft photo resolution by registration via planespotters.
//!
//! BEFORE this was done with `fetch()` FROM THE WEBVIEW. planespotters changed its
//! policy and now **rejects generic User-Agents** (it requires a descriptive one with
//! a contact URL/email). The webview sends its browser UA → the API
//! responded `{"error": "...User-Agent..."}` without the `photos` key, so NO
//! aircraft photo showed up anywhere in the app. Worse: `fetch()` in the webview does NOT
//! allow setting the `User-Agent` header (it is a forbidden header per the spec).
//!
//! Solution: request the JSON from Rust (reqwest), where we CAN send our own
//! UA with contact info. We return only the thumbnail URL; the frontend's `<img>`
//! loads it normally (images themselves do not validate the UA).

use std::sync::OnceLock;

/// Lazy reqwest client with a descriptive User-Agent (includes a contact URL,
/// which is exactly what planespotters requires).
fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(concat!(
                "SimFleet/",
                env!("CARGO_PKG_VERSION"),
                " (+https://github.com/Daniiel18/msfs-addons-browser)"
            ))
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

/// Returns the URL of planespotters' large thumbnail for a registration,
/// or `None` if there is no photo (or the registration is not valid / the API fails).
#[tauri::command]
pub async fn aircraft_photo(registration: String) -> Option<String> {
    let reg = registration.trim().to_uppercase();
    // Same validation as the frontend: 3..=10 alphanumeric + hyphen.
    if reg.len() < 3
        || reg.len() > 10
        || !reg.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return None;
    }
    let url = format!(
        "https://api.planespotters.net/pub/photos/reg/{}",
        urlencoding::encode(&reg)
    );
    let resp = client()
        .get(&url)
        .header("accept", "application/json")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: serde_json::Value = resp.json().await.ok()?;
    let first = body.get("photos")?.as_array()?.first()?;
    let src = first
        .pointer("/thumbnail_large/src")
        .or_else(|| first.pointer("/thumbnail/src"))
        .and_then(|v| v.as_str())?;
    Some(src.to_string())
}
