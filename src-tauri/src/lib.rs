pub mod achievements;
pub mod profiles;
// (16/11) AMD Adrenalin fix for MSFS (formerly a script with its scheduled task).
#[cfg(windows)]
pub mod adrenalin;
pub mod airac;
pub mod aircraft_maintenance;
pub mod airline_economy;
pub mod bug_report;
pub mod fleet_report;
pub mod error_capture;
pub mod live_report;
pub mod airport_card;
pub mod airport_thumbs;
pub mod airports;
pub mod cloud_sync;
pub mod ledger_sync;
pub mod maint_prices;
pub mod owner_ids;
pub mod commands;
pub mod community;
pub mod community_scanner;
pub mod cross_link;
pub mod damage;
pub mod db;
pub mod desktop_notice;
pub mod tl_i18n;
pub mod diagnostics;
pub mod discord_rpc;
pub mod drop_install;
pub mod download;
pub mod flight_autosave;
pub mod flight_log;
pub mod folder_link;
pub mod i18n;
pub mod flight_report;
pub mod flightsim_track;
pub mod fsto_account;
pub mod livery_meta;
pub mod gsx;
pub mod gsx_service_sync;
pub mod gsx_update;
// (v4.3.0) Reader of the gate that GSX shows in its in-sim menu (file on
// disk). It covers airports WITHOUT a GSX profile, where the INI gives no match and
// the simulator's Facility Data API returns nothing in MSFS 2020.
pub mod gsx_menu;
pub mod gsx_parking;
pub mod install;
pub mod landing_recorder;
// (8.4.0) Landing clip trimming with the Windows transcoder.
pub mod clip_repair;
pub mod clip_trim;
// (16/11) Landing clip thumbnails (the image Windows provides).
pub mod clip_thumb;
pub mod logger;
// L-vars read straight through SimConnect (brake temperatures, GSX gate, tyre wear).
pub mod settings_kv;
pub mod sim_lvars;
pub mod user_backup;
pub mod addon_meta;
pub mod content_xml;
pub mod optimizer;
pub mod package_ops;
pub mod sim_content;
pub mod parser;
pub mod crew;
pub mod perf_config;
pub mod pilot_name;
pub mod planespotters;
pub mod runways;
// (8.4.x) Water, lavatories and catering charged by the Tech Log and GSX: refunds.
pub mod service_refunds;
pub mod pmdg_install;
pub mod pmdg_liveries;
// (15/11) PMDG CDU through their official SDK. Windows only.
pub mod pmdg_cdu;
pub mod scoring;
pub mod sim;
pub mod simbrief;
pub mod simconnect_ffi;
pub mod simconnect_watcher;
pub mod sources;
// (v7.4.2) Isolated test environment (2nd instance alongside the main one).
pub mod test_env;
pub mod updater;
pub mod updates;
pub mod vas_acars;
pub mod vas_summary;
// (19/10) Startup lock with the Windows account (Hello / password).
pub mod clip_protocol;
pub mod licensing;
pub mod techlog;
// (01/11) Stage 5a: TechLog's Cockpit, Cabin and Flights screens.
pub mod techlog_pages;
// (02/11) Stage 5b: own Tech Log's Cockpit (standard switches).
pub mod cockpit_std;
pub mod launch_flow;
pub mod link_conditions;
pub mod metar;
pub mod dispatch;
pub mod addon_docs;
pub mod mx;
// (v8.3 · Stage 6.1) Aircraft locations and transfers.
pub mod ferry;
// (v8.3 · Stage 6.2a) Real OpenSky flights (user's account).
pub mod opensky;
// (v8.3 · Stage 6.2b) Aircraft database (OpenSky + adsbdb) and real fleets.
pub mod aircraft_db;
// (v8.3 · Stage 6.2d) "Your aircraft": flights + TechLog + installed liveries.
pub mod my_fleet;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use download::manager::DownloadManager;
use gsx::GsxClient;
use sources::Source;
use tauri::Manager;

pub struct AppState {
    pub sources: Vec<Arc<dyn Source>>,
    pub db: sqlx::SqlitePool,
    pub downloads: DownloadManager,
    /// Cached client for flightsim.to queries (GSX Pro profiles).
    /// It shares the same `reqwest::Client` as the main sources.
    pub gsx: GsxClient,
    /// Shared HTTP client — used by the updater command to
    /// talk to the GitHub API. It is instantiated only once at
    /// startup to reuse the connection pool.
    pub http: reqwest::Client,
    /// Flag shared between the `pref_minimize_to_tray` setter and
    /// the window close handler. When it is `true`, closing the
    /// window hides it instead of exiting.
    pub minimize_to_tray: Arc<AtomicBool>,
    /// (v2.1.0) Drag-and-drop sessions in progress. Each entry is
    /// a tempdir + a list of inspected items, waiting for the
    /// selection modal's commit.
    pub drop_sessions: drop_install::DropSessions,
    /// (v6.2.38) Skybound credentials + session, shared with the
    /// `SkyboundSource` source. Updated by `skybound_set_credentials`.
    pub skybound_auth: Arc<tokio::sync::RwLock<sources::skybound::SkyboundAuth>>,
    /// (v6.2.60) Embedded-browser downloads pending installation,
    /// associated with the flightsim.to `file_id` they came from
    /// (`download_path → file_id`). Written in `on_download` and read in
    /// `drop_commit` to register update tracking for those addons.
    pub livery_downloads: Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
    /// (v7 fix) REAL data dir resolved in `init_state` (portable next to the
    /// exe, or the `%LOCALAPPDATA%\SimFleet\data` fallback if the exe is not
    /// writable). Single source of truth: `get_app_settings` reads it from here
    /// to report the correct `appDataPath`/`logsPath` (before it re-derived them
    /// with different logic and in the fallback case showed a wrong path).
    pub data_dir: std::path::PathBuf,
}

impl AppState {
    pub fn source(&self, id: &str) -> Option<Arc<dyn Source>> {
        self.sources.iter().find(|s| s.id() == id).cloned()
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // (28/11) Child process that talks to AMD's ADLX for the GPU tuning
    // (`adrenalin::gpu_tuning`): it does its job and exits before anything
    // of the app starts.
    #[cfg(windows)]
    {
        if let Some(code) = adrenalin::gpu_tuning::helper_main() {
            std::process::exit(code);
        }
    }
    // (v6) SAFE MODE — `SIMFLEET_SAFE_MODE=1`. It allows running a SECOND
    // SimFleet instance (test build) alongside the main one while
    // the user flies: it skips single-instance (below), does NOT start the
    // SimConnect watcher nor the cloud auto-sync (see init_state). This way it
    // neither captures nor overwrites the data of the flight in progress (neither local nor on Drive).
    let safe_mode = test_env::is_active();
    if safe_mode {
        // (v7.4.2) The test dir is resolved NOW (before creating any
        // webview) to also isolate the WebView2 profile: localStorage,
        // cookies and sessions of the test instance live in their own dir
        // and do not touch the main one's. WebView2 gives this variable priority
        // over the dir that Tauri passes it.
        match test_env::data_dir() {
            Ok(dir) => {
                std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", dir.join("webview2"));
                eprintln!(
                    "[SimFleet] TEST ENVIRONMENT active — data in {} (secondary instance allowed).",
                    dir.display()
                );
            }
            Err(e) => {
                eprintln!("[SimFleet] ENTORNO DE PRUEBAS: {e:#}");
                std::process::exit(1);
            }
        }
    }
    /// Windows whose JavaScript may invoke Tauri commands. The external ones
    /// (fsto-embed, livery-browser, hoster-dl-*, fsto-account) load third-party
    /// pages: if they could call `invoke()`, any injected JS or
    /// XSS on those pages would run arbitrary commands on the machine.
    fn is_local_webview(label: &str) -> bool {
        matches!(label, "main" | "osd" | "desktop-notice")
    }

    let mut builder = tauri::Builder::default()
        .register_asynchronous_uri_scheme_protocol(clip_protocol::SCHEME, clip_protocol::handle);
    // (v2.2.0) Single instance — if the app is already running, opening the .exe
    // again sends the args to the existing instance and brings its window
    // to the front. In SAFE MODE it is NOT registered, to allow the 2nd instance.
    if !safe_mode {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // (v8.3) `get_window`: also with the flightsim.to webview inside.
            if let Some(win) = app.get_window("main") {
                let _ = win.show();
                let _ = win.unminimize();
                let _ = win.set_focus();
            }
        }));
    }
    // (v7.4.2) In tests: a synchronous mark for the frontend (test Supabase
    // tables/channels from the first render) and an autostart with its own name and
    // argument, so as not to overwrite the main one's «SimFleet» entry.
    let autostart = if safe_mode {
        builder = builder.plugin(
            tauri::plugin::Builder::<tauri::Wry, ()>::new("simfleet-test-env")
                .js_init_script(test_env::js_init_script())
                .build(),
        );
        tauri_plugin_autostart::Builder::new()
            .app_name(test_env::AUTOSTART_NAME)
            .arg(test_env::CLI_FLAG)
            .build()
    } else {
        tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, None)
    };
    builder
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_opener::init())
        // Native file selection dialog — it backs the
        // «Install from file…» flow in the header. The plugin is registered
        // before `setup` because the state initialization does not
        // need it, but the commands do (resolved at runtime).
        .plugin(tauri_plugin_dialog::init())
        // Autostart with Windows. We pass `vec![]` as extra args —
        // the executable will start with its defaults. The plugin registers
        // / deletes `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`
        // according to `manager.enable()` / `manager.disable()`.
        .plugin(autostart)
        .setup(|app| {
            let handle_for_init = app.handle().clone();
            let handle_for_tray = app.handle().clone();
            let state = tauri::async_runtime::block_on(async move {
                init_state(&handle_for_init).await
            })?;
            // Tray icon — menu with "Show" and "Quit". The `minimize_to_tray`
            // flag decides whether closing the window
            // hides or closes it; the tray icon keeps working
            // as a switch to show/hide.
            init_tray(&handle_for_tray)?;
            // (19/10) Sync with Fenix/PMDG TechLog: live listening +
            // charges for its maintenance in Finances.
            let techlog_pool = state.db.clone();
            // (v8.3 · Stage 6.2a) Real OpenSky flights every 30 min.
            opensky::spawn_loop(state.db.clone(), state.http.clone());
            licensing::spawn_renewal(app.handle().clone(), state.data_dir.clone());
            licensing::spawn_pending_drive(app.handle().clone(), state.data_dir.clone());
            app.manage(state);
            techlog::spawn_watchers(app.handle().clone(), techlog_pool.clone());
            // (26/10) Updates from the flightsim.to account (on open and
            // every 6 h).
            fsto_account::spawn_loop(app.handle().clone(), techlog_pool.clone());
            // (21/10) Recalculates once the already-scored flights if the
            // rubric changed (per-aircraft readings, altitude-based phases, new rules).
            {
                let pool = techlog_pool.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                    if let Err(e) = scoring::rescore_all_if_needed(&pool).await {
                        tracing::warn!(target: "scoring", "recalculating flights: {e:#}");
                    }
                    // (24/10) Once: maintenance charges already made, at real prices.
                    maint_prices::reprice_history_once(&pool).await;
                });
            }
            // (14/11) Without TechLog: failed parts put their failure on the Fenix.
            mx::failures::spawn(app.handle().clone(), techlog_pool.clone());
            // (16/11) In-flight failures: parts are evaluated while the flight is open.
            mx::live::spawn(app.handle().clone(), techlog_pool.clone());
            // (19/10) Stage 3B: the airline's overnight maintenance.
            mx::spawn_nightly(app.handle().clone(), techlog_pool);
            // (v7.4.2) Title of the test instance (taskbar / Alt-Tab).
            // Before, the frontend set it with `setTitle`, but the capability
            // does not include `core:window:allow-set-title` → it failed silently
            // and the window was called "SimFleet" just like the main one.
            if test_env::is_active() {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.set_title("SimFleet — ENTORNO DE PRUEBAS");
                }
            }
            // (v6.2.3) Windows: disables WebView2's accelerator keys
            // (F5 / Ctrl+R reload the app and JS cannot stop them — they are
            // accelerators the host processes at the native level) and the default
            // context menu. The app is NOT a browser.
            #[cfg(target_os = "windows")]
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.with_webview(|webview| {
                    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings3;
                    use windows_core::Interface;
                    // SAFETY: WebView2 COM API; runs on the UI thread.
                    unsafe {
                        let controller = webview.controller();
                        if let Ok(core) = controller.CoreWebView2() {
                            if let Ok(settings) = core.Settings() {
                                let _ =
                                    settings.SetAreDefaultContextMenusEnabled(false);
                                if let Ok(s3) =
                                    settings.cast::<ICoreWebView2Settings3>()
                                {
                                    let _ = s3
                                        .SetAreBrowserAcceleratorKeysEnabled(false);
                                }
                            }
                        }
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // If «minimize to tray» is enabled, we hide
            // the window instead of closing the app. The user
            // recovers it from the tray. Without the flag enabled, closing
            // works normally (exits the process).
            // (v8.3) ONLY the main window: before, any close (the
            // hoster/livery download windows when finishing or pressing
            // ✕) turned into "hide" and they stayed alive, with their download.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() != "main" {
                    return;
                }
                if let Some(state) = window.app_handle().try_state::<AppState>() {
                    if state.minimize_to_tray.load(Ordering::Relaxed) {
                        let _ = window.hide();
                        api.prevent_close();
                    }
                }
            }
        })
        .invoke_handler({
            let inner: Box<dyn Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync> = Box::new(tauri::generate_handler![
            commands::search::search,
            commands::search::list_sources,
            commands::search::browse_source,
            commands::search::catalog_addon,
            commands::livery::fsto_account_status,
            commands::livery::fsto_account_refresh,
            commands::addons::list_installed,
            commands::downloads::list_downloads,
            commands::downloads::start_download,
            commands::downloads::cancel_download,
            commands::downloads::pause_download,
            commands::downloads::resume_download,
            commands::downloads::clear_download,
            commands::downloads::download_job_status,
            commands::install::community_folder,
            commands::install::install_archive,
            commands::install::forget_install,
            commands::gsx::gsx_lookup,
            commands::gsx::gsx_services_now,
            commands::gsx::gsx_list_installed_icaos,
            commands::gsx::gsx_local_profiles,
            commands::gsx::gsx_airport_parkings,
            commands::gsx::gsx_check_profile_updates,
            commands::gsx::gsx_ack_update,
            commands::livery::open_livery_browser,
            commands::flightsim_embed::fsto_embed_show,
            commands::flightsim_embed::fsto_embed_bounds,
            commands::flightsim_embed::fsto_embed_hide,
            commands::flightsim_embed::fsto_embed_snapshot,
            commands::flightsim_embed::fsto_embed_nav,
            commands::techlog::techlog_aircraft,
            commands::techlog::techlog_managed_registrations,
            commands::techlog::techlog_action,
            commands::techlog::techlog_pending,
            commands::techlog::techlog_cancel_pending,
            commands::techlog::techlog_launch,
            commands::techlog::techlog_flight,
            commands::techlog::techlog_cabin,
            commands::techlog::techlog_cabin_set,
            commands::techlog::techlog_readings,
            commands::techlog::techlog_cockpit,
            commands::techlog::techlog_cockpit_action,
            commands::techlog::techlog_cabin_plan,
            commands::techlog::techlog_seat_info,
            commands::techlog::techlog_flights,
            commands::techlog::techlog_flight_detail,
            commands::techlog::techlog_flight_save,
            commands::techlog::techlog_flight_delete,
            commands::launch::launch_sequences,
            commands::launch::launch_sequence_save,
            commands::launch::launch_sequence_delete,
            commands::launch::launch_detected_apps,
            commands::launch::launch_sim_info,
            commands::launch::launch_run,
            commands::launch::launch_status,
            commands::launch::launch_cancel,
            commands::launch::launch_skip_wait,
            commands::launch::launch_test_step,
            commands::launch::launch_sequence_for_flight,
            commands::dispatch::dispatch_state,
            commands::dispatch::dispatch_set_mode,
            commands::dispatch::dispatch_set_keep,
            commands::dispatch::dispatch_liveries,
            commands::dispatch::dispatch_set_alternate,
            commands::dispatch::dispatch_set_scenery,
            commands::dispatch::dispatch_set_trip,
            commands::community::addon_docs,
            commands::community::addon_doc_preview,
            commands::community::addon_set_rating,
            commands::dispatch::dispatch_apply,
            commands::dispatch::content_set_save,
            commands::dispatch::content_set_update,
            commands::dispatch::content_set_rename,
            commands::dispatch::content_set_delete,
            commands::mx::mx_aircraft,
            commands::mx::mx_action,
            commands::mx::mx_flight,
            commands::mx::mx_get_wear_rates,
            commands::mx::mx_set_wear_rates,
            commands::adrenalin::adrenalin_status,
            commands::adrenalin::adrenalin_runs,
            commands::adrenalin::adrenalin_set_enabled,
            commands::adrenalin::adrenalin_run_now,
            commands::adrenalin::adrenalin_save_profile,
            commands::adrenalin::adrenalin_remove_old_task,
            commands::adrenalin::adrenalin_gpu_offer,
            commands::adrenalin::adrenalin_gpu_offer_apply,
            commands::adrenalin::adrenalin_gpu_offer_decline,
            commands::set_active_view,
            commands::adrenalin::adrenalin_grant_permission,
            commands::adrenalin::adrenalin_revoke_permission,
            commands::mx::mx_failures_status,
            commands::mx::mx_failures_set_enabled,
            commands::mx::pmdg_eula,
            commands::mx::pmdg_eula_accept,
            commands::livery::flightsim_check_updates,
            commands::livery::flightsim_ack_update,
            commands::livery::flightsim_download_meta,
            commands::gsx::gsx_install_profile,
            commands::gsx::read_text_file,
            gsx_update::gsx_check_update,
            gsx_update::gsx_set_installed_version,
            airac::airac_check_update,
            airac::airac_set_installed_cycle,
            airac::airac_updater_path,
            planespotters::aircraft_photo,
            commands::updater::check_for_update,
            commands::updater::install_update,
            commands::updater::check_rollback,
            commands::updater::rollback_to_previous,
            commands::airports::lookup_airports,
            commands::airports::airport_metar,
            commands::airports::airport_card,
            commands::airports::airport_photo,
            commands::airports::airport_runways,
            commands::community::scan_community,
            commands::community::sim_airports,
            commands::community::get_installed_sims,
            commands::community::community_targets,
            commands::community::pack_liveries,
            commands::community::is_safe_mode,
            commands::community::test_env_data_dir,
            commands::community::is_watcher_active,
            diagnostics::diagnostics_process_tree,
            diagnostics::diagnostics_app_metrics,
            commands::community::cross_link_create,
            commands::community::list_community_packages,
            commands::community::list_available_updates,
            commands::community::refresh_updates_for_installed,
            commands::community::uninstall_community_package,
            commands::community::dismiss_update,
            commands::community::dismiss_all_updates,
            commands::community::clear_dismissed_updates,
            commands::community::package_thumbnail,
            commands::community::list_pmdg_liveries,
            commands::community::set_package_enabled,
            commands::community::set_packages_enabled,
            commands::community::list_addon_links,
            commands::community::add_addon_link,
            commands::community::remove_addon_link,
            commands::community::set_addon_link_conditions,
            commands::launch::launch_scripts_pending,
            commands::launch::launch_scripts_approve,
            commands::content::content_report,
            commands::content::content_apply,
            commands::content::content_restore,
            commands::optimizer::optimizer_report,
            commands::optimizer::optimizer_clean,
            commands::community::set_addons_user_type,
            commands::community::edit_addons_tags,
            commands::community::list_addon_node_positions,
            commands::community::save_addon_node_positions,
            commands::perf::perf_read_config,
            commands::perf::perf_toggle_option,
            commands::perf::perf_enrich_from_source,
            commands::perf::perf_list_optimizable,
            commands::perf::perf_scan_all_from_source,
            commands::changelog::fetch_changelog,
            commands::simbrief::get_simbrief_pilot_id,
            commands::simbrief::set_simbrief_pilot_id,
            commands::simbrief::refresh_simbrief,
            commands::simbrief::list_simbrief_flights,
            commands::simbrief::delete_simbrief_flight,
            commands::simbrief::simbrief_exclude_ofp,
            commands::simbrief::list_simbrief_flights_all,
            licensing::license_status,
            licensing::license_refresh,
            licensing::license_sign_in,
            licensing::license_sign_out,
            profiles::profile_id,
            licensing::license_request,
            licensing::license_access_token,
            commands::stats::get_dashboard_stats,
            commands::stats::get_addon_health,
            commands::stats::health_move_to_sim,
            commands::stats::health_prune_tracked,
            commands::flight_log::list_flight_log,
            commands::flight_log::hangar_analytics,
            commands::flight_log::hangar_insight,
            commands::flight_log::pilot_profile,
            commands::flight_log::pilot_name_state,
            commands::flight_log::pilot_name_set,
            commands::flight_log::crew_get,
            commands::flight_log::crew_add,
            commands::flight_log::crew_respond,
            commands::flight_log::crew_remove,
            commands::flight_log::crew_activity,
            commands::flight_log::list_achievements,
            commands::economy::airline_economy,
            commands::economy::flight_gsx_baggage,
            commands::economy::airline_economy_stored,
            commands::bug_report::bug_report_collect,
            commands::bug_report::bug_report_send,
            commands::bug_report::bug_report_pending,
            commands::bug_report::bug_report_mine,
            commands::bug_report::bug_report_seen,
            commands::bug_report::bug_report_message,
            commands::bug_report::bug_report_rate,
            commands::bug_report::capture_main_window,
            commands::autosave::autosave_config,
            commands::autosave::autosave_set_config,
            commands::autosave::flight_saves,
            commands::autosave::autosave_folders,
            commands::autosave::autosave_set_dir,
            commands::autosave::autosave_open_dir,
            commands::autosave::autosave_save_now,
            commands::autosave::autosave_load,
            commands::economy::airline_balance_history,
            commands::economy::airline_policy,
            commands::economy::set_airline_policy,
            commands::economy::airline_fleet_maintenance,
            commands::economy::aircraft_maintenance_history,
            commands::economy::maintenance_alerts,
            commands::ferry::aircraft_location,
            commands::ferry::ferry_quote,
            commands::ferry::ferry_request,
            commands::ferry::ferry_cancel,
            commands::ferry::aircraft_reserve,
            commands::ferry::aircraft_reservation_cancel,
            commands::opensky::opensky_status,
            commands::opensky::opensky_sync_now,
            commands::opensky::opensky_set_activation,
            commands::opensky::opensky_set_enabled,
            commands::opensky::airline_fleet,
            commands::recording::recording_config,
            commands::recording::recording_engine_status,
            commands::recording::osd_test,
            commands::notice::desktop_notice,
            commands::recording::osd_debug,
            commands::ui_log::ui_log,
            commands::recording::osd_show_topmost,
            commands::recording::list_landing_clips,
            commands::recording::set_landing_favorite,
            commands::recording::delete_landing_clip,
            commands::recording::landing_clip_thumbnail,
            commands::flight_log::list_incomplete_flights,
            commands::flight_log::keep_partial_flight,
            commands::flight_log::delete_flight_log_entry,
            commands::flight_log::get_flight_status,
            commands::flight_log::get_flight_track,
            commands::flight_log::analyze_flight_damage,
            commands::flight_log::update_flight_log_entry,
            commands::flight_log::vas_acars_import,
            commands::flight_log::delete_flights_by_source,
            commands::settings::get_app_settings,
            commands::settings::set_app_setting,
            commands::settings::set_backend_locale,
            commands::settings::set_autostart,
            commands::settings::clear_caches,
            commands::settings::reset_settings,
            commands::backup::backup_community,
            commands::backup::export_addons,
            commands::backup::save_binary_file,
            commands::skybound::skybound_set_credentials,
            commands::skybound::skybound_status,
            commands::gsx_remote::gsx_remote_status,
            commands::cloud::cloud_get_config,
            commands::cloud::cloud_start_oauth,
            commands::cloud::cloud_disconnect,
            commands::cloud::cloud_upload_all,
            commands::cloud::cloud_download_missing,
            commands::cloud::cloud_test_connection,
            commands::cloud::cloud_purge,
            commands::drop::drop_inspect,
            commands::drop::drop_commit,
            commands::drop::drop_save_external,
            commands::drop::drop_cancel,
            commands::drop::delete_dropped_archive,
            // (v3.6.0 Phase H) Scoring + Airlines
            commands::scoring::score_get_report,
            commands::scoring::list_airlines,
        ]);
            move |invoke: tauri::ipc::Invoke<tauri::Wry>| {
                let label = invoke.message.webview_ref().label();
                if !is_local_webview(label) {
                    invoke.resolver.reject(format!("command not available from {label}"));
                    return true;
                }
                // Without a valid licence only the licence screen, the
                // language, error logging and updates answer.
                let command = invoke.message.command();
                if !licensing::is_licensed() && !licensing::allowed_while_locked(command) {
                    invoke.resolver.reject("license_required");
                    return true;
                }
                inner(invoke)
            }
        })
        .run(tauri::generate_context!())
        .expect("error running tauri app");
}

/// (v3.2.0) Resolves the PORTABLE data dir. Strategy:
///   1. `data/` folder next to the executable (`exe_parent/data/`).
///      If it is writable we use it — the whole app lives inside the
///      installation folder (Program Files/SimFleet or wherever
///      the user installed it).
///   2. If the executable's dir is NOT writable (Program Files without
///      admin), we fall back to `%LOCALAPPDATA%\SimFleet\data`
///      — it is still "user-scoped" and does not pollute Roaming/Temp.
///
/// Before (v3.1.x and earlier) we used `%APPDATA%\org.n0xful.msfsaddonsbrowser`,
/// which the user reported as invasive. The new portable architecture
/// migrates that data automatically on first launch.
pub(crate) fn resolve_portable_data_dir() -> anyhow::Result<std::path::PathBuf> {
    // (v7.4.2) The test environment has its own marked dir — never the
    // `data/` next to the exe (which could be the real installation's).
    if test_env::is_active() {
        return test_env::data_dir();
    }
    let exe = std::env::current_exe()?;
    let exe_dir = exe.parent()
        .ok_or_else(|| anyhow::anyhow!("current_exe has no parent"))?
        .to_path_buf();
    let candidate = exe_dir.join("data");
    // Write test: we try to create the dir + a temporary file.
    if std::fs::create_dir_all(&candidate).is_ok() {
        let probe = candidate.join(".write-probe");
        if std::fs::write(&probe, b"").is_ok() {
            let _ = std::fs::remove_file(&probe);
            return Ok(candidate);
        }
    }
    // Fallback: %LOCALAPPDATA%\SimFleet\data
    let local = std::env::var("LOCALAPPDATA")
        .map_err(|_| anyhow::anyhow!("LOCALAPPDATA not available"))?;
    let fallback = std::path::PathBuf::from(local)
        .join("SimFleet")
        .join("data");
    std::fs::create_dir_all(&fallback)?;
    Ok(fallback)
}

/// (v3.2.0) Migrates data from the old `%APPDATA%\org.n0xful.msfsaddonsbrowser`
/// to the new portable data dir. It only runs once — when it detects
/// that the new one is empty (no DB) AND the old one exists with data.
/// Best-effort: any failure is logged and the app continues.
fn migrate_legacy_appdata(new_dir: &Path) -> anyhow::Result<()> {
    let new_db = new_dir.join("msfs-addons.db");
    if new_db.exists() {
        // We already have data in the new location — do not overwrite.
        return Ok(());
    }
    let appdata = std::env::var("APPDATA").map_err(|_| anyhow::anyhow!("APPDATA?"))?;
    let legacy = std::path::PathBuf::from(appdata)
        .join("org.n0xful.msfsaddonsbrowser");
    let legacy_db = legacy.join("msfs-addons.db");
    if !legacy_db.exists() {
        return Ok(()); // nothing to migrate
    }
    eprintln!(
        "[migration] copying old data from {} → {}",
        legacy.display(), new_dir.display()
    );
    copy_dir_recursive(&legacy, new_dir)?;
    eprintln!("[migration] OK. The old directory is kept — you can delete it by hand if you want.");
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let src_p = entry.path();
        let dst_p = dst.join(entry.file_name());
        if kind.is_dir() {
            copy_dir_recursive(&src_p, &dst_p)?;
        } else if kind.is_file() {
            // If it already exists at the destination (rare), we skip so as not to
            // trample new changes.
            if !dst_p.exists() {
                let _ = std::fs::copy(&src_p, &dst_p);
            }
        }
    }
    Ok(())
}

/// (v7) Extracts uBlock Origin Lite (bundled as `resources/ublock-lite.zip`)
/// to `<data>/extensions/ublock-lite/` and registers the parent dir so the
/// download windows load the extension (kills mixdrop/hoster ads
/// with EasyList). Best-effort and idempotent: if something fails, the app continues without
/// uBOL; if it is already extracted, it only registers the dir.
fn prepare_ubol(app: &tauri::AppHandle, app_data_dir: &std::path::Path) {
    use tauri::Manager;
    let ext_parent = app_data_dir.join("extensions");
    let ext_dir = ext_parent.join("ublock-lite");
    if ext_dir.join("manifest.json").is_file() {
        crate::commands::livery::set_extensions_dir(ext_parent);
        return;
    }
    let zip_path = match app.path().resource_dir() {
        Ok(rd) => rd.join("resources").join("ublock-lite.zip"),
        Err(e) => {
            tracing::warn!("ubol: resource_dir not available: {e}");
            return;
        }
    };
    if !zip_path.is_file() {
        tracing::warn!("ubol: {} not found", zip_path.display());
        return;
    }
    let Ok(file) = std::fs::File::open(&zip_path) else {
        tracing::warn!("ubol: could not open {}", zip_path.display());
        return;
    };
    let mut archive = match zip::ZipArchive::new(file) {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!("ubol: invalid zip: {e}");
            return;
        }
    };
    if std::fs::create_dir_all(&ext_dir).is_err() {
        return;
    }
    for i in 0..archive.len() {
        let Ok(mut entry) = archive.by_index(i) else { continue };
        let Some(rel) = entry.enclosed_name() else { continue };
        let out = ext_dir.join(rel);
        if entry.is_dir() {
            let _ = std::fs::create_dir_all(&out);
            continue;
        }
        if let Some(parent) = out.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut f) = std::fs::File::create(&out) {
            let _ = std::io::copy(&mut entry, &mut f);
        }
    }
    tracing::info!("ubol: extension ready in {}", ext_dir.display());
    crate::commands::livery::set_extensions_dir(ext_parent);
}

async fn init_state(app: &tauri::AppHandle) -> anyhow::Result<AppState> {
    // (v3.2.0) PORTABLE data dir next to the executable. Everything the
    // app generates (DB, logs, OFPs, downloads, drag-drop temp)
    // lives inside it. If the old installation exists in
    // %APPDATA%\org.n0xful.msfsaddonsbrowser, we migrate first.
    let app_data_dir = match resolve_portable_data_dir() {
        Ok(p) => p,
        // (v7.4.2) In tests there is NO fallback: the OS `app_data_dir` is the
        // `%APPDATA%\<identifier>` of the real installation.
        Err(e) if test_env::is_active() => return Err(e),
        Err(e) => {
            // If everything fails, last fallback: the OS app_data_dir
            // so that the app at least starts (not ideal but
            // better than crashing).
            eprintln!("[init] resolve_portable_data_dir failed: {e:#}; falling back to the OS app_data_dir");
            app.path().app_data_dir()?
        }
    };
    std::fs::create_dir_all(&app_data_dir)?;
    // (05/12) The PC's folder: the licence session, logs and temp stay here;
    // each account's own data goes to its profile (resolved below).
    profiles::set_root(&app_data_dir);
    user_backup::init(&app_data_dir);
    // (v7.4.2) Tests start from scratch (it does not copy the real legacy data).
    // Inverse lock: the main one never opens a test dir.
    if !test_env::is_active() {
        test_env::ensure_not_test_dir(&app_data_dir)?;
        if let Err(e) = migrate_legacy_appdata(&app_data_dir) {
            eprintln!("[init] migrate_legacy_appdata failed (non-fatal): {e:#}");
        }
    }

    // (v3.2.0) Redirect the process's TEMP to the portable data dir.
    // It covers ALL the `tempfile::tempdir()` calls (drag-drop inspect,
    // .zip/.rar/.7z extraction, GSX install). The user explicitly
    // asked that the drag-drop temp files NOT pollute the operating system's
    // `%TEMP%`.
    {
        let temp_dir = app_data_dir.join("temp");
        let _ = std::fs::create_dir_all(&temp_dir);
        std::env::set_var("TMP", &temp_dir);
        std::env::set_var("TEMP", &temp_dir);
        // (v7 fix) The purge of embedded-browser downloads left over
        // from a previous session is done when restoring the downloads
        // (25/10: it respects what was already downloaded of those still pending).
    }

    // (v7) uBlock Origin Lite for the download browser (best-effort).
    prepare_ubol(app, &app_data_dir);

    logger::init(&app_data_dir)?;
    tracing::info!("app starting; data dir = {} (portable)", app_data_dir.display());

    // (v3.0.0) Cleanup of the old "MSFS Addons Browser" installation after
    // the rebrand to SimFleet. Best-effort: if the current app is running
    // from `%LOCALAPPDATA%\Programs\SimFleet\…` (or per-machine equivalent)
    // but the old folder `%LOCALAPPDATA%\Programs\MSFS Addons Browser\` still exists,
    // we delete it. This resolves the user's "clean up every trace of old folders and
    // instances from the system" without breaking the data
    // (which lives in AppData\Roaming\org.n0xful.msfsaddonsbrowser\,
    // intentionally kept for backward compatibility).
    // (v7.4.2) The test instance does not delete anything outside its dir.
    #[cfg(target_os = "windows")]
    if !test_env::is_active() {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let old_install =
                std::path::PathBuf::from(&local).join("Programs").join("MSFS Addons Browser");
            // We only try to delete if it is not where the current exe runs
            // (defense against deleting our own installation).
            let current_exe = std::env::current_exe().ok();
            let current_dir = current_exe.as_ref().and_then(|p| p.parent());
            let safe_to_delete = match current_dir {
                Some(d) => d != old_install.as_path(),
                None => true,
            };
            if safe_to_delete && old_install.is_dir() {
                tracing::info!(
                    "rebrand cleanup: deleting old installation at {}",
                    old_install.display()
                );
                match std::fs::remove_dir_all(&old_install) {
                    Ok(()) => tracing::info!("rebrand cleanup: OK"),
                    Err(e) => tracing::warn!(
                        "rebrand cleanup: failed to delete {}: {} — the user can clean it up manually",
                        old_install.display(),
                        e
                    ),
                }
            }
        }
    }

    // Log what we know about the Community folder up-front — the UI
    // will re-query this, but having it in the log helps troubleshoot
    // install failures reported by users without us seeing their screen.
    match community::detect_community_folder() {
        Ok(Some(info)) => tracing::info!(
            "community folder detected ({}): {} (exists={})",
            info.variant, info.path, info.exists
        ),
        Ok(None) => tracing::warn!("community folder not detected automatically"),
        Err(e) => tracing::warn!("community folder detection failed: {}", e),
    }

    let http = reqwest::Client::builder()
        .user_agent("SimFleet/3.0 (+https://github.com/Daniiel18/SimFleet)")
        .connect_timeout(std::time::Duration::from_secs(20))
        .build()?;

    // (v6.2.38) Shared Skybound auth (MSFS2024 source). It is filled
    // from the DB further below (bootstrap) and by the credentials command.
    let skybound_auth = Arc::new(tokio::sync::RwLock::new(
        sources::skybound::SkyboundAuth::default(),
    ));

    let mut sources: Vec<Arc<dyn Source>> = vec![
        Arc::new(sources::sceneryaddons::SceneryAddonsSource::new(http.clone())),
        Arc::new(sources::simplaza::SimplazaSource::new(http.clone())),
        // (v8.3) aerohub.st — in Explore and in search (not in the updates
        // scanner, see `updates::refresh_for_installed`).
        Arc::new(sources::aerohub::AerohubSource::new(http.clone())),
    ];
    // (v7.4.2) Skybound HIDDEN: it returns HTTP 530 (down/retired) since
    // 10/10. Out of the list it does not show in the UI nor does the updates
    // scanner query it. Its code remains intact: if it comes back, just set this to `true`.
    const SKYBOUND_ENABLED: bool = false;
    if SKYBOUND_ENABLED {
        sources.push(Arc::new(sources::skybound::SkyboundSource::new(
            http.clone(),
            skybound_auth.clone(),
        )));
    }

    // (05/12) The signed-in account's data profile (`profiles`): from here on
    // `app_data_dir` is that profile's folder.
    let root_data_dir = app_data_dir.clone();
    let app_data_dir = profiles::resolve(&root_data_dir).await;

    let db = db::init(&app_data_dir).await?;

    // (v6.2.38) Loads saved Skybound credentials into the shared `auth`.
    commands::skybound::bootstrap(&db, &skybound_auth).await;

    // Torrent output dir sits under app data so it's easy to clean and
    // survives app restarts only as long as the job itself is active.
    // Each job gets a `job-{uuid}` subfolder under here, wiped after
    // install regardless of outcome.
    let torrent_data_dir = app_data_dir.join("torrents");
    // The manager needs the pool to register installations in
    // `installed_addons` when a torrent finishes — we clone the handle
    // (it is cheap, internally it is an Arc).
    let downloads = DownloadManager::new(app.clone(), torrent_data_dir, db.clone());
    // (04/11) A folder change that a close left half-done, before any
    // installation starts.
    for folder in community::detect_all_community_folders().unwrap_or_default() {
        if folder.exists {
            install::recover_everywhere(std::path::Path::new(&folder.path));
        }
    }
    for folder in community::secondary_community_folders() {
        install::recover_everywhere(&folder);
    }
    // Resume downloads after the app closes/crashes. It loads the
    // jobs persisted in `download_jobs` and relaunches the active
    // torrents — librqbit detects the partial files in
    // `<torrent_data_dir>/job-{id}/` and continues where it left off.
    // Best-effort: if the DB is corrupt or empty we do not break the
    // app's startup, we only log.
    let restore_ok = match downloads.restore_persisted().await {
        Ok(n) if n > 0 => { tracing::info!("downloads: {n} job(s) restored after restart"); true },
        Ok(_) => { tracing::debug!("downloads: no persisted jobs to restore"); true },
        Err(e) => { tracing::warn!("downloads: restore_persisted failed: {e:#}"); false },
    };
    // (v7 fix · 25/10) Orphaned temp files from a previous session (cancelled
    // download / not installable / close without installing), except what was already downloaded
    // of the downloads that continue (paused or resuming).
    if restore_ok {
        downloads.purge_temp(&root_data_dir.join("temp")).await;
    } else {
        tracing::warn!("downloads: purge_temp skipped because restore_persisted failed");
    }

    // (v1.1.1) Cleanup of "ghost flights" — the watcher created them
    // in old versions when MSFS reported the aircraft at world
    // origin (0, 0) during the splash/menu. Best-effort.
    match flight_log::delete_junk_flights(&db).await {
        Ok(n) if n > 0 => tracing::info!(
            "flight_log: cleaned up {n} ghost flight(s) with invalid origin"
        ),
        Ok(_) => tracing::debug!("flight_log: no ghost flights to clean up"),
        Err(e) => tracing::warn!("flight_log: delete_junk_flights failed: {e:#}"),
    }
    // (v2.0.3) Automatic closing of orphaned flights — the app or the sim
    // closed mid-flight and the IN event was never marked. If the last
    // position tick is more than 24 h old, we close them with
    // `ended_at = last_position_at` (or `started_at` if there was never a
    // tick) so they do not stay in the "In flight now" state forever.
    // The watcher will keep restoring recent ones (<24h) when connecting
    // SimConnect — a user who paused for the whole night loses
    // nothing.
    const STALE_FLIGHT_SECONDS: i64 = 24 * 60 * 60;
    match flight_log::close_stale_open_flights(&db, STALE_FLIGHT_SECONDS).await {
        Ok(n) if n > 0 => tracing::info!(
            "flight_log: auto-closed {n} abandoned flight(s) (>24h without position update)"
        ),
        Ok(_) => tracing::debug!("flight_log: no abandoned flights to close"),
        Err(e) => tracing::warn!("flight_log: close_stale_open_flights failed: {e:#}"),
    }
    // (v4.20.0) SimBrief OFP cache cleanup at startup:
    // deletes plans >72h not linked to flights. It prevents the confirmation
    // modal at close from filling up with irrelevant old OFPs
    // (a shared account piled up 10+).
    if let Err(e) = simbrief::cleanup_stale_ofps(&db).await {
        tracing::warn!("simbrief: cleanup_stale_ofps failed: {e:#}");
    }
    // The GSX client shares the `reqwest::Client` with the sources — same
    // connection pool, same timeout, same DNS resolution.
    let gsx = GsxClient::new(http.clone());
    // (02/11) Own cockpit: its base for the «on load» profile.
    cockpit_std::init(db.clone());

    // We trigger the airport dataset sync in the
    // background. "Offline-first" strategy:
    //   1. Try to load the CSV bundled in `resources/` (included
    //      in the setup.exe — the app works without internet).
    //   2. If there is no resource or the read fails, download from the
    //      public OurAirports mirror.
    // Either way we do not block the splash — it is several seconds
    // of parsing/inserting that the user does not need to see.
    {
        let bg_pool = db.clone();
        let bg_http = http.clone();
        let bg_app = app.clone();
        tokio::spawn(async move {
            if let Err(e) =
                airports::ensure_dataset_with_app(&bg_pool, &bg_http, Some(&bg_app)).await
            {
                tracing::warn!("airports: background sync failed: {e:#}");
            }
            // (26/10) Runway hints for the FlightBook airport card.
            if let Err(e) = runways::ensure_dataset(&bg_pool, &bg_http).await {
                tracing::warn!("runways: background sync failed: {e:#}");
            }
            // (8.4.x) Services previously charged twice (Tech Log + GSX):
            // their refund, without waiting for Finances to be opened.
            if let Err(e) = service_refunds::reconcile_from_db(&bg_pool).await {
                tracing::warn!("refunds for services charged by GSX: {e:#}");
            }
        });
        // (28/11) GSX → Tech Log: water, lavatories and catering GSX did,
        // applied to the aircraft once a minute (only new receipts are read).
        let gsx_pool = db.clone();
        tokio::spawn(async move {
            loop {
                if let Err(e) = gsx_service_sync::sync(&gsx_pool).await {
                    tracing::warn!(target: "mx", "GSX → Tech Log sync: {e:#}");
                }
                gsx_service_sync::wait_next().await;
            }
        });
    }

    // The Community scan + updates refresh moves to the
    // frontend bootstrap so the splash screen shows them
    // as visible steps. Before we did a spawn here that duplicated
    // work with `useCommunityStore.bootstrap` and left the user
    // waiting without feedback.

    // "Flight in progress" watcher — it detects the MSFS process and
    // crosses it with the latest fresh SimBrief OFP to answer
    // "what am I flying now?". It emits `flight://current` to the
    // frontend when the state changes. We add it to Tauri's
    // state so the `get_flight_status` command can read it.
    // (v7.4.2) In the TEST ENVIRONMENT the watcher runs by default (user's
    // request: to test FlightBook/Best Landings live); what it records goes to the
    // test DB, never the real one. `SIMFLEET_DISABLE_WATCHER=1` turns it off
    // and then we manage an empty state so `get_flight_status` does not
    // fail.
    let safe_mode = test_env::is_active();
    let enable_watcher = test_env::watcher_enabled();
    let watcher_state = if enable_watcher {
        if safe_mode {
            tracing::warn!(
                target: "simconnect",
                "TEST ENVIRONMENT — SimConnect ACTIVE (flights are recorded in the test DB)"
            );
        }
        simconnect_watcher::spawn(db.clone(), app.clone())
    } else {
        tracing::warn!(
            target: "simconnect",
            "SAFE MODE — SimConnect watcher DISABLED (the flight is not captured)"
        );
        simconnect_watcher::disabled_state()
    };
    let watcher_for_live = watcher_state.clone();
    app.manage(watcher_state);

    // "Best Landings" controller: arms the replay buffer on
    // approach and saves the clip at touchdown. It reacts to the shared
    // FlightStatus (it does not touch the watcher). Opt-in (only if recording is
    // enabled in Settings). Requires the watcher to be active.
    if enable_watcher {
        landing_recorder::spawn_controller(db.clone(), app.clone(), app_data_dir.clone());
    }

    // (v7) Discord Rich Presence — its own thread, opt-in from Settings. It reads the
    // watcher's live state; if Discord is not open it does nothing.
    discord_rpc::spawn(db.clone(), app.clone());

    // (16/11) AMD Adrenalin fix: when opening (2 min later) and every hour.
    #[cfg(windows)]
    adrenalin::spawn(app.clone(), db.clone());

    // (29/11) Fleet report for the owner's admin website: version, flight
    // totals, finished flights, add-ons and recent errors.
    fleet_report::spawn(db.clone(), app_data_dir.clone());

    // (04/12) In-app problem reports kept offline are retried (#23).
    bug_report::spawn(app.clone(), app_data_dir.clone());

    // (04/12) Own flight autosave (#22): settings, and saves of ended flights removed.
    flight_autosave::spawn(db.clone());

    // (29/11) Live report: presence and, while flying, the live position and
    // traced route for the admin website.
    live_report::spawn(db.clone(), app_data_dir.clone(), watcher_for_live);

    // (v3.1.0) Cloud auto-sync — silent, once a day.
    // It only fires if:
    //   · There is a saved refresh_token (the user already authorized OAuth).
    //   · More than 24h have passed since the last sync (settings.google_last_sync_at).
    // In any case it is best-effort — if the connection fails, we do not
    // bother the user, we only log.
    // (v6) In SAFE MODE it did not auto-sync so as not to overwrite the real data.
    // (v7.4.2) Now the test environment UPLOADS to its own snapshot
    // (`test_env::sync_upload_file_name`) and only READS the real one when downloading,
    // so auto-sync runs just like on the main one (user's request).
    {
        let bg_pool = db.clone();
        let bg_http = http.clone();
        tokio::spawn(async move {
            // Small delay so as not to compete with the splash/scan on
            // startup — 15s gives the user time to see the dashboard.
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            match should_auto_sync(&bg_pool).await {
                Ok(true) => {
                    tracing::info!(target: "cloud", "auto-sync diario: arrancando");
                    match cloud_sync::sync_now(&bg_pool, &bg_http).await {
                        Ok(report) => tracing::info!(
                            target: "cloud",
                            "auto-sync OK: ↑{}↓{} flights · ↑{}↓{} tracks · ↑{}↓{} settings",
                            report.uploaded_flights, report.downloaded_flights,
                            report.uploaded_tracks, report.downloaded_tracks,
                            report.uploaded_settings, report.downloaded_settings,
                        ),
                        Err(e) => tracing::warn!(
                            target: "cloud",
                            "auto-sync failed (best-effort, app continues): {e:#}"
                        ),
                    }
                }
                Ok(false) => {
                    tracing::debug!(
                        target: "cloud",
                        "auto-sync: skip (last one <24h ago or no token)"
                    );
                }
                Err(e) => tracing::debug!(
                    target: "cloud",
                    "auto-sync should-check failed: {e:#}"
                ),
            }
        });
    }

    // Reads the minimize-to-tray setting to initialize the atomic
    // flag that the window close handler consults.
    let minimize_to_tray = Arc::new(AtomicBool::new(false));
    {
        let pool = db.clone();
        let flag = minimize_to_tray.clone();
        // We do not block init_state waiting for this — if the read
        // fails, it stays false (default) until the user
        // enables it from the settings panel.
        tokio::spawn(async move {
            if let Ok(Some((value,))) = sqlx::query_as::<_, (String,)>(
                "SELECT value FROM settings WHERE key = 'pref_minimize_to_tray'",
            )
            .fetch_optional(&pool)
            .await
            {
                let on = matches!(value.as_str(), "1" | "true" | "yes");
                flag.store(on, Ordering::Relaxed);
            }
            // The "Desktop notices" setting (on unless the user turned it off).
            if let Ok(Some((value,))) = sqlx::query_as::<_, (String,)>(
                "SELECT value FROM settings WHERE key = 'pref_desktop_notices'",
            )
            .fetch_optional(&pool)
            .await
            {
                crate::desktop_notice::set_enabled(matches!(value.as_str(), "1" | "true" | "yes"));
            }
        });
    }

    // (v5.1.0) Initializes the active MSFS version from the setting —
    // it affects the catalog filter and Community detection. If it is not
    // set it stays at 2020 (default) and the frontend shows the choice modal
    // on first launch.
    {
        let pool = db.clone();
        tokio::spawn(async move {
            if let Ok(Some((value,))) = sqlx::query_as::<_, (String,)>(
                "SELECT value FROM settings WHERE key = 'pref_sim_version'",
            )
            .fetch_optional(&pool)
            .await
            {
                crate::sim::set_from_str(&value);
            }
        });
    }

    Ok(AppState {
        sources,
        db,
        downloads,
        gsx,
        http,
        minimize_to_tray,
        drop_sessions: drop_install::DropSessions::default(),
        skybound_auth,
        livery_downloads: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        data_dir: app_data_dir.clone(),
    })
}

/// (v3.1.0) Decides whether the daily auto-sync should fire:
///   · There is a refresh_token (the user authorized OAuth).
///   · There is no last_sync_at, or >=24h have passed since the last one.
async fn should_auto_sync(pool: &sqlx::SqlitePool) -> anyhow::Result<bool> {
    let refresh: Option<(String,)> =
        sqlx::query_as("SELECT value FROM settings WHERE key = 'google_refresh_token'")
            .fetch_optional(pool)
            .await?;
    if refresh.as_ref().map(|r| r.0.is_empty()).unwrap_or(true) {
        return Ok(false);
    }
    let last: Option<(String,)> =
        sqlx::query_as("SELECT value FROM settings WHERE key = 'google_last_sync_at'")
            .fetch_optional(pool)
            .await?;
    let last_at = match last {
        Some((s,)) if !s.is_empty() => s,
        _ => return Ok(true), // never synced
    };
    // Format stored by sync_now: "%Y-%m-%dT%H:%M:%SZ"
    let parsed = chrono::DateTime::parse_from_rfc3339(&last_at)
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(&last_at, "%Y-%m-%dT%H:%M:%SZ")
            .map(|n| n.and_utc().into()));
    let last_dt = match parsed {
        Ok(d) => d.with_timezone(&chrono::Utc),
        Err(_) => return Ok(true), // parse failed → better to sync
    };
    let elapsed = chrono::Utc::now()
        .signed_duration_since(last_dt)
        .num_hours();
    Ok(elapsed >= 24)
}

/// Builds the tray icon with a "Show / Quit" menu. On
/// left click, it toggles the main window's visibility —
/// the standard pattern of Windows apps that use a tray.
/// The tray menu in the current language. Built at startup (before the
/// interface sends its language) and again by `set_backend_locale`.
pub(crate) fn tray_menu(app: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem};
    let show_item = MenuItem::with_id(app, "tray_show", crate::tr!("tray.showHide"), true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "tray_quit", crate::tr!("tray.quit"), true, None::<&str>)?;
    Menu::with_items(app, &[&show_item, &quit_item])
}

fn init_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};

    let menu = tray_menu(app)?;

    // (v8.3) `get_window`, not `get_webview_window`: with the flightsim.to
    // webview inside (multi-webview) the main one stops being a
    // WebviewWindow and the click on the tray did nothing.
    let toggle_window = |handle: &tauri::AppHandle| {
        if let Some(window) = handle.get_window("main") {
            match window.is_visible() {
                Ok(true) => {
                    let _ = window.hide();
                }
                _ => {
                    let _ = window.show();
                    let _ = window.set_focus();
                    let _ = window.unminimize();
                }
            }
        }
    };

    let icon = app
        .default_window_icon()
        .cloned()
        .ok_or_else(|| tauri::Error::AssetNotFound("default window icon".into()))?;

    let _tray = TrayIconBuilder::with_id("main-tray")
        .icon(icon)
        .tooltip(if test_env::is_active() {
            "SimFleet — ENTORNO DE PRUEBAS"
        } else {
            "SimFleet"
        })
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "tray_show" => toggle_window(app),
            "tray_quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(move |tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: tauri::tray::MouseButtonState::Up,
                ..
            } = event
            {
                toggle_window(tray.app_handle());
            }
        })
        .build(app)?;

    Ok(())
}
