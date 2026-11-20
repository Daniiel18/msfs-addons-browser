//! (v5.1.0) Active MSFS version chosen by the user.
//!
//! Affects:
//!   · The SceneryAddons catalog filter (show 2020 addons
//!     vs 2024 according to the chosen version).
//!   · The preference when detecting the Community folder (2020 vs 2024).
//!
//! It is a global atomic flag so any module can read it without
//! passing state around everywhere. It is initialized at startup from the
//! `pref_sim_version` setting and updated when the user
//! changes it in Settings (which asks for a restart to reapply everything).

use std::sync::atomic::{AtomicU8, Ordering};

/// 0 = MSFS 2020 (default), 1 = MSFS 2024.
static SIM: AtomicU8 = AtomicU8::new(0);

/// Sets the version from a setting string (`"msfs2024"` / `"2024"`
/// → 2024; anything else → 2020).
pub fn set_from_str(value: &str) {
    let v = value.to_lowercase();
    let code = if v.contains("2024") { 1 } else { 0 };
    SIM.store(code, Ordering::Relaxed);
}

/// `true` if the active version is MSFS 2024.
pub fn is_2024() -> bool {
    SIM.load(Ordering::Relaxed) == 1
}

/// Short label of the active version.
pub fn label() -> &'static str {
    if is_2024() {
        "MSFS 2024"
    } else {
        "MSFS 2020"
    }
}
