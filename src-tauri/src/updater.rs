//! Update check against GitHub Releases.
//!
//! Deliberate decision: we do **not** use `tauri-plugin-updater`. That plugin
//! requires signing the binaries with a private key and publishing a signed
//! manifest next to each release. For a project that does not yet have a
//! release pipeline (this one is distributed as a hand-made NSIS/MSIX)
//! it is overkill.
//!
//! Instead we read `https://api.github.com/repos/{owner}/{repo}/releases/latest`,
//! compare `tag_name` with `CARGO_PKG_VERSION`, and if there is a new
//! version we return to the frontend the `tag_name`, the notes (`body`,
//! which GitHub stores as Markdown) and the URL of the first Windows
//! asset. The UI shows a banner; the user decides whether to open the
//! release page in the browser.
//!
//! This can migrate to the official plugin once a pipeline exists; for
//! now, version comparison + URL is enough.

use semver::Version;
use serde::{Deserialize, Serialize};

/// Owner/repo of the project. Kept in code and not in a setting
/// because the update URL is not something the user should be able
/// to change — and because it is read before the UI exists.
///
/// If the repo moves, this constant is updated and recompiled.
const OWNER_REPO: &str = "Daniiel18/msfs-addons-browser";

const UA: &str = "SimFleet/9.0 (+https://github.com/Daniiel18/msfs-addons-browser)";

/// Maximum acceptable time for the version query to block the
/// home screen. Raised from 8s → 20s in v0.1.12 because some
/// users reported that GitHub took ~12s to respond from their
/// network and the app silently said "no update".
const TIMEOUT_SECS: u64 = 20;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    /// Current app version (from `Cargo.toml`).
    pub current_version: String,
    /// Latest version published on GitHub.
    pub latest_version: String,
    /// URL for the user to open the release page.
    pub release_url: String,
    /// URL of the first Windows asset (.exe / .msi / .msix). May be
    /// `None` if the release does not have binaries uploaded yet.
    pub asset_url: Option<String>,
    /// Release notes as they come from GitHub (Markdown).
    pub notes_markdown: String,
    /// Publication date (ISO-8601).
    pub published_at: Option<String>,
}

// Bug fix v0.1.13: do NOT use `rename_all = "camelCase"` — GitHub's REST
// API returns its fields in **snake_case** (tag_name,
// html_url, browser_download_url, etc). The rename forced serde to
// look for `browserDownloadUrl` (camelCase), which NEVER appears in the
// response, and the parse failed with "missing field
// `browserDownloadUrl` at line 1 column 3244". Without the rename, the
// Rust field names (already snake_case) match the JSON directly.
#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

/// Queries the GitHub API. Returns `Some(info)` only if the latest
/// **published** release (not draft or pre-release) has a version
/// strictly greater than the current one; any other case (same tag,
/// lower tag, malformed tag, HTTP error) → `None`.
///
/// Network errors are logged but not propagated to the frontend so that
/// starting offline does not show the user a confusing red message.
pub async fn check_latest(http: &reqwest::Client) -> anyhow::Result<Option<UpdateInfo>> {
    let url = format!("https://api.github.com/repos/{}/releases/latest", OWNER_REPO);
    tracing::info!("updater: querying {}", url);

    let resp = http
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", UA)
        .header("X-GitHub-Api-Version", "2022-11-28")
        .timeout(std::time::Duration::from_secs(TIMEOUT_SECS))
        .send()
        .await?;

    if !resp.status().is_success() {
        // 404 when there are no published releases yet — a normal case in
        // a freshly uploaded project. It is not a real error, just "no
        // update".
        tracing::debug!("updater: github returned {}", resp.status());
        return Ok(None);
    }

    let release: GhRelease = resp.json().await?;
    if release.draft || release.prerelease {
        tracing::debug!("updater: latest release is draft/pre-release, ignoring");
        return Ok(None);
    }

    let current = env!("CARGO_PKG_VERSION");
    let latest_str = release.tag_name.trim_start_matches('v');

    let current_v = match Version::parse(current) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("updater: cannot parse current version '{}': {}", current, e);
            return Ok(None);
        }
    };
    let latest_v = match Version::parse(latest_str) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(
                "updater: cannot parse remote tag '{}': {}",
                release.tag_name,
                e
            );
            return Ok(None);
        }
    };

    tracing::info!(
        target: "updater",
        "updater: current={} latest={} → update={}",
        current,
        latest_str,
        latest_v > current_v
    );
    if latest_v <= current_v {
        tracing::info!(
            target: "updater",
            "updater: you are already on the latest version, no update offered"
        );
        return Ok(None);
    }

    // Simple heuristic for the Windows asset: we prioritize `.msix`
    // (preferred on Windows 11), then `.msi`, then `.exe`. If the
    // release has none, asset_url stays None and the UI
    // offers only "open page".
    let asset_url = pick_windows_asset(&release.assets);

    Ok(Some(UpdateInfo {
        current_version: current.to_string(),
        latest_version: latest_str.to_string(),
        release_url: release.html_url,
        asset_url,
        notes_markdown: release.body.unwrap_or_default(),
        published_at: release.published_at,
    }))
}

/// Fetches a specific release by its tag (e.g. "v8.4.1").
/// Returns the Windows asset URL and the release page URL.
pub async fn fetch_release_by_tag(
    http: &reqwest::Client,
    tag: &str,
) -> anyhow::Result<Option<(String, Option<String>)>> {
    let url = format!(
        "https://api.github.com/repos/{}/releases/tags/{}",
        OWNER_REPO, tag
    );
    tracing::info!(target: "updater", "rollback: querying {}", url);

    let resp = http
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", UA)
        .header("X-GitHub-Api-Version", "2022-11-28")
        .timeout(std::time::Duration::from_secs(TIMEOUT_SECS))
        .send()
        .await?;

    if !resp.status().is_success() {
        tracing::warn!(target: "updater", "rollback: github returned {}", resp.status());
        return Ok(None);
    }

    let release: GhRelease = resp.json().await?;
    let asset_url = pick_windows_asset(&release.assets);
    Ok(Some((release.html_url, asset_url)))
}

/// Picks the preferred Windows asset. **Order matters**:
///
///   1. `.exe` (NSIS) — preferred because:
///      · Supports per-user install without admin (Tauri default).
///      · Replaces the running `.exe` using Restart Manager.
///      · Tauri configures it to relaunch the app post-install.
///   2. `.msix` — rarely used, MS Store apps.
///   3. `.msi` — last resort. **NOT recommended** because
///      `msiexec /quiet` installs fine but does NOT relaunch the app, and
///      the user reported (log v0.1.13→v0.1.14) that after
///      `exit(0)` the app disappeared and did not reopen.
fn pick_windows_asset(assets: &[GhAsset]) -> Option<String> {
    let by_ext = |ext: &str| {
        assets
            .iter()
            .find(|a| a.name.to_lowercase().ends_with(ext))
            .map(|a| a.browser_download_url.clone())
    };
    by_ext(".exe")
        .or_else(|| by_ext(".msix"))
        .or_else(|| by_ext(".msi"))
}
