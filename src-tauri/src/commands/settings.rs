//! Persistent configuration commands.
//!
//! Everything is stored in the `settings` table (k/v). The table has existed
//! since migration 001 and since 009 (`simbrief_pilot_id`);
//! here we add the new keys:
//!
//!   · `pref_show_simconnect_lines`   — bool
//!   · `pref_check_updates_on_start`  — bool
//!   · `pref_minimize_to_tray`        — bool (Close = hide)
//!   · `pref_desktop_notices`         — bool (notices over the desktop/sim)
//!
//! **Autostart with Windows** is managed by `tauri-plugin-autostart`
//! writing to `HKEY_CURRENT_USER\…\Run`. We do not persist the bool
//! in the DB because the plugin already reads it from the registry — the single
//! source of truth.

use std::collections::HashMap;
use std::sync::atomic::Ordering;

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tauri_plugin_autostart::ManagerExt;

use crate::AppState;

/// Snapshot of all the preferences relevant to the UI.
/// We always return **all** the keys with their defaults so
/// the frontend does not have to wire up "if it is empty use X".
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub show_simconnect_lines: bool,
    pub check_updates_on_start: bool,
    pub minimize_to_tray: bool,
    /// Notices in a small window over the desktop and the sim (downloads,
    /// errors while SimFleet is in the background).
    pub desktop_notices: bool,
    pub onboarding_completed: bool,
    /// Visual theme: "dark" (default) or "light". It controls the `dark`
    /// class on `<html>` (Tailwind class-based) and the FlightBook
    /// map's basemap.
    pub theme: String,
    /// (v3.1.0) UI language: "auto" | "es" | "en". Default "auto".
    pub language: String,
    /// (v3.39.0 #3) Units PER CATEGORY. Each quantity is chosen
    /// separately; the Imperial/Metric preset is only a UI shortcut. Users
    /// of v3.28–v3.38 (who only had `pref_unit_system`)
    /// migrate each category from that value — see `unit_pref`.
    pub unit_weight: String,   // "kg" | "lb"
    pub unit_altitude: String, // "ft" | "m"
    pub unit_speed: String,    // "kt" | "kmh" | "mph"
    pub unit_vs: String,       // "fpm" | "ms"
    pub unit_distance: String, // "nm" | "km" | "mi"
    pub unit_pressure: String, // "inHg" | "hPa"
    /// (v3.28.0 P7.11) Temperature unit: "C" | "F". Separate from the
    /// system because some imperial users want °C anyway
    /// (the worldwide METAR standard). Default "C".
    pub temp_unit: String,
    pub autostart_enabled: bool,
    pub simbrief_pilot_id: Option<String>,
    /// Detected Community folder — we show it read-only so
    /// the user knows which disk/path the app is reading.
    pub community_path: Option<String>,
    /// Absolute path to the logs folder (`<app_data>/logs/`).
    pub logs_path: Option<String>,
    /// Path to the app's data directory (`<app_data>/`).
    pub app_data_path: Option<String>,
    /// (v5.1.0) Active MSFS version: "msfs2020" | "msfs2024". Empty =
    /// not chosen yet → the frontend shows the choice modal on
    /// startup. It controls the SceneryAddons catalog filter and the
    /// Community folder preference.
    pub sim_version: String,
    /// (v6 #3) Live VS — Supabase Realtime credentials (multiplayer).
    /// Empty = feature disabled. They are stored in `settings`, NOT in code.
    pub vs_supabase_url: String,
    /// (v7) Discord Rich Presence: show on Discord what you are flying.
    pub discord_rpc_enabled: bool,
    /// (v7) Application ID from the Discord portal (per machine, not synced).
    pub discord_app_id: String,
    pub vs_supabase_key: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            show_simconnect_lines: true,
            check_updates_on_start: true,
            minimize_to_tray: false,
            desktop_notices: true,
            onboarding_completed: false,
            theme: "dark".to_string(),
            language: "auto".to_string(),
            unit_weight: "lb".to_string(),
            unit_altitude: "ft".to_string(),
            unit_speed: "kt".to_string(),
            unit_vs: "fpm".to_string(),
            unit_distance: "nm".to_string(),
            unit_pressure: "inHg".to_string(),
            temp_unit: "C".to_string(),
            autostart_enabled: false,
            simbrief_pilot_id: None,
            community_path: None,
            logs_path: None,
            app_data_path: None,
            sim_version: String::new(),
            vs_supabase_url: String::new(),
            discord_rpc_enabled: false,
            discord_app_id: String::new(),
            vs_supabase_key: String::new(),
        }
    }
}

#[tauri::command]
pub async fn get_app_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<AppSettings, String> {
    let kv = read_settings_map(&state.db).await.map_err(|e| e.to_string())?;
    let autostart_enabled = app.autolaunch().is_enabled().unwrap_or(false);
    let community_path = match crate::community::detect_community_folder() {
        Ok(Some(info)) if info.exists => Some(info.path),
        _ => None,
    };
    // (v3.2.0) PORTABLE data path — we resolve relative to the exe just like
    // `init_state`. If it fails it falls back to the OS `app_data_dir` as a
    // last resort. This reflects in the UI where the data really is
    // (the installation folder, not `%APPDATA%`).
    // (v7 fix) SINGLE source of truth: the real `data_dir` resolved in
    // `init_state` (with a write test + fallback to %LOCALAPPDATA%). Before it
    // was re-derived here with different logic and in the fallback case it reported a
    // wrong path (an empty folder) — the user could not find their logs.
    let app_data_path = Some(state.data_dir.to_string_lossy().into_owned());
    let logs_path = Some(state.data_dir.join("logs").to_string_lossy().into_owned());
    Ok(AppSettings {
        show_simconnect_lines: as_bool(&kv, "pref_show_simconnect_lines", true),
        check_updates_on_start: as_bool(&kv, "pref_check_updates_on_start", true),
        minimize_to_tray: as_bool(&kv, "pref_minimize_to_tray", false),
        desktop_notices: as_bool(&kv, "pref_desktop_notices", true),
        onboarding_completed: as_bool(&kv, "pref_onboarding_completed", false),
        theme: kv
            .get("pref_theme")
            .cloned()
            .unwrap_or_else(|| "dark".to_string()),
        language: kv
            .get("pref_language")
            .cloned()
            .unwrap_or_else(|| "auto".to_string()),
        // (v3.39.0 #3) Per category, with migration from the legacy
        // `pref_unit_system` when a category is not set.
        unit_weight: unit_pref(&kv, "pref_unit_weight", &["kg", "lb"], "kg", "lb"),
        unit_altitude: unit_pref(&kv, "pref_unit_altitude", &["ft", "m"], "m", "ft"),
        unit_speed: unit_pref(&kv, "pref_unit_speed", &["kt", "kmh", "mph"], "kmh", "kt"),
        unit_vs: unit_pref(&kv, "pref_unit_vs", &["fpm", "ms"], "ms", "fpm"),
        unit_distance: unit_pref(&kv, "pref_unit_distance", &["nm", "km", "mi"], "km", "nm"),
        unit_pressure: unit_pref(&kv, "pref_unit_pressure", &["inHg", "hPa"], "hPa", "inHg"),
        temp_unit: kv
            .get("pref_temp_unit")
            .filter(|s| matches!(s.as_str(), "C" | "F"))
            .cloned()
            .unwrap_or_else(|| "C".to_string()),
        autostart_enabled,
        simbrief_pilot_id: kv
            .get("simbrief_pilot_id")
            .filter(|s| !s.trim().is_empty())
            .cloned(),
        community_path,
        logs_path,
        app_data_path,
        sim_version: kv.get("pref_sim_version").cloned().unwrap_or_default(),
        vs_supabase_url: kv.get("vs_supabase_url").cloned().unwrap_or_default(),
        discord_rpc_enabled: as_bool(&kv, "pref_discord_rpc_enabled", false),
        discord_app_id: kv.get("discord_app_id").cloned().unwrap_or_default(),
        vs_supabase_key: kv.get("vs_supabase_key").cloned().unwrap_or_default(),
    })
}

/// Generic setter: the frontend passes `key, value` and it is stored in
/// `settings` (toggles, units, language and the like).
#[tauri::command]
pub async fn set_app_setting(
    key: String,
    value: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    if !is_valid_key(&key) {
        return Err(crate::tr!("settings.invalidKey", key = key));
    }
    crate::settings_kv::set(&state.db, &key, &value)
        .await
        .map_err(|e| e.to_string())?;
    // When the user toggles «minimize to tray», we sync the atomic
    // flag that the window close handler reads. Without this, the change
    // would only take effect on restarting the app.
    if key == "pref_minimize_to_tray" {
        let on = matches!(value.as_str(), "1" | "true" | "yes");
        state.minimize_to_tray.store(on, Ordering::Relaxed);
    }
    if key == "pref_desktop_notices" {
        crate::desktop_notice::set_enabled(matches!(value.as_str(), "1" | "true" | "yes"));
    }
    // (v5.1.0) MSFS version: updates the atomic flag instantly
    // (although the UI asks for a restart to reapply Community/scan).
    if key == "pref_sim_version" {
        crate::sim::set_from_str(&value);
    }
    Ok(())
}

/// (v7.1) The frontend pushes the resolved locale ("es"/"en") so that the backend's
/// user-facing messages (command errors, `DownloadJob`, events)
/// come out in the right language. It is called at bootstrap and on language change.
#[tauri::command]
pub fn set_backend_locale(app: tauri::AppHandle, locale: String) {
    crate::i18n::set_locale(&locale);
    // The tray menu was built before the interface sent its language.
    if let Some(tray) = app.tray_by_id("main-tray") {
        if let Ok(menu) = crate::tray_menu(&app) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}

/// Clears all the `pref_*` keys — returns the toggles to their
/// defaults. It does not touch `simbrief_pilot_id` nor the airport dataset
/// (those are data, not preferences).
#[tauri::command]
pub async fn reset_settings(state: tauri::State<'_, AppState>) -> Result<u64, String> {
    let r = sqlx::query("DELETE FROM settings WHERE key LIKE 'pref_%'")
        .execute(&state.db)
        .await
        .map_err(|e| e.to_string())?;
    // The flags the app reads live go back to their defaults too.
    state.minimize_to_tray.store(false, Ordering::Relaxed);
    crate::desktop_notice::set_enabled(true);
    Ok(r.rows_affected())
}

/// Autostart toggle — we delegate to the plugin so it writes to
/// the registry. We do not touch the DB; the plugin is the source of truth.
#[tauri::command]
pub async fn set_autostart(
    enabled: bool,
    app: tauri::AppHandle,
) -> Result<bool, String> {
    let manager = app.autolaunch();
    let already = manager.is_enabled().unwrap_or(false);
    if enabled && !already {
        manager
            .enable()
            .map_err(|e| crate::tr!("settings.autostartEnableFailed", e = e))?;
    } else if !enabled && already {
        manager
            .disable()
            .map_err(|e| crate::tr!("settings.autostartDisableFailed", e = e))?;
    }
    Ok(manager.is_enabled().unwrap_or(false))
}

/// Clears the update_check_cache + gsx_lookups caches. Useful when
/// the user suspects a cached value is stale and
/// wants to force a refresh without waiting for the TTL.
#[tauri::command]
pub async fn clear_caches(state: tauri::State<'_, AppState>) -> Result<u64, String> {
    let pool = &state.db;
    let r1 = sqlx::query("DELETE FROM update_check_cache")
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;
    let r2 = sqlx::query("DELETE FROM gsx_lookups")
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(r1.rows_affected() + r2.rows_affected())
}

// -----------------------------------------------------------------
// Helpers
// -----------------------------------------------------------------

fn is_valid_key(key: &str) -> bool {
    matches!(
        key,
        "pref_show_simconnect_lines"
            | "pref_check_updates_on_start"
            | "pref_minimize_to_tray"
            | "pref_desktop_notices"
            | "pref_onboarding_completed"
            // `pref_theme`: "dark" | "light" — controls the CSS class
            // on <html> (Tailwind class-based dark mode).
            | "pref_theme"
            // (v3.1.0) UI language: "auto" | "es" | "en".
            | "pref_language"
            // (v3.39.0 #3) Units per category (+ temperature).
            | "pref_unit_weight"
            | "pref_unit_altitude"
            | "pref_unit_speed"
            | "pref_unit_vs"
            | "pref_unit_distance"
            | "pref_unit_pressure"
            | "pref_temp_unit"
            // (v5.1.0) Active MSFS version: "msfs2020" | "msfs2024".
            | "pref_sim_version"
            // (v6 #2b) Best Landings — recording config (inherited from
            // LandingToast, without AutoLaunch since we control that ourselves).
            // (v6.2.18) rec_clip_seconds / rec_unlimited /
            // rec_monitor_index / rec_source_type / rec_ffmpeg_path /
            // rec_audio_device were removed — settings of old engines that nothing reads anymore.
            // (v7) Discord Rich Presence: toggle + Application ID.
            | "pref_discord_rpc_enabled"
            | "discord_app_id"
            | "rec_enabled"
            | "rec_osd_position"
            | "rec_output_path"
            | "rec_max_clips"
            | "rec_microphone"
            | "rec_osd_enabled"
            | "rec_fps"
            // (v6 #3) Live VS — credenciales de Supabase Realtime.
            | "vs_supabase_url"
            | "vs_supabase_key"
    )
}

fn as_bool(kv: &HashMap<String, String>, key: &str, default: bool) -> bool {
    kv.get(key)
        .map(|s| matches!(s.as_str(), "1" | "true" | "yes"))
        .unwrap_or(default)
}

/// (v3.39.0 #3) Reads a per-category unit preference. If the key
/// does not exist or holds an invalid value, it MIGRATES from the legacy
/// `pref_unit_system` ("metric" → `metric_default`, otherwise
/// `imperial_default`), so that users of v3.28–v3.38
/// keep their choice when moving to the per-category model.
fn unit_pref(
    kv: &HashMap<String, String>,
    key: &str,
    allowed: &[&str],
    metric_default: &str,
    imperial_default: &str,
) -> String {
    if let Some(v) = kv.get(key) {
        if allowed.contains(&v.as_str()) {
            return v.clone();
        }
    }
    let legacy_metric = kv
        .get("pref_unit_system")
        .map(|s| s == "metric")
        .unwrap_or(false);
    if legacy_metric {
        metric_default.to_string()
    } else {
        imperial_default.to_string()
    }
}

async fn read_settings_map(pool: &SqlitePool) -> anyhow::Result<HashMap<String, String>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT key, value FROM settings",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().collect())
}

