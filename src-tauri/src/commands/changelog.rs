use scraper::{Html, Selector};
use serde::Serialize;

use crate::AppState;

/// Result of scraping an addon's detail page looking for a
/// changelog. We return plain text split into lines so that
/// the frontend renders it as a list — more readable than dumping
/// HTML that would have to be sanitized.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Changelog {
    pub source_url: String,
    pub lines: Vec<String>,
}

/// Scrape the changelog from a SceneryAddons or Simplaza page.
///
/// Heuristic — the WordPress themes they use tend to have:
///   · An `<h2>` or `<h3>` heading with text "Changelog", "Change Log",
///     "What's New", "Release Notes", "Updates"…
///   · The following content in `<ul><li>…</li></ul>`, `<ol>`,
///     `<p>` with `<br>` or `<pre>`. We collect the following children
///     until the next heading or the end.
///
/// If nothing matches, we return an empty list — the frontend shows
/// "No changelog available".
#[tauri::command]
pub async fn fetch_changelog(
    page_url: String,
    state: tauri::State<'_, AppState>,
) -> Result<Changelog, String> {
    tracing::info!(target: "changelog", "fetch: {}", page_url);
    // (v2.2.0) Realistic User-Agent — without this some sites return
    // 403 or a Cloudflare challenge. A replica of the UA we use in
    // the Simplaza/SceneryAddons scrapers.
    let html = state
        .http
        .get(&page_url)
        .header(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
             (KHTML, like Gecko) Chrome/120.0 Safari/537.36",
        )
        .header("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
        .header("Accept-Language", "en-US,en;q=0.5")
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    tracing::debug!(target: "changelog", "HTML recibido {} bytes", html.len());

    let lines = extract_changelog_lines(&html);
    tracing::info!(
        target: "changelog",
        "extraidas {} líneas de {}",
        lines.len(), page_url
    );
    Ok(Changelog {
        source_url: page_url,
        lines,
    })
}

fn extract_changelog_lines(html: &str) -> Vec<String> {
    let doc = Html::parse_document(html);

    // First strategy: locate a heading that mentions changelog
    // and collect the following <li>/<p> until the next heading. The
    // result is a fairly clean list for the Neve (WordPress) themes
    // used by SceneryAddons and Simplaza.
    let head_selector = Selector::parse("h1, h2, h3, h4").ok();
    let Some(head_selector) = head_selector else {
        return Vec::new();
    };

    let mut start_idx: Option<usize> = None;
    let headings: Vec<_> = doc.select(&head_selector).collect();
    for (i, h) in headings.iter().enumerate() {
        let text = h.text().collect::<String>();
        let lower = text.to_lowercase();
        // (v2.2.0) More keywords + Spanish terms (Simplaza has
        // occasional bilingual content).
        if lower.contains("changelog")
            || lower.contains("change log")
            || lower.contains("what's new")
            || lower.contains("whats new")
            || lower.contains("release notes")
            || lower.contains("updates")
            || lower.contains("update history")
            || lower.contains("history")
            || lower.contains("version history")
            || lower.contains("versions")
            || lower.contains("cambios")
            || lower.contains("historial")
            || lower.contains("notas de versión")
            || lower.contains("registro de cambios")
        {
            tracing::debug!(target: "changelog", "match heading {:?}", text);
            start_idx = Some(i);
            break;
        }
    }
    let Some(idx) = start_idx else {
        // (v2.2.0) Fallback: look for containers `class=*changelog*` or
        // `id=*changelog*`. Some WordPress themes put the changelog
        // inside a <div> with a specific class and no heading of its own.
        tracing::debug!(target: "changelog", "sin heading — probando selectores por clase/id");
        let class_selectors = [
            "[id*='changelog' i]",
            "[class*='changelog' i]",
            "[id*='cambios' i]",
            "[class*='cambios' i]",
            "[id*='history' i]",
        ];
        for sel_str in &class_selectors {
            if let Ok(sel) = Selector::parse(sel_str) {
                for elem in doc.select(&sel) {
                    let mut lines = Vec::new();
                    collect_lines(&elem, &mut lines);
                    if !lines.is_empty() {
                        tracing::info!(
                            target: "changelog",
                            "fallback selector {} → {} líneas",
                            sel_str, lines.len()
                        );
                        let mut out: Vec<String> = Vec::new();
                        let mut prev = String::new();
                        for raw in lines {
                            let cleaned = raw.trim().to_string();
                            if cleaned.is_empty() || cleaned == prev {
                                continue;
                            }
                            prev = cleaned.clone();
                            out.push(cleaned);
                        }
                        return out;
                    }
                }
            }
        }
        tracing::info!(target: "changelog", "no se encontró ningún changelog en la página");
        return Vec::new();
    };

    // We take all the following DOM elements until the next
    // heading. Each `<li>`, `<p>`, `<pre>`, `<br>` separated by a
    // newline produces a distinct line.
    let start = headings[idx];
    let stop_id = headings.get(idx + 1).map(|h| h.id());
    let mut current = start.next_sibling();
    let mut lines: Vec<String> = Vec::new();

    while let Some(node) = current {
        if let Some(stop) = stop_id {
            if node.id() == stop {
                break;
            }
        }

        if let Some(elem) = node.value().as_element() {
            // If we find another heading before the expected one (rare,
            // but for safety), we stop.
            let tag = elem.name();
            if matches!(tag, "h1" | "h2" | "h3" | "h4") {
                break;
            }
            if let Some(elref) = scraper::ElementRef::wrap(node) {
                collect_lines(&elref, &mut lines);
            }
        }
        current = node.next_sibling();
    }

    // Final cleanup: trim, dedupe consecutive ones, filter empty ones.
    let mut out: Vec<String> = Vec::new();
    let mut prev = String::new();
    for raw in lines {
        let cleaned = raw.trim().to_string();
        if cleaned.is_empty() || cleaned == prev {
            continue;
        }
        prev = cleaned.clone();
        out.push(cleaned);
    }
    out
}

fn collect_lines(elem: &scraper::ElementRef<'_>, out: &mut Vec<String>) {
    let tag = elem.value().name();
    match tag {
        "ul" | "ol" => {
            let li_sel = Selector::parse("li").unwrap();
            for li in elem.select(&li_sel) {
                let text: String = li.text().collect::<String>();
                push_split(&text, out);
            }
        }
        "p" | "div" | "pre" => {
            // In `<p>`, the `<br>`s insert breaks that `text()` collapses
            // — manual split.
            let text: String = elem.text().collect::<String>();
            push_split(&text, out);
        }
        _ => {
            let text: String = elem.text().collect::<String>();
            push_split(&text, out);
        }
    }
}

fn push_split(s: &str, out: &mut Vec<String>) {
    for line in s.split(['\n', '\r']) {
        let t = line.trim();
        if !t.is_empty() {
            out.push(t.to_string());
        }
    }
}
