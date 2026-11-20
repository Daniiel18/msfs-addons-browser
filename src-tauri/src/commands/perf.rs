//! (v5.0.0) Commands of the per-airport performance (FPS) engine.
//!
//! The frontend passes `install_path` (the addon's folder in Community)
//! directly — it always has it in `CommunityPackage.installPath`.
//!
//! Key: to download the correct "Optional Configuration" note you have to
//! resolve the page of the INSTALLED DEVELOPER (e.g. Aerosoft's
//! ENGM, not JustSim's or Orbx's). We do it by crossing the
//! `developer` of the SceneryAddons result with the package's `creator`
//! and the `folderName` tokens.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::{stream, StreamExt};

use crate::logger::CmdTimer;
use crate::perf_config::{self, PerfConfig, ToggleResult};
use crate::sources::{Addon, Source};
use crate::{cmd_log, AppState};

/// Item for the bulk scans.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PerfScanItem {
    pub folder_name: String,
    pub install_path: String,
    #[serde(default)]
    pub icao: Option<String>,
    #[serde(default)]
    pub creator: Option<String>,
}

/// Concurrency of the bulk scan against SceneryAddons. Modest so as not to
/// hammer the server with ~150 airports.
const SCAN_CONCURRENCY: usize = 4;

fn norm(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Does the SceneryAddons result correspond to the installed dev? It crosses the
/// result's `developer` with the package's `creator` and the `folder`.
fn dev_matches(addon: &Addon, creator: &str, folder: &str) -> bool {
    let dev = addon.developer.as_deref().unwrap_or("");
    let rd = norm(dev);
    if rd.len() < 3 {
        return false;
    }
    let cr = norm(creator);
    let fd = norm(folder);
    if !cr.is_empty() && (rd.contains(&cr) || cr.contains(&rd)) {
        return true;
    }
    // Primer token del developer ("Aerosoft") presente en folder/creator.
    let first = norm(dev.split_whitespace().next().unwrap_or(""));
    if first.len() >= 3 && (fd.contains(&first) || cr.contains(&first)) {
        return true;
    }
    rd.len() >= 3 && fd.contains(&rd)
}

/// Resolves the URL of the installed DEV's airport page. If there are
/// several devs for the ICAO and none matches, it returns `None` (we do not
/// guess — downloading the wrong note gives incorrect options).
async fn resolve_page_url(
    source: &Arc<dyn Source>,
    icao: &str,
    creator: &str,
    folder: &str,
) -> Option<String> {
    let addons = match source.search(icao).await {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!("perf: search {icao} failed: {e}");
            return None;
        }
    };
    let hits: Vec<&Addon> = addons
        .iter()
        .filter(|a| {
            !a.page_url.is_empty()
                && a.icao
                    .as_deref()
                    .map(|c| c.eq_ignore_ascii_case(icao))
                    .unwrap_or(false)
        })
        .collect();
    // 1) Coincidencia por developer.
    if let Some(a) = hits.iter().find(|a| dev_matches(a, creator, folder)) {
        return Some(a.page_url.clone());
    }
    // 2) A single result for the ICAO → no ambiguity, use it.
    if hits.len() == 1 {
        return Some(hits[0].page_url.clone());
    }
    // 3) Varios devs y ninguno coincide → no adivinar.
    None
}

async fn fetch_html(http: &reqwest::Client, url: &str) -> String {
    match http.get(url).send().await {
        Ok(resp) => match resp.error_for_status() {
            Ok(ok) => ok.text().await.unwrap_or_default(),
            Err(e) => {
                tracing::warn!("perf: {url} returned error: {e}");
                String::new()
            }
        },
        Err(e) => {
            tracing::warn!("perf: no se pudo bajar {url}: {e}");
            String::new()
        }
    }
}

/// Returns the `folderName`s that ALREADY have a `config/simfleet_perf.json`
/// with real options (from the page or after a toggle) — for the badge.
/// It does NOT do a permissive scan.
#[tauri::command]
pub async fn perf_list_optimizable(items: Vec<PerfScanItem>) -> Result<Vec<String>, String> {
    cmd_log!("perf_list_optimizable", "n={}", items.len());
    let _t = CmdTimer::start("perf_list_optimizable");
    tokio::task::spawn_blocking(move || {
        items
            .into_iter()
            .filter(|it| perf_config::has_optional_objects(Path::new(&it.install_path)))
            .map(|it| it.folder_name)
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| crate::tr!("perf.scanTaskFailed", e = e))
}

/// (Bulk scanner) For each installed airport with an ICAO, it resolves the
/// installed DEV's page on SceneryAddons, downloads the note, parses it and
/// writes the config ONLY if the page provides it. It returns the `folderName`s
/// that ended up optimizable (for their badges). Limited concurrency.
#[tauri::command]
pub async fn perf_scan_all_from_source(
    items: Vec<PerfScanItem>,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<String>, String> {
    cmd_log!("perf_scan_all_from_source", "n={}", items.len());
    let _t = CmdTimer::start("perf_scan_all_from_source");
    let source = state
        .source("sceneryaddons")
        .ok_or_else(|| crate::tr!("perf.sourceUnavailable"))?;
    let http = state.http.clone();

    let found: Vec<String> = stream::iter(
        items
            .into_iter()
            .filter(|it| it.icao.as_deref().map(|c| c.len() == 4).unwrap_or(false)),
    )
    .map(|it| {
        let source = source.clone();
        let http = http.clone();
        async move {
            let icao = it.icao.clone().unwrap_or_default();
            let creator = it.creator.clone().unwrap_or_default();
            let page_url = resolve_page_url(&source, &icao, &creator, &it.folder_name).await?;
            let html = fetch_html(&http, &page_url).await;
            if html.is_empty() {
                return None;
            }
            let dir = PathBuf::from(&it.install_path);
            let folder = it.folder_name.clone();
            let icao_opt = it.icao.clone();
            let out_folder = it.folder_name.clone();
            let got = tokio::task::spawn_blocking(move || {
                perf_config::enrich_page_note_only(&dir, &folder, icao_opt, &html).is_some()
            })
            .await
            .unwrap_or(false);
            got.then_some(out_folder)
        }
    })
    .buffer_unordered(SCAN_CONCURRENCY)
    .filter_map(|x| async move { x })
    .collect()
    .await;

    tracing::info!(
        "perf scan: {} aeropuerto(s) con Optional Configuration",
        found.len()
    );
    Ok(found)
}

/// Reads (or generates by local scan) the addon's performance
/// manifest. `None` if the scenery has no optional objects.
#[tauri::command]
pub async fn perf_read_config(
    install_path: String,
    folder_name: String,
    icao: Option<String>,
) -> Result<Option<PerfConfig>, String> {
    cmd_log!("perf_read_config", "folder={folder_name}");
    let _t = CmdTimer::start("perf_read_config");
    let dir = PathBuf::from(&install_path);
    tokio::task::spawn_blocking(move || perf_config::read_or_generate(&dir, &folder_name, icao))
        .await
        .map_err(|e| crate::tr!("perf.readTaskFailed", e = e))
}

/// Applies a toggle: renames the option's files atomically
/// with rollback. `enable=false` disables (gains FPS).
#[tauri::command]
pub async fn perf_toggle_option(
    install_path: String,
    option_id: String,
    enable: bool,
) -> Result<ToggleResult, String> {
    cmd_log!("perf_toggle_option", "opt={option_id} enable={enable}");
    let _t = CmdTimer::start("perf_toggle_option");
    let dir = PathBuf::from(&install_path);
    tokio::task::spawn_blocking(move || perf_config::apply_toggle(&dir, &option_id, enable))
        .await
        .map_err(|e| crate::tr!("perf.toggleTaskFailed", e = e))?
        .map_err(|e| format!("{e:#}"))
}

/// (Modal button) Enriches the config by downloading the installed DEV's
/// note on SceneryAddons. It resolves the page by `creator`+`folder`.
/// If there is no dev/network match, it falls back to the local scan.
#[tauri::command]
pub async fn perf_enrich_from_source(
    install_path: String,
    folder_name: String,
    icao: Option<String>,
    creator: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<Option<PerfConfig>, String> {
    cmd_log!("perf_enrich_from_source", "folder={folder_name}");
    let _t = CmdTimer::start("perf_enrich_from_source");

    let html = match state.source("sceneryaddons") {
        Some(source) => {
            let icao_str = icao.clone().unwrap_or_default();
            let creator_str = creator.clone().unwrap_or_default();
            if icao_str.len() == 4 {
                match resolve_page_url(&source, &icao_str, &creator_str, &folder_name).await {
                    Some(url) => fetch_html(&state.http, &url).await,
                    None => String::new(),
                }
            } else {
                String::new()
            }
        }
        None => String::new(),
    };

    let dir = PathBuf::from(&install_path);
    tokio::task::spawn_blocking(move || {
        if html.is_empty() {
            perf_config::read_or_generate(&dir, &folder_name, icao)
        } else {
            perf_config::enrich_with_html(&dir, &folder_name, icao, &html)
        }
    })
    .await
    .map_err(|e| crate::tr!("perf.enrichTaskFailed", e = e))
}
