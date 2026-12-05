//! (v6.2.8) Update notices for the **AIRAC** (navigation data).
//!
//! Unlike GSX, AIRAC does NOT need scraping: the cycles follow a FIXED
//! 28-day calendar anchored to a known reference date
//! (AIRAC 2301 effective 2023-01-26, validated against 2501 = 2025-01-23). So
//! we compute the cycle in force for TODAY deterministically and compare it
//! with the one the user has installed. The frontend shows it in
//! Notifications + Dashboard and, on updating, opens Navigraph Hub.
//!
//! (v7.4.2) The INSTALLED cycle is no longer just a manual mark: it is read from the
//! navdata package that Navigraph Hub installs in Community
//! (`navigraph-nav-*`, manifest `"title": "AIRAC Cycle 2610 rev.1"`). Before, the
//! app only knew what the user had pressed in ITS button — if they updated
//! from Navigraph Hub (e.g. 2610 arrived on 27/09, 4 days before it became
//! effective) the app kept warning days later, and only checked at startup.
//! The manual mark stays as a fallback when there is no Navigraph navdata.

use std::path::Path;

use chrono::{Datelike, Duration, Local, NaiveDate};
use serde::Serialize;
use sqlx::SqlitePool;

use crate::AppState;

const AIRAC_INSTALLED_KEY: &str = "airac_installed_cycle";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiracUpdateInfo {
    pub installed_cycle: String,
    pub latest_cycle: String,
    pub effective_date: String, // ISO YYYY-MM-DD of the current cycle
    pub has_update: bool,
    /// (v7.4.2) Where `installed_cycle` comes from: `"navigraph"` (read from the
    /// navdata installed in Community) or `"manual"` (mark saved when
    /// pressing "Update" in the app).
    pub installed_source: &'static str,
    /// (v7.4.2) Next cycle and its effective date (ISO).
    pub next_cycle: String,
    pub next_effective_date: String,
    /// (28/11) Revision of the installed cycle ("AIRAC Cycle 2612 rev.1" → 1),
    /// when the navdata says it.
    pub installed_revision: Option<u32>,
    /// (28/11) Navdata of each add-on, from Navigraph Hub's log.
    pub addons: Vec<AiracAddon>,
    /// (05/12) #12 — Navigraph published a newer revision of the installed
    /// cycle (read from its public release notes for this sim).
    pub revision_update: Option<PublishedRevision>,
}

/// (05/12) #12 — The newest revision Navigraph lists for a sim.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PublishedRevision {
    pub cycle: String,
    pub revision: u32,
    /// Release date as Navigraph writes it (YYYY-MM-DD).
    pub date: String,
}

/// Navigraph's public "Release notes - AIRAC Cycle" topics on its forum, one
/// per sim. Their first post is edited for every new revision ("AIRAC 2612
/// Revision 3 (2026-11-30): …", then a history). No sign-in, no Navigraph Hub
/// token: just the forum's public JSON.
const RELEASE_NOTES_2024: &str = "https://forum.navigraph.com/t/18116.json";
const RELEASE_NOTES_2020: &str = "https://forum.navigraph.com/t/1755.json";
/// Looked up at most every 6 h (an hour after a failure).
const NOTES_EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
const NOTES_RETRY: std::time::Duration = std::time::Duration::from_secs(3600);

type NotesCache = std::sync::Mutex<Option<(std::time::Instant, bool, Option<PublishedRevision>)>>;
static NOTES: NotesCache = std::sync::Mutex::new(None);

/// The newest (non-skipped) revision in a release-notes text: the highest
/// cycle by date, then the highest revision. `None` if the format changed.
fn newest_revision(text: &str) -> Option<PublishedRevision> {
    let re = regex::Regex::new(r"AIRAC\s+(\d{4})\s+Revision\s+(\d+)\s*\((\d{4}-\d{2}-\d{2})\)\s*:?\s*([A-Za-z]*)").ok()?;
    re.captures_iter(text)
        .filter(|c| !c[4].eq_ignore_ascii_case("skipped"))
        .filter_map(|c| {
            let eff = cycle_effective_date(&c[1])?;
            Some((eff, PublishedRevision { cycle: c[1].to_string(), revision: c[2].parse().ok()?, date: c[3].to_string() }))
        })
        .max_by(|a, b| (a.0, a.1.revision).cmp(&(b.0, b.1.revision)))
        .map(|(_, r)| r)
}

/// Newest revision Navigraph lists for the sim in use (cached; `None` when
/// the forum is unreachable or its text no longer matches).
async fn published_revision(http: &reqwest::Client) -> Option<PublishedRevision> {
    let is_2024 = crate::sim::is_2024();
    if let Ok(g) = NOTES.lock() {
        if let Some((at, sim, rev)) = g.as_ref() {
            let wait = if rev.is_some() { NOTES_EVERY } else { NOTES_RETRY };
            if *sim == is_2024 && at.elapsed() < wait {
                return rev.clone();
            }
        }
    }
    let url = if is_2024 { RELEASE_NOTES_2024 } else { RELEASE_NOTES_2020 };
    let rev = async {
        let v: serde_json::Value = http
            .get(url)
            .timeout(std::time::Duration::from_secs(15))
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?
            .json()
            .await
            .ok()?;
        let cooked = v.pointer("/post_stream/posts/0/cooked")?.as_str()?;
        newest_revision(cooked)
    }
    .await;
    if rev.is_none() {
        tracing::debug!(target: "airac", "Navigraph release notes not read ({url})");
    }
    if let Ok(mut g) = NOTES.lock() {
        *g = Some((std::time::Instant::now(), is_2024, rev.clone()));
    }
    rev
}

/// A published revision newer than the installed one, for the same cycle.
fn revision_update(installed: &str, installed_rev: Option<u32>, published: Option<PublishedRevision>) -> Option<PublishedRevision> {
    let p = published?;
    (p.cycle == installed.trim() && installed_rev.is_some_and(|r| p.revision > r)).then_some(p)
}

/// (28/11) The navdata Navigraph Hub last installed for one format
/// (`pmdg-aircraft-workfolder`, `fenix-simulations-v2`, `active-sky`…).
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiracAddon {
    /// Hub's format id.
    pub format: String,
    /// Product name to show.
    pub name: String,
    pub cycle: String,
    /// Each format numbers its own revisions: not comparable across formats.
    pub revision: u32,
    /// When Hub installed it (as Hub logs it, local time).
    pub installed_at: String,
    /// Its cycle is older than the one in force.
    pub behind: bool,
}

/// Anchor: AIRAC 2301, effective 2023-01-26.
fn anchor() -> NaiveDate {
    NaiveDate::from_ymd_opt(2023, 1, 26).unwrap()
}

/// AIRAC cycle ("YYNN") and its effective date for a given date.
fn airac_for(date: NaiveDate) -> (String, NaiveDate) {
    let days = (date - anchor()).num_days();
    let periods = days.div_euclid(28);
    let eff = anchor() + Duration::days(periods * 28);
    let year = eff.year();
    // Ordinal within the year = number of effective dates of that year up to `eff`.
    let mut first = eff;
    while (first - Duration::days(28)).year() == year {
        first -= Duration::days(28);
    }
    let ordinal = ((eff - first).num_days() / 28) + 1;
    (format!("{:02}{:02}", year % 100, ordinal), eff)
}

/// (v7.4.2) Effective date of a "YYNN" cycle, or `None` if that cycle does not
/// exist in the calendar (e.g. "2615", or a "0001" from a base package).
/// It is the day validation: every cycle the app shows or compares goes through
/// here and is anchored to its real date.
fn cycle_effective_date(cycle: &str) -> Option<NaiveDate> {
    let c = cycle.trim();
    if c.len() != 4 || !c.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let yy: i32 = c[..2].parse().ok()?;
    let nn: i64 = c[2..].parse().ok()?;
    // Nothing before 2020 (MSFS 2020): discards junk like Navigraph's base package
    // "0.1.0", which would be read as "0001".
    if yy < 20 || nn < 1 {
        return None;
    }
    // First effective date of 20YY: the first multiple of 28 days from the
    // anchor that falls within that year.
    let jan1 = NaiveDate::from_ymd_opt(2000 + yy, 1, 1)?;
    let (_, eff_before) = airac_for(jan1 - Duration::days(1));
    let first = eff_before + Duration::days(28);
    let eff = first + Duration::days((nn - 1) * 28);
    // The ordinal cannot overflow into the next year (13 or 14 cycles/year).
    (eff.year() == 2000 + yy).then_some(eff)
}

/// (v7.4.2) REAL AIRAC cycle installed in the sim by Navigraph Hub. It is looked up
/// in the detected Communities (`navigraph-nav-*`), preferring that of the sim
/// chosen in the app and, within it, the newest cycle.
fn detect_navigraph_cycle() -> Option<(String, Option<u32>)> {
    let folders = crate::community::detect_all_community_folders().ok()?;
    let prefer = if crate::sim::is_2024() { "2024" } else { "2020" };
    let mut found: Vec<(bool, String, Option<u32>)> = Vec::new();
    for f in folders.iter().filter(|f| f.exists) {
        let Ok(rd) = std::fs::read_dir(&f.path) else {
            continue;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if !name.starts_with("navigraph-nav") {
                continue;
            }
            if let Some((c, rev)) = read_manifest(&e.path().join("manifest.json")) {
                found.push((f.variant.contains(prefer), c, rev));
            }
        }
    }
    let newest = |preferred_only: bool| {
        found
            .iter()
            .filter(|(p, _, _)| *p || !preferred_only)
            .filter_map(|(_, c, r)| cycle_effective_date(c).map(|d| (d, *r, c.clone())))
            .max()
            .map(|(_, r, c)| (c, r))
    };
    newest(true).or_else(|| newest(false))
}

/// (28/11) Formats Hub installed longer ago than this are left out of the
/// add-on list: most likely the add-on is no longer used.
const ADDON_MAX_AGE_DAYS: i64 = 84;

/// Product name of a Navigraph Hub format id.
fn addon_name(format: &str) -> String {
    let f = format.to_ascii_lowercase();
    let known = [
        ("msfs2024", "MSFS 2024"),
        ("msfs2020", "MSFS 2020"),
        ("pmdg", "PMDG"),
        ("fenix", "Fenix"),
        ("ifly", "iFly"),
        ("active-sky", "Active Sky"),
        ("fslabs", "FSLabs"),
        ("inibuilds", "iniBuilds"),
        ("headwind", "Headwind"),
        ("flybywire", "FlyByWire"),
    ];
    known
        .iter()
        .find(|(k, _)| f.starts_with(k))
        .map(|(_, n)| n.to_string())
        .unwrap_or_else(|| format.to_string())
}

/// (28/11) Navdata per format from Navigraph Hub's log: each install logs the
/// package it extracts, `…\<id>_<format>-<YYNN>-r<rev>.7z`. The last one per
/// format wins. `today` decides which are behind the cycle in force.
fn addons_from_log(log: &str, today: NaiveDate) -> Vec<AiracAddon> {
    static LINE_RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(
            r"^\[(\d{4}-\d{2}-\d{2})[^\]]*\].*ExtractionManager\] File: .*[\\/][0-9a-fA-F-]{36}_([A-Za-z0-9_.-]+?)-(\d{4})-r(\d+)\.7z\s*$",
        )
        .unwrap()
    });
    let (_, in_force) = airac_for(today);
    let mut last: std::collections::BTreeMap<String, AiracAddon> = std::collections::BTreeMap::new();
    for line in log.lines() {
        let Some(c) = LINE_RE.captures(line.trim_end()) else { continue };
        let (date, format, cycle) = (&c[1], c[2].to_string(), c[3].to_string());
        let Some(eff) = cycle_effective_date(&cycle) else { continue };
        let Ok(installed) = NaiveDate::parse_from_str(date, "%Y-%m-%d") else { continue };
        if (today - installed).num_days() > ADDON_MAX_AGE_DAYS {
            last.remove(&format);
            continue;
        }
        last.insert(
            format.clone(),
            AiracAddon {
                name: addon_name(&format),
                format,
                cycle,
                revision: c[4].parse().unwrap_or(0),
                installed_at: date.to_string(),
                behind: eff < in_force,
            },
        );
    }
    last.into_values().collect()
}

/// Navigraph Hub's logs (`%APPDATA%\navigraph-hub\logs`), oldest first.
fn hub_log() -> String {
    let Some(dir) = std::env::var_os("APPDATA").map(|a| Path::new(&a).join("navigraph-hub").join("logs")) else {
        return String::new();
    };
    ["main.old.log", "main.log"]
        .iter()
        .filter_map(|f| std::fs::read_to_string(dir.join(f)).ok())
        .collect::<Vec<_>>()
        .join("\n")
}

/// (28/11) Cycle and revision of a navdata manifest: the title's "rev.N" or
/// the third part of a cycle-shaped `package_version` ("26.12.1").
fn read_manifest(path: &Path) -> Option<(String, Option<u32>)> {
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let cycle = cycle_of_manifest(&v)?;
    static REV_RE: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)\brev\.?\s*(\d+)").unwrap());
    let from_title = v
        .get("title")
        .and_then(|t| t.as_str())
        .and_then(|t| REV_RE.captures(t))
        .and_then(|c| c[1].parse().ok());
    let from_version = || {
        let pv = v.get("package_version")?.as_str()?;
        let parts: Vec<&str> = pv.split('.').collect();
        let as_cycle = format!("{:0>2}{:0>2}", parts.first()?, parts.get(1)?);
        (as_cycle == cycle).then(|| parts.get(2)?.parse().ok())?
    };
    let revision = from_title.or_else(from_version);
    Some((cycle, revision))
}

fn cycle_of_manifest(v: &serde_json::Value) -> Option<String> {
    static TITLE_RE: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)AIRAC\s+Cycle\s+(\d{4})\b").unwrap());
    let from_title = v
        .get("title")
        .and_then(|t| t.as_str())
        .and_then(|t| TITLE_RE.captures(t))
        .map(|c| c[1].to_string());
    let from_version = || {
        let pv = v.get("package_version")?.as_str()?;
        let mut it = pv.split('.');
        let yy: u32 = it.next()?.parse().ok()?;
        let nn: u32 = it.next()?.parse().ok()?;
        Some(format!("{yy:02}{nn:02}"))
    };
    from_title
        .or_else(from_version)
        .filter(|c| cycle_effective_date(c).is_some())
}

async fn read_installed(pool: &SqlitePool, latest: &str, today: NaiveDate) -> String {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT value FROM settings WHERE key = ?1")
            .bind(AIRAC_INSTALLED_KEY)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    match row.map(|r| r.0).filter(|s| cycle_effective_date(s).is_some()) {
        Some(v) => v,
        // Default seed: the cycle BEFORE the current one, so that the first
        // run shows the notification (also serves as a test). On
        // update it is replaced by the real one.
        None => {
            let prev = airac_for(today - Duration::days(28)).0;
            if prev == latest {
                latest.to_string()
            } else {
                prev
            }
        }
    }
}

async fn save_installed(pool: &SqlitePool, cycle: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO settings (key, value, updated_at)
        VALUES (?1, ?2, datetime('now'))
        ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at
        "#,
    )
    .bind(AIRAC_INSTALLED_KEY)
    .bind(cycle.trim())
    .execute(pool)
    .await
    .map(|_| ())
}

/// Computes the AIRAC state for `today` given the installed cycle. Pure (no
/// IO) so the date logic can be tested.
fn evaluate(today: NaiveDate, installed: &str) -> (String, NaiveDate, bool, String, NaiveDate) {
    let (latest_cycle, eff) = airac_for(today);
    let (next_cycle, next_eff) = airac_for(eff + Duration::days(28));
    // "Newer" is decided by effective DATE, not by the number (year crossings
    // 2613→2701, invalid cycles…). An invalid installed cycle counts
    // as outdated.
    let has_update = match cycle_effective_date(installed) {
        Some(installed_eff) => installed_eff < eff,
        None => true,
    };
    (latest_cycle, eff, has_update, next_cycle, next_eff)
}

#[tauri::command]
pub async fn airac_check_update(
    state: tauri::State<'_, AppState>,
) -> Result<AiracUpdateInfo, String> {
    // (v7.2.4) LOCAL date, not UTC: AIRAC cycles are effective at 0000Z,
    // but the user compares against THEIR calendar. With UTC, a user at
    // UTC-4 (Dominican Rep.) saw the new cycle the night BEFORE the printed
    // effective date (at 20:00 local it was already the next day in UTC).
    // Using the local date, the notice appears on the same day as the date shown.
    let today = Local::now().date_naive();
    let latest_now = airac_for(today).0;
    let (detected, log) = tokio::task::spawn_blocking(|| (detect_navigraph_cycle(), hub_log()))
        .await
        .unwrap_or((None, String::new()));
    let addons = addons_from_log(&log, today);
    let installed_revision = detected.as_ref().and_then(|(_, r)| *r);
    let (installed, installed_source) = match detected.map(|(c, _)| c) {
        Some(c) => {
            // Keeps the manual mark aligned with reality.
            let _ = save_installed(&state.db, &c).await;
            (c, "navigraph")
        }
        None => (read_installed(&state.db, &latest_now, today).await, "manual"),
    };
    let (latest_cycle, eff, has_update, next_cycle, next_eff) = evaluate(today, &installed);
    // A new cycle already says it all; only the installed cycle's revisions matter here.
    let revision_update = if has_update || installed_source != "navigraph" {
        None
    } else {
        revision_update(&installed, installed_revision, published_revision(&state.http).await)
    };
    Ok(AiracUpdateInfo {
        installed_cycle: installed,
        latest_cycle,
        effective_date: eff.format("%Y-%m-%d").to_string(),
        has_update,
        installed_source,
        next_cycle,
        next_effective_date: next_eff.format("%Y-%m-%d").to_string(),
        installed_revision,
        addons,
        revision_update,
    })
}

/// Marks a cycle as installed (after updating in Navigraph Hub).
#[tauri::command]
pub async fn airac_set_installed_cycle(
    cycle: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    if cycle_effective_date(&cycle).is_none() {
        return Err(crate::tr!("airac.invalidCycle", cycle = cycle));
    }
    save_installed(&state.db, &cycle).await.map_err(|e| e.to_string())
}

/// Resolves the updater's path (Navigraph Hub) PER USER. Returns the
/// exe or the shortcut if it exists; `None` if it is not found (the frontend
/// then opens the website). The path is not hardcoded because it lives in the
/// user's profile (another PC = another user).
#[tauri::command]
pub fn airac_updater_path() -> Option<String> {
    let candidates: Vec<std::path::PathBuf> = {
        let mut v = Vec::new();
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            v.push(
                std::path::Path::new(&local)
                    .join("Programs")
                    .join("navigraph-hub")
                    .join("Navigraph Hub.exe"),
            );
        }
        if let Ok(appdata) = std::env::var("APPDATA") {
            v.push(
                std::path::Path::new(&appdata)
                    .join(r"Microsoft\Windows\Start Menu\Programs\Navigraph Hub\Navigraph Hub.lnk"),
            );
        }
        v
    };
    candidates
        .into_iter()
        .find(|p| p.exists())
        .map(|p| p.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn navigraph_release_notes_give_the_newest_revision() {
        let notes = "<p>AIRAC 2612 Revision 3 (2026-11-30): adjustment of the glideslope elevations.</p>            <p>History:</p><p>AIRAC 2612 Revision 2 (2026-11-29): skipped<br>            AIRAC 2611 Revision 3 (2026-11-01): Glideslope tweaked</p>";
        let r = super::newest_revision(notes).unwrap();
        assert_eq!((r.cycle.as_str(), r.revision, r.date.as_str()), ("2612", 3, "2026-11-30"));
        // A skipped revision is never offered; an unknown format gives nothing.
        let only_skipped = "AIRAC 2612 Revision 4 (2026-12-01): skipped AIRAC 2612 Revision 3 (2026-11-30): fix";
        assert_eq!(super::newest_revision(only_skipped).unwrap().revision, 3);
        assert_eq!(super::newest_revision("<p>Nothing here</p>"), None);
        // Only a newer revision of the installed cycle counts.
        assert!(super::revision_update("2612", Some(1), Some(r.clone())).is_some());
        assert!(super::revision_update("2612", Some(3), Some(r.clone())).is_none());
        assert!(super::revision_update("2611", Some(1), Some(r.clone())).is_none());
        assert!(super::revision_update("2612", None, Some(r)).is_none());
    }

    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    /// Official effective dates (ICAO AIRAC calendar).
    const KNOWN: &[(&str, (i32, u32, u32))] = &[
        ("2001", (2020, 1, 2)),
        ("2014", (2020, 12, 31)), // 14-cycle year
        ("2101", (2021, 1, 28)),
        ("2301", (2023, 1, 26)),
        ("2313", (2023, 12, 28)),
        ("2401", (2024, 1, 25)),
        ("2501", (2025, 1, 23)),
        ("2513", (2025, 12, 25)),
        ("2601", (2026, 1, 22)),
        ("2609", (2026, 9, 3)),
        ("2610", (2026, 10, 1)),
        ("2611", (2026, 10, 29)),
        ("2613", (2026, 12, 24)),
        ("2701", (2027, 1, 21)),
    ];

    #[test]
    fn effective_dates_match_official_calendar() {
        for (cycle, (y, m, day)) in KNOWN {
            assert_eq!(cycle_effective_date(cycle), Some(d(*y, *m, *day)), "{cycle}");
            // Round trip: the effective day and the previous one fall in the correct cycle.
            assert_eq!(airac_for(d(*y, *m, *day)).0, *cycle, "{cycle} the effective day");
            assert_ne!(airac_for(d(*y, *m, *day) - Duration::days(1)).0, *cycle);
        }
    }

    #[test]
    fn invalid_cycles_are_rejected() {
        for bad in ["2615", "2614", "0000", "2600", "26", "abcd", "0001"] {
            assert_eq!(cycle_effective_date(bad), None, "{bad}");
        }
    }

    #[test]
    fn manifests_give_cycle_and_revision() {
        let tmp = tempfile::tempdir().unwrap();
        let m = tmp.path().join("manifest.json");
        let read = |json: &str| {
            std::fs::write(&m, json).unwrap();
            read_manifest(&m)
        };
        assert_eq!(read(r#"{"title":"AIRAC Cycle 2612 rev.1","package_version":"0.1.0"}"#), Some(("2612".into(), Some(1))));
        assert_eq!(read(r#"{"title":"Fixedwing","package_version":"26.12.2"}"#), Some(("2612".into(), Some(2))));
        assert_eq!(read(r#"{"title":"AIRAC Cycle 2610","package_version":"0.1.0"}"#), Some(("2610".into(), None)));
        assert_eq!(read(r#"{"title":"AIRAC Cycle Base","package_version":"0.1.0"}"#), None);
    }

    #[test]
    fn hub_log_gives_each_addon_navdata() {
        let log = r"[2026-10-30 20:00:00.000] [info]  [ExtractionManager] File: C:\Hub\downloads\5857e866-9bc3-4a52-ac6c-a83c61998faa_pmdg-aircraft-workfolder-2611-r2.7z
[2026-11-25 20:56:24.666] [info]  [ExtractionManager] Removing temp file: C:\Hub\downloads\5857e866-9bc3-4a52-ac6c-a83c61998faa_pmdg-aircraft-workfolder-2611-r4.7z
[2026-11-25 20:56:25.048] [info]  [ExtractionManager] File: C:\Hub\downloads\fb38e0f5-60f2-40c0-9c3b-f8d0ad359309_pmdg-aircraft-workfolder-2611-r4.7z
[2026-11-25 20:56:29.251] [info]  [ExtractionManager] File: C:\Hub\downloads\e95663ea-c153-4feb-bade-116466266a8b_active-sky-2611-r2.7z
[2026-11-26 16:21:30.752] [info]  [ExtractionManager] File: C:\Hub\downloads\b865c0b0-dbac-4b89-900b-db7f2dec6ec2_ifly-aircraft-737max8_2024-2612-r1.7z
[2026-11-26 16:21:32.382] [info]  [ExtractionManager] File: C:\Hub\downloads\70eff3c5-bcf7-4c77-b478-f0f211342177_pmdg-aircraft-workfolder-2612-r1.7z
[2026-05-01 10:00:00.000] [info]  [ExtractionManager] File: C:\Hub\downloads\70eff3c5-bcf7-4c77-b478-f0f211342177_fslabs-2605-r1.7z";
        let got = addons_from_log(log, d(2026, 11, 28));
        let view: Vec<(&str, &str, u32, bool)> =
            got.iter().map(|a| (a.name.as_str(), a.cycle.as_str(), a.revision, a.behind)).collect();
        assert_eq!(
            view,
            [("Active Sky", "2611", 2, true), ("iFly", "2612", 1, false), ("PMDG", "2612", 1, false)],
            "the last install per format; FSLabs is too old to list"
        );
    }

    #[test]
    fn update_flag_follows_effective_dates() {
        // 2610 installed (arrived on 27/09): no notice until 29/10.
        assert!(!evaluate(d(2026, 9, 27), "2610").2, "installed before becoming effective");
        assert!(!evaluate(d(2026, 10, 18), "2610").2);
        assert!(!evaluate(d(2026, 10, 28), "2610").2, "the eve of 2611");
        assert!(evaluate(d(2026, 10, 29), "2610").2, "the same day as 2611");
        // 2609 installed: the notice starts EXACTLY on 01/10, not before.
        assert!(!evaluate(d(2026, 9, 30), "2609").2);
        assert!(evaluate(d(2026, 10, 1), "2609").2);
        // Year crossing.
        assert!(evaluate(d(2027, 1, 21), "2613").2);
        assert!(!evaluate(d(2027, 1, 20), "2613").2);
        // Next cycle.
        let (_, _, _, next, next_eff) = evaluate(d(2026, 10, 18), "2610");
        assert_eq!((next.as_str(), next_eff), ("2611", d(2026, 10, 29)));
    }
}
