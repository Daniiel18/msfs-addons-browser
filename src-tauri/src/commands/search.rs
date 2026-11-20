use crate::db::repo;
use crate::logger::CmdTimer;
use crate::sources::{Addon, BrowsePage, SourceDescriptor};
use crate::{cmd_log, AppState};

#[tauri::command]
pub async fn list_sources(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<SourceDescriptor>, String> {
    cmd_log!("list_sources");
    Ok(state.sources.iter().map(|s| s.descriptor()).collect())
}

#[tauri::command]
pub async fn search(
    query: String,
    source_id: String,
    kind: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<Addon>, String> {
    cmd_log!("search", "query={:?} source={} kind={:?}", query, source_id, kind);
    let _t = CmdTimer::start("search");
    let source = state
        .source(&source_id)
        .ok_or_else(|| format!("unknown source: {}", source_id))?;

    // (26/10) Filter by type (aerohub); the other sources ignore it.
    let res = match kind.as_deref().filter(|k| !k.is_empty()) {
        Some(k) => source.search_kind(&query, k).await,
        None => source.search(&query).await,
    };
    let addons = res.map_err(|e| {
        tracing::error!(
            "search('{}', source={}) error: {e}",
            query,
            source_id
        );
        e.to_string()
    })?;
    tracing::info!(
        "search('{}', source={}) → {} resultados",
        query,
        source_id,
        addons.len()
    );

    for a in &addons {
        if let Err(e) = repo::upsert_addon(&state.db, a).await {
            tracing::warn!("failed to cache addon {}: {}", a.id, e);
        }
    }
    Ok(addons)
}

/// (25/10) Opens a specific catalog addon (updates modal and
/// bell): it looks it up in its source by its name (and by its ICAO if the
/// name does not bring it) and returns only that one, with its download links. If
/// the source no longer lists it, it returns what it found.
#[tauri::command]
pub async fn catalog_addon(
    addon_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<Addon>, String> {
    cmd_log!("catalog_addon", "id={}", addon_id);
    let (source_id, name, icao) = repo::addon_lookup(&state.db, &addon_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("addon no encontrado en el catálogo: {addon_id}"))?;
    let source = state
        .source(&source_id)
        .ok_or_else(|| format!("unknown source: {}", source_id))?;
    let mut fallback = Vec::new();
    for q in std::iter::once(name).chain(icao) {
        let mut found = source.search(&q).await.map_err(|e| e.to_string())?;
        for a in &found {
            if let Err(e) = repo::upsert_addon(&state.db, a).await {
                tracing::warn!("failed to cache addon {}: {}", a.id, e);
            }
        }
        if let Some(i) = found.iter().position(|a| a.id == addon_id) {
            return Ok(vec![found.swap_remove(i)]);
        }
        if fallback.is_empty() {
            fallback = found;
        }
    }
    tracing::info!("catalog_addon({addon_id}): {source_id} no longer lists it; {} results", fallback.len());
    Ok(fallback)
}

/// Walks a `source`'s paginated catalog (no query). The home
/// screen uses it to show the user the most recent addons
/// instead of an empty placeholder. The source decides the
/// amount per page — the frontend only paints `addons` and respects
/// `hasMore` to decide whether to draw a "Next" button.
#[tauri::command]
pub async fn browse_source(
    source_id: String,
    page: usize,
    kind: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<BrowsePage, String> {
    cmd_log!("browse_source", "source={} page={} kind={:?}", source_id, page, kind);
    let _t = CmdTimer::start("browse_source");
    let source = state
        .source(&source_id)
        .ok_or_else(|| format!("unknown source: {}", source_id))?;

    let res = match kind.as_deref().filter(|k| !k.is_empty()) {
        Some(k) => source.browse_kind(page.max(1), k).await,
        None => source.browse(page.max(1)).await,
    };
    let result = res.map_err(|e| {
        tracing::error!("browse_source({}, page={}) error: {e}", source_id, page);
        e.to_string()
    })?;
    tracing::info!(
        "browse_source({}, page={}) → {} addons, hasMore={}",
        source_id,
        page,
        result.addons.len(),
        result.has_more
    );

    // We also persist the addons in the cache — so an update
    // detector that shares an ICAO with an installed package
    // can resolve even without the user having typed a search.
    for a in &result.addons {
        if let Err(e) = repo::upsert_addon(&state.db, a).await {
            tracing::warn!("failed to cache addon {}: {}", a.id, e);
        }
    }
    Ok(result)
}
