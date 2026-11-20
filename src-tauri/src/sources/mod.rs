pub mod aerohub;
pub mod sceneryaddons;
pub mod simplaza;
pub mod skybound;

use async_trait::async_trait;
use scraper::{ElementRef, Selector};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Addon {
    pub id: String,
    pub source: String,
    pub title: String,
    pub developer: Option<String>,
    pub name: String,
    pub version: Option<String>,
    pub icao: Option<String>,
    pub simulator: String,
    pub page_url: String,
    pub download_methods: Vec<DownloadMethod>,
    /// Featured-image URL scraped from the source's search page. `None`
    /// when the theme doesn't expose a thumbnail for this post (or the
    /// selector missed it); the UI falls back to a placeholder icon.
    pub image_url: Option<String>,
    /// Publication date scraped from the source listing's `<time>`.
    /// ISO-8601 when it could be parsed; `None` when the
    /// element was not there or the `datetime` attribute was missing.
    pub released_at: Option<String>,
    /// (v8.3) Installation notes from the entry (aerohub: "Run Setup.exe",
    /// "paste the .zip in …"). `None` in sources that do not have them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadMethod {
    pub kind: DownloadKind,
    pub name: String,
    pub url: String,
    /// (v7) ADDITIONAL URLs of a multi-part file (part 2, 3, …). Empty
    /// for the normal single-file case. When it carries parts, `url` is
    /// part 1 and the embedded browser downloads all of them IN ORDER and joins them before
    /// installing (multi-volume RAR or 7z/zip concatenation). Only Skybound produces them
    /// today; it rides through the frontend without the frontend having to know it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
    /// (v7) The archive's password (Skybound states it on the addon's entry,
    /// e.g. "https://skybound.cx"). It is passed to the extraction so it does NOT ask
    /// for a key. It rides through the frontend like `parts`. `None` = no known key
    /// (the known passwords are still tried when extracting).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadKind {
    Torrent,
    Mirror,
    Direct,
}

/// (v7) Sorts the download methods putting first those that WORK in the
/// embedded browser (torrent with auto-install → modsfire → mixdrop → the rest) and
/// HIDES rapidgator: its anti-bot (Cloudflare) deliberately blocks the
/// embedded download to push premium, so it never completes. It is applied to the
/// methods of all sources before sending them to the frontend.
pub fn prioritize_methods(mut methods: Vec<DownloadMethod>) -> Vec<DownloadMethod> {
    methods.retain(|m| {
        let s = format!("{} {}", m.name, m.url).to_ascii_lowercase();
        !(s.contains("rapidgator") || s.contains("rg.to"))
    });
    methods.sort_by_key(|m| {
        if matches!(m.kind, DownloadKind::Torrent) {
            return 0u8;
        }
        let s = format!("{} {}", m.name, m.url).to_ascii_lowercase();
        if s.contains("modsfire") {
            1
        } else if s.contains("mixdrop") {
            2
        } else {
            3
        }
    });
    methods
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceDescriptor {
    pub id: String,
    pub name: String,
    pub home_url: String,
}

/// Result of a paginated browse of a source's catalog.
/// It includes the addons of the requested page + a `has_more` flag so
/// the frontend knows whether it is worth painting the "Next" button.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowsePage {
    pub addons: Vec<Addon>,
    pub page: usize,
    pub has_more: bool,
}

#[async_trait]
pub trait Source: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn home_url(&self) -> &'static str;

    async fn search(&self, query: &str) -> Result<Vec<Addon>, SourceError>;

    /// Walks the source's paginated catalog. `page` is 1-based —
    /// `1` corresponds to the home page. Sources that do not support browse
    /// may return `NotImplemented`; the frontend interprets it
    /// as "there is no catalog" and shows the search hint.
    async fn browse(&self, _page: usize) -> Result<BrowsePage, SourceError> {
        Err(SourceError::NotImplemented)
    }

    /// (26/10) Catalog filtered by type (`plane`, `helicopter`, `scenery`,
    /// `utility` in aerohub). Sources without filters ignore it.
    async fn browse_kind(&self, page: usize, _kind: &str) -> Result<BrowsePage, SourceError> {
        self.browse(page).await
    }

    /// (26/10) Search filtered by type (see `browse_kind`).
    async fn search_kind(&self, query: &str, _kind: &str) -> Result<Vec<Addon>, SourceError> {
        self.search(query).await
    }

    /// (25/10) Only the listing's cards (name, developer,
    /// version), without opening each entry: what the updates scanner needs
    /// for sources that are read whole instead of searching for what is installed.
    async fn listing(&self, _page: usize) -> Result<BrowsePage, SourceError> {
        Err(SourceError::NotImplemented)
    }

    fn descriptor(&self) -> SourceDescriptor {
        SourceDescriptor {
            id: self.id().to_string(),
            name: self.name().to_string(),
            home_url: self.home_url().to_string(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("parse error: {0}")]
    Parse(String),
    #[error("not implemented")]
    NotImplemented,
    #[error("other: {0}")]
    Other(String),
    /// (v7.4.2) The source is down or unreachable (HTTP 5xx, e.g. Cloudflare's
    /// 530 when the origin does not respond). The message is already
    /// user-facing (i18n), without a technical prefix.
    #[error("{0}")]
    Unavailable(String),
}

impl SourceError {
    /// (v7.4.2) `true` if the error indicates the ENTIRE SOURCE is not responding
    /// (not a failure of that specific search): retrying other searches
    /// against it in the same scan is pointless.
    pub fn is_unavailable(&self) -> bool {
        match self {
            SourceError::Unavailable(_) => true,
            SourceError::Http(e) => {
                e.is_connect()
                    || e.is_timeout()
                    || e.status().is_some_and(|s| s.is_server_error())
            }
            _ => false,
        }
    }
}

pub(crate) fn stable_id(source: &str, page_url: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut h);
    page_url.hash(&mut h);
    format!("{}-{:016x}", source, h.finish())
}

/// Extracts the publication date from a WordPress `<article>` —
/// both sources use the Neve theme that renders the date as
/// `<time datetime="2024-09-15T10:23:00+02:00" class="entry-date">`.
/// We return the raw `datetime` (ISO-8601) — the frontend
/// formats according to the locale.
pub(crate) fn extract_article_date(article: &ElementRef<'_>) -> Option<String> {
    let sel = Selector::parse("time.entry-date, time[datetime], time.published").ok()?;
    let time_el = article.select(&sel).next()?;
    if let Some(dt) = time_el.value().attr("datetime") {
        let trimmed = dt.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    // Fallback: the `<time>`'s text content (e.g. "Sep 15, 2024").
    // It is not ISO but at least it is readable for the user.
    let txt = time_el.text().collect::<String>().trim().to_string();
    if txt.is_empty() {
        None
    } else {
        Some(txt)
    }
}

/// Pull the featured-image URL out of an `<article>` on a WordPress search
/// page. Works for both SceneryAddons and Simplaza — they ship the same
/// Neve theme markup:
///
/// ```html
/// <div class="nv-post-thumbnail-wrap img-wrap">
///   <a …><img class="wp-post-image"
///              src="…/foo.jpg"
///              srcset="…/foo.jpg 1280w, …/foo-300x169.jpg 300w, …"></a>
/// </div>
/// ```
///
/// We prefer a mid-size variant from `srcset` (~768w when present, else
/// 300w) because the card thumbnail is ~96px on screen — pulling the 1280w
/// master would waste a lot of bandwidth. If parsing `srcset` fails for
/// any reason we fall back to the `src` attribute untouched.
pub(crate) fn extract_article_image(article: &ElementRef<'_>) -> Option<String> {
    // `unwrap` is fine — the selector string is a compile-time literal that
    // the test suite would catch. Wrapping it in a `OnceLock` just bloats
    // the call site; parsing a two-selector string is microseconds.
    let img_sel = Selector::parse(".nv-post-thumbnail-wrap img, img.wp-post-image").ok()?;
    let img = article.select(&img_sel).next()?;

    if let Some(srcset) = img.value().attr("srcset") {
        if let Some(picked) = pick_from_srcset(srcset) {
            return Some(picked);
        }
    }
    img.value().attr("src").map(|s| s.trim().to_string())
}

/// Pick a reasonably-sized image from a `srcset` string. Returns the URL
/// with width nearest to (but not below) 600 — prefers 768w if available,
/// otherwise 300w, otherwise the largest.
///
/// A `srcset` looks like: `"url1 300w, url2 768w, url3 1024w, url4 1280w"`.
/// Invalid chunks are silently skipped so one malformed entry doesn't
/// throw the whole value away.
fn pick_from_srcset(srcset: &str) -> Option<String> {
    let mut candidates: Vec<(u32, String)> = srcset
        .split(',')
        .filter_map(|chunk| {
            let mut parts = chunk.trim().rsplitn(2, char::is_whitespace);
            let descriptor = parts.next()?;
            let url = parts.next()?.trim().to_string();
            // Only width descriptors — ignore pixel-density ones (`2x`).
            let w: u32 = descriptor.trim_end_matches('w').parse().ok()?;
            Some((w, url))
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by_key(|(w, _)| *w);

    // Prefer 768w, else 300w, else the largest available.
    if let Some((_, u)) = candidates.iter().find(|(w, _)| *w == 768) {
        return Some(u.clone());
    }
    if let Some((_, u)) = candidates.iter().find(|(w, _)| *w == 300) {
        return Some(u.clone());
    }
    candidates.pop().map(|(_, u)| u)
}
