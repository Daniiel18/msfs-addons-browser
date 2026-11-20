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
fn detect_navigraph_cycle() -> Option<String> {
    let folders = crate::community::detect_all_community_folders().ok()?;
    let prefer = if crate::sim::is_2024() { "2024" } else { "2020" };
    let mut found: Vec<(bool, String)> = Vec::new();
    for f in folders.iter().filter(|f| f.exists) {
        let Ok(rd) = std::fs::read_dir(&f.path) else {
            continue;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if !name.starts_with("navigraph-nav") {
                continue;
            }
            if let Some(c) = read_manifest_cycle(&e.path().join("manifest.json")) {
                found.push((f.variant.contains(prefer), c));
            }
        }
    }
    let newest = |preferred_only: bool| {
        found
            .iter()
            .filter(|(p, _)| *p || !preferred_only)
            .filter_map(|(_, c)| cycle_effective_date(c).map(|d| (d, c.clone())))
            .max()
            .map(|(_, c)| c)
    };
    newest(true).or_else(|| newest(false))
}

/// Reads the cycle from the manifest of a Navigraph navdata package:
/// `"title": "AIRAC Cycle 2610 rev.1"` or, failing that, `"package_version": "26.10.1"`.
/// Discards whatever is not a real cycle (the base package says
/// "AIRAC Cycle Base" / "0.1.0").
fn read_manifest_cycle(path: &Path) -> Option<String> {
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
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
    let detected = tokio::task::spawn_blocking(detect_navigraph_cycle)
        .await
        .ok()
        .flatten();
    let (installed, installed_source) = match detected {
        Some(c) => {
            // Keeps the manual mark aligned with reality.
            let _ = save_installed(&state.db, &c).await;
            (c, "navigraph")
        }
        None => (read_installed(&state.db, &latest_now, today).await, "manual"),
    };
    let (latest_cycle, eff, has_update, next_cycle, next_eff) = evaluate(today, &installed);
    Ok(AiracUpdateInfo {
        installed_cycle: installed,
        latest_cycle,
        effective_date: eff.format("%Y-%m-%d").to_string(),
        has_update,
        installed_source,
        next_cycle,
        next_effective_date: next_eff.format("%Y-%m-%d").to_string(),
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
