//! Lookup of GSX Pro profiles on flightsim.to.
//!
//! The site is a SPA behind Cloudflare; the HTML of
//! `https://flightsim.to/miscellaneous/gsx-pro` is an empty shell that
//! hydrates its content via JS. By examining the bundle (`/assets/index-*.js`)
//! we found the endpoint the frontend itself uses:
//!
//! ```text
//! GET https://flightsim.to/backend/files/filter?cat=miscellaneous&sub_cat=gsx-pro&limit=N
//! ```
//!
//! The endpoint **does not support filtering by ICAO**, so we download a large
//! batch (≈300 profiles) once a day and do the match
//! by ICAO on the client by looking for the string in the profile's title. The resulting
//! queries are cached in SQLite (table `gsx_lookups`,
//! migration 003) with a 24h TTL — profiles do not update often enough
//! to justify hammering the origin on every search.
//!
//! The full catalog scrape (the N=300 list) is kept
//! separate from the per-ICAO cache: we refresh it in an in-memory `OnceCell`.
//! The reason: if the user searches 30 different ICAOs in a
//! minute, we want to make **one** GET to flightsim.to, not 30. The
//! propagation to the per-ICAO row in SQLite is to survive
//! app restarts.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::db::repo;

/// Base URL of flightsim.to's internal API. The full endpoint
/// is composed by appending `/filter?cat=…&sub_cat=…&limit=…`.
const BACKEND: &str = "https://flightsim.to/backend/files";

/// Realistic User-Agent. The server answers 403 to `reqwest`'s default
/// UAs (`reqwest/x.y`). Any modern browser UA works.
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36";

/// Page size of flightsim.to's backend. The server **ignores**
/// `limit` when it exceeds 50 — it always returns `perPage=50` even if
/// you ask for 400. So we iterate pages explicitly.
const PAGE_SIZE: usize = 50;

/// Safety cap: do not download more than N pages even if the API
/// reports more in `totalPages`. Today flightsim.to says ~212 pages
/// (~10,600 profiles); 300 gives us room for growth without
/// allowing an infinite loop if the API lies.
///
/// Historical note: it started at 80 when the meta said total=2,536.
/// The user reported "EGAC says 1 when there are 4" — the 3 missing
/// profiles were from 3 years ago, outside the 4,000 window.
/// Raising the cap to 300 covers the entire catalog today and tomorrow.
const MAX_PAGES: usize = 300;

/// Concurrency for the parallel download of pages. 16 simultaneous
/// finish the whole catalog (~212 pages) in ~7 s without triggering
/// rate limits on flightsim.to. Tested against the real endpoint.
const PAGE_CONCURRENCY: usize = 16;

/// TTL of the rows in `gsx_lookups`. After this we re-query.
/// It is deliberately generous: the catalog barely changes day to day.
const CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// TTL of the in-memory catalog — shorter than SQLite's because the
/// process lives for less time and we want a dev restart not to
/// load stale data.
const MEMORY_CATALOG_TTL: Duration = Duration::from_secs(60 * 60);

/// Serializable form of the profile that the frontend consumes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GsxProfile {
    pub id: i64,
    pub title: String,
    pub link: String,
    pub thumbnail: Option<String>,
    pub author_name: Option<String>,
    pub simulator: Option<String>,
    /// (v6.2.44) Published version of the profile ("3.0") — from the filter API.
    #[serde(default)]
    pub version: Option<String>,
    /// (v6.2.44) Last update date ISO-8601 ("2026-07-19T…Z").
    /// We use it to detect updates by comparing it with the local installed
    /// .ini's mtime.
    #[serde(default)]
    pub updated_at: Option<String>,
    /// (v6.2.64) Number of downloads of the profile on flightsim.to.
    #[serde(default)]
    pub downloads: Option<i64>,
    /// (v6.2.64) Average rating (0-5) and number of votes — for the offer modal.
    #[serde(default)]
    pub rating: Option<f64>,
    #[serde(default)]
    pub rating_count: Option<i64>,
}

// ---- Types of flightsim.to's raw response ----------------------------
//
// We only deserialize the fields we need. The real payload has many
// more (downloads, rating, tags…); ignoring them with `serde(default)`
// protects us against future schema changes.

#[derive(Debug, Deserialize)]
struct RawListResponse {
    #[serde(default)]
    data: Vec<RawProfile>,
    #[serde(default)]
    meta: Option<RawMeta>,
}

#[derive(Debug, Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
struct RawMeta {
    // Kept for future logs / diagnostics even though we now only
    // read `total_pages` in the pagination flow.
    #[serde(default)]
    total: usize,
    #[serde(default)]
    page: usize,
    #[serde(default)]
    per_page: usize,
    #[serde(default)]
    total_pages: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawProfile {
    id: i64,
    title: String,
    link: Option<String>,
    thumbnail: Option<String>,
    simulator: Option<String>,
    #[serde(default)]
    author: Option<RawAuthor>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    downloads: Option<i64>,
    #[serde(default)]
    rating: Option<f64>,
    #[serde(default)]
    rating_count: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct RawAuthor {
    #[serde(default)]
    name: Option<String>,
    #[serde(default, rename = "displayName")]
    display_name: Option<String>,
}

impl From<RawProfile> for GsxProfile {
    fn from(r: RawProfile) -> Self {
        let author_name = r
            .author
            .and_then(|a| a.display_name.or(a.name))
            .filter(|s| !s.trim().is_empty());
        Self {
            id: r.id,
            title: r.title,
            link: r.link.unwrap_or_default(),
            thumbnail: r.thumbnail,
            author_name,
            simulator: r.simulator,
            version: r.version.filter(|s| !s.trim().is_empty()),
            updated_at: r.updated_at.filter(|s| !s.trim().is_empty()),
            downloads: r.downloads,
            rating: r.rating,
            rating_count: r.rating_count,
        }
    }
}

// ---- Client with a catalog cached in memory -------------------------------

/// An in-memory cache entry with its timestamp. The idea is not to
/// hit flightsim.to N times if the user searches several ICAOs in a
/// row: we load the whole catalog once and do the match
/// locally.
struct MemoryCatalog {
    profiles: Vec<GsxProfile>,
    fetched_at: Instant,
}

#[derive(Clone)]
pub struct GsxClient {
    inner: Arc<Inner>,
}

struct Inner {
    http: reqwest::Client,
    catalog: Mutex<Option<MemoryCatalog>>,
}

impl GsxClient {
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            inner: Arc::new(Inner {
                http,
                catalog: Mutex::new(None),
            }),
        }
    }

    /// Returns the entire catalog, reloading it if expired. This
    /// is the only thing that reaches the network — the ICAO filtering is done
    /// over the in-memory list.
    async fn catalog(&self) -> anyhow::Result<Vec<GsxProfile>> {
        let mut guard = self.inner.catalog.lock().await;
        if let Some(cat) = guard.as_ref() {
            if cat.fetched_at.elapsed() < MEMORY_CATALOG_TTL {
                return Ok(cat.profiles.clone());
            }
        }
        let fresh = self.fetch_catalog().await?;
        *guard = Some(MemoryCatalog {
            profiles: fresh.clone(),
            fetched_at: Instant::now(),
        });
        Ok(fresh)
    }

    /// Fetches **the entire** GSX Pro catalog from flightsim.to
    /// paginating all the pages in parallel.
    ///
    /// Why we paginate: the `/backend/files/filter` endpoint ignores
    /// `limit` and always returns `perPage=50`. Without paginating
    /// we were downloading only the 50 most recent of the
    /// ~2,500 total profiles, so any ICAO that was not
    /// on the current home page appeared as "0 profiles" —
    /// the bug the user reported.
    ///
    /// Strategy:
    ///   1. Request page 1 — returns `meta.totalPages`.
    ///   2. Launch pages 2..=N in parallel with a semaphore.
    ///   3. Concatenate all the results.
    ///
    /// The in-memory cache (`MEMORY_CATALOG_TTL = 1h`) absorbs the
    /// cost — only the first query each hour pays the ~3 s of
    /// download.
    async fn fetch_catalog(&self) -> anyhow::Result<Vec<GsxProfile>> {
        let started = std::time::Instant::now();

        // Page 1 gives us meta.totalPages. We request it separately
        // to learn the shape before spawning the others.
        let first = self.fetch_page(1).await?;
        let total_pages = first
            .meta
            .map(|m| m.total_pages)
            .unwrap_or(1)
            .clamp(1, MAX_PAGES);

        let mut all: Vec<RawProfile> = first.data;
        tracing::info!(
            "gsx: paginando catálogo — totalPages={}, first batch={}",
            total_pages,
            all.len()
        );

        if total_pages > 1 {
            // Spawn of pages 2..=N with limited concurrency.
            let sem = Arc::new(tokio::sync::Semaphore::new(PAGE_CONCURRENCY));
            let mut handles = Vec::with_capacity(total_pages - 1);
            for page in 2..=total_pages {
                let sem = sem.clone();
                let this = self.clone_for_task();
                handles.push(tokio::spawn(async move {
                    let _permit = sem.acquire().await.ok()?;
                    match this.fetch_page(page).await {
                        Ok(r) => Some(r.data),
                        Err(e) => {
                            tracing::warn!("gsx: página {page} falló: {e:#}");
                            None
                        }
                    }
                }));
            }
            for h in handles {
                if let Ok(Some(items)) = h.await {
                    all.extend(items);
                }
            }
        }

        let profiles: Vec<GsxProfile> = all.into_iter().map(GsxProfile::from).collect();
        tracing::info!(
            "gsx: catálogo completo ({} perfiles, {}ms)",
            profiles.len(),
            started.elapsed().as_millis()
        );
        Ok(profiles)
    }

    /// Helper: downloads a specific page of the catalog.
    /// Returns the raw response with `data` + `meta` so the
    /// caller can decide how many more pages it needs.
    async fn fetch_page(&self, page: usize) -> anyhow::Result<RawListResponse> {
        let url = format!(
            "{}/filter?cat=miscellaneous&sub_cat=gsx-pro&page={}&perPage={}",
            BACKEND, page, PAGE_SIZE
        );
        let resp = self
            .inner
            .http
            .get(&url)
            // Headers *exactly* as flightsim.to's frontend sets them.
            // Without Referer the backend returns 403; without
            // Accept JSON it falls back to HTML.
            .header("Accept", "application/json")
            .header("Referer", "https://flightsim.to/miscellaneous/gsx-pro")
            .header("User-Agent", UA)
            .send()
            .await?
            .error_for_status()?;
        let raw: RawListResponse = resp.json().await?;
        Ok(raw)
    }

    /// Cheap clone (internal `Arc`) to move the client between
    /// `tokio::spawn` tasks. Needed because `&self` is not `'static`.
    fn clone_for_task(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }

    /// Filters the catalog by ICAO. Matches with a word boundary
    /// (not a Unicode regex but enough for 4-letter ASCII
    /// ICAOs): the title must contain the ICAO surrounded by
    /// non-alphanumeric characters or be at the start/end. That
    /// avoids the classic false positive: ICAO `LFPG` must not
    /// match `LFPGX`.
    fn match_by_icao<'a>(
        profiles: &'a [GsxProfile],
        icao: &str,
    ) -> Vec<&'a GsxProfile> {
        let needle = icao.trim().to_ascii_uppercase();
        if needle.is_empty() {
            return Vec::new();
        }
        profiles
            .iter()
            .filter(|p| title_has_icao(&p.title, &needle))
            .collect()
    }
}

/// `title.contains(needle)` does not work for us because we want a word
/// boundary. We use a manual scan that is faster than building a
/// `Regex` for each catalog candidate (~400 elements).
fn title_has_icao(title: &str, icao: &str) -> bool {
    let upper = title.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    let needle = icao.as_bytes();
    if needle.is_empty() || bytes.len() < needle.len() {
        return false;
    }
    let max = bytes.len() - needle.len();
    for i in 0..=max {
        if &bytes[i..i + needle.len()] != needle {
            continue;
        }
        let before_ok = i == 0 || !is_word_char(bytes[i - 1]);
        let after_idx = i + needle.len();
        let after_ok = after_idx == bytes.len() || !is_word_char(bytes[after_idx]);
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

#[inline]
fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Resolves the list of profiles for an ICAO, using the SQLite
/// cache first and refreshing against flightsim.to if it is expired.
///
/// The per-ICAO cache avoids repeating the filtering when one
/// search touches the same ICAOs several times — but the real source of
/// truth is `GsxClient`'s in-memory catalog.
pub async fn lookup_with_cache(
    client: &GsxClient,
    pool: &sqlx::SqlitePool,
    icao: &str,
) -> anyhow::Result<Vec<GsxProfile>> {
    let key = icao.trim().to_ascii_uppercase();
    if key.is_empty() {
        return Ok(Vec::new());
    }

    // Valid cache hit → return as is.
    //
    // Exception: we treat entries with an empty result (`[]`) as a
    // miss. It is the simplest way to invalidate the old caches
    // that were written when the in-memory catalog only carried 50
    // profiles (pre-pagination bug). Re-evaluating against the now
    // complete catalog is practically free (in-memory HashMap lookup),
    // and if the answer is still `[]` we update the
    // row — negligible cost per ICAO.
    if let Some(row) = repo::get_gsx_lookup(pool, &key).await? {
        if let Some(age) = parse_sqlite_datetime(&row.fetched_at) {
            if age < CACHE_TTL {
                if let Ok(parsed) = serde_json::from_str::<Vec<GsxProfile>>(&row.profiles_json) {
                    // (v6.2.68) Revalidate caches in the OLD FORMAT: if NO
                    // profile carries `downloads`, the row was written before adding
                    // downloads/rating (v6.2.64) → we re-query to populate the
                    // offer modal (downloads/stars/"Most popular").
                    let stale_format = parsed.iter().all(|p| p.downloads.is_none());
                    if !parsed.is_empty() && !stale_format {
                        tracing::debug!("gsx: cache hit for {} ({} profiles)", key, parsed.len());
                        return Ok(parsed);
                    }
                    tracing::debug!("gsx: cache miss revalidate (vacía/vieja) for {}", key);
                }
            }
        }
    }

    // Miss o vencida → recargar.
    let catalog = client.catalog().await?;
    let matches: Vec<GsxProfile> = GsxClient::match_by_icao(&catalog, &key)
        .into_iter()
        .cloned()
        .collect();
    tracing::info!(
        "gsx: lookup({}) → {} match(es) en {} perfiles del catálogo",
        key,
        matches.len(),
        catalog.len()
    );

    let payload = serde_json::to_string(&matches)?;
    if let Err(e) = repo::set_gsx_lookup(pool, &key, &payload).await {
        // If the cache fails we keep returning the hot result.
        tracing::warn!("gsx: no se pudo escribir caché para {}: {e:#}", key);
    }
    Ok(matches)
}

/// SQLite format `YYYY-MM-DD HH:MM:SS` (UTC). We return how much time
/// has passed since then until now; `None` if it does not parse.
fn parse_sqlite_datetime(s: &str) -> Option<Duration> {
    let dt = chrono::NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%d %H:%M:%S").ok()?;
    let dt = dt.and_utc();
    let now = chrono::Utc::now();
    let elapsed = now.signed_duration_since(dt).to_std().ok()?;
    Some(elapsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_match_word_boundary() {
        // Typical case: "GSX Profile - Asobo LFPG Paris-Charles de Gaulle"
        assert!(title_has_icao("GSX Profile - Asobo LFPG Paris", "LFPG"));
        // Falso positivo a evitar: LFPGX no debe machear LFPG
        assert!(!title_has_icao("Profile LFPGX something", "LFPG"));
        // At the start and at the end of the title
        assert!(title_has_icao("LFPG everything", "LFPG"));
        assert!(title_has_icao("airport LFPG", "LFPG"));
        // Case-insensitive
        assert!(title_has_icao("airport lfpg", "LFPG"));
        // No-match
        assert!(!title_has_icao("EGLL Heathrow", "LFPG"));
        // Empty
        assert!(!title_has_icao("anything", ""));
    }
}
