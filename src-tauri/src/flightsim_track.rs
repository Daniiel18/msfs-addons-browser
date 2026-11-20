//! (v6.2.60) Tracking of updates for addons downloaded from flightsim.to.
//!
//! Forward-only and RELIABLE: when installing through the EMBEDDED browser we record the
//! flightsim.to `file_id` that each Community folder came from + its
//! `updatedAt` at that moment (baseline). The check compares the catalog's
//! CURRENT `updatedAt` against the baseline — if it advanced, there really is a
//! new version. No guessing by name (that gave false positives as with GSX).
//!
//! flightsim.to API used (public, only requires a browser User-Agent):
//!   `GET /backend/files/detail?id=<id>` → flat object with `title`, `version`,
//!   `updatedAt` (ISO-8601) and `link` (`https://flightsim.to/addon/<id>/<slug>`).

use serde::Deserialize;
use std::collections::HashMap;

use sqlx::SqlitePool;

/// Browser User-Agent — the API answers 403 to reqwest's default UAs.
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/120.0 Safari/537.36";
const DETAIL: &str = "https://flightsim.to/backend/files/detail";

#[derive(Debug, Clone, Deserialize)]
struct RawDetail {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default, rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(default)]
    link: Option<String>,
    /// (v6.2.74) Sim compatibility reported by flightsim.to.
    #[serde(default)]
    msfs2020: Option<bool>,
    #[serde(default)]
    msfs2024: Option<bool>,
    /// (v6.2.75) Addon image gallery.
    #[serde(default)]
    images: Vec<RawImage>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawImage {
    #[serde(default)]
    url: Option<String>,
    #[serde(default, rename = "isMain")]
    is_main: Option<bool>,
}

#[derive(Debug, Clone)]
struct FileMeta {
    title: Option<String>,
    version: Option<String>,
    updated_at: Option<String>,
    link: Option<String>,
    msfs2020: Option<bool>,
    msfs2024: Option<bool>,
    /// (v6.2.75) URL of the main image (with `?width` for a reasonable size).
    thumbnail: Option<String>,
}

/// (v6.2.74) Compatibility metadata of a flightsim.to file, to
/// decide which Community (2020/2024) to install what was downloaded into.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlightsimMeta {
    pub file_id: String,
    pub title: Option<String>,
    /// true/false if flightsim.to declares it; None if it does not report the flag.
    pub msfs2020: Option<bool>,
    pub msfs2024: Option<bool>,
    pub link: String,
}

/// Available update for a tracked addon (one per Community folder).
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlightsimUpdate {
    pub folder_name: String,
    pub file_id: String,
    pub title: Option<String>,
    pub has_update: bool,
    /// Installed version (baseline).
    pub current_version: Option<String>,
    /// Current version published on flightsim.to.
    pub latest_version: Option<String>,
    /// URL of the addon page (to open in the embedded browser and re-download).
    pub link: String,
    /// (v6.2.75) Addon image on flightsim.to (for the card/modal in Addons).
    pub thumbnail: Option<String>,
}

/// Extracts the numeric `file_id` from a flightsim.to URL
/// (`…/file/<id>/<slug>` or `…/addon/<id>/<slug>`). None if it is not a
/// flightsim.to file page.
pub fn file_id_from_url(url: &str) -> Option<String> {
    let parsed = tauri::Url::parse(url).ok()?;
    if !parsed.host_str().unwrap_or("").contains("flightsim.to") {
        return None;
    }
    let mut segs = parsed.path_segments()?;
    while let Some(s) = segs.next() {
        if s == "file" || s == "addon" {
            if let Some(id) = segs.next() {
                if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
                    return Some(id.to_string());
                }
            }
        }
    }
    None
}

/// `GET /backend/files/detail?id=<id>` → current metadata (version + updatedAt).
async fn fetch_detail(http: &reqwest::Client, file_id: &str) -> Option<FileMeta> {
    let resp = http
        .get(DETAIL)
        .query(&[("id", file_id)])
        .header("User-Agent", UA)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let raw: RawDetail = resp.json().await.ok()?;
    let clean = |o: Option<String>| o.filter(|s| !s.trim().is_empty());
    // Main image (isMain) or the first one; we add `?width=800` so as not to
    // download the PNG at full resolution (it can be several MB).
    let thumbnail = raw
        .images
        .iter()
        .find(|i| i.is_main == Some(true))
        .or_else(|| raw.images.first())
        .and_then(|i| i.url.clone())
        .filter(|u| !u.trim().is_empty())
        .map(|u| if u.contains('?') { u } else { format!("{u}?width=800") });
    Some(FileMeta {
        title: clean(raw.title),
        version: clean(raw.version),
        updated_at: clean(raw.updated_at),
        link: clean(raw.link),
        msfs2020: raw.msfs2020,
        msfs2024: raw.msfs2024,
        thumbnail,
    })
}

/// (v6.2.74) Compatibility metadata of a `file_id` (for the 2020/
/// 2024 routing when installing what was downloaded from the embedded browser).
pub async fn fetch_meta(http: &reqwest::Client, file_id: &str) -> Option<FlightsimMeta> {
    let m = fetch_detail(http, file_id).await?;
    Some(FlightsimMeta {
        file_id: file_id.to_string(),
        title: m.title,
        msfs2020: m.msfs2020,
        msfs2024: m.msfs2024,
        link: m
            .link
            .unwrap_or_else(|| format!("https://flightsim.to/addon/{file_id}")),
    })
}

/// Records the baseline of an addon freshly installed from the embedded browser: for
/// each Community folder created, stores the current `file_id` + version + `updatedAt`.
/// Best-effort: if we cannot read the `detail`, we do not record (we do not
/// want rows without a baseline that later give false positives).
pub async fn record_tracked(
    db: &SqlitePool,
    http: &reqwest::Client,
    file_id: &str,
    folders: &[String],
) {
    if folders.is_empty() {
        return;
    }
    let Some(meta) = fetch_detail(http, file_id).await else {
        tracing::warn!(
            target: "flightsim",
            "detail unavailable for file_id={} — not registering tracking",
            file_id
        );
        return;
    };
    for folder in folders {
        let res = sqlx::query(
            r#"
            INSERT INTO flightsim_tracked_files
                (folder_name, file_id, title, known_version, known_updated, link, thumbnail, tracked_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, datetime('now'))
            ON CONFLICT(folder_name) DO UPDATE SET
                file_id       = excluded.file_id,
                title         = excluded.title,
                known_version = excluded.known_version,
                known_updated = excluded.known_updated,
                link          = excluded.link,
                thumbnail     = excluded.thumbnail,
                tracked_at    = excluded.tracked_at
            "#,
        )
        .bind(folder)
        .bind(file_id)
        .bind(&meta.title)
        .bind(&meta.version)
        .bind(&meta.updated_at)
        .bind(&meta.link)
        .bind(&meta.thumbnail)
        .execute(db)
        .await;
        match res {
            Ok(_) => tracing::info!(
                target: "flightsim",
                "tracking registrado: {} → file_id={} v={:?}",
                folder, file_id, meta.version
            ),
            Err(e) => tracing::warn!(
                target: "flightsim",
                "no pude registrar tracking de {}: {}",
                folder, e
            ),
        }
    }
}

/// Checks updates for all tracked addons. For each `file_id` it queries the
/// current `detail` ONCE and flags an update if its `updatedAt` advanced relative
/// to the baseline. Returns one entry per tracked folder (the front end filters by
/// `has_update` and by folders actually installed).
pub async fn check_updates(db: &SqlitePool, http: &reqwest::Client) -> Vec<FlightsimUpdate> {
    // (26/10) With a flightsim.to session, the account drives it ("My Downloads"):
    // what it flags with a new version (and was not ignored) is an update.
    let account: Option<HashMap<String, crate::fsto_account::AccountItem>> =
        match crate::fsto_account::logged_in(db).await {
            Some(state) => Some(
                crate::fsto_account::active_items(db, &state)
                    .await
                    .into_iter()
                    .map(|i| (i.file_id.to_string(), i))
                    .collect(),
            ),
            None => None,
        };
    let rows: Vec<(
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    )> = sqlx::query_as(
        "SELECT folder_name, file_id, title, known_version, known_updated, link, thumbnail \
             FROM flightsim_tracked_files",
    )
    .fetch_all(db)
    .await
    .unwrap_or_default();

    // Cache by file_id: several folders may come from the same file.
    let mut cache: std::collections::HashMap<String, Option<FileMeta>> =
        std::collections::HashMap::new();
    let mut out = Vec::with_capacity(rows.len());
    for (folder, file_id, title, known_version, known_updated, link, stored_thumb) in rows {
        let meta = match cache.get(&file_id) {
            Some(m) => m.clone(),
            None => {
                let m = fetch_detail(http, &file_id).await;
                cache.insert(file_id.clone(), m.clone());
                m
            }
        };
        let latest_version = meta.as_ref().and_then(|m| m.version.clone());
        let latest_updated = meta.as_ref().and_then(|m| m.updated_at.clone());
        let latest_link = meta.as_ref().and_then(|m| m.link.clone());
        // Genuine update: the catalog advanced its `updatedAt` relative to the baseline.
        let has_update = match &account {
            Some(acct) => match acct.get(&file_id) {
                Some(item) => match (&known_version, &item.latest_version) {
                    (Some(kv), Some(lv)) if kv == lv => false,
                    (Some(_), Some(_)) => true,
                    _ => match (parse_iso(known_updated.as_deref()), parse_iso(latest_updated.as_deref())) {
                        (Some(base), Some(cur)) => cur > base,
                        _ => true,
                    },
                },
                None => false,
            },
            None => match (
                parse_iso(known_updated.as_deref()),
                parse_iso(latest_updated.as_deref()),
            ) {
                (Some(base), Some(cur)) => cur > base,
                _ => false,
            },
        };
        let latest_version = latest_version
            .or_else(|| account.as_ref().and_then(|a| a.get(&file_id)).and_then(|i| i.latest_version.clone()));
        let link = latest_link
            .or(link)
            .unwrap_or_else(|| format!("https://flightsim.to/addon/{file_id}"));
        // (v6.2.75) Thumbnail: the stored one, or the one from the detail (backfill of old
        // rows saved before the column existed).
        let thumbnail =
            stored_thumb.or_else(|| meta.as_ref().and_then(|m| m.thumbnail.clone()));
        let _ = sqlx::query(
            "UPDATE flightsim_tracked_files SET last_checked_at = datetime('now'), \
             thumbnail = COALESCE(thumbnail, ?2) WHERE folder_name = ?1",
        )
        .bind(&folder)
        .bind(&thumbnail)
        .execute(db)
        .await;
        out.push(FlightsimUpdate {
            folder_name: folder,
            file_id,
            title,
            has_update,
            current_version: known_version,
            latest_version,
            link,
            thumbnail,
        });
    }
    out
}

/// Marks an addon as handled: advances its baseline to the current `updatedAt` so
/// the badge does not reappear after pressing it (the click opens flightsim.to).
pub async fn ack_update(db: &SqlitePool, http: &reqwest::Client, folder_name: &str) {
    let file_id: Option<String> =
        sqlx::query_scalar("SELECT file_id FROM flightsim_tracked_files WHERE folder_name = ?1")
            .bind(folder_name)
            .fetch_optional(db)
            .await
            .ok()
            .flatten();
    let Some(file_id) = file_id else { return };
    // (26/10) And on the flightsim.to account, until the next version.
    if let Ok(id) = file_id.parse::<i64>() {
        crate::fsto_account::dismiss(db, &[id]).await;
    }
    if let Some(meta) = fetch_detail(http, &file_id).await {
        let _ = sqlx::query(
            "UPDATE flightsim_tracked_files \
             SET known_version = ?2, known_updated = ?3, last_checked_at = datetime('now') \
             WHERE folder_name = ?1",
        )
        .bind(folder_name)
        .bind(&meta.version)
        .bind(&meta.updated_at)
        .execute(db)
        .await;
    }
}

/// ISO-8601 (`2026-07-26T21:28:01Z`) → epoch secs.
fn parse_iso(s: Option<&str>) -> Option<i64> {
    let s = s?;
    chrono::DateTime::parse_from_rfc3339(s.trim())
        .ok()
        .map(|dt| dt.timestamp())
}
