//! Problems the interface reports into `simfleet.log` (target `ui`):
//! uncaught errors, unhandled promise rejections and render crashes, so a
//! support case shows what failed on screen too.

/// The most a single message keeps (a stack trace can be long).
const MAX_CHARS: usize = 2000;

// Async, so Tauri runs it off the main thread.
#[tauri::command]
pub async fn ui_log(level: String, message: String) {
    let mut text: String = message.chars().take(MAX_CHARS).collect();
    if message.chars().count() > MAX_CHARS {
        text.push('…');
    }
    if level == "error" {
        tracing::error!(target: "ui", "{text}");
    } else {
        tracing::warn!(target: "ui", "{text}");
    }
}
