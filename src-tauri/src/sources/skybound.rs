//! (v6.2.40) **Skybound** source (https://skybound.cx) for MSFS2024.
//!
//! Simplaza does not publish MSFS2024 addons, so for that sim version
//! we offer Skybound. The site is a Next.js/PayloadCMS with a **PUBLIC
//! JSON API** at `/api/addons` — NO login is needed to browse/search
//! (the download is done on the web). We filter to what is compatible with MSFS2024
//! and exclude the "scenery" category (already covered by SceneryAddons).
//!
//! Cloudflare blocks obvious bot clients (datacenter/odd UA) with 403,
//! so we send browser headers. From the user's residential IP
//! it usually passes; if it ever demands a JS challenge, we would have to
//! resort to the WebView.

use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::RwLock;

use super::{stable_id, Addon, BrowsePage, DownloadKind, DownloadMethod, Source, SourceError};

const BASE: &str = "https://skybound.cx";
const CATALOG_SLUG: &str = "msfs-2024";
const SIM_SLUG_2024: &str = "msfs-2024";
const PER_PAGE: usize = 30;

/// Credentials (optional, to automate downloads in the future).
/// Browsing/searching does NOT need them.
#[derive(Default)]
pub struct SkyboundAuth {
    pub username: Option<String>,
    pub password: Option<String>,
    pub session_cookie: Option<String>,
}

pub struct SkyboundSource {
    client: reqwest::Client,
    #[allow(dead_code)]
    auth: Arc<RwLock<SkyboundAuth>>,
}

impl SkyboundSource {
    pub fn new(client: reqwest::Client, auth: Arc<RwLock<SkyboundAuth>>) -> Self {
        Self { client, auth }
    }

    /// GET to the API with browser headers (to get past Cloudflare).
    async fn api_get(&self, path_and_query: &str) -> Result<serde_json::Value, SourceError> {
        let url = format!("{BASE}{path_and_query}");
        let resp = self
            .client
            .get(&url)
            .header(reqwest::header::ACCEPT, "application/json, text/plain, */*")
            .header(reqwest::header::ACCEPT_LANGUAGE, "en-US,en;q=0.9")
            .header(reqwest::header::REFERER, format!("{BASE}/{CATALOG_SLUG}"))
            .header(
                reqwest::header::USER_AGENT,
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36",
            )
            .send()
            .await
            .map_err(SourceError::Http)?;
        let status = resp.status();
        if status.as_u16() == 403 {
            return Err(SourceError::Other(crate::tr!("skybound.cloudflareBlocked")));
        }
        // (v7.4.2) 5xx (530 = Cloudflare with no origin): Skybound is down.
        // Own error → clear message in the UI and the update scanner stops
        // bombarding it for the rest of the scan.
        if status.is_server_error() {
            return Err(SourceError::Unavailable(crate::tr!(
                "source.unavailable",
                name = "Skybound",
                status = status.as_u16()
            )));
        }
        if !status.is_success() {
            return Err(SourceError::Other(format!("Skybound HTTP {status}")));
        }
        resp.json::<serde_json::Value>().await.map_err(SourceError::Http)
    }

    /// Is the addon compatible with MSFS2024?
    fn is_2024(doc: &serde_json::Value) -> bool {
        doc.get("compatibility")
            .and_then(|c| c.as_array())
            .map(|arr| {
                arr.iter().any(|e| {
                    e.get("simulator")
                        .and_then(|s| s.get("slug"))
                        .and_then(|s| s.as_str())
                        .map(|s| s.eq_ignore_ascii_case(SIM_SLUG_2024))
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false)
    }

    /// Is it scenery? (we exclude it: SceneryAddons already covers it.)
    fn is_scenery(doc: &serde_json::Value) -> bool {
        doc.get("category")
            .and_then(|c| c.get("slug"))
            .and_then(|s| s.as_str())
            .map(|s| s.eq_ignore_ascii_case("scenery"))
            .unwrap_or(false)
    }

    /// Declared version for MSFS2024 (last in the array), if any.
    fn version_2024(doc: &serde_json::Value) -> Option<String> {
        let arr = doc.get("compatibility")?.as_array()?;
        let entry = arr.iter().find(|e| {
            e.get("simulator")
                .and_then(|s| s.get("slug"))
                .and_then(|s| s.as_str())
                .map(|s| s.eq_ignore_ascii_case(SIM_SLUG_2024))
                .unwrap_or(false)
        })?;
        let versions = entry.get("versions")?.as_array()?;
        versions
            .last()
            .and_then(|v| v.get("versionNumber"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    }

    /// Pretty name of a download host. Generic: clean domain with an
    /// initial capital. Common cases with their own name.
    fn host_name(url: &str) -> String {
        if url.to_lowercase().starts_with("magnet:") {
            return "Torrent".into();
        }
        let host = url
            .split("://")
            .nth(1)
            .unwrap_or(url)
            .split('/')
            .next()
            .unwrap_or("")
            .trim_start_matches("www.");
        let low = host.to_lowercase();
        for (needle, label) in [
            ("modsfire", "Modsfire"),
            ("buzzheavier", "Buzzheavier"),
            ("drive.google", "Google Drive"),
            ("mega.nz", "MEGA"),
            ("mega.io", "MEGA"),
            ("mediafire", "MediaFire"),
            ("gofile", "Gofile"),
            ("pixeldrain", "Pixeldrain"),
            ("1fichier", "1fichier"),
            ("sharepoint", "SharePoint"),
            ("dropbox", "Dropbox"),
        ] {
            if low.contains(needle) {
                return label.into();
            }
        }
        // Generic: first segment of the domain, capitalized.
        let base = low.split('.').next().unwrap_or(&low);
        let mut c = base.chars();
        match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            None => crate::tr!("skybound.download"),
        }
    }

    /// Is the URL/label something that is NOT the addon's installable file? Skybound
    /// mixes PDF manuals, SharePoint viewers, docs pages and pastebins in the same
    /// list. Filtering them avoids offering a button that downloads a PDF or opens
    /// a viewer instead of the addon.
    fn is_junk_download(url: &str, label: &str, mime: Option<&str>) -> bool {
        let u = url.trim().to_ascii_lowercase();
        if u.is_empty() || u == "/blank" || u == "#" {
            return true;
        }
        if u.ends_with(".pdf") {
            return true;
        }
        if mime.map(|m| m.to_ascii_lowercase().contains("pdf")).unwrap_or(false) {
            return true;
        }
        // Denylist against the HOST (not the whole URL) so as not to discard a real
        // download whose PATH happens to contain "docs"/"milviz".
        let host = u
            .split("://")
            .nth(1)
            .unwrap_or(&u)
            .split('/')
            .next()
            .unwrap_or("");
        const JUNK_HOSTS: &[&str] = &[
            "sharepoint.com",
            "pastebin.com",
            "milviz.com",
            "tfdidesign.com",
            "onedrive.live.com",
        ];
        if JUNK_HOSTS.iter().any(|h| host.contains(h))
            || host.starts_with("docs.")
            || host.contains(".docs.")
        {
            return true;
        }
        // Documentation labels. FINAL word (not a raw substring), so
        // "Pilot Manual" is junk but "Manual Install" (the addon) is NOT.
        let l = label.trim().to_ascii_lowercase();
        matches!(
            l.as_str(),
            "manual"
                | "pilot manual"
                | "pilot's manual"
                | "checklist"
                | "documentation"
                | "readme"
                | "changelog"
                | "pilot notes"
                | "pilot's notes"
        ) || l.ends_with(" manual")
            || l.ends_with(" checklist")
            || l.ends_with(" notes")
    }

    /// Parses a "… Part N" label → (normalized base, N). `None` if it is not
    /// a part. E.g.: "v1.0.0 - Part 2" → ("1.0.0", 2); "Liveries - Part 3" →
    /// ("liveries", 3); "2.3 - Steam - Part 1" → ("2.3 - steam", 1).
    fn part_info(label: &str) -> Option<(String, u32)> {
        let low = label.to_ascii_lowercase();
        // `to_ascii_lowercase` does not change byte lengths → `pos` works to
        // index both `low` and `label`.
        let pos = low.rfind("part")?;
        let after = low[pos + 4..].trim_start_matches([' ', ':', '-', '#', '.']);
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            return None;
        }
        let n: u32 = digits.parse().ok()?;
        let base_raw = label[..pos]
            .trim()
            .trim_end_matches(['-', '·', '—', ' ', ':'])
            .trim();
        let base = base_raw
            .strip_prefix('v')
            .or_else(|| base_raw.strip_prefix('V'))
            .unwrap_or(base_raw)
            .trim()
            .to_ascii_lowercase();
        Some((base, n))
    }

    /// Readable name for a multi-part group from its base. Takes the
    /// last segment that is NOT a version number: "2.3 - steam" → "Steam";
    /// "1.0.0" → "Completo"; "liveries" → "Liveries".
    fn pretty_part_base(base: &str) -> String {
        let is_ver = |s: &str| s.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(true);
        // `str::Split` is not reversible → we collect before looking from the end.
        let segs: Vec<&str> = base
            .split(" - ")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        let seg = segs.iter().rev().find(|s| !is_ver(s)).copied();
        match seg {
            None => "Completo".to_string(),
            Some(s) => match s.to_ascii_lowercase().as_str() {
                "ms store" | "msstore" => "MS Store".to_string(),
                "steam" => "Steam".to_string(),
                other => {
                    let mut c = other.chars();
                    match c.next() {
                        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                        None => "Completo".to_string(),
                    }
                }
            },
        }
    }

    /// Extracts the download methods of the NEWEST version compatible with
    /// MSFS2024 (just one, like a SceneryAddons page), instead of the whole
    /// history. Classifies each entry by its `label`/`versionNumber`:
    ///   · **junk** (PDF manuals, SharePoint, docs, pastebin, `/blank`) → out.
    ///   · **magnet** → torrent.
    ///   · **"Part N"** of the same base → GROUPED into ONE multi-part method
    ///     (`url` = part 1, `parts` = the rest) that the embedded browser downloads IN
    ///     ORDER and joins before installing.
    ///   · **mirror/backup** → loose method marked "(mirror)".
    ///   · **Skybound file** (downloadType direct) → "Skybound (directo)".
    /// This way Skybound's mirrors behave like SceneryAddons': one clean
    /// button per real download, without noise or loose parts that fail.
    fn extract_downloads(doc: &serde_json::Value) -> Vec<DownloadMethod> {
        struct Raw {
            label: String,
            url: String,
            kind: DownloadKind,
            host: String,
            is_skybound_file: bool,
        }

        // 1. The newest version compatible with 2024 (last in the array).
        let mut version: Option<&serde_json::Value> = None;
        if let Some(comp) = doc.get("compatibility").and_then(|c| c.as_array()) {
            for entry in comp {
                let is_2024 = entry
                    .get("simulator")
                    .and_then(|s| s.get("slug"))
                    .and_then(|s| s.as_str())
                    .map(|s| s.eq_ignore_ascii_case(SIM_SLUG_2024))
                    .unwrap_or(false);
                if !is_2024 {
                    continue;
                }
                if let Some(vs) = entry.get("versions").and_then(|v| v.as_array()) {
                    if let Some(v) = vs.last() {
                        version = Some(v);
                    }
                }
            }
        }
        let Some(v) = version else {
            return Vec::new();
        };

        // 2. Normalize each entry (primary + additionalDownloads) to `Raw`.
        //    `downloadType` decides whether the external `url` or Skybound's
        //    `file` takes precedence (an entry may carry both).
        let mk = |label: &str,
                  dt: &str,
                  url_field: Option<&serde_json::Value>,
                  file_field: Option<&serde_json::Value>|
         -> Option<Raw> {
            let as_file = || -> Option<Raw> {
                let f = file_field?.as_object()?;
                let fu = f.get("url").and_then(|u| u.as_str())?;
                let mime = f.get("mimeType").and_then(|m| m.as_str());
                if Self::is_junk_download(fu, label, mime) {
                    return None;
                }
                let abs = if fu.starts_with("http") {
                    fu.to_string()
                } else {
                    format!("{BASE}{fu}")
                };
                Some(Raw {
                    label: label.to_string(),
                    url: abs,
                    kind: DownloadKind::Direct,
                    host: "Skybound".into(),
                    is_skybound_file: true,
                })
            };
            let as_url = || -> Option<Raw> {
                let u = url_field?.as_str()?.trim();
                if u.is_empty() {
                    return None;
                }
                let low = u.to_ascii_lowercase();
                if low.contains("skybound.cx") || low.contains("flightsim.to") {
                    return None;
                }
                if low.starts_with("magnet:") {
                    return Some(Raw {
                        label: label.to_string(),
                        url: u.to_string(),
                        kind: DownloadKind::Torrent,
                        host: "Torrent".into(),
                        is_skybound_file: false,
                    });
                }
                if !low.starts_with("http") {
                    return None;
                }
                if Self::is_junk_download(u, label, None) {
                    return None;
                }
                Some(Raw {
                    label: label.to_string(),
                    url: u.to_string(),
                    kind: DownloadKind::Mirror,
                    host: Self::host_name(u),
                    is_skybound_file: false,
                })
            };
            if matches!(dt, "direct" | "file") {
                as_file().or_else(as_url)
            } else {
                as_url().or_else(as_file)
            }
        };

        let mut raws: Vec<Raw> = Vec::new();
        {
            let dt = v.get("downloadType").and_then(|x| x.as_str()).unwrap_or("");
            let label = v.get("versionNumber").and_then(|x| x.as_str()).unwrap_or("");
            if let Some(r) = mk(label, dt, v.get("url"), v.get("file")) {
                raws.push(r);
            }
        }
        if let Some(adds) = v.get("additionalDownloads").and_then(|a| a.as_array()) {
            for a in adds {
                let dt = a.get("downloadType").and_then(|x| x.as_str()).unwrap_or("");
                let label = a.get("label").and_then(|x| x.as_str()).unwrap_or("");
                if let Some(r) = mk(label, dt, a.get("url"), a.get("file")) {
                    raws.push(r);
                }
            }
        }
        if raws.is_empty() {
            return Vec::new();
        }

        // 3. Agrupa multi-parte (misma base, >=2 partes). Dedup por URL.
        let mut groups: std::collections::BTreeMap<String, Vec<(u32, usize)>> =
            std::collections::BTreeMap::new();
        for (i, r) in raws.iter().enumerate() {
            if let Some((base, n)) = Self::part_info(&r.label) {
                groups.entry(base).or_default().push((n, i));
            }
        }

        let mut out: Vec<DownloadMethod> = Vec::new();
        let mut used: std::collections::HashSet<usize> = std::collections::HashSet::new();
        let mut seen_url: std::collections::HashSet<String> = std::collections::HashSet::new();

        // 3a. Grupos multi-parte reales (>=2 partes), ordenados por N.
        for (base, mut items) in groups {
            items.sort_by_key(|(n, _)| *n);
            // Indices of ALL the members BEFORE dedup — to mark them as used
            // if we accept the group (so the duplicate mirrors do NOT reappear as
            // loose fragments in 3b).
            let all_idxs: Vec<usize> = items.iter().map(|(_, i)| *i).collect();
            // Dedup by part number: if the same set is mirrored on two
            // mirrors with identical labels ("Part 1"/"Part 2" on A and on B), the base
            // collapses and we get [1,1,2,2] → we keep ONE URL per N (the
            // first, which is usually the primary/modsfire). Without this they
            // would interleave A1,B1,A2,B2 → corrupt archive when joined.
            items.dedup_by_key(|(n, _)| *n);
            // They must be CONTIGUOUS parts 1..=k; otherwise (numbers missing/skipped),
            // we do NOT join them (broken data) — they fall to loose methods below.
            let contiguous = items
                .iter()
                .enumerate()
                .all(|(k, (n, _))| *n as usize == k + 1);
            if items.len() < 2 || !contiguous {
                continue;
            }
            // Accepted → marks ALL the original members (incl. the duplicate
            // mirrors we deduped) as used.
            for i in &all_idxs {
                used.insert(*i);
            }
            let part_urls: Vec<String> = items.iter().map(|(_, i)| raws[*i].url.clone()).collect();
            let host = raws[items[0].1].host.clone();
            let pretty = Self::pretty_part_base(&base);
            let name = if pretty == "Completo" {
                crate::tr!("skybound.downloadParts", host = host, n = part_urls.len())
            } else {
                crate::tr!("skybound.namedParts", host = host, name = pretty, n = part_urls.len())
            };
            let (first, rest) = part_urls.split_first().unwrap();
            seen_url.insert(first.to_ascii_lowercase());
            out.push(DownloadMethod {
                kind: DownloadKind::Mirror,
                name,
                url: first.clone(),
                parts: rest.to_vec(),
                password: None,
            });
        }

        // 3b. Loose methods (not a part). Name by role/host.
        for (i, r) in raws.iter().enumerate() {
            if used.contains(&i) {
                continue;
            }
            if !seen_url.insert(r.url.to_ascii_lowercase()) {
                continue;
            }
            let l = r.label.to_ascii_lowercase();
            let starts_digit = l.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(true);
            let name = if r.is_skybound_file {
                crate::tr!("skybound.direct")
            } else if matches!(r.kind, DownloadKind::Torrent) {
                "Torrent".to_string()
            } else if l.contains("mirror") || l.contains("backup") {
                format!("{} (mirror)", r.host)
            } else if !r.label.trim().is_empty() && !starts_digit {
                // Etiqueta con nombre propio (Liveries, Update…) → mostrarla.
                format!("{} · {}", r.host, r.label.trim())
            } else {
                r.host.clone()
            };
            out.push(DownloadMethod {
                kind: r.kind,
                name,
                url: r.url.clone(),
                parts: Vec::new(),
                password: None,
            });
        }

        out
    }

    /// Extracts the archive password from the `description` (Payload/
    /// Lexical rich text). Skybound writes it as "File password: https://skybound.cx".
    /// Joins all the text, looks for "password" and takes the next token.
    fn extract_password(doc: &serde_json::Value) -> Option<String> {
        fn collect_text(node: &serde_json::Value, out: &mut String) {
            if let Some(t) = node.get("text").and_then(|t| t.as_str()) {
                out.push_str(t);
                out.push(' ');
            }
            if let Some(children) = node.get("children").and_then(|c| c.as_array()) {
                for c in children {
                    collect_text(c, out);
                }
            }
            if let Some(root) = node.get("root") {
                collect_text(root, out);
            }
        }
        let desc = doc.get("description")?;
        let mut text = String::new();
        collect_text(desc, &mut text);
        // `to_ascii_lowercase` preserves byte positions → `pos` works
        // to index the original text.
        let low = text.to_ascii_lowercase();
        let pos = low.find("password")?;
        let after = &text[pos + "password".len()..];
        // Skips separators (":", "-", "="), spaces and an optional "is"/"es".
        let sep = |c: char| c.is_whitespace() || matches!(c, ':' | '-' | '=' | '\u{a0}');
        let after = after.trim_start_matches(sep);
        // Skips an "is"/"es" ONLY if it is a standalone word (end of string or followed by a
        // separator) — otherwise, a key starting with "is"/"es" (e.g. "island")
        // would be mangled to "land".
        let after = ["is", "es"]
            .iter()
            .find_map(|w| {
                after
                    .strip_prefix(*w)
                    .filter(|rest| rest.is_empty() || rest.starts_with(sep))
            })
            .unwrap_or(after);
        let after = after.trim_start_matches(sep);
        let token: String = after.chars().take_while(|c| !c.is_whitespace()).collect();
        let token = token
            .trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ')' | '(' | '"' | '\''))
            .to_string();
        if token.is_empty() || token.len() > 128 {
            return None;
        }
        Some(token)
    }

    fn map_addon(&self, doc: &serde_json::Value) -> Option<Addon> {
        let title = doc.get("title")?.as_str()?.to_string();
        let slug = doc.get("slug")?.as_str()?.to_string();
        let page_url = format!("{BASE}/{CATALOG_SLUG}/{slug}");
        // Image: thumbnail.url (or the small size) → absolute.
        let image_url = doc
            .get("thumbnail")
            .map(|t| {
                t.get("sizes")
                    .and_then(|s| s.get("small"))
                    .and_then(|s| s.get("url"))
                    .and_then(|u| u.as_str())
                    .or_else(|| t.get("url").and_then(|u| u.as_str()))
            })
            .flatten()
            .map(|rel| {
                if rel.starts_with("http") {
                    rel.to_string()
                } else {
                    format!("{BASE}{rel}")
                }
            });
        let released_at = doc
            .get("createdAt")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        Some(Addon {
            id: stable_id("skybound", &page_url),
            source: "skybound".into(),
            title,
            developer: None,
            name: slug,
            version: Self::version_2024(doc),
            icao: None,
            simulator: "MSFS 2024".into(),
            page_url: page_url.clone(),
            // Real links from the description (buzzheavier / GDrive / magnet)
            // + fallback to Skybound's page (where the rest is downloaded
            // after logging in with Clerk on the web).
            download_methods: {
                let mut m = Self::extract_downloads(doc);
                m.push(DownloadMethod {
                    kind: DownloadKind::Direct,
                    name: crate::tr!("skybound.openInSkybound"),
                    url: page_url,
                    parts: Vec::new(),
                    password: None,
                });
                // (v7) Archive password stated on the page ("File password:
                // https://skybound.cx") → we attach it to each method so that the
                // extraction does NOT ask for a password.
                let pw = Self::extract_password(doc);
                if pw.is_some() {
                    for method in &mut m {
                        method.password = pw.clone();
                    }
                }
                // (v7) Prioriza modsfire/mixdrop y esconde rapidgator.
                super::prioritize_methods(m)
            },
            image_url,
            released_at,
            notes: None,
        })
    }

    /// Fetches ALL the addons (~90) and filters to MSFS2024 without scenery.
    async fn all_2024(&self) -> Result<Vec<Addon>, SourceError> {
        let v = self
            .api_get("/api/addons?depth=2&limit=200&sort=-createdAt")
            .await?;
        let docs = v
            .get("docs")
            .and_then(|d| d.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(docs
            .iter()
            .filter(|d| Self::is_2024(d) && !Self::is_scenery(d))
            .filter_map(|d| self.map_addon(d))
            .collect())
    }
}

#[async_trait]
impl Source for SkyboundSource {
    fn id(&self) -> &'static str {
        "skybound"
    }
    fn name(&self) -> &'static str {
        "Skybound"
    }
    fn home_url(&self) -> &'static str {
        BASE
    }

    async fn search(&self, query: &str) -> Result<Vec<Addon>, SourceError> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        // API PayloadCMS: where[title][like] (case-insensitive).
        let path = format!(
            "/api/addons?where[title][like]={}&depth=2&limit=100&sort=-createdAt",
            urlencoding::encode(q)
        );
        let v = self.api_get(&path).await?;
        let docs = v
            .get("docs")
            .and_then(|d| d.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(docs
            .iter()
            .filter(|d| Self::is_2024(d) && !Self::is_scenery(d))
            .filter_map(|d| self.map_addon(d))
            .collect())
    }

    async fn browse(&self, page: usize) -> Result<BrowsePage, SourceError> {
        let all = self.all_2024().await?;
        let page = page.max(1);
        let start = (page - 1) * PER_PAGE;
        let slice: Vec<Addon> = all.iter().skip(start).take(PER_PAGE).cloned().collect();
        let has_more = start + slice.len() < all.len();
        Ok(BrowsePage {
            addons: slice,
            page,
            has_more,
        })
    }
}
