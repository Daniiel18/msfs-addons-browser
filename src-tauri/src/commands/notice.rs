//! (23/10) Desktop notice with SimFleet's design (see `desktop_notice`).

/// Shows a notice in the corner of the screen. `kind`: "info" | "success" | "error".
/// `anchor: "app"` puts it in the corner of the SimFleet window (e.g. so that
/// it shows above flightsim.to); otherwise, in the monitor's.
#[tauri::command]
pub async fn desktop_notice(
    app: tauri::AppHandle,
    title: String,
    body: Option<String>,
    kind: Option<String>,
    anchor: Option<String>,
) -> Result<(), String> {
    crate::desktop_notice::show(&app, title, body, kind, anchor.as_deref() == Some("app"));
    Ok(())
}
