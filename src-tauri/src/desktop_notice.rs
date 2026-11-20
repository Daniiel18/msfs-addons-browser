//! (23/10) Desktop notices with SimFleet's design.
//!
//! They used to be Windows notifications (notification plugin): with
//! Windows' design and, in the test environment, signed by "PowerShell".
//! Now they are a window of their own ("notify") in the bottom right corner of the
//! primary monitor: transparent, always on top (also over the sim in
//! borderless fullscreen), out of the taskbar and WITHOUT stealing
//! focus. Up to 3 stacked notices; each one goes away by itself after 7 s.
//!
//! The window uses no IPC (it has no capability of its own): the backend passes it the
//! list with `eval` and clicks arrive as navigations to
//! `https://sfnotice.local/{open|close}/{id}`, which are intercepted and cancelled.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

const LABEL: &str = "notify";
const NAV_HOST: &str = "sfnotice.local";
/// Logical measurements: they must match `DesktopNotices.tsx`.
const WIDTH: f64 = 360.0;
const CARD_H: f64 = 76.0;
const GAP: f64 = 8.0;
const PAD: f64 = 10.0;
const MARGIN: f64 = 12.0;
const MAX: usize = 3;
const TTL: Duration = Duration::from_secs(7);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub id: u64,
    pub title: String,
    pub body: Option<String>,
    /// "info" | "success" | "error".
    pub kind: String,
}

static NOTICES: Mutex<Vec<Notice>> = Mutex::new(Vec::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
/// The last notice asked to go in the corner of SimFleet's window.
static ANCHOR_APP: AtomicBool = AtomicBool::new(false);
/// The user's "Desktop notices" setting (`pref_desktop_notices`, on by
/// default): off, nothing shows over the desktop or the sim.
static ENABLED: AtomicBool = AtomicBool::new(true);

/// Applies the "Desktop notices" setting (at startup and when it changes).
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

/// Shows a notice. It never fails: if the window cannot be created, it is logged.
/// `in_app`: in the corner of SimFleet's window (if it is in view).
pub fn show(app: &AppHandle, title: String, body: Option<String>, kind: Option<String>, in_app: bool) {
    // In-app notices stand in for the app's own toasts while flightsim.to
    // covers them, so they show whatever the setting says.
    if !in_app && !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    ANCHOR_APP.store(in_app, Ordering::Relaxed);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let kind = match kind.as_deref() {
        Some("success") => "success",
        Some("error") => "error",
        _ => "info",
    };
    if let Ok(mut list) = NOTICES.lock() {
        list.push(Notice { id, title, body, kind: kind.into() });
        while list.len() > MAX {
            list.remove(0);
        }
    }
    render(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(TTL).await;
        dismiss(&app, id);
    });
}

fn dismiss(app: &AppHandle, id: u64) {
    let changed = NOTICES
        .lock()
        .map(|mut list| {
            let before = list.len();
            list.retain(|n| n.id != id);
            list.len() != before
        })
        .unwrap_or(false);
    if changed {
        render(app);
    }
}

fn snapshot() -> Vec<Notice> {
    NOTICES.lock().map(|l| l.clone()).unwrap_or_default()
}

/// Passes the current list to the page (if it already loaded, it paints it instantly).
fn push_list(win: &tauri::WebviewWindow) {
    let json = serde_json::to_string(&snapshot()).unwrap_or_else(|_| "[]".into());
    let _ = win.eval(format!("window.__sfNotices && window.__sfNotices({json})"));
}

/// Click on a notice: "open" brings SimFleet to the front; both close it.
fn on_click(app: &AppHandle, url: &tauri::Url) {
    let mut parts = url.path().trim_matches('/').split('/');
    let action = parts.next().unwrap_or_default();
    let id = parts.next().and_then(|s| s.parse::<u64>().ok());
    if action == "open" {
        // `get_window`: la ventana principal puede tener 2 webviews (flightsim.to).
        if let Some(main) = app.get_window("main") {
            let _ = main.unminimize();
            let _ = main.show();
            let _ = main.set_focus();
        }
    }
    if let Some(id) = id {
        dismiss(app, id);
    }
}

/// Creates the window (only once). NOT from the main thread: on Windows
/// creating a WebView2 there can block (wry#583); `show` always arrives
/// from an async command or a task, and clicks only happen with the
/// window already created.
fn window(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    static BUILD: Mutex<()> = Mutex::new(());
    let _guard = BUILD.lock().ok()?;
    if let Some(w) = app.get_webview_window(LABEL) {
        return Some(w);
    }
    let nav_app = app.clone();
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html".into()))
        .title("SimFleet")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        // Same WebView2 environment options as `main`/`osd` (tauri.conf.json):
        // if they do not match, WebView2 refuses to create it (0x8007139F).
        .browser_extensions_enabled(true)
        .inner_size(WIDTH, PAD * 2.0 + CARD_H)
        .on_navigation(move |url| {
            if url.host_str() == Some(NAV_HOST) {
                on_click(&nav_app, url);
                return false;
            }
            true
        })
        // The page just loaded: paint whatever there is now.
        .on_page_load(|w, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
                push_list(&w);
            }
        })
        .build();
    match built {
        Ok(w) => Some(w),
        Err(e) => {
            tracing::warn!(target: "notify", "no se pudo crear la ventana de avisos: {e}");
            None
        }
    }
}

fn render(app: &AppHandle) {
    let count = snapshot().len();
    if count == 0 {
        if let Some(w) = app.get_webview_window(LABEL) {
            // Also empty the page: otherwise, when shown again
            // the last notice would peek out for an instant.
            push_list(&w);
            let _ = app.run_on_main_thread(move || hide_window(&w));
        }
        return;
    }
    let Some(win) = window(app) else { return };
    push_list(&win);
    // Position and Win32 (show without activating) on the main thread.
    let _ = app.run_on_main_thread(move || place_and_show(&win, count));
}

/// Bottom right corner of the primary monitor's work area
/// (above the taskbar), with just the height for `count` notices:
/// the rest of the screen is not covered by an invisible window.
fn place_and_show(win: &tauri::WebviewWindow, count: usize) {
    let n = count as f64;
    let h = PAD * 2.0 + n * CARD_H + (n - 1.0).max(0.0) * GAP;
    // Rectangle where it goes (physical): SimFleet's window if requested and in
    // view; otherwise, the primary monitor's work area.
    let app_rect = ANCHOR_APP
        .load(Ordering::Relaxed)
        .then(|| win.app_handle().get_window("main"))
        .flatten()
        .filter(|m| m.is_visible().unwrap_or(false) && !m.is_minimized().unwrap_or(true))
        .and_then(|m| Some((m.outer_position().ok()?, m.outer_size().ok()?, m.scale_factor().ok()?)));
    let (pos, size, scale) = match app_rect {
        Some((p, s, f)) => (p, s, f),
        None => {
            let Ok(Some(mon)) = win.primary_monitor() else {
                let _ = win.show();
                return;
            };
            let area = mon.work_area();
            (area.position, area.size, mon.scale_factor())
        }
    };
    let (pw, ph) = ((WIDTH * scale).round() as i32, (h * scale).round() as i32);
    let m = (MARGIN * scale).round() as i32;
    let x = pos.x + size.width as i32 - pw - m;
    let y = pos.y + size.height as i32 - ph - m;
    let _ = win.set_size(tauri::PhysicalSize::new(pw as u32, ph as u32));
    let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
    show_no_activate(win);
}

/// Shows the window on top of everything WITHOUT activating it: whoever is in the sim
/// does not lose focus. `WS_EX_NOACTIVATE` also prevents a click from activating it.
#[cfg(windows)]
fn show_no_activate(win: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, HWND_TOPMOST,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW,
    };
    let Ok(raw) = win.hwnd() else {
        let _ = win.show();
        return;
    };
    let hwnd = HWND(raw.0);
    // SAFETY: HWND of a live window; runs on the UI thread.
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let want = ex | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize;
        if ex != want {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
        }
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

/// Hides with Win32: the window was shown with `ShowWindow` (without activating) and
/// Tauri still believes it is hidden, so its `hide()` would do nothing.
#[cfg(windows)]
fn hide_window(win: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
    match win.hwnd() {
        // SAFETY: HWND of a live window; runs on the UI thread.
        Ok(raw) => unsafe {
            let _ = ShowWindow(HWND(raw.0), SW_HIDE);
        },
        Err(_) => {
            let _ = win.hide();
        }
    }
}

#[cfg(not(windows))]
fn show_no_activate(win: &tauri::WebviewWindow) {
    let _ = win.show();
}

#[cfg(not(windows))]
fn hide_window(win: &tauri::WebviewWindow) {
    let _ = win.hide();
}
