//! Airports dataset for the map view.
//!
//! Source: OurAirports (CC0). The stable GitHub Pages mirror is
//! `https://davidmegginson.github.io/ourairports-data/airports.csv`,
//! weighs ~7MB and has ~80k rows. We filter by `type` (discarding
//! heliports/closed/seaplane bases) and by 4-letter ASCII ICAO.
//!
//! Update strategy:
//!   · The download happens on the first startup, in the background, without
//!     blocking the UI.
//!   · TTL = 30 days. If the `airports_dataset_fetched_at` row in
//!     `settings` indicates a recent fetch, we do nothing.
//!   · If the network fails, we leave whatever there is (or nothing on the first
//!     startup). The frontend shows "loading airports…" until
//!     the table has >0 rows.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

const SOURCE_URL: &str =
    "https://davidmegginson.github.io/ourairports-data/airports.csv";

const SETTING_KEY: &str = "airports_dataset_fetched_at";

const TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Airport types we want to draw on the map. The dataset
/// also contains `heliport`, `seaplane_base`, `balloonport`,
/// `closed`; we discard them so as not to fill the map with junk.
const ACCEPTED_TYPES: &[&str] = &["large_airport", "medium_airport", "small_airport"];

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AirportPoint {
    pub icao: String,
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
    pub iso_country: Option<String>,
    #[sqlx(rename = "type")]
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub municipality: Option<String>,
}

/// (v4.11.0) Lightweight airport info by ICAO for the FlightBook:
/// name, city (municipality) and country (ISO-2). The frontend converts
/// the ISO to a readable name with `Intl.DisplayNames`.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AirportBrief {
    pub icao: String,
    pub name: String,
    pub municipality: Option<String>,
    pub iso_country: Option<String>,
    /// (04/12) For distances (friends' flight progress).
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
}

/// Looks up several airports by ICAO in a single query. Returns only
/// the ones found (ICAOs with no match simply don't appear).
pub async fn lookup_airports(
    pool: &SqlitePool,
    icaos: &[String],
) -> anyhow::Result<Vec<AirportBrief>> {
    let cleaned: Vec<String> = icaos
        .iter()
        .map(|s| s.trim().to_uppercase())
        .filter(|s| !s.is_empty())
        .collect();
    if cleaned.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = cleaned.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT icao, name, municipality, iso_country, latitude, longitude FROM airports WHERE icao IN ({placeholders})"
    );
    let mut q = sqlx::query_as::<_, AirportBrief>(&sql);
    for ic in &cleaned {
        q = q.bind(ic);
    }
    Ok(q.fetch_all(pool).await?)
}

/// A row as it arrives from the CSV. We only deserialize what we are going
/// to store; any new column upstream is ignored.
#[derive(Debug, Deserialize)]
struct RawAirport {
    #[serde(rename = "ident")]
    ident: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "name")]
    name: String,
    #[serde(rename = "latitude_deg")]
    latitude_deg: String,
    #[serde(rename = "longitude_deg")]
    longitude_deg: String,
    #[serde(default, rename = "iso_country")]
    iso_country: String,
    #[serde(default, rename = "municipality")]
    municipality: String,
}

/// Launches the dataset download if:
///   · The table is empty, or
///   · The stored timestamp exceeds the TTL.
///
/// It is safe to call several times: if it is up to date, it exits quickly.
/// This function should only be invoked from a normal async task;
/// we do **not** burn the main thread with the download.
pub async fn ensure_dataset(pool: &SqlitePool, http: &reqwest::Client) -> anyhow::Result<()> {
    ensure_dataset_with_app(pool, http, None).await
}

/// Same logic as `ensure_dataset` but it accepts the `AppHandle`
/// to resolve the bundled resource `resources/airports.csv`.
/// When `app` is `None` or the resource does not exist, it falls back to the
/// HTTP download; this serves development builds where the CSV
/// is not included.
///
/// Strategy for the app to work "out of the box" on a
/// fresh install without internet:
///   1. If the table does not need a refresh, exit.
///   2. If app+resource → parse the bundled CSV → persist.
///   3. If it fails → retry the HTTP download.
///
/// This meets the user's requirement: distribute the setup.exe
/// with the database built in.
pub async fn ensure_dataset_with_app(
    pool: &SqlitePool,
    http: &reqwest::Client,
    app: Option<&tauri::AppHandle>,
) -> anyhow::Result<()> {
    if !needs_refresh(pool).await? {
        return Ok(());
    }

    // Attempt 1: bundled resource (`resources/airports.csv`).
    if let Some(handle) = app {
        match try_load_bundled(pool, handle).await {
            Ok(true) => {
                tracing::info!(target: "airports", "dataset loaded from bundled resource (offline-first OK)");
                return Ok(());
            }
            Ok(false) => {
                tracing::info!(target: "airports", "bundled resource not found — falling back to download");
            }
            Err(e) => {
                tracing::warn!(target: "airports", "bundled resource failed: {e:#} — falling back to download");
            }
        }
    }

    // Attempt 2: HTTP download.
    tracing::info!(target: "airports", "downloading dataset from {}", SOURCE_URL);
    let body = http
        .get(SOURCE_URL)
        .timeout(Duration::from_secs(60))
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;

    let parsed = parse_csv(body.as_ref())?;
    tracing::info!(target: "airports", "parsed {} usable rows from download", parsed.len());

    persist(pool, &parsed).await?;
    set_fetched_at_now(pool).await?;
    Ok(())
}

async fn try_load_bundled(
    pool: &SqlitePool,
    app: &tauri::AppHandle,
) -> anyhow::Result<bool> {
    use tauri::path::BaseDirectory;
    use tauri::Manager;

    let resource = match app
        .path()
        .resolve("resources/airports.csv", BaseDirectory::Resource)
    {
        Ok(p) => p,
        Err(e) => {
            tracing::debug!(target: "airports", "could not resolve resource path: {e}");
            return Ok(false);
        }
    };
    if !resource.exists() {
        tracing::debug!(target: "airports", "resource airports.csv no existe en {}", resource.display());
        return Ok(false);
    }
    tracing::info!(target: "airports", "leyendo airports.csv bundleado: {}", resource.display());
    let bytes = tokio::task::spawn_blocking({
        let p = resource.clone();
        move || std::fs::read(p)
    })
    .await??;
    let parsed = parse_csv(&bytes)?;
    if parsed.is_empty() {
        // Dev placeholder (headers only): we return `false` so that
        // the caller tries the HTTP download. Without this, we would mark an empty
        // dataset as "already loaded" and the app would be left without
        // airports until the next TTL (30d).
        tracing::info!(
            target: "airports",
            "empty bundle (dev placeholder) — falling back to download"
        );
        return Ok(false);
    }
    tracing::info!(target: "airports", "bundle parsed: {} usable rows", parsed.len());
    persist(pool, &parsed).await?;
    set_fetched_at_now(pool).await?;
    Ok(true)
}

async fn needs_refresh(pool: &SqlitePool) -> anyhow::Result<bool> {
    // Case 1: empty table → always refresh.
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM airports")
        .fetch_one(pool)
        .await?;
    if count == 0 {
        return Ok(true);
    }

    // Case 2: we have data → check the timestamp.
    let value: Option<String> =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = ?1")
            .bind(SETTING_KEY)
            .fetch_optional(pool)
            .await?;
    let Some(ts) = value else {
        return Ok(true);
    };

    let parsed = chrono::NaiveDateTime::parse_from_str(ts.trim(), "%Y-%m-%d %H:%M:%S")
        .ok()
        .map(|dt| dt.and_utc());
    let Some(then) = parsed else {
        return Ok(true);
    };

    let now = chrono::Utc::now();
    let age = now.signed_duration_since(then).to_std().unwrap_or_default();
    Ok(age >= TTL)
}

async fn set_fetched_at_now(pool: &SqlitePool) -> anyhow::Result<()> {
    sqlx::query(
        r#"
        INSERT INTO settings (key, value, updated_at)
        VALUES (?1, datetime('now'), datetime('now'))
        ON CONFLICT(key) DO UPDATE SET
            value = excluded.value,
            updated_at = excluded.updated_at
        "#,
    )
    .bind(SETTING_KEY)
    .execute(pool)
    .await?;
    Ok(())
}

fn parse_csv(bytes: &[u8]) -> anyhow::Result<Vec<AirportPoint>> {
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(true)
        .from_reader(bytes);
    let mut out = Vec::with_capacity(40_000);
    for record in rdr.deserialize::<RawAirport>() {
        let raw = match record {
            Ok(r) => r,
            Err(e) => {
                tracing::debug!("airports: skipping malformed row: {}", e);
                continue;
            }
        };
        if !ACCEPTED_TYPES.contains(&raw.kind.as_str()) {
            continue;
        }
        let icao = raw.ident.trim().to_ascii_uppercase();
        if icao.len() != 4 || !icao.bytes().all(|b| b.is_ascii_alphanumeric()) {
            continue;
        }
        let lat = raw.latitude_deg.trim().parse::<f64>().ok();
        let lon = raw.longitude_deg.trim().parse::<f64>().ok();
        let (Some(latitude), Some(longitude)) = (lat, lon) else {
            continue;
        };
        if !(latitude.is_finite() && longitude.is_finite()) {
            continue;
        }
        out.push(AirportPoint {
            icao,
            name: raw.name.trim().to_string(),
            latitude,
            longitude,
            iso_country: opt_string(raw.iso_country),
            kind: Some(raw.kind),
            municipality: opt_string(raw.municipality),
        });
    }
    Ok(out)
}

fn opt_string(s: String) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

/// Replaces the whole dataset. Simpler than an incremental diff and
/// sufficient for a table of ~30k rows; the transaction takes
/// under a second on a modest SSD.
async fn persist(pool: &SqlitePool, rows: &[AirportPoint]) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM airports").execute(&mut *tx).await?;

    // Manual bulk insert: chunks of 500 rows using expanded
    // placeholders. We tried `execute_many` earlier but it generates a
    // worse volume of roundtrips than a single INSERT per chunk.
    const CHUNK: usize = 500;
    for chunk in rows.chunks(CHUNK) {
        let mut sql = String::from(
            "INSERT INTO airports (icao, name, latitude, longitude, iso_country, type, municipality) VALUES ",
        );
        let mut first = true;
        for _ in chunk {
            if !first {
                sql.push(',');
            }
            sql.push_str("(?, ?, ?, ?, ?, ?, ?)");
            first = false;
        }
        let mut q = sqlx::query(&sql);
        for r in chunk {
            q = q
                .bind(&r.icao)
                .bind(&r.name)
                .bind(r.latitude)
                .bind(r.longitude)
                .bind(&r.iso_country)
                .bind(&r.kind)
                .bind(&r.municipality);
        }
        q.execute(&mut *tx).await?;
    }

    tx.commit().await?;
    Ok(())
}

/// Point on the map for an addon **installed** in the Community
/// folder. The source of truth is the `installed_addons` table,
/// not the search catalog (`addons`), which is filled with each
/// user query and showed on the map things that had only been browsed,
/// not installed.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonOnMap {
    pub addon_id: String,
    pub source: String,
    pub title: String,
    pub icao: String,
    pub airport_name: String,
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Debug, sqlx::FromRow)]
#[allow(dead_code)]
struct InstalledRow {
    id: String,
    title: String,
    source: Option<String>,
    addon_icao: Option<String>,
}

/// Returns one point per installation with a resolvable ICAO. Rules:
///
///   1. If the installation came from a catalog torrent, we use
///      the ICAO already extracted by the parser (`addons.icao`).
///   2. If it is manual (no `addon_id`), we do a best effort:
///      we look for a `\b[A-Z]{4}\b` pattern in the title and
///      validate it against the `airports` table. No match →
///      the installation does not appear on the map.
///
/// The implicit INNER-JOIN with `airports` is the final safety
/// net: any ICAO that does not exist in the OurAirports dataset
/// (typos, false positives like "MSFS" or "PACK") is discarded.
pub async fn list_addons_on_map(pool: &SqlitePool) -> anyhow::Result<Vec<AddonOnMap>> {
    // Step 1: load the airports dataset into memory. ~30k
    // entries with (icao → name/lat/lon) take <2MB and save us
    // a round-trip per installation.
    let airport_rows: Vec<(String, String, f64, f64)> = sqlx::query_as::<_, (String, String, f64, f64)>(
        "SELECT icao, name, latitude, longitude FROM airports",
    )
    .fetch_all(pool)
    .await?;
    let airports: std::collections::HashMap<String, (String, f64, f64)> = airport_rows
        .into_iter()
        .map(|(icao, name, lat, lon)| (icao, (name, lat, lon)))
        .collect();

    if airports.is_empty() {
        // The dataset has not been synced yet → return empty.
        return Ok(Vec::new());
    }

    // Step 2: packages REALLY installed in Community (v3.1.0).
    // Before we read `installed_addons` (SimFleet's catalog table,
    // only those the user downloaded through
    // our app). That left out everything installed manually or
    // with third-party managers, including TNCM, LFPO and many others
    // the user reported as "disappeared from the map".
    //
    // Now the source is `community_packages` (populated by the FS
    // scanner). It filters to SCENERY with an ICAO present, JOIN with airports
    // to resolve coords. This does cover ALL the airports in
    // the Community folder, however they got there.
    #[derive(sqlx::FromRow)]
    struct CommunityScenery {
        folder_name: String,
        title: String,
        icao: Option<String>,
    }
    let installed = sqlx::query_as::<_, CommunityScenery>(
        r#"
        SELECT folder_name, title, icao
        FROM community_packages
        WHERE UPPER(content_type) = 'SCENERY'
          AND icao IS NOT NULL AND TRIM(icao) <> ''
        ORDER BY title COLLATE NOCASE ASC
        "#,
    )
    .fetch_all(pool)
    .await?;

    // Step 3: resolve ICAO + airport for each one.
    let mut out = Vec::with_capacity(installed.len());
    let mut seen_icaos: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    for row in installed {
        let icao_candidate = row
            .icao
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_uppercase())
            .or_else(|| extract_icao_from_title(&row.title));

        let Some(icao) = icao_candidate else { continue };
        // Deduplicate: if two packs declare the same ICAO (base
        // library + detailed scenery, for example) we only show one.
        if !seen_icaos.insert(icao.clone()) {
            continue;
        }
        let Some((airport_name, lat, lon)) = airports.get(&icao).cloned() else {
            continue;
        };
        out.push(AddonOnMap {
            addon_id: row.folder_name,
            source: "community".to_string(),
            title: row.title,
            icao,
            airport_name,
            latitude: lat,
            longitude: lon,
        });
    }
    tracing::info!(
        target: "airports",
        "list_addons_on_map: {} airports resolvable from community_packages",
        out.len()
    );
    Ok(out)
}

/// Looks for an ICAO code (4 consecutive ASCII letters) in `title`
/// with a word boundary. It does not filter by valid airport; the caller
/// does that via the `airports` table. Returns the first
/// match, in uppercase.
///
/// Examples:
///   · `"BravoAirspace MDSD v1.6"` → `Some("MDSD")`
///   · `"FlyByWire Sound Pack"`    → `Some("PACK")` (discarded by airports)
///   · `"A320 Livery Premium"`     → `None` (no 4 consecutive letters)
fn extract_icao_from_title(title: &str) -> Option<String> {
    let upper = title.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    if bytes.len() < 4 {
        return None;
    }
    // (v1.1.4) Same heuristic as `community_scanner::extract_icao`:
    // it prioritizes candidates preceded by "AIRPORT-" so that folders
    // like `kaze-airport-mhtg-toncontin` pick MHTG instead of KAZE.
    let mut candidates: Vec<(usize, String)> = Vec::new();
    for i in 0..=bytes.len() - 4 {
        let candidate = &bytes[i..i + 4];
        if !candidate.iter().all(|b| b.is_ascii_alphabetic()) {
            continue;
        }
        let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        let after_ok = i + 4 == bytes.len() || !bytes[i + 4].is_ascii_alphanumeric();
        if before_ok && after_ok {
            if let Ok(s) = String::from_utf8(candidate.to_vec()) {
                candidates.push((i, s));
            }
        }
    }
    if candidates.is_empty() {
        return None;
    }
    if candidates.len() == 1 {
        return Some(candidates.into_iter().next().unwrap().1);
    }
    for (i, cand) in &candidates {
        if *i < 8 {
            continue;
        }
        let prefix = &bytes[*i - 8..*i];
        if prefix.starts_with(b"AIRPORT")
            && matches!(prefix[7], b'-' | b'_' | b' ')
        {
            return Some(cand.clone());
        }
    }
    Some(candidates.into_iter().next().unwrap().1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icao_extraction_matches_expected() {
        assert_eq!(
            extract_icao_from_title("BravoAirspace MDSD v1.6"),
            Some("MDSD".to_string())
        );
        assert_eq!(
            extract_icao_from_title("KJFK New York John F. Kennedy"),
            Some("KJFK".to_string())
        );
        // 5+ consecutive letters → not a 4-letter ICAO
        assert_eq!(extract_icao_from_title("MDSDX Airport"), None);
        // No 4 consecutive letters
        assert_eq!(extract_icao_from_title("A320 Livery Premium"), None);
        // Case-insensitive
        assert_eq!(extract_icao_from_title("mdsd lower"), Some("MDSD".to_string()));
    }
}
