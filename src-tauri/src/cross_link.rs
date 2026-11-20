//! (v6 #1) Cross-linking MSFS 2020 ↔ 2024 via NTFS junctions.
//!
//! When the user has **both** MSFS versions installed and downloads a
//! scenery labeled "MSFS 2020/2024", after installing it in the Community of
//! the ACTIVE version we offer to create a *junction* (directory symlink) in
//! the Community of the OTHER version. This way the same package shows up in both sims
//! without duplicating GBs on disk: the junction just points to the original folder.
//!
//! We use `mklink /J` (junction) instead of
//! [`std::os::windows::fs::symlink_dir`] on purpose: the junction does NOT require
//! administrator privileges or "Developer Mode" enabled, whereas the directory
//! symlink does. For our case (linking folders on the same
//! machine) the junction is functionally identical.

use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::community;
use crate::install::InstalledPackage;

/// A freshly installed package, candidate to be linked in the other Community.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrossLinkPkg {
    /// Name of the package folder inside Community (it will be the junction's
    /// name at the destination).
    pub name: String,
    /// Absolute path of the installed package (the junction's source).
    pub source_path: String,
}

/// Cross-link offer the backend emits to the frontend after an installation.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrossLinkOffer {
    /// `"msfs2020"` | `"msfs2024"`: the OTHER version (the link's destination).
    pub other_version: String,
    /// Readable label for the modal (`"MSFS 2020"` / `"MSFS 2024"`).
    pub other_label: String,
    /// Destination Community folder where the junctions will be created.
    pub other_community: String,
    /// Packages to link.
    pub packages: Vec<CrossLinkPkg>,
}

/// Does the addon's title indicate dual 2020 + 2024 compatibility?
/// SceneryAddons labels the posts as "MSFS 2020", "MSFS 2024" or
/// "MSFS 2020/2024"; only those that mention BOTH years can be linked.
pub fn is_dual_compat(title: &str) -> bool {
    let t = title.to_lowercase();
    t.contains("2020") && t.contains("2024")
}

/// (v7.2.3) `minimum_game_version` threshold that separates the version tracks of the
/// two sims. MSFS **2020** runs at ~1.10–1.40; MSFS **2024** started at 1.0 and
/// today is around ~1.6 (seen in real manifests: Fenix A320 = "1.39.9" in the 2020
/// build vs "1.6.34" in the 2024 build). So `major==1 && minor < 10` ⇒ the
/// package was COMPILED for 2024 (2024 track), and therefore does NOT load in 2020.
/// Heuristic: it can fail with VERY old 2020 addons (1.7–1.9); those
/// would be marked as "2024 only" and linking them to 2020 would not be offered.
const MSFS2024_MINOR_CEILING: u32 = 10;

/// Reads `minimum_game_version` from the package's `manifest.json` and returns
/// `(major, minor)`. None if there is no manifest or it cannot be parsed.
fn read_min_game_version(pkg_path: &str) -> Option<(u32, u32)> {
    let manifest = Path::new(pkg_path).join("manifest.json");
    let raw = std::fs::read_to_string(manifest).ok()?;
    let json: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let v = json.get("minimum_game_version")?.as_str()?;
    let mut parts = v.trim().split('.');
    let major: u32 = parts.next()?.trim().parse().ok()?;
    let minor: u32 = parts.next().unwrap_or("0").trim().parse().ok()?;
    Some((major, minor))
}

/// Was this package COMPILED natively for MSFS 2024 (and therefore does NOT
/// load in MSFS 2020)? It is decided by the `minimum_game_version` track. If there
/// is no data, we return `false` (we assume compatible: the junction is
/// reversible and the user decides in the modal).
pub fn is_msfs2024_native_pkg(pkg_path: &str) -> bool {
    match read_min_game_version(pkg_path) {
        Some((1, minor)) => minor < MSFS2024_MINOR_CEILING,
        _ => false,
    }
}

/// Builds a cross-link offer IF:
///   · both 2020 **and** 2024 are installed, and
///   · `compat_label` marks dual compatibility, and
///   · there is at least one package and the other version's Community is located.
///
/// `compat_label` must be the simulator compatibility label (the `simulator`
/// field, e.g. "MSFS 2020/2024"), NOT the addon's clean name: the latter does not
/// mention the years and would make the offer never fire.
///
/// Returns `None` in any other case (nothing is offered).
pub fn build_offer(compat_label: &str, packages: &[InstalledPackage]) -> Option<CrossLinkOffer> {
    if packages.is_empty() || !is_dual_compat(compat_label) {
        return None;
    }
    let pkgs = packages
        .iter()
        .map(|p| CrossLinkPkg {
            name: p.name.clone(),
            source_path: p.install_path.clone(),
        })
        .collect();
    build_offer_inner(pkgs)
}

/// (v6.1 #37) Variant for drag&drop + flightsim.to downloads (via drop):
/// dropped files do NOT carry a SceneryAddons compatibility label,
/// so we deduce it from the `minimum_game_version` of the `manifest.json` itself.
///
/// (v7.2.3) The OTHER Community (the link's destination) = the one that is NOT the active one.
/// MSFS 2024 is BACKWARD-COMPATIBLE with 2020 addons, but MSFS 2020 does NOT load
/// native 2024 addons. That is why, if the destination is 2020, we EXCLUDE from
/// the offer the packages compiled for 2024 (they would not load there). If the destination
/// is 2024, all are offered (2020 ones work in 2024). For a
/// flightsim.to addon this respects the sim the user downloaded the build for.
///
/// `install_paths` are absolute paths of the packages just installed in the
/// active Community; the junction's name is derived from the last component.
pub fn build_offer_for_paths(install_paths: &[String]) -> Option<CrossLinkOffer> {
    let other_is_2020 = crate::sim::is_2024();
    let pkgs: Vec<CrossLinkPkg> = install_paths
        .iter()
        .filter_map(|p| {
            // 2020 destination + native 2024 package → don't offer it (it doesn't load).
            if other_is_2020 && is_msfs2024_native_pkg(p) {
                tracing::info!(
                    target: "cross_link",
                    "skipping cross-link to 2020 for native 2024 package: {}",
                    p
                );
                return None;
            }
            let name = Path::new(p).file_name()?.to_string_lossy().into_owned();
            Some(CrossLinkPkg {
                name,
                source_path: p.clone(),
            })
        })
        .collect();
    if pkgs.is_empty() {
        return None;
    }
    build_offer_inner(pkgs)
}

/// Shared core: requires 2020 **and** 2024 installed + locating the
/// OTHER version's Community. It builds the offer with the given packages.
fn build_offer_inner(packages: Vec<CrossLinkPkg>) -> Option<CrossLinkOffer> {
    if packages.is_empty() {
        return None;
    }
    let (has2020, has2024) = community::detect_installed_sims();
    if !(has2020 && has2024) {
        return None;
    }

    // The OTHER version = the one that is NOT the active one.
    let active_is_2024 = crate::sim::is_2024();
    let (other_token, other_version, other_label) = if active_is_2024 {
        ("2020", "msfs2020", "MSFS 2020")
    } else {
        ("2024", "msfs2024", "MSFS 2024")
    };

    let all = community::detect_all_community_folders().ok()?;
    // We prefer a Community of the other version that EXISTS; if none, the first
    // of that version (we will create it when linking).
    let other = all
        .iter()
        .find(|c| c.variant.contains(other_token) && c.exists)
        .or_else(|| all.iter().find(|c| c.variant.contains(other_token)))?;

    Some(CrossLinkOffer {
        other_version: other_version.to_string(),
        other_label: other_label.to_string(),
        other_community: other.path.clone(),
        packages,
    })
}

/// Result of creating the junctions.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrossLinkResult {
    /// Packages linked successfully.
    pub linked: Vec<String>,
    /// Packages that already existed at the destination (they are respected, not touched).
    pub skipped: Vec<String>,
    /// Failures as `"name: reason"`.
    pub failed: Vec<String>,
}

/// Creates NTFS junctions in `other_community` pointing to each `source_path`.
/// The link's name is the package's name. It overwrites nothing: if the
/// destination already exists, it is skipped.
pub fn create_junctions(other_community: &str, packages: &[CrossLinkPkg]) -> CrossLinkResult {
    let mut linked = Vec::new();
    let mut skipped = Vec::new();
    let mut failed = Vec::new();

    let base = Path::new(other_community);
    if let Err(e) = std::fs::create_dir_all(base) {
        for p in packages {
            failed.push(crate::tr!("crossLink.destCreateFailed", name = p.name, e = e));
        }
        return CrossLinkResult {
            linked,
            skipped,
            failed,
        };
    }

    for p in packages {
        let link = base.join(&p.name);
        if link.exists() {
            // Something with that name already exists (real folder or previous junction).
            skipped.push(p.name.clone());
            continue;
        }
        if !Path::new(&p.source_path).is_dir() {
            failed.push(crate::tr!("crossLink.sourceMissing", name = p.name));
            continue;
        }
        match make_junction(&link, Path::new(&p.source_path)) {
            Ok(()) => linked.push(p.name.clone()),
            Err(e) => failed.push(format!("{}: {e}", p.name)),
        }
    }

    CrossLinkResult {
        linked,
        skipped,
        failed,
    }
}

#[cfg(windows)]
fn make_junction(link: &Path, target: &Path) -> anyhow::Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    // CREATE_NO_WINDOW: avoids the flash of a console when invoking cmd.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let link_s = link.to_string_lossy();
    let target_s = target.to_string_lossy();
    // (v7) Anti command-injection: `cmd /C mklink` RE-PARSES its arguments,
    // so a folder name with shell metacharacters (& | < > ^ " %)
    // would execute arbitrary commands (e.g. a folder `addon & calc`). We
    // reject them; they do not appear in valid MSFS package names.
    let bad = |c: char| matches!(c, '&' | '|' | '<' | '>' | '^' | '"' | '%');
    if link_s.contains(bad) || target_s.contains(bad) {
        anyhow::bail!("{}", crate::tr!("crossLink.badJunctionChars", path = link.display()));
    }
    let out = Command::new("cmd")
        .args(["/C", "mklink", "/J", &link_s, &target_s])
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let std_out = String::from_utf8_lossy(&out.stdout);
        anyhow::bail!("{}", crate::tr!("crossLink.mklinkFailed", err = err.trim(), out = std_out.trim()));
    }
}

#[cfg(not(windows))]
fn make_junction(link: &Path, target: &Path) -> anyhow::Result<()> {
    std::os::unix::fs::symlink(target, link)?;
    Ok(())
}
