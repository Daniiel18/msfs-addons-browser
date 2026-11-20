//! (v4.26.0) Image download for airports without a thumbnail.
//!
//! Many scenery packs carry the SDK's "PLACEHOLDER" PNG or
//! no image at all. This module looks for a real photo on
//! **Wikipedia** (REST API `page/summary`, which resolves redirects:
//! "SUMU" → Carrasco Airport article) and saves it as
//! `simfleet-thumbnail.jpg` AT THE ROOT of the package — exactly
//! where `find_thumbnail` looks first, so the card/popover use it
//! without touching anything else.
//!
//! Rules:
//!   · Only SCENERY with a resolved ICAO that isn't a library pack.
//!   · Skips packages that already have `simfleet-thumbnail.jpg` or a
//!     "real" thumbnail (not named placeholder and ≥30 KB).
//!   · If Wikipedia has no photo, it writes a marker
//!     `simfleet-thumbnail.none` so as not to re-query on every scan.
//!   · Sequential with a 250 ms pause — gentle on the API.
//!   · On finishing it emits `thumbs://updated` with the count so the
//!     frontend invalidates its thumbnail cache.

use std::path::Path;

use tauri::Emitter;

use crate::commands::community::find_thumbnail;
use crate::db::repo;

/// Entry point — best-effort, meant to run in the background
/// after each scan. It only downloads images for AIRPORTS without a
/// thumbnail (from Wikipedia, by ICAO/name). Aircraft and liveries use
/// their NATIVE thumbnail (ContentInfo/Thumbnail.jpg), which the scanner
/// resolves — an internet photo for a specific livery would come out
/// wrong.
pub async fn fetch_missing(
    pool: &sqlx::SqlitePool,
    http: &reqwest::Client,
    app: &tauri::AppHandle,
) -> anyhow::Result<usize> {
    let pkgs = repo::list_community_packages(pool).await?;
    let is_scenery = |p: &repo::CommunityPackageRow| {
        p.content_type
            .as_deref()
            .map(|c| c.trim().eq_ignore_ascii_case("SCENERY"))
            .unwrap_or(false)
    };
    // (v5.0.0 N6) ALL addons without a native thumbnail (not library):
    //   · Airports → Wikipedia photo (by ICAO/name).
    //   · Rest (aircraft, liveries, mods) → image from their listing on
    //     flightsim.to (its `og:image`). Covers freeware + liveries. Payware
    //     (Fenix/PMDG) isn't on flightsim.to → falls back to the silhouette.
    let candidates: Vec<_> = pkgs.iter().filter(|p| !p.is_library_pack).collect();

    // Cap on web downloads per scan so as not to hammer flightsim.to;
    // the rest is resolved in later scans (the `.none` marker avoids
    // endless retries).
    let mut web_budget = 40usize;
    let mut downloaded = 0usize;
    for pkg in candidates {
        let root = Path::new(&pkg.install_path);
        if !needs_thumbnail(root) {
            continue;
        }
        let is_airport =
            is_scenery(pkg) && pkg.icao.is_some() && pkg.airport_name.is_some();
        let (result, source) = if is_airport {
            let icao = pkg.icao.as_deref().unwrap_or_default();
            let name = pkg.airport_name.as_deref().unwrap_or_default();
            (fetch_one(http, icao, name, "airport").await, "Wikipedia")
        } else {
            if web_budget == 0 {
                continue; // processed in the next scan
            }
            web_budget -= 1;
            let creator = pkg.creator.as_deref().unwrap_or_default();
            (
                fetch_from_flightsimto(http, &pkg.title, creator).await,
                "flightsim.to",
            )
        };
        match result {
            Ok(Some(bytes)) => {
                let out = root.join("simfleet-thumbnail.jpg");
                if let Err(e) = std::fs::write(&out, &bytes) {
                    tracing::debug!(target: "scan", "thumbs: no pude escribir {}: {e}", out.display());
                } else {
                    tracing::info!(
                        target: "scan",
                        "thumbs: {} ← {} ({} KB)",
                        pkg.folder_name,
                        source,
                        bytes.len() / 1024
                    );
                    downloaded += 1;
                }
            }
            Ok(None) => {
                // No article/photo — marker so as not to retry on
                // each scan. Deleted by hand if the user wants to
                // force another attempt.
                let _ = std::fs::write(root.join("simfleet-thumbnail.none"), b"");
            }
            Err(e) => {
                // Transient error (network down, rate limit): we do NOT
                // write a marker — it is retried on the next scan.
                tracing::debug!(target: "scan", "thumbs: {} falló: {e:#}", pkg.folder_name);
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }

    if downloaded > 0 {
        let _ = app.emit("thumbs://updated", downloaded);
    }
    Ok(downloaded)
}

/// Is an image download needed? Yes when there is no `simfleet-thumbnail.*`
/// nor marker, and the local thumbnail is nonexistent or suspected to be a
/// placeholder (the name gives it away, or it weighs <30 KB — the SDK's gray JPGs
/// compress very small; a real airport photo doesn't).
fn needs_thumbnail(root: &Path) -> bool {
    if root.join("simfleet-thumbnail.jpg").is_file()
        || root.join("simfleet-thumbnail.none").is_file()
    {
        return false;
    }
    match find_thumbnail(root, 0) {
        None => true,
        Some(found) => {
            let p = Path::new(&found);
            let name = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_lowercase();
            if name.contains("placeholder") {
                return true;
            }
            std::fs::metadata(p).map(|m| m.len() < 30 * 1024).unwrap_or(true)
        }
    }
}

/// Searches for the article on Wikipedia and downloads the main image.
/// `kind` = "airport" → requires an airport keyword in title/desc;
/// "aircraft" → requires an aircraft keyword. Without the guard, "Boeing 777"
/// could land on the Boeing company page.
async fn fetch_one(
    http: &reqwest::Client,
    primary: &str,
    secondary: &str,
    kind: &str,
) -> anyhow::Result<Option<Vec<u8>>> {
    fetch_sized(http, primary, secondary, kind, None).await
}

/// (24/10) Photo of an airport for the FlightBook card: the Wikipedia
/// thumbnail at `px` width (the original weighs up to 4 MB). Wikimedia only
/// serves standard widths (250, 330, 500, 960…).
pub(crate) async fn fetch_airport_photo(
    http: &reqwest::Client,
    icao: &str,
    name: &str,
    px: u32,
) -> anyhow::Result<Option<Vec<u8>>> {
    if let Some(bytes) = fetch_sized(http, icao, name, "airport", Some(px)).await? {
        return Ok(Some(bytes));
    }
    // (26/10) The ICAO is often a disambiguation ("KMSP") and OurAirports'
    // name isn't always the article title ("… / Wold–Chamberlain
    // Field"): we search for the article with an airport infobox that cites the ICAO.
    match search_airport_article(http, icao).await? {
        Some(title) => fetch_sized(http, &title, "", "airport", Some(px)).await,
        None => Ok(None),
    }
}

/// Title of the Wikipedia article (with «Infobox airport») that cites `icao`.
async fn search_airport_article(http: &reqwest::Client, icao: &str) -> anyhow::Result<Option<String>> {
    if icao.len() != 4 || !icao.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Ok(None);
    }
    let query = format!("\"{icao}\" hastemplate:\"Infobox airport\"");
    let resp = http
        .get("https://en.wikipedia.org/w/api.php")
        .query(&[
            ("action", "query"),
            ("list", "search"),
            ("srsearch", query.as_str()),
            ("srlimit", "1"),
            ("srprop", ""),
            ("format", "json"),
        ])
        .timeout(std::time::Duration::from_secs(12))
        .send()
        .await?;
    if !resp.status().is_success() {
        return Ok(None);
    }
    let body: serde_json::Value = resp.json().await?;
    Ok(body.pointer("/query/search/0/title").and_then(|v| v.as_str()).map(String::from))
}

async fn fetch_sized(
    http: &reqwest::Client,
    primary: &str,
    secondary: &str,
    kind: &str,
    thumb_px: Option<u32>,
) -> anyhow::Result<Option<Vec<u8>>> {
    for term in [primary, secondary] {
        if term.is_empty() {
            continue;
        }
        let url = format!(
            "https://en.wikipedia.org/api/rest_v1/page/summary/{}?redirect=true",
            urlencoding::encode(&term.replace(' ', "_"))
        );
        let resp = match http
            .get(&url)
            .header("accept", "application/json")
            .timeout(std::time::Duration::from_secs(12))
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => return Err(e.into()), // red — transitorio, reintentar luego
        };
        if !resp.status().is_success() {
            continue; // 404 → try next term
        }
        let body: serde_json::Value = resp.json().await?;
        // Guard: the redirect must land on the expected article
        // type (airport / aircraft), not on an arbitrary abbreviation.
        let hay = format!(
            "{} {}",
            body.get("title").and_then(|v| v.as_str()).unwrap_or(""),
            body.get("description").and_then(|v| v.as_str()).unwrap_or("")
        )
        .to_lowercase();
        let looks_right = match kind {
            "airport" => ["airport", "aerodrome", "airfield", "air base", "airpark"]
                .iter()
                .any(|k| hay.contains(k)),
            "aircraft" => [
                "aircraft",
                "airliner",
                "airplane",
                "narrow-body",
                "wide-body",
                "twinjet",
                "trijet",
                "quadjet",
                "regional jet",
                "turboprop",
                "freighter",
                "family of",
            ]
            .iter()
            .any(|k| hay.contains(k)),
            _ => true,
        };
        if !looks_right {
            continue;
        }
        // With `thumb_px` (FlightBook card): thumbnail ".../320px-Photo.jpg"
        // and PHOTOS only. (26/10) If the article's main image is a logo, a
        // map or a diagram, the first real photo of the article is searched for.
        let thumb = match thumb_px {
            Some(_) => match body.pointer("/thumbnail/source").and_then(|v| v.as_str()).filter(|u| looks_like_photo(u)) {
                Some(u) => Some(u.to_string()),
                None if kind == "airport" => {
                    let title = body
                        .pointer("/titles/canonical")
                        .or_else(|| body.get("title"))
                        .and_then(|v| v.as_str())
                        .unwrap_or(term)
                        .replace(' ', "_");
                    article_photo(http, &title).await?
                }
                None => None,
            },
            None => None,
        };
        let img_url = match thumb_px {
            Some(px) => thumb.as_deref().map(|u| resize_thumb(u, px)),
            None => body
                .pointer("/originalimage/source")
                .or_else(|| body.pointer("/thumbnail/source"))
                .and_then(|v| v.as_str())
                .map(String::from),
        };
        let Some(img_url) = img_url else {
            continue; // article without a photo
        };
        let get = |u: String| http.get(u).timeout(std::time::Duration::from_secs(20)).send();
        let mut img = get(img_url.clone()).await?;
        // Original smaller than the requested width: Wikimedia doesn't enlarge;
        // the thumbnail as is will do.
        if !img.status().is_success() {
            if let Some(orig) = thumb.filter(|u| *u != img_url) {
                img = get(orig).await?;
            }
        }
        if !img.status().is_success() {
            continue;
        }
        let ct = img
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        if !ct.starts_with("image/") {
            continue;
        }
        let bytes = img.bytes().await?;
        // Caps defensivos: ni iconitos (<5 KB) ni murales (>4 MB).
        if bytes.len() < 5 * 1024 || bytes.len() > 4 * 1024 * 1024 {
            continue;
        }
        return Ok(Some(bytes.to_vec()));
    }
    Ok(None)
}

/// ".../thumb/a/ab/Photo.jpg/320px-Photo.jpg" → same file at `px` width.
fn resize_thumb(url: &str, px: u32) -> String {
    match url.rsplit_once('/') {
        Some((dir, file)) => match file.split_once("px-") {
            Some((w, rest)) if w.chars().all(|c| c.is_ascii_digit()) && !w.is_empty() => format!("{dir}/{px}px-{rest}"),
            _ => url.to_string(),
        },
        None => url.to_string(),
    }
}

/// (26/10) Does the Wikimedia file look like a PHOTO? Only JPEG (logos,
/// maps and diagrams are usually SVG or PNG) and without words that give away a
/// logo, a map, a plan, a poster or a flag.
fn looks_like_photo(url: &str) -> bool {
    // Wikimedia adds "?utm_source=…" to the thumbnails.
    let url = url.split(['?', '#']).next().unwrap_or(url);
    let file = url.rsplit('/').next().unwrap_or(url);
    let file = urlencoding::decode(file).map(|c| c.into_owned()).unwrap_or_else(|_| file.to_string()).to_lowercase();
    if !(file.ends_with(".jpg") || file.ends_with(".jpeg")) || file.contains(".svg") {
        return false;
    }
    const WORDS: [&str; 22] = [
        "map", "maps", "mapa", "karte", "carte", "plan", "plano", "chart", "sign", "signs", "icon", "seal", "flag",
        "logo", "diagram", "layout", "location", "locator", "emblem", "schema", "symbol", "screenshot",
    ];
    const PARTS: [&str; 8] = ["logo", "diagram", "locationmap", "locator", "layout", "emblem", "topograph", "coat_of_arms"];
    if PARTS.iter().any(|p| file.contains(p)) {
        return false;
    }
    !file
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| WORDS.contains(&w) || (w.len() > 4 && w.ends_with("map")))
}

/// (26/10) First photo of the article (REST API `media-list` gallery),
/// in the order they appear.
async fn article_photo(http: &reqwest::Client, title: &str) -> anyhow::Result<Option<String>> {
    let url = format!("https://en.wikipedia.org/api/rest_v1/page/media-list/{}", urlencoding::encode(title));
    let resp = http
        .get(&url)
        .header("accept", "application/json")
        .timeout(std::time::Duration::from_secs(12))
        .send()
        .await?;
    if !resp.status().is_success() {
        return Ok(None);
    }
    let body: serde_json::Value = resp.json().await?;
    let items = body.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    Ok(items
        .iter()
        .filter(|i| i.get("type").and_then(|v| v.as_str()) == Some("image"))
        .filter_map(|i| i.pointer("/srcset/0/src").and_then(|v| v.as_str()))
        .map(|src| if src.starts_with("//") { format!("https:{src}") } else { src.to_string() })
        .find(|src| looks_like_photo(src)))
}

/// (v5.0.0 N6) Marketing image from flightsim.to: searches for the addon,
/// opens the first listing (`/file/...`) and takes its `og:image` (the addon's
/// hero image). Covers liveries, freeware aircraft and mods. Best-effort:
/// if there is no listing or image, returns `None` (the typed silhouette is used).
/// Payware (Fenix/PMDG) isn't on flightsim.to → falls back to the silhouette.
async fn fetch_from_flightsimto(
    http: &reqwest::Client,
    title: &str,
    creator: &str,
) -> anyhow::Result<Option<Vec<u8>>> {
    const UA: &str = "Mozilla/5.0 (SimFleet)";
    let query = clean_addon_query(title, creator);
    if query.len() < 3 {
        return Ok(None);
    }
    let search_url = format!(
        "https://flightsim.to/search/{}",
        urlencoding::encode(&query)
    );
    let resp = http
        .get(&search_url)
        .header("user-agent", UA)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await?;
    if resp.status().is_server_error() {
        // 5xx: transitorio → Err para reintentar (no marcar `.none`).
        anyhow::bail!("flightsim.to search {} → {}", query, resp.status());
    }
    if !resp.status().is_success() {
        return Ok(None);
    }
    let search_html = resp.text().await?;
    // SYNC extraction (scraper is not Send): we pull out the path as a String
    // before crossing any await.
    let Some(detail_path) = first_file_link(&search_html) else {
        return Ok(None);
    };
    let detail_url = if detail_path.starts_with("http") {
        detail_path
    } else {
        format!("https://flightsim.to{detail_path}")
    };
    let dresp = http
        .get(&detail_url)
        .header("user-agent", UA)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await?;
    if !dresp.status().is_success() {
        return Ok(None);
    }
    let detail_html = dresp.text().await?;
    let Some(img_url) = og_image(&detail_html) else {
        return Ok(None);
    };
    let img = http
        .get(&img_url)
        .header("user-agent", UA)
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await?;
    if !img.status().is_success() {
        return Ok(None);
    }
    let ct = img
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if !ct.starts_with("image/") {
        return Ok(None);
    }
    let bytes = img.bytes().await?;
    if bytes.len() < 5 * 1024 || bytes.len() > 6 * 1024 * 1024 {
        return Ok(None);
    }
    Ok(Some(bytes.to_vec()))
}

/// Cleans the title to search on flightsim.to: strips "(branch …)",
/// the version, sim tokens and "&"; trims to 5 useful words.
fn clean_addon_query(title: &str, creator: &str) -> String {
    let mut t = title.to_string();
    if let Some(i) = t.find('(') {
        t.truncate(i);
    }
    let cleaned = t
        .split_whitespace()
        .filter(|w| {
            let wl = w.to_lowercase();
            let is_version = wl.starts_with('v')
                && wl.chars().nth(1).map(|c| c.is_ascii_digit()).unwrap_or(false);
            !is_version && !wl.contains("fs2020") && !wl.contains("msfs") && *w != "&"
        })
        .take(5)
        .collect::<Vec<_>>()
        .join(" ");
    let cleaned = cleaned.trim();
    if cleaned.len() >= 3 {
        cleaned.to_string()
    } else if creator.trim().len() >= 3 {
        creator.trim().to_string()
    } else {
        String::new()
    }
}

/// First link to a flightsim.to listing (`/file/...`).
fn first_file_link(html: &str) -> Option<String> {
    use scraper::{Html, Selector};
    let doc = Html::parse_document(html);
    let sel = Selector::parse("a[href*='/file/']").ok()?;
    doc.select(&sel)
        .filter_map(|a| a.value().attr("href"))
        .map(|h| h.to_string())
        .next()
}

/// `og:image` (or twitter:image) of a listing.
fn og_image(html: &str) -> Option<String> {
    use scraper::{Html, Selector};
    let doc = Html::parse_document(html);
    for prop in [
        "meta[property='og:image']",
        "meta[name='og:image']",
        "meta[property='twitter:image']",
        "meta[name='twitter:image']",
    ] {
        if let Ok(sel) = Selector::parse(prop) {
            if let Some(c) = doc
                .select(&sel)
                .next()
                .and_then(|el| el.value().attr("content"))
            {
                if c.starts_with("http") {
                    return Some(c.to_string());
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wikimedia_thumbnail_is_asked_at_the_needed_width() {
        let u = "https://upload.wikimedia.org/wikipedia/commons/thumb/a/ab/JFK_Airport.jpg/320px-JFK_Airport.jpg";
        assert_eq!(
            resize_thumb(u, 640),
            "https://upload.wikimedia.org/wikipedia/commons/thumb/a/ab/JFK_Airport.jpg/640px-JFK_Airport.jpg"
        );
        let plain = "https://upload.wikimedia.org/wikipedia/commons/a/ab/JFK_Airport.jpg";
        assert_eq!(resize_thumb(plain, 640), plain, "sin tamaño en el nombre: tal cual");
    }

    #[test]
    fn only_real_photos_go_on_the_airport_card() {
        let t = |f: &str| format!("https://upload.wikimedia.org/wikipedia/commons/thumb/a/ab/{f}/320px-{f}");
        assert!(looks_like_photo(&t("JFK_Airport_Terminal_4.jpg")));
        assert!(looks_like_photo(&format!("{}?utm_source=en.wikipedia.org", t("JFK_Aerial_Nov_14_2018.jpg"))));
        assert!(looks_like_photo(&t("Plane_landing_at_SBGR.jpeg")), "«plane» no es «plan»");
        assert!(!looks_like_photo(&t("Calgary_International_Airport_logo.jpg")));
        assert!(!looks_like_photo(&t("YYC_airport_map.jpg")));
        assert!(!looks_like_photo(&t("CYYCLocationMap.jpg")));
        assert!(!looks_like_photo(&t("KJFK_Airport_Diagram.jpg")));
        assert!(!looks_like_photo(&format!("{}.png", t("Airport_icon.svg"))));
        assert!(!looks_like_photo(&t("Terminal%20sign.jpg")));
    }
}
