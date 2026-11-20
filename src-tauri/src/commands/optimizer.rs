use crate::cmd_log;
use crate::optimizer::{self, CleanedCache, OptimizerReport};

/// (06/11) Card, MSFS settings, caches and Windows tips.
#[tauri::command]
pub async fn optimizer_report() -> Result<OptimizerReport, String> {
    optimizer::report().await.map_err(|e| e.to_string())
}

/// (06/11) Empties the ticked caches. They arrive by id: the front end sends no paths.
#[tauri::command]
pub async fn optimizer_clean(ids: Vec<String>) -> Result<Vec<CleanedCache>, String> {
    cmd_log!("optimizer_clean", "{:?}", ids);
    optimizer::clean(ids).await.map_err(|e| e.to_string())
}
