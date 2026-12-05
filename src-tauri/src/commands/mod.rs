pub mod addons;
pub mod adrenalin;
pub mod autosave;
pub mod airports;
pub mod backup;
pub mod bug_report;
pub mod changelog;
pub mod cloud;
pub mod community;
pub mod dispatch;
pub mod downloads;
pub mod drop;
pub mod economy;
pub mod ferry;
pub mod flightsim_embed;
pub mod opensky;
pub mod flight_log;
pub mod gsx;
pub mod install;
pub mod launch;
pub mod livery;
pub mod mx;
pub mod notice;
pub mod content;
pub mod optimizer;
pub mod perf;
pub mod recording;
pub mod ui_log;
pub mod scoring;
pub mod gsx_remote;
pub mod search;
pub mod settings;
pub mod simbrief;
pub mod skybound;
pub mod stats;
pub mod techlog;
pub mod updater;

/// (29/11) The screen the pilot is on, for the admin website's live view.
#[tauri::command]
pub fn set_active_view(view: String) {
    crate::live_report::set_active_view(&view);
}
