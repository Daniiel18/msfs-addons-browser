//! (16/11) What PMDG requires for SimFleet to use its SDK.
//!
//!   · Its EULA (1.t): an app that uses the SDK has to show it and the user
//!     has to accept it manually. It is read from PMDG's own installation (it is not
//!     distributed with SimFleet) and, without accepting it, no PMDG is touched.
//!   · Its options: the CDU only publishes its screen with
//!     `EnableCDUBroadcast.<n>=1` in the `[SDK]` section of `737_Options.ini` /
//!     `777_Options.ini`. SimFleet adds it with the simulator closed (the aircraft
//!     reads the file on loading), saving a copy first.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::Utc;
use serde::Serialize;
use sqlx::SqlitePool;

const EULA_SETTING: &str = "pmdg_eula_accepted";
const EULA_FILE: &str = "END-USER SOFTWARE LICENSE AGREEMENT.txt";
const BACKUP_EXT: &str = "simfleet-backup";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    B737,
    B777,
}

impl Model {
    pub const ALL: [Model; 2] = [Model::B737, Model::B777];

    fn packages(self) -> &'static [&'static str] {
        match self {
            Model::B737 => &["pmdg-aircraft-736", "pmdg-aircraft-737", "pmdg-aircraft-738", "pmdg-aircraft-739"],
            Model::B777 => &["pmdg-aircraft-77er", "pmdg-aircraft-77f", "pmdg-aircraft-77l", "pmdg-aircraft-77w"],
        }
    }

    fn options_file(self) -> &'static str {
        match self {
            Model::B737 => "737_Options.ini",
            Model::B777 => "777_Options.ini",
        }
    }
}

// ---------------------------------------------------------------------------
// EULA
// ---------------------------------------------------------------------------

/// Date when the user accepted PMDG's EULA, if they accepted it.
pub async fn eula_accepted_at(pool: &SqlitePool) -> Option<String> {
    sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?1")
        .bind(EULA_SETTING)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .filter(|v| !v.is_empty())
}

pub async fn accept_eula(pool: &SqlitePool) -> Result<()> {
    crate::settings_kv::set(pool, EULA_SETTING, &Utc::now().to_rfc3339()).await?;
    tracing::info!(target: "mx", "PMDG EULA accepted by the user");
    Ok(())
}

/// The EULA as it comes with the installed PMDG.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Eula {
    /// Package it was read from (`pmdg-aircraft-738`).
    pub package: String,
    pub text: String,
}

/// Reads the EULA from the `Documentation` folder of the first PMDG found,
/// in Community or among the Marketplace packages.
pub fn eula() -> Option<Eula> {
    let mut roots: Vec<PathBuf> = crate::community::detect_all_community_folders()
        .unwrap_or_default()
        .into_iter()
        .map(|c| PathBuf::from(c.path))
        .collect();
    roots.extend(crate::community::secondary_community_folders());
    roots.extend(crate::community::official_package_folders());
    for root in roots {
        for model in Model::ALL {
            for pkg in model.packages() {
                let file = root.join(pkg).join("Documentation").join(EULA_FILE);
                if let Ok(bytes) = std::fs::read(&file) {
                    let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
                    if !text.trim().is_empty() {
                        return Some(Eula { package: pkg.to_string(), text });
                    }
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// EnableCDUBroadcast
// ---------------------------------------------------------------------------

/// `WASM\…` / `Packages` folders where PMDG keeps its `work`. In the
/// test environment only a fake one (`SIMFLEET_PMDG_WORK_ROOT`): never the real ones.
pub(crate) fn work_roots() -> Vec<PathBuf> {
    if crate::test_env::is_active() {
        return std::env::var_os("SIMFLEET_PMDG_WORK_ROOT").map(PathBuf::from).into_iter().collect();
    }
    crate::community::addon_work_roots_all()
}

/// Options files of that PMDG across all the simulator's profiles.
pub fn options_files(model: Model) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in work_roots() {
        for pkg in model.packages() {
            let file = root.join(pkg).join("work").join(model.options_file());
            if file.is_file() {
                out.push(file);
            }
        }
    }
    out
}

/// The file with `EnableCDUBroadcast.<cdu>=1` in `[SDK]`, or `None` if it already has it.
fn with_cdu_broadcast(content: &str, cdu: u8) -> Option<String> {
    let nl = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let key = format!("EnableCDUBroadcast.{cdu}");
    let line = format!("{key}=1");
    let mut lines: Vec<String> = content.lines().map(String::from).collect();
    let header = lines.iter().position(|l| l.trim().eq_ignore_ascii_case("[SDK]"));
    match header {
        Some(h) => {
            let end = lines[h + 1..].iter().position(|l| l.trim_start().starts_with('[')).map_or(lines.len(), |i| h + 1 + i);
            let existing = (h + 1..end).find(|i| {
                lines[*i].split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(&key))
            });
            match existing {
                Some(i) if lines[i].split_once('=').is_some_and(|(_, v)| v.trim() == "1") => return None,
                Some(i) => lines[i] = line,
                None => lines.insert(h + 1, line),
            }
        }
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("[SDK]".into());
            lines.push(line);
        }
    }
    let mut out = lines.join(nl);
    if content.ends_with('\n') {
        out.push_str(nl);
    }
    Some(out)
}

/// Adds the line if missing; first saves a copy (the first time). `true` if it wrote.
pub fn ensure_cdu_broadcast(path: &Path, cdu: u8) -> Result<bool> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let content = String::from_utf8(bytes).with_context(|| format!("{} is not UTF-8 text", path.display()))?;
    let Some(updated) = with_cdu_broadcast(&content, cdu) else { return Ok(false) };
    let backup = path.with_extension(format!("ini.{BACKUP_EXT}"));
    if !backup.exists() {
        std::fs::copy(path, &backup).with_context(|| format!("copying {}", path.display()))?;
    }
    std::fs::write(path, updated).with_context(|| format!("writing {}", path.display()))?;
    tracing::info!(target: "mx", "EnableCDUBroadcast.{cdu}=1 added to {} (backup in {})", path.display(), backup.display());
    Ok(true)
}

/// Is the simulator (2020 or 2024) open? The real one, also in tests.
pub fn sim_open() -> bool {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::new());
    sys.processes().values().any(|p| {
        let name = p.name().to_string_lossy().to_lowercase();
        name == "flightsimulator.exe" || name == "flightsimulator2024.exe"
    })
}

/// With the simulator closed: enables CDU `cdu` in the options of all the
/// installed PMDGs. Returns the changed files.
pub fn ensure_all(cdu: u8) -> Vec<PathBuf> {
    if sim_open() {
        return Vec::new();
    }
    let mut changed = Vec::new();
    for model in Model::ALL {
        for file in options_files(model) {
            match ensure_cdu_broadcast(&file, cdu) {
                Ok(true) => changed.push(file),
                Ok(false) => {}
                Err(e) => tracing::warn!(target: "mx", "PMDG options: {e:#}"),
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_is_added_once_to_the_sdk_section() {
        // No [SDK] section: it is added at the end.
        let ini = "[IRS]\r\nIRS_QuickAlign=1\r\n";
        let out = with_cdu_broadcast(ini, 1).unwrap();
        assert_eq!(out, "[IRS]\r\nIRS_QuickAlign=1\r\n\r\n[SDK]\r\nEnableCDUBroadcast.1=1\r\n");
        assert!(with_cdu_broadcast(&out, 1).is_none(), "already set: not touched");

        // With [SDK] and other lines: it goes right below and doesn't touch the rest.
        let ini = "[SDK]\nEnableDataBroadcast=1\n\n[IRS]\nIRS_QuickAlign=1\n";
        let out = with_cdu_broadcast(ini, 1).unwrap();
        assert_eq!(out, "[SDK]\nEnableCDUBroadcast.1=1\nEnableDataBroadcast=1\n\n[IRS]\nIRS_QuickAlign=1\n");

        // Set to 0: becomes 1. Another CDU's does not count.
        let ini = "[SDK]\nEnableCDUBroadcast.0=1\nenablecdubroadcast.1 = 0\n";
        assert_eq!(with_cdu_broadcast(ini, 1).unwrap(), "[SDK]\nEnableCDUBroadcast.0=1\nEnableCDUBroadcast.1=1\n");
        assert!(with_cdu_broadcast("[SDK]\nEnableCDUBroadcast.1 = 1\n", 1).is_none());
        // CDU 1's line in another section is not valid.
        let ini = "[Other]\nEnableCDUBroadcast.1=1\n[SDK]\n";
        assert_eq!(with_cdu_broadcast(ini, 1).unwrap(), "[Other]\nEnableCDUBroadcast.1=1\n[SDK]\nEnableCDUBroadcast.1=1\n");
    }

    #[test]
    fn the_file_is_backed_up_before_the_first_change() {
        let dir = tempfile::tempdir().unwrap();
        let ini = dir.path().join("737_Options.ini");
        std::fs::write(&ini, "[IRS]\r\nIRS_QuickAlign=1\r\n").unwrap();
        assert!(ensure_cdu_broadcast(&ini, 1).unwrap());
        let backup = dir.path().join("737_Options.ini.simfleet-backup");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "[IRS]\r\nIRS_QuickAlign=1\r\n");
        assert!(std::fs::read_to_string(&ini).unwrap().contains("[SDK]\r\nEnableCDUBroadcast.1=1"));
        // Already there: it neither writes nor overwrites the copy.
        assert!(!ensure_cdu_broadcast(&ini, 1).unwrap());
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "[IRS]\r\nIRS_QuickAlign=1\r\n");
    }
}
