use async_trait::async_trait;
use futures_util::{stream, StreamExt};
use scraper::{Html, Selector};

use super::{
    extract_article_date, extract_article_image, stable_id, Addon, BrowsePage, DownloadKind,
    DownloadMethod, Source, SourceError,
};

const BASE: &str = "https://simplaza.org";

/// Max parallel detail-page fetches. The bottleneck is Simplaza's origin
/// (WordPress on shared hosting), not the client — 6 keeps wall-clock
/// latency ~1/6 of the sequential version while still being polite.
const DETAIL_CONCURRENCY: usize = 6;

/// Hard cap on how many detail pages we fetch per search. A common-word
/// query like "777" can match dozens of posts on WordPress body search;
/// fetching them all is pointless UI lag — the user can always refine.
const MAX_DETAIL_FETCHES: usize = 40;

/// Simplaza hosts aircraft / addons (PMDG, Fenix, liveries…), not airports.
/// Their search page at `https://simplaza.org/?s={query}` uses the default
/// WordPress layout — each result is an `<article>` with the title inside
/// `h2 a`. Detail pages expose download links through the same `get.php`
/// pattern as SceneryAddons (served from `download.simplaza.org`), with the
/// hoster name carried in the `hoster` query param.
pub struct SimplazaSource {
    client: reqwest::Client,
}

impl SimplazaSource {
    pub fn new(client: reqwest::Client) -> Self {
        Self { client }
    }

    async fn fetch_html(&self, url: &str) -> Result<String, SourceError> {
        let resp = self.client.get(url).send().await?.error_for_status()?;
        Ok(resp.text().await?)
    }

    async fn download_methods(&self, page_url: &str) -> Vec<DownloadMethod> {
        let html = match self.fetch_html(page_url).await {
            Ok(h) => h,
            Err(e) => {
                tracing::warn!("simplaza: could not fetch detail page {}: {}", page_url, e);
                return vec![];
            }
        };
        parse_download_methods(&html)
    }
}

/// Simplaza's download links all go through `https://download.simplaza.org/get.php?hoster=X&file=Y&hash=Z`.
/// The hoster query param is authoritative, so we parse that to derive both
/// the kind (torrent vs mirror) and a pretty label — the raw link text is
/// just "Download" for every button, which is useless as a UI label.
fn parse_download_methods(html: &str) -> Vec<DownloadMethod> {
    let doc = Html::parse_document(html);
    let sel = Selector::parse("a[href*='download.simplaza.org']").unwrap();
    let mut out = Vec::new();

    for a in doc.select(&sel) {
        let raw = a.value().attr("href").unwrap_or("").trim();
        if raw.is_empty() {
            continue;
        }
        // WordPress emits `&#038;` for `&` — decode before URL-parsing.
        let href = decode_html_entities(raw);

        let Some(hoster) = extract_hoster(&href) else { continue };
        let lower = hoster.to_lowercase();
        let kind = if lower.contains("torrent") {
            DownloadKind::Torrent
        } else {
            DownloadKind::Mirror
        };
        let name = match kind {
            DownloadKind::Torrent => "Torrent Download".to_string(),
            _ => format!("{} Download", prettify_hoster(&hoster)),
        };

        out.push(DownloadMethod { kind, name, url: href, parts: Vec::new(), password: None });
    }

    // Dedupe identical URLs (Simplaza sometimes duplicates a link in nearby
    // containers) while preserving order.
    let mut seen = std::collections::HashSet::new();
    out.retain(|m| seen.insert(m.url.clone()));
    out
}

fn extract_hoster(href: &str) -> Option<String> {
    let parsed = url::Url::parse(href).ok()?;
    parsed
        .query_pairs()
        .find(|(k, _)| k == "hoster")
        .map(|(_, v)| v.into_owned())
}

/// Extracts "relevant" tokens for loose matching: alphanumerics
/// of >=3 chars + prefixes of compound tokens.
///
///   "A32NX"     → ["a32nx", "a32"]
///   "B737-800"  → ["b737", "800", "b737-800"]
///   "PMDG"      → ["pmdg"]
///   "iniBuilds" → ["inibuilds"]
///   "Fenix"     → ["fenix"]
///
/// Lets "A32NX" match "Airbus A320 Liveries" (they share
/// the token "a32"). Called ONCE per search query, not per
/// result, so the size is O(query length).
fn extract_relevance_tokens(q_lower: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    // 1) The raw token, as it came.
    if q_lower.len() >= 3 {
        tokens.push(q_lower.to_string());
    }
    // 2) Alphanumeric sub-tokens separated by non-alpha.
    for tok in q_lower.split(|c: char| !c.is_alphanumeric()) {
        if tok.len() >= 3 {
            tokens.push(tok.to_string());
        }
    }
    // 3) Alpha+digit prefixes (e.g. "A32NX" → "a32").
    // We look for sequences of [letters][digits] without a separator.
    let chars: Vec<char> = q_lower.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_alphabetic() {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_alphabetic() {
                j += 1;
            }
            // Now chars[i..j] are letters. If what follows are
            // digits, we capture `letters+digits` as a prefix.
            if j < chars.len() && chars[j].is_ascii_digit() {
                let mut k = j;
                while k < chars.len() && chars[k].is_ascii_digit() {
                    k += 1;
                }
                let prefix: String = chars[i..k].iter().collect();
                if prefix.len() >= 3 {
                    tokens.push(prefix);
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    tokens.sort();
    tokens.dedup();
    tokens
}

fn prettify_hoster(h: &str) -> String {
    // Common hosters with canonical capitalization; fall back to Title-case
    // of whatever came in the query string.
    match h.to_lowercase().as_str() {
        "rapidgator" => "Rapidgator".into(),
        "modsfire"   => "ModsFire".into(),
        "mixdrop"    => "MixDrop".into(),
        "mediafire"  => "MediaFire".into(),
        "mega"       => "Mega".into(),
        "gofile"     => "GoFile".into(),
        "1fichier"   => "1fichier".into(),
        "uptobox"    => "Uptobox".into(),
        "pixeldrain" => "Pixeldrain".into(),
        _ => {
            let mut c = h.chars();
            match c.next() {
                Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        }
    }
}

fn decode_html_entities(s: &str) -> String {
    s.replace("&#038;", "&")
        .replace("&amp;", "&")
        .replace("&#038;", "&")
}

struct SearchEntry {
    title: String,
    page_url: String,
    image_url: Option<String>,
    released_at: Option<String>,
}

/// Pure sync parser — keeps non-`Send` scraper types out of the async fn.
///
/// Two-phase strategy:
///   1. Preferred path — walk each `<article>` and pull the title anchor +
///      featured image from the same scope. This is what the Neve theme
///      ships today (matches the SceneryAddons layout).
///   2. Fallback path — if no articles were found (old theme, custom
///      landing page, etc.), try a list of bare title selectors and skip
///      the image entirely. Losing the thumbnail is better than losing
///      the result.
fn parse_search_page(html: &str) -> Vec<SearchEntry> {
    let doc = Html::parse_document(html);

    let article_sel = Selector::parse("article").unwrap();
    // Ordered from most-specific to least — first match wins per article.
    let title_selectors = [
        "h2.entry-title a",
        ".entry-title a",
        "h2 a",
        ".post-title a",
    ];

    let mut out: Vec<SearchEntry> = Vec::new();

    for article in doc.select(&article_sel) {
        let anchor = title_selectors.iter().find_map(|sel_str| {
            let sel = Selector::parse(sel_str).ok()?;
            article.select(&sel).next()
        });
        let Some(a) = anchor else { continue };
        let title: String = a.text().collect::<String>().trim().to_string();
        let page_url = a.value().attr("href").unwrap_or("").trim().to_string();
        if title.is_empty() || page_url.is_empty() || is_non_result(&page_url) {
            continue;
        }
        let image_url = extract_article_image(&article);
        let released_at = extract_article_date(&article);
        out.push(SearchEntry {
            title,
            page_url,
            image_url,
            released_at,
        });
    }

    if out.is_empty() {
        // Fallback for stripped-down themes that don't wrap results in
        // `<article>` tags. We don't get images here, but the user still
        // gets results.
        let flat_selectors = [
            "h2.entry-title a",
            ".post-title a",
            ".search-results a[href]",
        ];
        for sel_str in flat_selectors {
            let Ok(sel) = Selector::parse(sel_str) else { continue };
            for a in doc.select(&sel) {
                let title: String = a.text().collect::<String>().trim().to_string();
                let page_url = a.value().attr("href").unwrap_or("").trim().to_string();
                if title.is_empty() || page_url.is_empty() || is_non_result(&page_url) {
                    continue;
                }
                out.push(SearchEntry {
                    title,
                    page_url,
                    image_url: None,
                    released_at: None,
                });
            }
            if !out.is_empty() {
                break;
            }
        }
    }

    // Dedupe by page_url while preserving order.
    let mut seen = std::collections::HashSet::new();
    out.retain(|e| seen.insert(e.page_url.clone()));
    out
}

/// Skip obvious non-result links (nav, promos, category pages).
fn is_non_result(page_url: &str) -> bool {
    page_url.contains("/category/")
        || page_url.contains("/tag/")
        || page_url.contains("/page/")
        || page_url.ends_with("/simplaza.org/")
        || page_url == BASE
}

#[async_trait]
impl Source for SimplazaSource {
    fn id(&self) -> &'static str { "simplaza" }
    fn name(&self) -> &'static str { "Simplaza" }
    fn home_url(&self) -> &'static str { BASE }

    async fn search(&self, query: &str) -> Result<Vec<Addon>, SourceError> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(vec![]);
        }

        let search_url = format!("{}/?s={}", BASE, urlencoding::encode(q));
        tracing::info!("simplaza: searching {}", search_url);
        let html = self.fetch_html(&search_url).await?;

        let entries = parse_search_page(&html);
        tracing::info!("simplaza: parsed {} raw entries", entries.len());

        let q_lower = q.to_lowercase();
        // Query tokens (alphanumerics ≥3 chars). For "A32NX"
        // it extracts ["a32nx", "a32", "nx"]. For "iniBuilds" it extracts
        // ["inibuilds"]. This serves the relaxed filter below.
        let q_tokens = extract_relevance_tokens(&q_lower);

        // First pass: filter by relevance — v0.1.15 was too
        // strict (it required an exact substring in title or developer).
        // That rejected "Airbus A320 Neo" when the query was
        // "A32NX" (it doesn't contain "A32NX" but does contain "A32"). The user's log
        // showed `parsed 30 raw → 0 candidates` because of this.
        //
        // v0.1.16: we accept if the title OR the developer contains
        // the full query, OR at least one alphanumeric token of the
        // query with >=3 chars. That matches A32NX↔A320 and generic
        // queries like "PMDG" ↔ "PMDG 737 NGX Liveries Pack".
        let relevant: Vec<_> = entries
            .into_iter()
            .filter_map(
                |SearchEntry {
                     title,
                     page_url,
                     image_url,
                     released_at,
                 }| {
                    if !visible_for_selected_sim(&title) {
                        return None;
                    }
                    let parsed = crate::parser::parse(&title);
                    let t_lower = title.to_lowercase();
                    let dev_lower = parsed
                        .developer
                        .as_deref()
                        .map(|d| d.to_lowercase())
                        .unwrap_or_default();
                    let in_title = t_lower.contains(&q_lower);
                    let in_dev = !dev_lower.is_empty() && dev_lower.contains(&q_lower);
                    let token_hit = q_tokens
                        .iter()
                        .any(|tok| t_lower.contains(tok) || dev_lower.contains(tok));
                    if !in_title && !in_dev && !token_hit {
                        return None;
                    }
                    Some((title, page_url, image_url, released_at, parsed))
                },
            )
            .take(MAX_DETAIL_FETCHES)
            .collect();

        // Second pass: fetch each detail page to extract download methods.
        // `buffered` drives up to DETAIL_CONCURRENCY requests in flight while
        // preserving input order — so search relevance ranking is not lost.
        // This was the main cause of 15+ s latency on broad queries like
        // "777" when done sequentially.
        let total = relevant.len();
        let addons: Vec<Addon> = stream::iter(relevant.into_iter().map(
            |(title, page_url, image_url, released_at, parsed)| async move {
                let mut methods = self.download_methods(&page_url).await;
                if methods.is_empty() {
                    methods.push(DownloadMethod {
                        kind: DownloadKind::Direct,
                        name: "Abrir en Simplaza".to_string(),
                        url: page_url.clone(),
                        parts: Vec::new(),
                        password: None,
                    });
                }
                let simulator = simulator_from_title(&title).to_string();
                Addon {
                    id: stable_id("simplaza", &page_url),
                    source: "simplaza".into(),
                    title,
                    developer: parsed.developer,
                    name: parsed.name,
                    version: parsed.version,
                    icao: parsed.icao,
                    simulator,
                    download_methods: super::prioritize_methods(methods),
                    page_url,
                    image_url,
                    released_at,
                    notes: None,
                }
            },
        ))
        .buffered(DETAIL_CONCURRENCY)
        .collect()
        .await;

        tracing::info!(
            "simplaza: {} results (from {} candidates, concurrency={})",
            addons.len(),
            total,
            DETAIL_CONCURRENCY,
        );
        Ok(addons)
    }

    async fn browse(&self, page: usize) -> Result<BrowsePage, SourceError> {
        // Simplaza is also WordPress: `/page/N/` for following
        // pages, `/` for the home. Same strategy as
        // SceneryAddons.
        let url = if page <= 1 {
            format!("{}/", BASE)
        } else {
            format!("{}/page/{}/", BASE, page)
        };
        tracing::info!("simplaza: browsing {}", url);

        let html = self.fetch_html(&url).await?;
        let entries = parse_search_page(&html);
        let has_more = doc_has_next_page(&html);

        let prepped: Vec<_> = entries
            .into_iter()
            .filter(|e| visible_for_selected_sim(&e.title))
            .take(MAX_DETAIL_FETCHES)
            .map(|e| {
                let parsed = crate::parser::parse(&e.title);
                (e.title, e.page_url, e.image_url, e.released_at, parsed)
            })
            .collect();

        let addons: Vec<Addon> = stream::iter(prepped.into_iter().map(
            |(title, page_url, image_url, released_at, parsed)| async move {
                let mut methods = self.download_methods(&page_url).await;
                if methods.is_empty() {
                    methods.push(DownloadMethod {
                        kind: DownloadKind::Direct,
                        name: "Abrir en Simplaza".to_string(),
                        url: page_url.clone(),
                        parts: Vec::new(),
                        password: None,
                    });
                }
                let simulator = simulator_from_title(&title).to_string();
                Addon {
                    id: stable_id("simplaza", &page_url),
                    source: "simplaza".into(),
                    title,
                    developer: parsed.developer,
                    name: parsed.name,
                    version: parsed.version,
                    icao: parsed.icao,
                    simulator,
                    download_methods: super::prioritize_methods(methods),
                    page_url,
                    image_url,
                    released_at,
                    notes: None,
                }
            },
        ))
        .buffered(DETAIL_CONCURRENCY)
        .collect()
        .await;

        Ok(BrowsePage { addons, page, has_more })
    }
}

/// (v7.4.2) Simulator of a Simplaza post according to its TITLE. Simplaza
/// classifies everything under `msfs-2020-*` and only some titles say
/// "[MSFS 2024]" or "MSFS 2020/2024". A bare year does NOT count: "v2024.10.31"
/// is a version (REX, Parallel 42…), not the simulator — that's why we require the
/// "MSFS" prefix or the "2020/2024" pair.
fn simulator_from_title(title: &str) -> &'static str {
    static RE_2024: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)\bmsfs\s*2024\b").unwrap());
    static RE_2020: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)\bmsfs\s*2020\b").unwrap());
    static RE_BOTH: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"2020\s*[/&+,]\s*2024").unwrap());
    let both = RE_BOTH.is_match(title);
    let has24 = both || RE_2024.is_match(title);
    let has20 = both || RE_2020.is_match(title);
    match (has20, has24) {
        (true, true) => "MSFS 2020/2024",
        (false, true) => "MSFS 2024",
        _ => "MSFS 2020",
    }
}

/// (v7.4.2) Is this post shown with the chosen MSFS version? In MSFS
/// 2024 the WHOLE catalog is shown (2020 addons usually work in 2024 and
/// Simplaza barely labels the 2024 ones — user's decision); in 2020 those
/// marked 2024-only are hidden.
fn visible_for_selected_sim(title: &str) -> bool {
    crate::sim::is_2024() || simulator_from_title(title) != "MSFS 2024"
}

fn doc_has_next_page(html: &str) -> bool {
    let doc = Html::parse_document(html);
    let sel = match Selector::parse("a.next.page-numbers, a.next") {
        Ok(s) => s,
        Err(_) => return false,
    };
    doc.select(&sel).next().is_some()
}

#[cfg(test)]
mod sim_label_tests {
    use super::simulator_from_title;

    #[test]
    fn labels_from_title() {
        assert_eq!(simulator_from_title("LIMC Milan Malpensa Airport (Merged) v3.5.0 [MSFS 2024]"), "MSFS 2024");
        assert_eq!(simulator_from_title("Some Airport v1.0 [MSFS 2020/2024]"), "MSFS 2020/2024");
        assert_eq!(simulator_from_title("Pack for MSFS 2020 & 2024"), "MSFS 2020/2024");
        // A year in the VERSION is not the simulator.
        assert_eq!(simulator_from_title("Parallel 42 – Flow Pro v2024.44.4.14"), "MSFS 2020");
        assert_eq!(simulator_from_title("Flysimware – Learjet 35A v1.8.6"), "MSFS 2020");
    }
}
