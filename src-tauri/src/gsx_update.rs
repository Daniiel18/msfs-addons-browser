//! (v6.2.4) **GSX / couatl** (FSDreamTeam) update check.
//!
//! FSDT has no API: they publish each release's notes in
//! `couatl_liveupdate_notes.html`, with the NEWEST version on top in the format
//! `Version X.Y.Z – date`. We parse the first match = latest version and
//! compare it with the version the user has installed (persisted in
//! `settings` under `gsx_installed_version`). The frontend queries this every hour
//! and shows it in Notifications + Dashboard. On updating (click on the
//! notification → opens the "FSDT Installer"), the frontend calls
//! `gsx_set_installed_version` with the latest, so it does not warn again
//! until the next one.

use serde::Serialize;
use sqlx::SqlitePool;

use crate::AppState;

const GSX_NOTES_URL: &str = "https://www.fsdreamteam.com/couatl_liveupdate_notes.html";
const GSX_INSTALLED_KEY: &str = "gsx_installed_version";
/// Default seed DELIBERATELY below the latest published so
/// the first run shows the notification (it also serves as a test). As
/// soon as the user updates, it is replaced by the real version.
const GSX_DEFAULT_INSTALLED: &str = "4.0.4";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsxUpdateInfo {
    pub installed_version: String,
    pub latest_version: Option<String>,
    pub latest_date: Option<String>,
    pub has_update: bool,
    pub notes_url: String,
}

/// First (= newest) "Version X.Y.Z – date" on the page.
fn parse_latest(html: &str) -> Option<(String, Option<String>)> {
    let re = regex::Regex::new(
        r"(?i)Version\s+(\d+\.\d+\.\d+)\s*[\x{2013}\x{2014}\-]?\s*([^<\r\n]{0,40})",
    )
    .ok()?;
    let c = re.captures(html)?;
    let ver = c.get(1)?.as_str().to_string();
    let date = c
        .get(2)
        .map(|m| m.as_str().trim().to_string())
        .filter(|s| !s.is_empty());
    Some((ver, date))
}

/// `a > b` by semver; if either fails to parse, numeric comparison by parts.
fn version_gt(a: &str, b: &str) -> bool {
    match (semver::Version::parse(a), semver::Version::parse(b)) {
        (Ok(va), Ok(vb)) => va > vb,
        _ => {
            let nums = |s: &str| -> Vec<u64> {
                s.split('.').filter_map(|p| {
                    let d: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
                    d.parse::<u64>().ok()
                }).collect()
            };
            let na = nums(a);
            let nb = nums(b);
            if !na.is_empty() && na.len() == nb.len() {
                let n = na.len();
                if let Some((x, y)) = (0..n).map(|k| (na[k], nb[k])).find(|(x, y)| x != y) {
                    return x > y;
                }
                return false;
            }
            a > b
        }
    }
}

async fn read_installed(pool: &SqlitePool) -> String {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT value FROM settings WHERE key = ?1")
            .bind(GSX_INSTALLED_KEY)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    row.map(|r| r.0)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| GSX_DEFAULT_INSTALLED.to_string())
}

#[tauri::command]
pub async fn gsx_check_update(
    state: tauri::State<'_, AppState>,
) -> Result<GsxUpdateInfo, String> {
    let installed = read_installed(&state.db).await;
    let client = reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (SimFleet GSX update check)")
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let html = client
        .get(GSX_NOTES_URL)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    let (latest, date) = match parse_latest(&html) {
        Some((v, d)) => (Some(v), d),
        None => (None, None),
    };
    let has_update = latest
        .as_deref()
        .map(|l| version_gt(l, &installed))
        .unwrap_or(false);
    Ok(GsxUpdateInfo {
        installed_version: installed,
        latest_version: latest,
        latest_date: date,
        has_update,
        notes_url: GSX_NOTES_URL.to_string(),
    })
}

/// Marks a version as installed (called by the frontend when the user
/// updates GSX from the notification). This way it does not warn again for that version.
#[tauri::command]
pub async fn gsx_set_installed_version(
    version: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    sqlx::query(
        r#"
        INSERT INTO settings (key, value, updated_at)
        VALUES (?1, ?2, datetime('now'))
        ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at
        "#,
    )
    .bind(GSX_INSTALLED_KEY)
    .bind(version.trim())
    .execute(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}
