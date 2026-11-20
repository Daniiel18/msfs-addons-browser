pub mod achievements;
// (16/11) Arreglo de AMD Adrenalin para MSFS (antes un script con su tarea programada).
#[cfg(windows)]
pub mod adrenalin;
pub mod airac;
pub mod aircraft_maintenance;
pub mod airline_economy;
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
pub mod flight_log;
pub mod folder_link;
pub mod i18n;
pub mod flight_report;
pub mod flightsim_track;
pub mod fsto_account;
pub mod livery_meta;
pub mod gsx;
pub mod gsx_update;
// (v4.3.0) Lector del gate que GSX muestra en su menú in-sim (archivo en
// disco). Cubre aeropuertos SIN perfil de GSX, donde el INI no da match y
// la API de Facility Data del simulador no devuelve nada en MSFS 2020.
pub mod gsx_menu;
pub mod gsx_parking;
pub mod install;
pub mod landing_recorder;
// (8.4.0) Recorte del clip de aterrizaje con el transcodificador de Windows.
pub mod clip_trim;
// (16/11) Miniaturas de los clips de aterrizaje (la imagen que da Windows).
pub mod clip_thumb;
pub mod logger;
// L-vars read straight through SimConnect (brake temperatures, GSX gate, tyre wear).
pub mod settings_kv;
pub mod sim_lvars;
pub mod user_backup;
pub mod msfs_logbook;
pub mod addon_meta;
pub mod content_xml;
pub mod optimizer;
pub mod package_ops;
pub mod sim_content;
pub mod parser;
pub mod perf_config;
pub mod planespotters;
pub mod runways;
// (8.4.x) Agua, baños y catering que cobran el Tech Log y GSX: reembolsos.
pub mod service_refunds;
pub mod pmdg_install;
pub mod pmdg_liveries;
// (15/11) CDU de los PMDG por su SDK oficial. Sólo en Windows.
pub mod pmdg_cdu;
pub mod scoring;
pub mod sim;
pub mod simbrief;
pub mod simconnect_ffi;
pub mod simconnect_watcher;
pub mod sources;
// (v7.4.2) Entorno de pruebas aislado (2ª instancia junto a la principal).
pub mod test_env;
pub mod updater;
pub mod updates;
pub mod vas_acars;
pub mod vas_summary;
// (19/10) Bloqueo de inicio con la cuenta de Windows (Hello / contraseña).
pub mod win_lock;
pub mod techlog;
// (01/11) Etapa 5a: pantallas Cockpit, Cabina y Vuelos de TechLog.
pub mod techlog_pages;
// (02/11) Etapa 5b: Cockpit del Tech Log propio (interruptores estándar).
pub mod cockpit_std;
pub mod launch_flow;
pub mod link_conditions;
pub mod metar;
pub mod dispatch;
pub mod addon_docs;
pub mod mx;
// (v8.3 · Etapa 6.1) Ubicación de aviones y traslados.
pub mod ferry;
// (v8.3 · Etapa 6.2a) Vuelos reales de OpenSky (cuenta del usuario).
pub mod opensky;
// (v8.3 · Etapa 6.2b) Base de aviones (OpenSky + adsbdb) y flotas reales.
pub mod aircraft_db;
// (v8.3 · Etapa 6.2d) "Tus aviones": vuelos + TechLog + pinturas instaladas.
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
    /// Cliente cacheado para consultas a flightsim.to (perfiles GSX Pro).
    /// Comparte el mismo `reqwest::Client` que las fuentes principales.
    pub gsx: GsxClient,
    /// HTTP client compartido — lo usa el comando de updater para
    /// hablar con la API de GitHub. Se instancia una sola vez al
    /// arrancar para reutilizar el connection pool.
    pub http: reqwest::Client,
    /// Flag compartido entre el setter de `pref_minimize_to_tray` y
    /// el handler de cierre de ventana. Cuando es `true`, cerrar la
    /// ventana la oculta en lugar de salir.
    pub minimize_to_tray: Arc<AtomicBool>,
    /// (v2.1.0) Sesiones de drag-and-drop en curso. Cada entrada es
    /// un tempdir + lista de items inspeccionados, esperando el
    /// commit del modal de selección.
    pub drop_sessions: drop_install::DropSessions,
    /// (v6.2.38) Credenciales + sesión de Skybound, compartidas con la
    /// fuente `SkyboundSource`. Las actualiza `skybound_set_credentials`.
    pub skybound_auth: Arc<tokio::sync::RwLock<sources::skybound::SkyboundAuth>>,
    /// (v6.2.60) Descargas del navegador embebido pendientes de instalar,
    /// asociadas al `file_id` de flightsim.to de donde salieron
    /// (`download_path → file_id`). Se escribe en `on_download` y se lee en
    /// `drop_commit` para registrar el tracking de updates de esos addons.
    pub livery_downloads: Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
    /// (v7 fix) Dir de datos REAL resuelto en `init_state` (portable junto al
    /// exe, o el fallback `%LOCALAPPDATA%\SimFleet\data` si el exe no es
    /// escribible). Única fuente de verdad: `get_app_settings` lo lee de aquí
    /// para reportar `appDataPath`/`logsPath` correctos (antes los re-derivaba
    /// con lógica distinta y en el caso fallback mostraba un path equivocado).
    pub data_dir: std::path::PathBuf,
}

impl AppState {
    pub fn source(&self, id: &str) -> Option<Arc<dyn Source>> {
        self.sources.iter().find(|s| s.id() == id).cloned()
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // (v6) MODO SEGURO — `SIMFLEET_SAFE_MODE=1`. Permite correr una SEGUNDA
    // instancia de SimFleet (build de pruebas) junto a la principal mientras
    // el usuario vuela: salta el single-instance (abajo), NO arranca el
    // watcher de SimConnect ni el auto-sync a la nube (ver init_state). Así
    // no captura ni pisa la data del vuelo en curso (ni local ni en Drive).
    let safe_mode = test_env::is_active();
    if safe_mode {
        // (v7.4.2) El dir de pruebas se resuelve YA (antes de crear ningún
        // webview) para aislar también el perfil de WebView2: localStorage,
        // cookies y sesiones de la instancia de pruebas viven en su propio dir
        // y no tocan los de la principal. WebView2 da prioridad a esta variable
        // sobre el dir que Tauri le pasa.
        match test_env::data_dir() {
            Ok(dir) => {
                std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", dir.join("webview2"));
                eprintln!(
                    "[SimFleet] ENTORNO DE PRUEBAS activo — datos en {} (instancia secundaria permitida).",
                    dir.display()
                );
            }
            Err(e) => {
                eprintln!("[SimFleet] ENTORNO DE PRUEBAS: {e:#}");
                std::process::exit(1);
            }
        }
    }
    /// Ventanas cuyo JavaScript puede invocar comandos Tauri. Las externas
    /// (fsto-embed, livery-browser, hoster-dl-*, fsto-account) cargan páginas
    /// de terceros: si pudieran llamar a `invoke()`, cualquier JS inyectado o
    /// XSS en esas páginas ejecutaría comandos arbitrarios en el equipo.
    fn is_local_webview(label: &str) -> bool {
        matches!(label, "main" | "osd" | "desktop-notice")
    }

    let mut builder = tauri::Builder::default();
    // (v2.2.0) Single instance — si la app ya está corriendo, abrir el .exe
    // de nuevo le manda los args a la instancia existente y trae su ventana
    // al frente. En MODO SEGURO NO se registra, para permitir la 2ª instancia.
    if !safe_mode {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // (v8.3) `get_window`: también con el webview de flightsim.to dentro.
            if let Some(win) = app.get_window("main") {
                let _ = win.show();
                let _ = win.unminimize();
                let _ = win.set_focus();
            }
        }));
    }
    // (v7.4.2) En pruebas: marca síncrona para el frontend (tablas/canales de
    // Supabase de pruebas desde el primer render) y autoarranque con nombre y
    // argumento propios, para no pisar la entrada «SimFleet» de la principal.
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
        // Diálogo nativo de selección de archivos — sostiene el flujo
        // «Instalar desde archivo…» del header. El plugin se registra
        // antes que `setup` porque la inicialización del state no lo
        // necesita, pero los comandos sí (resolved at runtime).
        .plugin(tauri_plugin_dialog::init())
        // Autostart con Windows. Pasamos `vec![]` como args extra —
        // el ejecutable arrancará con sus defaults. El plugin registra
        // / borra `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`
        // según `manager.enable()` / `manager.disable()`.
        .plugin(autostart)
        .setup(|app| {
            let handle_for_init = app.handle().clone();
            let handle_for_tray = app.handle().clone();
            let state = tauri::async_runtime::block_on(async move {
                init_state(&handle_for_init).await
            })?;
            // Tray icon — menú con "Mostrar" y "Salir". El flag
            // `minimize_to_tray` decide si el cierre de la ventana
            // oculta o cierra; el icono de bandeja sigue funcionando
            // como interruptor para mostrar/ocultar.
            init_tray(&handle_for_tray)?;
            // (19/10) Sincronía con Fenix/PMDG TechLog: escucha en vivo +
            // cobros de su mantenimiento en Finanzas.
            let techlog_pool = state.db.clone();
            // (v8.3 · Etapa 6.2a) Vuelos reales de OpenSky cada 30 min.
            opensky::spawn_loop(state.db.clone(), state.http.clone());
            app.manage(state);
            techlog::spawn_watchers(app.handle().clone(), techlog_pool.clone());
            // (26/10) Actualizaciones de la cuenta de flightsim.to (al abrir y
            // cada 6 h).
            fsto_account::spawn_loop(app.handle().clone(), techlog_pool.clone());
            // (21/10) Recalcula una vez los vuelos ya puntuados si cambió la
            // rúbrica (lecturas por avión, fases por altitud, reglas nuevas).
            {
                let pool = techlog_pool.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                    if let Err(e) = scoring::rescore_all_if_needed(&pool).await {
                        tracing::warn!(target: "scoring", "recalcular vuelos: {e:#}");
                    }
                    // (24/10) Una vez: cobros de mantenimiento ya hechos a precios reales.
                    maint_prices::reprice_history_once(&pool).await;
                });
            }
            // (14/11) Sin TechLog: las piezas falladas ponen su fallo en el Fenix.
            mx::failures::spawn(app.handle().clone(), techlog_pool.clone());
            // (16/11) Fallos en vuelo: las piezas se evalúan mientras el vuelo está abierto.
            mx::live::spawn(app.handle().clone(), techlog_pool.clone());
            // (19/10) Etapa 3B: mantenimiento nocturno de la aerolínea.
            mx::spawn_nightly(app.handle().clone(), techlog_pool);
            // (v7.4.2) Título de la instancia de pruebas (taskbar / Alt-Tab).
            // Antes lo ponía el frontend con `setTitle`, pero la capability
            // no incluye `core:window:allow-set-title` → fallaba en silencio
            // y la ventana se llamaba "SimFleet" igual que la principal.
            if test_env::is_active() {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.set_title("SimFleet — ENTORNO DE PRUEBAS");
                }
            }
            // (v6.2.3) Windows: desactiva las teclas aceleradoras del WebView2
            // (F5 / Ctrl+R recargan la app y el JS no puede frenarlas — son
            // accelerators que el host procesa a nivel nativo) y el menú
            // contextual por defecto. La app NO es un navegador.
            #[cfg(target_os = "windows")]
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.with_webview(|webview| {
                    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings3;
                    use windows_core::Interface;
                    // SAFETY: API COM de WebView2; corre en el hilo de UI.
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
            // Si está activado «minimizar a la bandeja», ocultamos
            // la ventana en lugar de cerrar la app. El usuario la
            // recupera desde el tray. Sin el flag activado, el cierre
            // funciona normal (sale del proceso).
            // (v8.3) SÓLO la ventana principal: antes cualquier cierre (las
            // ventanas de descarga de hosters/liveries al terminar o al pulsar
            // ✕) se convertía en "ocultar" y quedaban vivas, con su descarga.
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
            commands::gsx::gsx_list_installed_icaos,
            commands::gsx::gsx_local_profiles,
            commands::gsx::gsx_airport_parkings,
            commands::gsx::gsx_check_profile_updates,
            commands::gsx::gsx_ack_update,
            commands::livery::start_livery_download_watch,
            commands::livery::open_livery_browser,
            commands::flightsim_embed::fsto_embed_show,
            commands::flightsim_embed::fsto_embed_bounds,
            commands::flightsim_embed::fsto_embed_hide,
            commands::flightsim_embed::fsto_embed_snapshot,
            commands::flightsim_embed::fsto_embed_nav,
            commands::techlog::techlog_status,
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
            commands::adrenalin::adrenalin_grant_permission,
            commands::adrenalin::adrenalin_revoke_permission,
            commands::mx::mx_failures_status,
            commands::mx::mx_failures_set_enabled,
            commands::mx::pmdg_cdu_probe,
            commands::mx::pmdg_eula,
            commands::mx::pmdg_eula_accept,
            commands::livery::save_installer_to,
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
            commands::airports::list_addons_on_map,
            commands::airports::refresh_airports_dataset,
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
            commands::community::diagnose_update_for_package,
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
            commands::simbrief::simbrief_briefing,
            commands::simbrief::list_simbrief_flights,
            commands::simbrief::delete_simbrief_flight,
            commands::simbrief::simbrief_exclude_ofp,
            commands::simbrief::list_simbrief_flights_all,
            win_lock::lock_info,
            win_lock::lock_verify_hello,
            win_lock::lock_verify_password,
            commands::simbrief::flight_route_fixes,
            commands::stats::get_dashboard_stats,
            commands::stats::get_addon_health,
            commands::stats::health_move_to_sim,
            commands::stats::health_prune_tracked,
            commands::flight_log::list_flight_log,
            commands::flight_log::hangar_analytics,
            commands::flight_log::hangar_insight,
            commands::flight_log::pilot_profile,
            commands::flight_log::list_achievements,
            commands::economy::airline_economy,
            commands::economy::airline_balance_history,
            commands::economy::airline_policy,
            commands::economy::set_airline_policy,
            commands::economy::airline_fleet_maintenance,
            commands::economy::service_aircraft,
            commands::economy::aircraft_maintenance,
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
            commands::opensky::airline_fleet,
            commands::recording::recording_config,
            commands::recording::recording_engine_status,
            commands::recording::osd_test,
            commands::notice::desktop_notice,
            commands::recording::osd_debug,
            commands::ui_log::ui_log,
            commands::recording::osd_show_topmost,
            commands::recording::recording_test_clip,
            commands::recording::list_landing_clips,
            commands::recording::set_landing_favorite,
            commands::recording::delete_landing_clip,
            commands::recording::landing_clip_thumbnail,
            commands::flight_log::list_incomplete_flights,
            commands::flight_log::keep_partial_flight,
            commands::flight_log::delete_flight_log_entry,
            commands::flight_log::force_close_flight_log_entry,
            commands::flight_log::debug_seed_flight_log,
            commands::flight_log::get_flight_status,
            commands::flight_log::get_flight_track,
            commands::flight_log::get_flight_track_full,
            commands::flight_log::save_flight_metar,
            commands::flight_log::analyze_flight_damage,
            commands::flight_log::update_flight_log_entry,
            commands::flight_log::msfs_logbook_detect,
            commands::flight_log::msfs_logbook_import,
            commands::flight_log::vas_acars_detect,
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
            commands::cloud::cloud_set_credentials,
            commands::cloud::cloud_start_oauth,
            commands::cloud::cloud_disconnect,
            commands::cloud::cloud_sync_now,
            commands::cloud::cloud_upload_all,
            commands::cloud::cloud_download_missing,
            commands::cloud::cloud_test_connection,
            commands::cloud::cloud_purge,
            commands::cloud::folder_sync_get_config,
            commands::cloud::folder_sync_save,
            commands::cloud::folder_sync_load,
            commands::cloud::folder_sync_clear,
            commands::drop::drop_inspect,
            commands::drop::drop_commit,
            commands::drop::drop_save_external,
            commands::drop::drop_cancel,
            commands::drop::delete_dropped_archive,
            // (v3.6.0 Phase H) Scoring + Airlines
            commands::scoring::score_flight,
            commands::scoring::score_get_report,
            commands::scoring::list_airlines,
            commands::scoring::airline_kpis,
        ]);
            move |invoke: tauri::ipc::Invoke<tauri::Wry>| {
                let label = invoke.message.webview_ref().label();
                if !is_local_webview(label) {
                    invoke.resolver.reject(format!("command not available from {label}"));
                    return true;
                }
                inner(invoke)
            }
        })
        .run(tauri::generate_context!())
        .expect("error running tauri app");
}

/// (v3.2.0) Resuelve el data dir PORTABLE. Estrategia:
///   1. Carpeta `data/` al lado del ejecutable (`exe_parent/data/`).
///      Si es escribible la usamos — toda la app vive dentro de la
///      carpeta de instalación (Program Files/SimFleet o donde sea
///      que el usuario instaló).
///   2. Si el dir del ejecutable NO es escribible (Program Files sin
///      admin), caemos a `%LOCALAPPDATA%\SimFleet\data` como fallback
///      — sigue siendo "user-scoped" y no contamina Roaming/Temp.
///
/// Antes (v3.1.x y previo) usábamos `%APPDATA%\org.n0xful.msfsaddonsbrowser`
/// que el usuario reportó como invasivo. La nueva arquitectura
/// portable migra esos datos automáticamente al primer arranque.
pub(crate) fn resolve_portable_data_dir() -> anyhow::Result<std::path::PathBuf> {
    // (v7.4.2) El entorno de pruebas tiene su propio dir marcado — nunca el
    // `data/` junto al exe (que podría ser el de la instalación real).
    if test_env::is_active() {
        return test_env::data_dir();
    }
    let exe = std::env::current_exe()?;
    let exe_dir = exe.parent()
        .ok_or_else(|| anyhow::anyhow!("current_exe sin parent"))?
        .to_path_buf();
    let candidate = exe_dir.join("data");
    // Test de escritura: intentamos crear el dir + un archivo temporal.
    if std::fs::create_dir_all(&candidate).is_ok() {
        let probe = candidate.join(".write-probe");
        if std::fs::write(&probe, b"").is_ok() {
            let _ = std::fs::remove_file(&probe);
            return Ok(candidate);
        }
    }
    // Fallback: %LOCALAPPDATA%\SimFleet\data
    let local = std::env::var("LOCALAPPDATA")
        .map_err(|_| anyhow::anyhow!("LOCALAPPDATA no disponible"))?;
    let fallback = std::path::PathBuf::from(local)
        .join("SimFleet")
        .join("data");
    std::fs::create_dir_all(&fallback)?;
    Ok(fallback)
}

/// (v3.2.0) Migra datos del `%APPDATA%\org.n0xful.msfsaddonsbrowser`
/// viejo al data dir portable nuevo. Sólo corre una vez — al detectar
/// que el nuevo está vacío (sin DB) Y el viejo existe con datos.
/// Best-effort: cualquier fallo se loguea y la app sigue.
fn migrate_legacy_appdata(new_dir: &Path) -> anyhow::Result<()> {
    let new_db = new_dir.join("msfs-addons.db");
    if new_db.exists() {
        // Ya tenemos datos en la nueva ubicación — no sobrescribir.
        return Ok(());
    }
    let appdata = std::env::var("APPDATA").map_err(|_| anyhow::anyhow!("APPDATA?"))?;
    let legacy = std::path::PathBuf::from(appdata)
        .join("org.n0xful.msfsaddonsbrowser");
    let legacy_db = legacy.join("msfs-addons.db");
    if !legacy_db.exists() {
        return Ok(()); // nada que migrar
    }
    eprintln!(
        "[migration] copiando datos viejos desde {} → {}",
        legacy.display(), new_dir.display()
    );
    copy_dir_recursive(&legacy, new_dir)?;
    eprintln!("[migration] OK. El directorio viejo se conserva — puedes borrarlo a mano si quieres.");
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
            // Si ya existe en destino (raro), saltamos para no
            // pisotear cambios nuevos.
            if !dst_p.exists() {
                let _ = std::fs::copy(&src_p, &dst_p);
            }
        }
    }
    Ok(())
}

/// (v7) Extrae uBlock Origin Lite (bundleado como `resources/ublock-lite.zip`)
/// a `<data>/extensions/ublock-lite/` y registra el dir padre para que las
/// ventanas de descarga carguen la extensión (mata anuncios de mixdrop/hosters
/// con EasyList). Best-effort e idempotente: si algo falla, la app sigue sin
/// uBOL; si ya está extraído, sólo registra el dir.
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
            tracing::warn!("ubol: resource_dir no disponible: {e}");
            return;
        }
    };
    if !zip_path.is_file() {
        tracing::warn!("ubol: no se encontró {}", zip_path.display());
        return;
    }
    let Ok(file) = std::fs::File::open(&zip_path) else {
        tracing::warn!("ubol: no se pudo abrir {}", zip_path.display());
        return;
    };
    let mut archive = match zip::ZipArchive::new(file) {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!("ubol: zip inválido: {e}");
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
    tracing::info!("ubol: extensión lista en {}", ext_dir.display());
    crate::commands::livery::set_extensions_dir(ext_parent);
}

async fn init_state(app: &tauri::AppHandle) -> anyhow::Result<AppState> {
    // (v3.2.0) Data dir PORTABLE al lado del ejecutable. Todo lo que
    // genere la app (DB, logs, OFPs, descargas, temp del drag-drop)
    // vive aquí dentro. Si existe la instalación vieja en
    // %APPDATA%\org.n0xful.msfsaddonsbrowser, migramos antes.
    let app_data_dir = match resolve_portable_data_dir() {
        Ok(p) => p,
        // (v7.4.2) En pruebas NO hay fallback: el `app_data_dir` del SO es el
        // `%APPDATA%\<identifier>` de la instalación real.
        Err(e) if test_env::is_active() => return Err(e),
        Err(e) => {
            // Si todo falla, último fallback: app_data_dir del SO
            // para que la app al menos arranque (no es ideal pero
            // mejor que crashear).
            eprintln!("[init] resolve_portable_data_dir falló: {e:#}; usando app_data_dir del SO");
            app.path().app_data_dir()?
        }
    };
    std::fs::create_dir_all(&app_data_dir)?;
    user_backup::init(&app_data_dir);
    // (v7.4.2) Pruebas arranca desde cero (no copia los datos legacy reales).
    // Candado inverso: la principal jamás abre un dir de pruebas.
    if !test_env::is_active() {
        test_env::ensure_not_test_dir(&app_data_dir)?;
        if let Err(e) = migrate_legacy_appdata(&app_data_dir) {
            eprintln!("[init] migrate_legacy_appdata falló (no fatal): {e:#}");
        }
    }

    // (v3.2.0) Redirigir el TEMP del proceso al data dir portable.
    // Cubre TODOS los `tempfile::tempdir()` (drag-drop inspect,
    // extracción de .zip/.rar/.7z, GSX install). El usuario pidió
    // explícitamente que los temp del drag-drop NO contaminen
    // `%TEMP%` del sistema operativo.
    {
        let temp_dir = app_data_dir.join("temp");
        let _ = std::fs::create_dir_all(&temp_dir);
        std::env::set_var("TMP", &temp_dir);
        std::env::set_var("TEMP", &temp_dir);
        // (v7 fix) La purga de descargas del navegador embebido que hayan
        // quedado de una sesión anterior se hace al restaurar las descargas
        // (25/10: respeta lo ya bajado de las que siguen pendientes).
    }

    // (v7) uBlock Origin Lite para el navegador de descargas (best-effort).
    prepare_ubol(app, &app_data_dir);

    logger::init(&app_data_dir)?;
    tracing::info!("app starting; data dir = {} (portable)", app_data_dir.display());

    // (v3.0.0) Cleanup de instalación vieja "MSFS Addons Browser" tras
    // el rebrand a SimFleet. Best-effort: si la app actual está corriendo
    // desde `%LOCALAPPDATA%\Programs\SimFleet\…` (o equivalente per-machine)
    // pero todavía existe la carpeta vieja `%LOCALAPPDATA%\Programs\MSFS Addons Browser\`,
    // la borramos. Esto resuelve el "limpia todo rastro de carpetas e
    // instancias viejas del sistema" del usuario sin romper los datos
    // (que viven en AppData\Roaming\org.n0xful.msfsaddonsbrowser\,
    // intencionalmente conservado para retrocompat).
    // (v7.4.2) La instancia de pruebas no borra nada fuera de su dir.
    #[cfg(target_os = "windows")]
    if !test_env::is_active() {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let old_install =
                std::path::PathBuf::from(&local).join("Programs").join("MSFS Addons Browser");
            // Sólo intentamos borrar si no es donde corre el exe actual
            // (defensa contra borrar nuestra propia instalación).
            let current_exe = std::env::current_exe().ok();
            let current_dir = current_exe.as_ref().and_then(|p| p.parent());
            let safe_to_delete = match current_dir {
                Some(d) => d != old_install.as_path(),
                None => true,
            };
            if safe_to_delete && old_install.is_dir() {
                tracing::info!(
                    "rebrand cleanup: borrando instalación vieja en {}",
                    old_install.display()
                );
                match std::fs::remove_dir_all(&old_install) {
                    Ok(()) => tracing::info!("rebrand cleanup: OK"),
                    Err(e) => tracing::warn!(
                        "rebrand cleanup: falló borrar {}: {} — el usuario puede limpiar manualmente",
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
        .user_agent("SimFleet/3.0 (+https://github.com/Daniiel18/msfs-addons-browser)")
        .connect_timeout(std::time::Duration::from_secs(20))
        .build()?;

    // (v6.2.38) Auth compartida de Skybound (fuente MSFS2024). Se llena
    // desde la DB más abajo (bootstrap) y por el comando de credenciales.
    let skybound_auth = Arc::new(tokio::sync::RwLock::new(
        sources::skybound::SkyboundAuth::default(),
    ));

    let mut sources: Vec<Arc<dyn Source>> = vec![
        Arc::new(sources::sceneryaddons::SceneryAddonsSource::new(http.clone())),
        Arc::new(sources::simplaza::SimplazaSource::new(http.clone())),
        // (v8.3) aerohub.st — en Explorar y en la búsqueda (no en el escáner
        // de updates, ver `updates::refresh_for_installed`).
        Arc::new(sources::aerohub::AerohubSource::new(http.clone())),
    ];
    // (v7.4.2) Skybound OCULTO: devuelve HTTP 530 (caído/retirado) desde el
    // 10/10. Fuera de la lista no sale en la UI ni lo consulta el escáner de
    // updates. Su código sigue intacto: si vuelve, basta poner esto a `true`.
    const SKYBOUND_ENABLED: bool = false;
    if SKYBOUND_ENABLED {
        sources.push(Arc::new(sources::skybound::SkyboundSource::new(
            http.clone(),
            skybound_auth.clone(),
        )));
    }

    let db = db::init(&app_data_dir).await?;

    // (v6.2.38) Carga credenciales de Skybound guardadas al `auth` compartido.
    commands::skybound::bootstrap(&db, &skybound_auth).await;

    // Torrent output dir sits under app data so it's easy to clean and
    // survives app restarts only as long as the job itself is active.
    // Each job gets a `job-{uuid}` subfolder under here, wiped after
    // install regardless of outcome.
    let torrent_data_dir = app_data_dir.join("torrents");
    // El manager necesita el pool para registrar instalaciones en
    // `installed_addons` cuando termina un torrent — clonamos el handle
    // (es barato, internamente es un Arc).
    let downloads = DownloadManager::new(app.clone(), torrent_data_dir, db.clone());
    // (04/11) Un cambio de carpetas que un cierre dejó a medias, antes de que
    // arranque ninguna instalación.
    for folder in community::detect_all_community_folders().unwrap_or_default() {
        if folder.exists {
            install::recover_everywhere(std::path::Path::new(&folder.path));
        }
    }
    for folder in community::secondary_community_folders() {
        install::recover_everywhere(&folder);
    }
    // Resume de descargas tras un cierre/crash de la app. Carga los
    // jobs persistidos en `download_jobs` y re-lanza los torrents
    // activos — librqbit detecta los ficheros parciales en
    // `<torrent_data_dir>/job-{id}/` y continúa desde donde se quedó.
    // Best-effort: si la DB está corrupta o vacía no rompemos el
    // arranque de la app, sólo logueamos.
    let restore_ok = match downloads.restore_persisted().await {
        Ok(n) if n > 0 => { tracing::info!("downloads: {n} job(s) restaurado(s) tras restart"); true },
        Ok(_) => { tracing::debug!("downloads: sin jobs persistidos para restaurar"); true },
        Err(e) => { tracing::warn!("downloads: restore_persisted falló: {e:#}"); false },
    };
    // (v7 fix · 25/10) Temporales huérfanos de una sesión anterior (descarga
    // cancelada / no instalable / cierre sin instalar), salvo lo ya bajado
    // de las descargas que siguen (en pausa o reanudándose).
    if restore_ok {
        downloads.purge_temp(&app_data_dir.join("temp")).await;
    } else {
        tracing::warn!("downloads: purge_temp omitida porque restore_persisted falló");
    }

    // (v1.1.1) Cleanup de "vuelos fantasma" — los creaba el watcher
    // en versiones viejas cuando MSFS reportaba el avión en world
    // origin (0, 0) durante el splash/menú. Best-effort.
    match flight_log::delete_junk_flights(&db).await {
        Ok(n) if n > 0 => tracing::info!(
            "flight_log: limpiados {n} vuelo(s) fantasma con origen no válido"
        ),
        Ok(_) => tracing::debug!("flight_log: sin vuelos fantasma para limpiar"),
        Err(e) => tracing::warn!("flight_log: delete_junk_flights falló: {e:#}"),
    }
    // (v2.0.3) Cierre automático de vuelos huérfanos — la app o el sim
    // se cerraron mid-flight y nunca se marcó el IN event. Si el último
    // tick de posición tiene más de 24 h, los cerramos con
    // `ended_at = last_position_at` (o `started_at` si nunca hubo
    // tick) para que no queden en estado "En vuelo ahora" eternamente.
    // El watcher seguirá restaurando los recientes (<24h) al conectar
    // SimConnect — el usuario que pausó la noche entera no pierde
    // nada.
    const STALE_FLIGHT_SECONDS: i64 = 24 * 60 * 60;
    match flight_log::close_stale_open_flights(&db, STALE_FLIGHT_SECONDS).await {
        Ok(n) if n > 0 => tracing::info!(
            "flight_log: auto-cerrados {n} vuelo(s) abandonados (>24h sin update de posición)"
        ),
        Ok(_) => tracing::debug!("flight_log: sin vuelos abandonados que cerrar"),
        Err(e) => tracing::warn!("flight_log: close_stale_open_flights falló: {e:#}"),
    }
    // (v4.20.0) Limpieza del caché de OFPs de SimBrief al arrancar:
    // borra planes >72h no linkeados a vuelos. Evita que el modal de
    // confirmación al cierre se llene de OFPs viejos irrelevantes
    // (cuenta compartida acumulaba 10+).
    if let Err(e) = simbrief::cleanup_stale_ofps(&db).await {
        tracing::warn!("simbrief: cleanup_stale_ofps falló: {e:#}");
    }
    // Cliente GSX comparte el `reqwest::Client` con las fuentes — mismo
    // pool de conexiones, mismo timeout, misma resolución DNS.
    let gsx = GsxClient::new(http.clone());
    // (02/11) Cockpit propio: su base para el perfil «al cargar».
    cockpit_std::init(db.clone());

    // Disparamos la sincronización del dataset de aeropuertos en
    // background. Estrategia "offline-first":
    //   1. Intenta cargar el CSV bundleado en `resources/` (incluido
    //      en el setup.exe — la app funciona sin internet).
    //   2. Si no hay recurso o la lectura falla, descarga del
    //      mirror público de OurAirports.
    // De todas formas no bloqueamos el splash — son varios segundos
    // de parsing/insert que el usuario no necesita ver.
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
            // (26/10) Pistas para la tarjeta de aeropuerto del FlightBook.
            if let Err(e) = runways::ensure_dataset(&bg_pool, &bg_http).await {
                tracing::warn!("runways: background sync failed: {e:#}");
            }
            // (8.4.x) Servicios cobrados dos veces (Tech Log + GSX) de antes:
            // su reembolso, sin esperar a abrir Finanzas.
            if let Err(e) = service_refunds::reconcile_from_db(&bg_pool).await {
                tracing::warn!("reembolsos de servicios cobrados por GSX: {e:#}");
            }
        });
    }

    // El scan de Community + refresh de updates se mueve al
    // bootstrap del frontend para que la splash screen los muestre
    // como pasos visibles. Antes hacíamos un spawn aquí que duplicaba
    // trabajo con `useCommunityStore.bootstrap` y dejaba al usuario
    // esperando sin feedback.

    // Watcher de "vuelo en curso" — detecta el proceso MSFS y lo
    // cruza con la última OFP fresca de SimBrief para responder a
    // "¿qué estoy volando ahora?". Emite `flight://current` al
    // frontend cuando cambia el estado. Lo añadimos al state de
    // Tauri para que el comando `get_flight_status` pueda leerlo.
    // (v7.4.2) En el ENTORNO DE PRUEBAS el watcher corre por defecto (pedido
    // del usuario: probar FlightBook/Best Landings en vivo); lo que graba va a
    // la DB de pruebas, nunca a la real. `SIMFLEET_DISABLE_WATCHER=1` lo apaga
    // y entonces gestionamos un estado vacío para que `get_flight_status` no
    // falle.
    let safe_mode = test_env::is_active();
    let enable_watcher = test_env::watcher_enabled();
    let watcher_state = if enable_watcher {
        if safe_mode {
            tracing::warn!(
                target: "simconnect",
                "ENTORNO DE PRUEBAS — SimConnect ACTIVO (los vuelos se graban en la DB de pruebas)"
            );
        }
        simconnect_watcher::spawn(db.clone(), app.clone())
    } else {
        tracing::warn!(
            target: "simconnect",
            "MODO SEGURO — watcher de SimConnect DESACTIVADO (no se captura el vuelo)"
        );
        simconnect_watcher::disabled_state()
    };
    app.manage(watcher_state);

    // (v6 #2b) Controlador de "Best Landings": arma el replay buffer en
    // aproximación y guarda el clip al touchdown. Reacciona al FlightStatus
    // compartido (no toca el watcher). Opt-in (solo si la grabación está
    // activada en Ajustes). Requiere el watcher activo.
    if enable_watcher {
        landing_recorder::spawn_controller(db.clone(), app.clone(), app_data_dir.clone());
    }

    // (v7) Discord Rich Presence — hilo propio, opt-in desde Ajustes. Lee el
    // estado en vivo del watcher; si Discord no está abierto no hace nada.
    discord_rpc::spawn(db.clone(), app.clone());

    // (16/11) Arreglo de AMD Adrenalin: al abrir (2 min después) y cada hora.
    #[cfg(windows)]
    adrenalin::spawn(app.clone(), db.clone());

    // (v3.1.0) Auto-sync con la nube — silencioso, una vez al día.
    // Sólo dispara si:
    //   · Hay refresh_token guardado (usuario ya autorizó OAuth).
    //   · Han pasado >24h desde el último sync (settings.google_last_sync_at).
    // En cualquier caso es best-effort — si falla la conexión, no
    // molestamos al usuario, sólo logueamos.
    // (v6) En MODO SEGURO no se auto-sincronizaba para no pisar la data real.
    // (v7.4.2) Ahora el entorno de pruebas SUBE a su propio snapshot
    // (`test_env::sync_upload_file_name`) y sólo LEE el real al bajar, así
    // que el auto-sync corre igual que en la principal (pedido del usuario).
    {
        let bg_pool = db.clone();
        let bg_http = http.clone();
        tokio::spawn(async move {
            // Pequeño delay para no competir con el splash/scan al
            // arrancar — 15s da tiempo al usuario a ver el dashboard.
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            match should_auto_sync(&bg_pool).await {
                Ok(true) => {
                    tracing::info!(target: "cloud", "auto-sync diario: arrancando");
                    match cloud_sync::sync_now(&bg_pool, &bg_http).await {
                        Ok(report) => tracing::info!(
                            target: "cloud",
                            "auto-sync OK: ↑{}↓{} vuelos · ↑{}↓{} tracks · ↑{}↓{} settings",
                            report.uploaded_flights, report.downloaded_flights,
                            report.uploaded_tracks, report.downloaded_tracks,
                            report.uploaded_settings, report.downloaded_settings,
                        ),
                        Err(e) => tracing::warn!(
                            target: "cloud",
                            "auto-sync falló (best-effort, app sigue): {e:#}"
                        ),
                    }
                }
                Ok(false) => {
                    tracing::debug!(
                        target: "cloud",
                        "auto-sync: skip (último <24h o sin token)"
                    );
                }
                Err(e) => tracing::debug!(
                    target: "cloud",
                    "auto-sync should-check falló: {e:#}"
                ),
            }
        });
    }

    // Lee el setting de minimize-to-tray para inicializar el flag
    // atómico que el handler de cierre de ventana consulta.
    let minimize_to_tray = Arc::new(AtomicBool::new(false));
    {
        let pool = db.clone();
        let flag = minimize_to_tray.clone();
        // No bloqueamos init_state esperando esto — si la lectura
        // falla, queda en false (default) hasta que el usuario lo
        // active desde el panel de settings.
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

    // (v5.1.0) Inicializa la versión de MSFS activa desde el setting —
    // afecta el filtro del catálogo y la detección de Community. Si no
    // está seteado queda en 2020 (default) y el frontend muestra el modal
    // de elección al primer arranque.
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

/// (v3.1.0) Decide si toca disparar el auto-sync diario:
///   · Hay refresh_token (usuario autorizó OAuth).
///   · No hay last_sync_at, o han pasado >=24h desde el último.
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
        _ => return Ok(true), // nunca sincronizado
    };
    // Formato guardado en sync_now: "%Y-%m-%dT%H:%M:%SZ"
    let parsed = chrono::DateTime::parse_from_rfc3339(&last_at)
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(&last_at, "%Y-%m-%dT%H:%M:%SZ")
            .map(|n| n.and_utc().into()));
    let last_dt = match parsed {
        Ok(d) => d.with_timezone(&chrono::Utc),
        Err(_) => return Ok(true), // parse falló → mejor sincronizar
    };
    let elapsed = chrono::Utc::now()
        .signed_duration_since(last_dt)
        .num_hours();
    Ok(elapsed >= 24)
}

/// Construye el icono de bandeja con menú "Mostrar / Salir". En el
/// click izquierdo, alterna la visibilidad de la ventana principal —
/// patrón estándar de apps Windows que usan tray.
fn init_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};

    let show_item = MenuItem::with_id(app, "tray_show", "Mostrar / Ocultar", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "tray_quit", "Salir", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_item, &quit_item])?;

    // (v8.3) `get_window`, no `get_webview_window`: con el webview de
    // flightsim.to dentro (multi-webview) la principal deja de ser un
    // WebviewWindow y el clic en la bandeja no hacía nada.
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
