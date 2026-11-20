//! Update detector for packages installed in
//! Community.
//!
//! It combines two steps:
//!   1. **Active refresh** (`refresh_for_installed`) — for each
//!      ICAO with an installed version, it runs a search on each
//!      source with that ICAO as the query. Concurrency via
//!      `tokio::sync::Semaphore` so as not to hammer the origin.
//!      Skip for any (ICAO, source) whose entry in
//!      `update_check_cache` is within the TTL.
//!   2. **Detection** (`compute_available`) — JOIN between
//!      `community_packages` and the most recent catalog version
//!      per ICAO; we compare semver and emit an update only if
//!      catalog > local.
//!
//! Why cache + concurrency?
//!
//! Without a cache: every app launch triggers N×M HTTP queries,
//! with N ≈ 100 ICAOs and M = 2 sources → 200 GETs. That felt like
//! "minutes in the backend searching and searching", as the user
//! reported.
//!
//! With a cache (6h TTL): the first launch is still costly
//! but later ones are **instant** because we skip 100% of the
//! queries that are still valid. Only what has expired is rechecked.
//!
//! With concurrency (semaphore of 6): the first time drops from
//! ~50s to ~10s on a decent connection. The semaphore is global
//! (not per source) so as not to open 12 simultaneous connections.

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use sqlx::SqlitePool;
use tokio::sync::Semaphore;

use chrono::{DateTime, NaiveDateTime, Utc};

use crate::db::repo;
use crate::sources::{Addon, Source};

/// Cache TTL: 6 hours. High enough that repeating a
/// session does not touch the network, low enough that real
/// updates take no more than a day to show up.
const CACHE_TTL: Duration = Duration::from_secs(6 * 60 * 60);

/// Global concurrency of the refresh. Tested on SceneryAddons +
/// Simplaza: 12 simultaneous requests do not trigger rate limits and cut the
/// total time ≈8× compared with serial queries. Higher than that
/// we start seeing `429 Too Many Requests` on sceneryaddons.
const MAX_CONCURRENT: usize = 12;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableUpdate {
    pub folder_name: String,
    pub title: String,
    pub icao: String,
    pub installed_version: String,
    pub latest_version: String,
    pub source: String,
    pub addon_id: String,
    pub page_url: String,
    /// (25/10) For the modal's card: image and developer from the catalog.
    pub image_url: Option<String>,
    pub developer: String,
}

/// (25/10) How many words of the installed title the catalog name
/// has: "PMDG 777-200LR" matches "PMDG Boeing 777-200LR" (3) better than
/// "PMDG Boeing 777-200ER" (2), which also matches through "777-200".
fn closeness(installed: &str, catalog: &str) -> usize {
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    };
    let cat = words(catalog);
    words(installed).iter().filter(|w| cat.contains(w)).count()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshSummary {
    pub icaos_checked: usize,
    pub queries_run: usize,
    pub queries_skipped_cached: usize,
    pub queries_failed: usize,
    pub addons_seen: usize,
    pub elapsed_ms: u128,
}

/// Reads the local cache (catalog + community packages) and returns
/// the detected updates. Zero network — fit to be called
/// each time the notifications panel opens.
///
/// Groups by `folder_name` and, within each group, picks the
/// candidate with the **highest version** (not the most recent one
/// we saw). That avoids the bug where opening Simplaza after
/// SceneryAddons made an "update" to a lower version appear.
/// (v4.16.3) Normalizes a creator/developer name to ONLY lowercase
/// ASCII alphanumeric characters. It collapses "MK-STUDIOS", "MK–STUDIOS"
/// (en-dash), "MK Studios", "mk.studios" → all to "mkstudios". It makes the
/// creator↔developer match robust against punctuation/spaces/Unicode.
fn norm_alnum(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// (v5.4.1) Collapses developer sub-brands into one canonical token. Some
/// houses publish scenery under another brand: the manifest says
/// "iniScene" but the catalog (SceneryAddons) lists "iniBuilds" — they are
/// the same house. Without this, the creator↔developer match failed and the addon
/// was neither recognized as installed nor had its version compared (false update / not
/// marked as installed, reported on KLAX from iniScene/iniBuilds).
pub fn canon_dev(s: &str) -> String {
    let n = norm_alnum(s);
    match n.as_str() {
        "iniscene" => "inibuilds".to_string(),
        _ => n,
    }
}

pub async fn compute_available(pool: &SqlitePool) -> anyhow::Result<Vec<AvailableUpdate>> {
    use std::collections::HashMap;

    let candidates = repo::catalog_versions_for_community(pool).await?;
    let dismissed = repo::list_dismissed_versions(pool).await?;
    // (02/11) What SimFleet installed, with the catalog version of that
    // moment, and what is needed to recognize earlier installations.
    let installs = repo::catalog_installs(pool).await.unwrap_or_default();
    let history = InstallHistory::load(pool).await;
    tracing::info!(
        "compute_available: {} filas del JOIN community↔addons↔airports, {} dismissed",
        candidates.len(),
        dismissed.len()
    );

    // (v6.2.21) Number of distinct INSTALLED packages per ICAO — for the
    // "Path D" fallback below (same as the Search card).
    let mut folders_per_icao: HashMap<String, std::collections::HashSet<String>> =
        HashMap::new();
    for c in &candidates {
        folders_per_icao
            .entry(c.icao.to_ascii_uppercase())
            .or_default()
            .insert(c.folder_name.clone());
    }

    // Per folder, keep the match whose catalog_version is
    // higher (lenient semver). On a tie, keep the first one seen.
    // We use `Entry` so as not to clash with the borrow checker
    // when we need to read + write the same bucket.
    let mut by_folder: HashMap<String, repo::UpdateCandidate> = HashMap::new();
    for c in candidates {
        // (v4.16.3) NORMALIZED creator↔developer match (alphanumeric only,
        // lowercase) — robust against Unicode dashes: the catalog has
        // "MK–STUDIOS" (en-dash) and the manifest "MK-STUDIOS" (ASCII hyphen);
        // the SQL INSTR did not catch it → the update was not detected in
        // Dashboard/Map. Here both collapse to "mkstudios" → match.
        // It still avoids cross-developer false positives (same ICAO, different
        // dev), which was the filter's original purpose.
        //
        // (v6.2.21) PARITY with the Search card ("Path D"): if the
        // catalog or the manifest has no parseable developer/creator, the
        // card still showed "Update" when that ICAO has a SINGLE
        // installed package — but here it was skipped and the bell did not warn
        // (reported with KJFK iniBuilds v1.0.2→v1.0.3). Mirror rule:
        //   · both with a developer and DIFFERENT → skip (real conflict);
        //   · either one empty → only passes if it is the only one installed for that ICAO.
        let cn = canon_dev(&c.creator);
        let dn = canon_dev(&c.developer);
        let dev_match =
            !cn.is_empty() && !dn.is_empty() && (cn.contains(&dn) || dn.contains(&cn));
        let dev_conflict = !cn.is_empty() && !dn.is_empty() && !dev_match;
        if dev_conflict {
            tracing::debug!(
                "compute_available: skip {} — creator '{}' ≠ developer '{}'",
                c.folder_name, c.creator, c.developer
            );
            continue;
        }
        if !dev_match {
            let unique = folders_per_icao
                .get(&c.icao.to_ascii_uppercase())
                .map_or(false, |s| s.len() == 1);
            if !unique {
                tracing::debug!(
                    "compute_available: skip {} — no reliable developer and {} installed with ICAO {}",
                    c.folder_name,
                    folders_per_icao
                        .get(&c.icao.to_ascii_uppercase())
                        .map_or(0, |s| s.len()),
                    c.icao
                );
                continue;
            }
        }
        use std::collections::hash_map::Entry;
        match by_folder.entry(c.folder_name.clone()) {
            Entry::Vacant(v) => {
                v.insert(c);
            }
            Entry::Occupied(mut o) => {
                let old = o.get();
                // (25/10) Same version: the entry that most resembles what is
                // installed (the 777-200LR does not open the 777-200ER's).
                let tie = !is_newer(&old.catalog_version, &c.catalog_version)
                    && closeness(&c.title, &c.catalog_name) > closeness(&old.title, &old.catalog_name);
                if is_newer(&c.catalog_version, &old.catalog_version) || tie {
                    o.insert(c);
                }
            }
        }
    }
    tracing::info!(
        "compute_available: {} unique folders after grouping by max version",
        by_folder.len()
    );

    let mut out = Vec::new();
    for (_, c) in by_folder {
        // (v6.2.22) Dismissal is PER VERSION: it is only hidden while the
        // catalog stays on the version the user dismissed. If a newer one
        // came out, the notice REAPPEARS (reported bug: they dismissed KJFK at
        // v1.0.2 and the v1.0.3 notice never reached the bell/dashboard/map).
        if dismissed
            .get(&c.folder_name)
            .is_some_and(|v| v == &c.catalog_version)
        {
            tracing::debug!(
                "compute_available: skip {} (dismissed by user at v{})",
                c.folder_name,
                c.catalog_version
            );
            continue;
        }
        if covered_by_install(&c.folder_name, &c.catalog_addon_id, &c.catalog_version, &installs) {
            tracing::debug!(
                "compute_available: skip {} — SimFleet already installed v{} of {}",
                c.folder_name,
                c.catalog_version,
                c.catalog_addon_id
            );
            continue;
        }
        if is_newer(&c.catalog_version, &c.installed_version) {
            // (02/11) Same-number hotfix downloaded and installed with SimFleet
            // before installations were recorded: it is recorded.
            if same_numbers_with_suffix(&c.catalog_version, &c.installed_version)
                && history.installed_after_download(&c.folder_name, &c.catalog_addon_id)
            {
                if let Err(e) = repo::record_catalog_install(
                    pool,
                    &c.folder_name,
                    &c.catalog_addon_id,
                    Some(&c.catalog_source),
                    &c.catalog_version,
                )
                .await
                {
                    tracing::warn!("compute_available: could not record {}: {e:#}", c.folder_name);
                }
                tracing::info!(
                    "compute_available: {} already has v{} (downloaded and installed with SimFleet)",
                    c.folder_name,
                    c.catalog_version
                );
                continue;
            }
            tracing::info!(
                "compute_available: UPDATE {} ({}): v{} → v{} (source={})",
                c.folder_name,
                c.icao,
                c.installed_version,
                c.catalog_version,
                c.catalog_source
            );
            out.push(AvailableUpdate {
                folder_name: c.folder_name,
                title: c.title,
                icao: c.icao,
                installed_version: c.installed_version,
                latest_version: c.catalog_version,
                source: c.catalog_source,
                addon_id: c.catalog_addon_id,
                page_url: c.catalog_page_url,
                image_url: c.catalog_image_url.filter(|u| !u.is_empty()),
                developer: c.developer,
            });
        } else {
            tracing::debug!(
                "compute_available: skip {} ({}): installed v{} >= catalog v{}",
                c.folder_name,
                c.icao,
                c.installed_version,
                c.catalog_version
            );
        }
    }
    // Deterministic order so the UI does not jump row by row when
    // refreshing — alphabetical by title.
    out.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    tracing::info!("compute_available: {} updates a emitir al frontend", out.len());
    Ok(out)
}

/// (02/11) Records what SimFleet has just installed from a catalog
/// entry (`paths` = folders installed in Community) with the version the
/// catalog has now. With no entry or no version it records nothing.
pub async fn record_installed_packages(pool: &SqlitePool, addon_id: &str, source: Option<&str>, paths: &[String]) {
    if addon_id.trim().is_empty() || paths.is_empty() {
        return;
    }
    let Some(version) = repo::addon_version(pool, addon_id).await else {
        return;
    };
    for p in paths {
        let Some(folder) = std::path::Path::new(p).file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        match repo::record_catalog_install(pool, folder, addon_id, source, &version).await {
            Ok(()) => tracing::info!("updates: {folder} instalado desde SimFleet ({addon_id} v{version})"),
            Err(e) => tracing::warn!("updates: could not record the installation of {folder}: {e:#}"),
        }
    }
}

/// (02/11) Has SimFleet already installed this version (or a newer one)
/// of that same catalog entry in that folder?
fn covered_by_install(
    folder: &str,
    addon_id: &str,
    catalog_version: &str,
    installs: &std::collections::HashMap<(String, String), String>,
) -> bool {
    installs
        .get(&(folder.to_lowercase(), addon_id.to_string()))
        .is_some_and(|v| !is_newer(catalog_version, v))
}

/// Leading numbers of a version: "v1.2.8 Hotfix" → [1, 2, 8].
fn leading_numbers(s: &str) -> Vec<u64> {
    let s = s.trim().trim_start_matches(['v', 'V']).trim_start();
    let head: String = s.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    head.split('.').filter(|p| !p.is_empty()).filter_map(|p| p.parse().ok()).collect()
}

/// (02/11) A hotfix that does not change the number: the catalog has the same
/// numbers as what is installed plus a text ("1.2.8 Hotfix" versus
/// "1.2.8"). Comparing text, it always looked newer.
fn same_numbers_with_suffix(catalog: &str, installed: &str) -> bool {
    let (c, i) = (leading_numbers(catalog), leading_numbers(installed));
    if c.is_empty() || i.is_empty() {
        return false;
    }
    let at = |v: &[u64], k: usize| v.get(k).copied().unwrap_or(0);
    let same = (0..c.len().max(i.len())).all(|k| at(&c, k) == at(&i, k));
    let rest = catalog
        .trim()
        .trim_start_matches(['v', 'V'])
        .trim_start()
        .trim_start_matches(|ch: char| ch.is_ascii_digit() || ch == '.');
    same && rest.chars().any(char::is_alphanumeric)
}

fn parse_ts(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .ok()
        .or_else(|| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok().map(|n| n.and_utc()))
}

/// (02/11) To recognize installations from before they were recorded: when each
/// folder was rewritten, each entry's completed downloads, and since
/// when the catalog has its current version.
#[derive(Default)]
struct InstallHistory {
    folder_at: std::collections::HashMap<String, DateTime<Utc>>,
    jobs: std::collections::HashMap<String, Vec<DateTime<Utc>>>,
    version_since: std::collections::HashMap<String, DateTime<Utc>>,
}

impl InstallHistory {
    async fn load(pool: &SqlitePool) -> Self {
        let mut h = InstallHistory::default();
        let folders: Vec<(String, Option<String>)> =
            sqlx::query_as("SELECT folder_name, folder_modified_at FROM community_packages")
                .fetch_all(pool)
                .await
                .unwrap_or_default();
        for (folder, at) in folders {
            if let Some(at) = at.as_deref().and_then(parse_ts) {
                h.folder_at.insert(folder.to_lowercase(), at);
            }
        }
        let jobs: Vec<(String, String)> =
            sqlx::query_as("SELECT addon_id, created_at FROM download_jobs WHERE phase = 'completed' AND addon_id <> ''")
                .fetch_all(pool)
                .await
                .unwrap_or_default();
        for (addon, at) in jobs {
            if let Some(at) = parse_ts(&at) {
                h.jobs.entry(addon).or_default().push(at);
            }
        }
        let since: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT id, version_seen_at, first_seen_at FROM addons
             WHERE id IN (SELECT addon_id FROM download_jobs WHERE phase = 'completed')",
        )
        .fetch_all(pool)
        .await
        .unwrap_or_default();
        for (addon, changed, first) in since {
            if let Some(at) = changed.or(first).as_deref().and_then(parse_ts) {
                h.version_since.insert(addon, at);
            }
        }
        h
    }

    /// The entry was downloaded with SimFleet after the catalog had its
    /// current version and the folder was rewritten after that download.
    fn installed_after_download(&self, folder: &str, addon_id: &str) -> bool {
        let Some(folder_at) = self.folder_at.get(&folder.to_lowercase()) else {
            return false;
        };
        let since = self.version_since.get(addon_id);
        self.jobs
            .get(addon_id)
            .is_some_and(|js| js.iter().any(|at| at <= folder_at && since.map_or(true, |s| at >= s)))
    }
}

/// Refresh with cache + concurrency. Returns a detailed summary.
///
/// Flow:
///   1. List installed ICAOs with a version.
///   2. For each (icao, source): if the cache is valid → skip; otherwise
///      add a task.
///   3. Launch tasks in parallel limited by `MAX_CONCURRENT`.
///   4. Each task: search → upsert addons → set cache.
///
/// Isolated errors: a source that is down does not break the others; it is only
/// counted in `queries_failed` and the cache is not updated for
/// that (icao, source) — it will be retried on the next launch.
pub async fn refresh_for_installed(
    pool: &SqlitePool,
    sources: &[Arc<dyn Source>],
) -> anyhow::Result<RefreshSummary> {
    let started = std::time::Instant::now();
    // ICAOs come only from installed SCENERY — useful for
    // SceneryAddons (which IS an airport catalog).
    let icaos = repo::community_icaos_with_version(pool).await?;
    // Keywords come from AIRCRAFT/INSTRUMENT/MISC — useful for
    // both catalogs (Simplaza has aircraft; SceneryAddons
    // sometimes does too).
    let keywords = repo::community_addon_keywords_with_version(pool).await?;

    let mut summary = RefreshSummary {
        icaos_checked: icaos.len() + keywords.len(),
        queries_run: 0,
        queries_skipped_cached: 0,
        queries_failed: 0,
        addons_seen: 0,
        elapsed_ms: 0,
    };
    if (icaos.is_empty() && keywords.is_empty()) || sources.is_empty() {
        summary.elapsed_ms = started.elapsed().as_millis();
        return Ok(summary);
    }

    // **Bug fix v0.1.16**: in v0.1.15 we sent ALL the terms
    // to ALL the sources. That was ~50% wasted queries:
    // Simplaza has no airports → searching `KLAS` on Simplaza
    // always returned 0 useful results, but it still took up a
    // semaphore request and cluttered the log.
    //
    // Now we choose which query goes to which source by relevance:
    //   · ICAOs → only `sceneryaddons` (airport catalog).
    //   · Aircraft keywords → all sources (aircraft are
    //     published in both catalogs).
    // (v8.3) aerohub is not searched addon by addon. (25/10) The user's
    // decision: its updates come out without entering its catalog → its whole
    // listing is read in the background (at most every 12 h), at the same time as
    // the searches of the other sources.
    let listing = sources.iter().find(|s| s.id() == "aerohub").cloned().map(|src| {
        let pool = pool.clone();
        tokio::spawn(async move { refresh_listing(&pool, src).await })
    });
    let sources: Vec<Arc<dyn Source>> =
        sources.iter().filter(|s| s.id() != "aerohub").cloned().collect();
    let sources = &sources[..];
    let mut tasks: Vec<(String, Arc<dyn Source>)> = Vec::new();
    for icao in &icaos {
        for source in sources {
            // Skip Simplaza para ICAOs — no tiene aeropuertos.
            if source.id() == "simplaza" {
                continue;
            }
            if cache_is_fresh(pool, icao, source.id()).await {
                summary.queries_skipped_cached += 1;
                continue;
            }
            tasks.push((icao.clone(), source.clone()));
        }
    }
    for keyword in &keywords {
        for source in sources {
            if cache_is_fresh(pool, keyword, source.id()).await {
                summary.queries_skipped_cached += 1;
                continue;
            }
            tasks.push((keyword.clone(), source.clone()));
        }
    }

    if tasks.is_empty() {
        summary.elapsed_ms = started.elapsed().as_millis();
        tracing::info!(
            "updates: 100% cached ({} skips), nothing to request",
            summary.queries_skipped_cached
        );
        return Ok(summary);
    }

    let total_tasks = tasks.len();
    tracing::info!(
        target: "updates",
        "[Addon Update Scan] starting · {} queries to run ({} already cached); concurrency={}",
        total_tasks,
        summary.queries_skipped_cached,
        MAX_CONCURRENT
    );

    let sem = Arc::new(Semaphore::new(MAX_CONCURRENT));
    let down: DownSources = Arc::default();
    let mut handles = Vec::with_capacity(tasks.len());
    // (v3.1.3) Atomic counter to enumerate tasks N/total while
    // processing — the user asked for auditability to know whether the
    // scanner hangs on a specific addon.
    let progress_counter = Arc::new(std::sync::atomic::AtomicUsize::new(0));

    for (icao, source) in tasks {
        let sem = sem.clone();
        let pool = pool.clone();
        let counter = progress_counter.clone();
        let down = down.clone();
        handles.push(tokio::spawn(async move {
            // Permit released on leaving the scope — it bounds the
            // window of in-flight requests to the backend.
            let _permit = sem.acquire_owned().await.ok()?;
            if down.lock().map(|d| d.contains(source.id())).unwrap_or(false) {
                return Some(QueryOutcome::Failed);
            }
            let n = counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            tracing::info!(
                target: "updates",
                "[Addon Update Scan] [{}/{}] {} en {} | Processing…",
                n, total_tasks, icao, source.id()
            );
            let res = source.search(&icao).await;
            let outcome = match res {
                Ok(addons) => {
                    let count = addons.len();
                    let icao_matches = addons
                        .iter()
                        .filter(|a| {
                            a.icao
                                .as_deref()
                                .map(|s| s.eq_ignore_ascii_case(&icao))
                                .unwrap_or(false)
                        })
                        .count();
                    persist_addons(&pool, &addons).await;
                    let best = pick_best_for_icao(&addons, &icao);
                    let (version, addon_id) = best
                        .map(|a| (a.version.clone(), Some(a.id.clone())))
                        .unwrap_or((None, None));
                    tracing::info!(
                        "updates: search({} in {}) → {} results, {} with ICAO match, best version = {:?}",
                        icao,
                        source.id(),
                        count,
                        icao_matches,
                        version
                    );
                    if let Err(e) = repo::set_update_check_cache(
                        &pool,
                        &icao,
                        source.id(),
                        version.as_deref(),
                        addon_id.as_deref(),
                    )
                    .await
                    {
                        tracing::warn!("updates: cache set failed ({}, {}): {e:#}", icao, source.id());
                    }
                    QueryOutcome::Ok { addons_seen: count }
                }
                Err(e) => {
                    let first_down = e.is_unavailable()
                        && down.lock().map(|mut d| d.insert(source.id())).unwrap_or(false);
                    if first_down {
                        tracing::warn!(
                            "updates: {} is not responding ({}) — skipping its remaining searches in this scan",
                            source.id(),
                            e
                        );
                    } else if !e.is_unavailable() {
                        tracing::warn!(
                            "updates: search('{}') in {} failed: {}",
                            icao,
                            source.id(),
                            e
                        );
                    }
                    QueryOutcome::Failed
                }
            };
            Some(outcome)
        }));
    }

    // Recoger resultados — `join_all` para esperar a todas.
    for h in handles {
        match h.await {
            Ok(Some(QueryOutcome::Ok { addons_seen })) => {
                summary.queries_run += 1;
                summary.addons_seen += addons_seen;
            }
            Ok(Some(QueryOutcome::Failed)) | Ok(None) => {
                summary.queries_run += 1;
                summary.queries_failed += 1;
            }
            Err(e) => {
                summary.queries_run += 1;
                summary.queries_failed += 1;
                tracing::warn!("updates: task panicked: {e}");
            }
        }
    }

    if let Some(h) = listing {
        if let Ok(seen) = h.await {
            summary.addons_seen += seen;
        }
    }

    summary.elapsed_ms = started.elapsed().as_millis();
    tracing::info!(
        "updates: refresh terminado en {}ms — {} OK, {} fail, {} skipped, {} addons vistos",
        summary.elapsed_ms,
        summary.queries_run - summary.queries_failed,
        summary.queries_failed,
        summary.queries_skipped_cached,
        summary.addons_seen
    );
    Ok(summary)
}

enum QueryOutcome {
    Ok { addons_seen: usize },
    Failed,
}

/// (25/10) How often a source's whole listing is re-read (aerohub).
const LISTING_EVERY_HOURS: i64 = 12;
/// Page cap per read (aerohub: 24 per page, ~7 today).
const LISTING_MAX_PAGES: usize = 30;

/// (25/10) Reads the whole listing of `source` (cards only) and stores its
/// versions in the local catalog, from where `compute_available` takes them.
/// At most every 12 h; if a page fails it is retried on the next
/// launch. Returns the addons seen.
async fn refresh_listing(pool: &SqlitePool, source: Arc<dyn Source>) -> usize {
    let key = format!("{}_listing_scan_at", source.id());
    let last: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?1")
        .bind(&key)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();
    let fresh = last
        .and_then(|v| chrono::DateTime::parse_from_rfc3339(&v).ok())
        .is_some_and(|at| chrono::Utc::now() - at.with_timezone(&chrono::Utc) < chrono::Duration::hours(LISTING_EVERY_HOURS));
    if fresh {
        tracing::debug!("updates: listing of {} read less than {LISTING_EVERY_HOURS} h ago", source.id());
        return 0;
    }
    let mut seen = 0;
    for page in 1..=LISTING_MAX_PAGES {
        match source.listing(page).await {
            Ok(res) => {
                persist_addons(pool, &res.addons).await;
                seen += res.addons.len();
                if !res.has_more {
                    let _ = sqlx::query("INSERT OR REPLACE INTO settings (key, value, updated_at) VALUES (?1, ?2, datetime('now'))")
                        .bind(&key)
                        .bind(chrono::Utc::now().to_rfc3339())
                        .execute(pool)
                        .await;
                    tracing::info!("updates: listing of {} read ({page} pages, {seen} addons)", source.id());
                    return seen;
                }
                // No bursts: aerohub's nginx answers 503 if they come together.
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
            Err(e) => {
                tracing::warn!("updates: listing of {} failed at page {page}: {e}", source.id());
                return seen;
            }
        }
    }
    seen
}

/// (v7.4.2) Sources that reported "down" (`SourceError::is_unavailable`)
/// during THIS scan. Before, with Skybound returning HTTP 530 since
/// 10/10, each scan launched ~50 searches doomed to fail (and 50 WARNs
/// in the log). Now the first outage "opens the circuit" and the remaining
/// searches to that source are skipped until the next scan.
type DownSources = Arc<std::sync::Mutex<std::collections::HashSet<&'static str>>>;

async fn cache_is_fresh(pool: &SqlitePool, icao: &str, source: &str) -> bool {
    let row = match repo::get_update_check_cache(pool, icao, source).await {
        Ok(Some(r)) => r,
        _ => return false,
    };
    // If last time we did not extract a version (parser failed, source
    // down, broken regex…) we treat the entry as expired and
    // try again. Without this, a failed search
    // stays "cached" for 6h and the user sees "0 updates" forever
    // until the next TTL — exactly what the user reported
    // after fixing the version regex.
    if row
        .last_known_version
        .as_deref()
        .map(|v| v.trim().is_empty())
        .unwrap_or(true)
    {
        tracing::debug!(
            "updates: cache invalidated for ({}, {}) because last_known_version is empty",
            icao,
            source
        );
        return false;
    }
    let Some(dt) = chrono::NaiveDateTime::parse_from_str(row.checked_at.trim(), "%Y-%m-%d %H:%M:%S").ok()
    else {
        return false;
    };
    let then = dt.and_utc();
    let now = chrono::Utc::now();
    let age = match now.signed_duration_since(then).to_std() {
        Ok(d) => d,
        Err(_) => return false,
    };
    age < CACHE_TTL
}

async fn persist_addons(pool: &SqlitePool, addons: &[Addon]) {
    for a in addons {
        if let Err(e) = repo::upsert_addon(pool, a).await {
            tracing::warn!("updates: upsert_addon failed for {}: {e:#}", a.id);
        }
    }
}

/// Picks the "best" addon to represent the query's current version
/// in the catalog. Two-phase heuristic:
///
///   1. If the query looks like an ICAO (4 letters, all alpha), we require
///      `a.icao == query`. That works for SCENERY.
///   2. If it does NOT look like an ICAO (e.g. "A350", "Fenix", "iniBuilds"), we look for
///      the addon whose name/title contains the keyword. This covers
///      AIRCRAFT where the catalog has no ICAO populated.
///
/// In both cases we require a non-empty version. v0.1.13 only did
/// phase 1 → for AIRCRAFT queries (keyword) it always returned None →
/// Simplaza updates never appeared (bug in log app.log.2026-05-16).
fn pick_best_for_icao<'a>(addons: &'a [Addon], query: &str) -> Option<&'a Addon> {
    let q_lower = query.to_lowercase();
    let q_upper = query.to_ascii_uppercase();
    let looks_like_icao = query.len() == 4
        && query.chars().all(|c| c.is_ascii_alphabetic());

    addons
        .iter()
        .filter(|a| {
            // A non-empty version is required in both phases.
            let has_version = a
                .version
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            if !has_version {
                return false;
            }
            if looks_like_icao {
                // Fase 1: ICAO match estricto.
                return a
                    .icao
                    .as_deref()
                    .map(|s| s.to_ascii_uppercase() == q_upper)
                    .unwrap_or(false);
            }
            // Phase 2: aircraft keyword — the name or title must
            // contain the query (case-insensitive). This is what
            // matches "A350" with "iniBuilds A350-900 …".
            let in_name = a.name.to_lowercase().contains(&q_lower);
            let in_title = a.title.to_lowercase().contains(&q_lower);
            in_name || in_title
        })
        .max_by(|a, b| {
            let av = a.version.as_deref().and_then(parse_lenient);
            let bv = b.version.as_deref().and_then(parse_lenient);
            match (av, bv) {
                (Some(x), Some(y)) => x.cmp(&y),
                _ => a.version.cmp(&b.version),
            }
        })
}

/// `latest > installed` with tolerant version comparison.
///
/// Strategy (in order):
///   1. Both parse as semver (with leading-zero strip) → compare.
///   2. If they do NOT both parse but have a similar "shape" (same
///      number of digits in the major), compare lexicographically.
///   3. If they have a DIFFERENT shape (e.g. `1.0.0` vs `2026.01.03`),
///      do **NOT** compare — return false. This avoids the reported
///      bug: catalog "Boeing 737-800 Liveries v2026.01.03"
///      against a pkg with version="1.0.0" was flagged as an update
///      because "2026.01.03" > "1.0.0" lexicographically, but
///      they are clearly different projects (incompatible versioning
///      formats).
fn is_newer(latest: &str, installed: &str) -> bool {
    if latest.trim().is_empty() || installed.trim().is_empty() {
        return false;
    }
    let (l, i) = align_year(latest, installed);
    let (l, i) = (l.as_str(), i.as_str());
    // Shape check BEFORE parsing: if the formats are incompatible
    // (e.g. 1 digit in the major vs 4 digits), we do NOT consider them
    // the same version identity, even if both parse as
    // semver. This avoids the "1.0.0 → 2026.01.03" bug.
    if !versions_have_compatible_shape(l, i) {
        tracing::debug!(
            "is_newer: shapes incompatibles '{}' vs '{}' — no se considera update",
            l, i
        );
        return false;
    }
    let lp = parse_lenient(l);
    let ip = parse_lenient(i);
    if let (Some(a), Some(b)) = (&lp, &ip) {
        return a > b;
    }
    // (25/10) More than three numbers ("2026.39.1.16"): semver does not parse them;
    // they are compared number by number (lexicographically "2026.4" > "2026.39").
    if let (Some(a), Some(b)) = (numeric_parts(l), numeric_parts(i)) {
        let n = a.len().max(b.len());
        let at = |v: &[u64], k: usize| v.get(k).copied().unwrap_or(0);
        return (0..n).map(|k| (at(&a, k), at(&b, k))).find(|(x, y)| x != y).is_some_and(|(x, y)| x > y);
    }
    // Extract only the digits of each segment to compare numerically.
    fn extract_nums(s: &str) -> Vec<u64> {
        s.split('.').filter_map(|p| {
            let d: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
            d.parse::<u64>().ok()
        }).collect()
    }
    let la = extract_nums(l);
    let ia = extract_nums(i);
    if !la.is_empty() && la.len() == ia.len() {
        let n = la.len();
        if let Some((x, y)) = (0..n).map(|k| (la[k], ia[k])).find(|(x, y)| x != y) {
            return x > y;
        }
    }
    l > i
}

/// All numeric parts ("2026.39.1.16" → [2026, 39, 1, 16]); `None`
/// if any of them is not numeric.
fn numeric_parts(s: &str) -> Option<Vec<u64>> {
    s.split('.').map(|p| p.parse::<u64>().ok()).collect()
}

/// (25/10) ChasePlane: its manifest says "26.33.5" (two-digit year,
/// week, build) and aerohub "2026.39.1.16". If one version starts with a
/// year 20AA and the other with its last two digits (±1 for the year change
/// between them), the short one is rewritten with the full year so they can be
/// compared. An ordinary major ("10.2.0" versus "2026.01.03") stays
/// far from the year and is still a different format.
fn align_year(a: &str, b: &str) -> (String, String) {
    let strip = |s: &str| s.trim().trim_start_matches('v').trim().to_string();
    let (a, b) = (strip(a), strip(b));
    let widen = |short: &str, long: &str| -> Option<String> {
        let ms = short.split('.').next()?;
        let ml = long.split('.').next()?;
        if ms.len() != 2 || ml.len() != 4 || !ml.starts_with("20") {
            return None;
        }
        let year: i64 = ml.parse().ok()?;
        let yy = 2000 + ms.parse::<i64>().ok()?;
        ((yy - year).abs() <= 1).then(|| format!("{yy}{}", &short[2..]))
    };
    if let Some(w) = widen(&a, &b) {
        return (w, b);
    }
    if let Some(w) = widen(&b, &a) {
        return (a, w);
    }
    (a, b)
}

/// True if two version strings could reasonably be the
/// same version identity of the same addon. We distinguish
/// "classic semver" (major ≤ 2 digits, e.g. 1.2.3) from "date
/// version" (major = 4 digits, e.g. 2026.01.03).
///
/// We accept `1.6` vs `1.5.5` (both classic, a different number of
/// parts is OK) and `2026.05.16` vs `2026.01.03` (both date).
/// We reject `1.0.0` vs `2026.01.03` — they are different shapes
/// and comparing them produces false positives.
fn versions_have_compatible_shape(a: &str, b: &str) -> bool {
    let strip = |s: &str| s.trim_start_matches('v').trim().to_string();
    let aa = strip(a);
    let bb = strip(b);
    let major_a = aa.split('.').next().unwrap_or("");
    let major_b = bb.split('.').next().unwrap_or("");
    let a_digits = major_a.chars().filter(|c| c.is_ascii_digit()).count();
    let b_digits = major_b.chars().filter(|c| c.is_ascii_digit()).count();
    // Bucket: ≤3 digits = "classic", ≥4 = "date/build-number".
    // Different buckets → incompatible.
    let a_is_date = a_digits >= 4;
    let b_is_date = b_digits >= 4;
    a_is_date == b_is_date
}

fn parse_lenient(s: &str) -> Option<semver::Version> {
    let s = s.trim_start_matches('v').trim();
    if let Ok(v) = semver::Version::parse(s) {
        return Some(v);
    }
    // **Bug fix v0.1.17**: the semver spec forbids leading zeros
    // in numeric components. Strings like "2026.01.03"
    // (date format) failed to parse and fell back to lexicographic,
    // giving false positives (lex "2026.01.03" > "1.0.0").
    // Now we strip leading zeros from each numeric part before
    // retrying the parse.
    let parts: Vec<String> = s
        .split('.')
        .map(|p| {
            // Keep the non-numeric parts as they are (alpha
            // suffixes like `1.0.0-beta` or `1.0.0+build`).
            if p.chars().all(|c| c.is_ascii_digit()) {
                let trimmed = p.trim_start_matches('0');
                if trimmed.is_empty() {
                    "0".to_string()
                } else {
                    trimmed.to_string()
                }
            } else {
                p.to_string()
            }
        })
        .collect();
    let padded = match parts.len() {
        1 => format!("{}.0.0", parts[0]),
        2 => format!("{}.{}.0", parts[0], parts[1]),
        _ => parts.join("."),
    };
    semver::Version::parse(&padded).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With a COPY of the real database (`UPDATES_DB`): which updates the panel sees.
    #[tokio::test]
    #[ignore]
    async fn available_real_copy() {
        let Ok(path) = std::env::var("UPDATES_DB") else { return };
        // The catalog is filtered by the active sim (the user's: 2024).
        crate::sim::set_from_str(&std::env::var("UPDATES_SIM").unwrap_or_else(|_| "msfs2024".into()));
        let pool = SqlitePool::connect(&format!("sqlite:{path}")).await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        for u in compute_available(&pool).await.unwrap() {
            println!("{:14} {:30} {} → {}  {}  img={}", u.source, u.title, u.installed_version, u.latest_version, u.page_url, u.image_url.is_some());
        }
    }

    /// Fake source: two listing pages, counts the requests.
    struct FakeListing(std::sync::atomic::AtomicUsize);

    #[async_trait::async_trait]
    impl Source for FakeListing {
        fn id(&self) -> &'static str { "aerohub" }
        fn name(&self) -> &'static str { "AeroHub" }
        fn home_url(&self) -> &'static str { "https://aerohub.st" }
        async fn search(&self, _q: &str) -> Result<Vec<Addon>, crate::sources::SourceError> {
            Ok(vec![])
        }
        async fn listing(&self, page: usize) -> Result<crate::sources::BrowsePage, crate::sources::SourceError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let addon = Addon {
                id: format!("ah-{page}"),
                source: "aerohub".into(),
                title: format!("Addon {page}"),
                developer: Some("Dev".into()),
                name: format!("Addon {page}"),
                version: Some("1.2.7".into()),
                icao: None,
                simulator: "MSFS 2024".into(),
                page_url: format!("https://aerohub.st/addon/{page}"),
                download_methods: vec![],
                image_url: None,
                released_at: None,
                notes: None,
            };
            Ok(crate::sources::BrowsePage { addons: vec![addon], page, has_more: page < 2 })
        }
    }

    /// (25/10) aerohub: its whole listing goes to the local catalog and is not
    /// read again until 12 h have passed.
    #[tokio::test]
    async fn a_listing_source_is_read_whole_at_most_every_12_hours() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        let fake = Arc::new(FakeListing(Default::default()));
        let src: Arc<dyn Source> = fake.clone();
        assert_eq!(refresh_listing(&pool, src.clone()).await, 2);
        let stored: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM addons WHERE source = 'aerohub' AND version = '1.2.7'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(stored, 2);
        assert_eq!(refresh_listing(&pool, src.clone()).await, 0, "read just now");
        assert_eq!(fake.0.load(std::sync::atomic::Ordering::SeqCst), 2);
        sqlx::query("UPDATE settings SET value = ?1 WHERE key = 'aerohub_listing_scan_at'")
            .bind((chrono::Utc::now() - chrono::Duration::hours(13)).to_rfc3339())
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(refresh_listing(&pool, src).await, 2, "after 12 h it is re-read");
    }

    /// (25/10) Variants with the same version: the one with the same name wins.
    #[test]
    fn the_closest_catalog_variant_wins_a_tie() {
        assert!(closeness("PMDG 777-200LR", "PMDG Boeing 777-200LR") > closeness("PMDG 777-200LR", "PMDG Boeing 777-200ER"));
        assert_eq!(closeness("PMDG 777F", "PMDG Boeing 777-Freighter"), 1);
    }

    #[test]
    fn newer_semver_strict() {
        assert!(is_newer("1.6.5", "1.5.5"));
        assert!(is_newer("2.0.0", "1.99.0"));
        assert!(!is_newer("1.5.5", "1.5.5"));
        assert!(!is_newer("1.5.4", "1.5.5"));
    }

    #[test]
    fn newer_padded_versions() {
        assert!(is_newer("1.6", "1.5.5"));
        assert!(is_newer("2", "1.9.9"));
        assert!(!is_newer("1.5", "1.5.5"));
    }

    #[test]
    fn newer_with_v_prefix() {
        assert!(is_newer("v1.6.5", "v1.5.5"));
    }

    #[test]
    fn empty_inputs_return_false() {
        assert!(!is_newer("", "1.0.0"));
        assert!(!is_newer("1.0.0", ""));
    }

    #[test]
    fn date_versions_with_leading_zeros_parse() {
        // Bug reported by a user: catalog "v2026.01.03" must be
        // parsed as Version{2026, 1, 3} and NOT fall back to lex.
        let v = parse_lenient("2026.01.03").expect("debe parsear");
        assert_eq!(v.major, 2026);
        assert_eq!(v.minor, 1);
        assert_eq!(v.patch, 3);
    }

    #[test]
    fn rejects_incompatible_shapes() {
        // Catalog date format (2026.01.03 = 4 digits in the major)
        // vs installed classic semver (1.0.0 = 1 digit in the major)
        // = different shape = not the same version identity.
        // The user reported the false positive "1.0.0 → 2026.01.03"
        // for liveries that should not have matched.
        assert!(!is_newer("2026.01.03", "1.0.0"));
        assert!(!is_newer("v2026.01.03", "v1.0.0"));
        // The inverse too: installed date, catalog semver → do not
        // claim it as "older".
        assert!(!is_newer("1.0.0", "2026.01.03"));
    }

    /// (25/10) ChasePlane: "26.33.5" instalado, "2026.39.1.16" en aerohub.
    #[test]
    fn a_two_digit_year_meets_its_four_digit_version() {
        assert!(is_newer("2026.39.1.16", "26.33.5"));
        assert!(!is_newer("26.33.5", "2026.39.1.16"));
        assert!(!is_newer("2026.33.5", "26.33.5"), "same version");
        assert!(is_newer("2026.02.1", "25.50.1"), "year change");
        assert!(is_newer("v2026.39.1.16", "v26.33.5"));
        // An ordinary major is not a year: it is still another format.
        assert!(!is_newer("2026.01.03", "10.2.0"));
        assert!(!is_newer("2026.01.03", "1.0.0"));
    }

    /// (25/10) Four numbers: number by number, not lexicographic.
    #[test]
    fn four_part_versions_compare_number_by_number() {
        assert!(!is_newer("2026.4.0.1", "2026.39.1"));
        assert!(is_newer("2026.39.1.16", "2026.39.1.9"));
        assert!(!is_newer("2026.39.1.16", "2026.39.1.16"));
    }

    #[test]
    fn accepts_compatible_date_versions() {
        // Two date versions of the same shape ARE compared.
        assert!(is_newer("2026.05.16", "2026.01.03"));
        assert!(!is_newer("2026.01.03", "2026.05.16"));
    }

    /// (02/11) "1.2.8 Hotfix" versus "1.2.8": same numbers and a text.
    #[test]
    fn a_same_number_hotfix_is_told_apart() {
        assert!(same_numbers_with_suffix("1.2.8 Hotfix", "1.2.8"));
        assert!(same_numbers_with_suffix("v1.2.8 (Hotfix)", "1.2.8"));
        assert!(same_numbers_with_suffix("1.2.8.0 Hotfix", "1.2.8"));
        assert!(!same_numbers_with_suffix("1.2.8", "1.2.8"));
        assert!(!same_numbers_with_suffix("1.2.9", "1.2.8"));
        assert!(!same_numbers_with_suffix("1.2.8 Hotfix", "1.2.7"));
        assert!(!same_numbers_with_suffix("Hotfix", "1.2.8"));
        // Comparing text the hotfix looks newer: that is why it is recorded.
        assert!(is_newer("1.2.8 Hotfix", "1.2.8"));
    }

    /// (02/11) What was installed from SimFleet covers that version and earlier
    /// ones, not a newer one.
    #[test]
    fn an_install_covers_its_catalog_version() {
        let mut installs = std::collections::HashMap::new();
        installs.insert(("inibuilds-aircraft-a350".to_string(), "aerohub-1".to_string()), "1.2.8 Hotfix".to_string());
        assert!(covered_by_install("iniBuilds-Aircraft-A350", "aerohub-1", "1.2.8 Hotfix", &installs));
        assert!(!covered_by_install("inibuilds-aircraft-a350", "aerohub-1", "1.2.9", &installs));
        assert!(!covered_by_install("inibuilds-aircraft-a350", "aerohub-1", "1.2.8 Hotfix 2", &installs));
        assert!(!covered_by_install("inibuilds-aircraft-a350", "simplaza-9", "1.2.8", &installs));
        assert!(!covered_by_install("otra-carpeta", "aerohub-1", "1.2.8 Hotfix", &installs));
    }

    /// (02/11) Installations from before they were recorded: download after
    /// the catalog had the version and folder rewritten afterwards.
    #[test]
    fn an_old_install_is_recognised_from_its_download() {
        let t = |s: &str| parse_ts(s).unwrap();
        let mut h = InstallHistory::default();
        h.folder_at.insert("inibuilds-aircraft-a350".into(), t("2026-11-02 03:16:09"));
        h.jobs.insert("aerohub-1".into(), vec![t("2026-11-02T03:09:48.257005400+00:00")]);
        h.version_since.insert("aerohub-1".into(), t("2026-10-25 04:12:46"));
        assert!(h.installed_after_download("inibuilds-aircraft-a350", "aerohub-1"));
        // The folder predates the download: it was not installed with it.
        h.folder_at.insert("inibuilds-aircraft-a350".into(), t("2026-11-02 03:00:00"));
        assert!(!h.installed_after_download("inibuilds-aircraft-a350", "aerohub-1"));
        // The download predates the release of this version.
        h.folder_at.insert("inibuilds-aircraft-a350".into(), t("2026-11-02 03:16:09"));
        h.version_since.insert("aerohub-1".into(), t("2026-11-02 03:12:00"));
        assert!(!h.installed_after_download("inibuilds-aircraft-a350", "aerohub-1"));
        assert!(!h.installed_after_download("inibuilds-aircraft-a350", "aerohub-2"));
    }

    #[test]
    fn accepts_pmdg_style_versions() {
        // PMDG uses schemes like "1.0.7" — classic semver.
        assert!(is_newer("1.0.8", "1.0.7"));
    }
}
