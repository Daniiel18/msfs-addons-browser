//! Reader of **GSX's in-sim menu** to fill in the gate when an
//! airport has no GSX profile.
//!
//! ## How GSX exposes the gate (verified in the panel's JS)
//!
//! GSX writes its menu to a plain text file on disk:
//!
//! ```text
//! <FSDT root>\MSFS\fsdreamteam-gsx-pro\html_ui\InGamePanels\FSDT_GSX_Panel\menu
//! ```
//!
//! (path via the registry `HKCU\Software\Fsdreamteam\root`). **Line 0 = the
//! menu's title**; lines 1..N = the options.
//!
//! BUT since GSX Pro ~4.0.x the **gate is NO LONGER in that file**. The
//! title (line 0) is just "Activate Services at \<airport\>", and the
//! gate ("Gate B 14") travels in a **separate string slot encoded in
//! LVars** (`L:FSDT_GSX_MENU_SUBTITLE_*`), which NEVER touches the disk — GSX
//! did this on purpose so that tools that parse `./menu`
//! keep seeing a single-line title.
//!
//! That is why here we combine two sources:
//!   · **`menu` file** → the TITLE, which says WHICH menu is open
//!     (we are only interested in the main one: "Activate Services at …").
//!   · **subtitle (LVar)** → the GATE, read/decoded by
//!     [`crate::sim_lvars`] straight through SimConnect and passed to
//!     [`gate_from_menu`].
//!
//! The file only has content while GSX's menu is open;
//! the watcher reads it while the aircraft is stopped on the ground.

use std::path::PathBuf;
use std::sync::OnceLock;

/// Relative path (from FSDT's root) of GSX's menu file.
const MENU_REL: &str =
    r"MSFS\fsdreamteam-gsx-pro\html_ui\InGamePanels\FSDT_GSX_Panel\menu";

/// Prefix (lowercase) of the title of GSX's **main** menu — the
/// only one whose subtitle is the gate the aircraft is assigned to. Other
/// menus ("Select Position at…", pushback, operator) have a different
/// subtitle and must NOT fill in the gate.
const TITLE_PREFIX: &str = "activate services at";

/// MSFS/GSX position type words. The gate/parking name
/// contains one of these as a token. It validates that the subtitle is
/// really a position and not something else.
const POSITION_KEYWORDS: &[&str] = &[
    "gate", "ramp", "parking", "stand", "apron", "dock", "cargo", "remote",
    "hangar", "mil", "military", "fuel", "pad", "tie", "vehicle",
];

/// Resolves **only once** the path to GSX's `menu` file via the Windows
/// registry. Cached in a `OnceLock`.
fn menu_path() -> Option<&'static PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(resolve_menu_path).as_ref()
}

#[cfg(target_os = "windows")]
fn resolve_menu_path() -> Option<PathBuf> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    // FSDT's installer stores the root in HKCU\Software\Fsdreamteam\root.
    let key = match hkcu.open_subkey(r"Software\Fsdreamteam") {
        Ok(k) => k,
        Err(_) => {
            tracing::info!(
                target: "gsx_menu",
                "FSDT no encontrado en el registro (HKCU\\Software\\Fsdreamteam) — \
                 GSX no instalado o instalado por otro usuario"
            );
            return None;
        }
    };
    let root: String = match key.get_value("root") {
        Ok(v) => v,
        Err(_) => return None,
    };
    if root.trim().is_empty() {
        return None;
    }
    let path = PathBuf::from(root).join(MENU_REL);
    tracing::info!(
        target: "gsx_menu",
        "menu file de GSX resuelto: {}",
        path.display()
    );
    Some(path)
}

#[cfg(not(target_os = "windows"))]
fn resolve_menu_path() -> Option<PathBuf> {
    None
}

/// Reads the **first line** (title) of GSX's menu file. `None`
/// if GSX is not there / the menu is closed (empty file).
pub fn read_title() -> Option<String> {
    let path = menu_path()?;
    // Cheap read: the file is a few hundred bytes.
    let content = std::fs::read_to_string(path).ok()?;
    let title = content.lines().next()?.trim().to_string();
    if title.is_empty() {
        None
    } else {
        Some(title)
    }
}

/// Does the title correspond to the main menu ("Activate Services at …")?
pub fn is_services_menu(title: &str) -> bool {
    title.trim().to_lowercase().starts_with(TITLE_PREFIX)
}

/// Combines title (file) + subtitle (LVar) → gate name.
///
/// Returns `Some("Gate B 14")` ONLY if the open menu is the main one
/// ("Activate Services at …") and the subtitle looks like a position. `None`
/// in any other case (menu closed, another menu, non-position subtitle).
pub fn gate_from_menu(subtitle: Option<&str>) -> Option<String> {
    let subtitle = subtitle?;
    let title = read_title()?;
    if !is_services_menu(&title) {
        return None;
    }
    clean_position(subtitle)
}

/// Normalizes and validates a string as a GSX position name. It collapses
/// spaces, discards empty / too-long ones, and requires it to contain a known
/// position type word. `pub(crate)` so it can be tested.
pub(crate) fn clean_position(raw: &str) -> Option<String> {
    let cleaned = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() || cleaned.len() > 40 {
        return None;
    }
    if !cleaned.split_whitespace().any(is_position_keyword) {
        return None;
    }
    Some(cleaned)
}

/// Is the token (stripped of punctuation) a position type word?
fn is_position_keyword(tok: &str) -> bool {
    let tl = tok
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    POSITION_KEYWORDS.contains(&tl.as_str())
}

#[cfg(test)]
mod tests {
    use super::{clean_position, is_services_menu};

    #[test]
    fn detects_services_menu() {
        assert!(is_services_menu(
            "Activate Services at MDSD/Las Americas International"
        ));
        assert!(is_services_menu("activate services at KATL/Atlanta"));
        assert!(!is_services_menu("Select Position at KATL/Atlanta"));
        assert!(!is_services_menu("Select pushback direction"));
        assert!(!is_services_menu(""));
    }

    #[test]
    fn cleans_gate_subtitle() {
        assert_eq!(
            clean_position("Gate B 14"),
            Some("Gate B 14".to_string())
        );
        assert_eq!(clean_position("Parking 30"), Some("Parking 30".to_string()));
        assert_eq!(
            clean_position("N Parking 6"),
            Some("N Parking 6".to_string())
        );
        assert_eq!(
            clean_position("  Gate   A1 "),
            Some("Gate A1".to_string())
        );
    }

    #[test]
    fn rejects_non_position_subtitle() {
        // Subtitles that are NOT a position (another menu) → None.
        assert_eq!(clean_position("Lufthansa"), None);
        assert_eq!(clean_position("Boeing 737"), None);
        assert_eq!(clean_position(""), None);
        assert_eq!(clean_position("   "), None);
    }
}
