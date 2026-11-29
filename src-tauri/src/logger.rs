use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use tracing::{Event, Subscriber};
use tracing_subscriber::fmt::format::{FormatEvent, FormatFields, Writer};
use tracing_subscriber::fmt::{FmtContext, FormattedFields};
use tracing_subscriber::prelude::*;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::{fmt, EnvFilter};

/// (v3.37.0 #11) Custom formatter for readable logs.
///
/// Output: `[YYYY/MM/DD HH:MM:SS] [LEVEL]    [category] message key=val`
///
/// · Date FIRST in brackets (full year) — user request.
/// · `[LEVEL]` padded to 9 chars to align columns. Besides
///   ERROR/WARN/INFO/DEBUG/TRACE we support a synthetic level
///   **SUCCESS**: it is emitted with `success!(...)` (an `info!` with the marker
///   field `success = true`) and the formatter paints it as
///   `[SUCCESS]` (the marker is NOT printed as a field).
/// · `[category]` = the tracing `target` (last segment if it is a
///   module path): cmd, scan, download, cloud_sync, settings, …
struct CompactFormat;

/// (v3.37.0 #11) Visitor that separates the special `message` field (the
/// log text) from the rest of the fields (`key=value`) and detects the
/// `success` marker. Numeric/error types are not overwritten:
/// the default `Visit` forwards them to `record_debug`.
#[derive(Default)]
struct EventVisitor {
    message: String,
    fields: String,
    is_success: bool,
}

impl tracing::field::Visit for EventVisitor {
    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        if field.name() == "success" {
            self.is_success = self.is_success || value;
            return;
        }
        use std::fmt::Write;
        let _ = write!(self.fields, " {}={}", field.name(), value);
    }
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.message.push_str(value);
            return;
        }
        use std::fmt::Write;
        let _ = write!(self.fields, " {}={}", field.name(), value);
    }
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        match field.name() {
            "message" => {
                let _ = write!(self.message, "{:?}", value);
            }
            // in case `success` arrives as debug instead of bool.
            "success" => {}
            name => {
                let _ = write!(self.fields, " {}={:?}", name, value);
            }
        }
    }
}

impl<S, N> FormatEvent<S, N> for CompactFormat
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> std::fmt::Result {
        let meta = event.metadata();
        let mut visitor = EventVisitor::default();
        event.record(&mut visitor);

        // [YYYY/MM/DD HH:MM:SS] local — date first, full year.
        let now = chrono::Local::now();
        write!(writer, "[{}] ", now.format("%Y/%m/%d %H:%M:%S"))?;

        // [LEVEL] with synthetic SUCCESS; padded to 9 to align.
        let level_str = if visitor.is_success {
            "[SUCCESS]"
        } else {
            match *meta.level() {
                tracing::Level::ERROR => "[ERROR]",
                tracing::Level::WARN => "[WARN]",
                tracing::Level::INFO => "[INFO]",
                tracing::Level::DEBUG => "[DEBUG]",
                tracing::Level::TRACE => "[TRACE]",
            }
        };
        write!(writer, "{:<9} ", level_str)?;

        // [category] — last segment of the tracing target.
        let target = meta.target();
        let category = target.rsplit("::").next().unwrap_or(target);
        write!(writer, "[{}] ", category)?;

        // Message + extra fields (key=value). The `success` marker was already
        // consumed by the visitor and is not printed.
        write!(writer, "{}", visitor.message)?;
        write!(writer, "{}", visitor.fields)?;

        // Spans if any (info!() inside a span gets the name).
        if let Some(scope) = ctx.event_scope() {
            for span in scope.from_root() {
                let ext = span.extensions();
                let fields = ext.get::<FormattedFields<N>>();
                if let Some(f) = fields {
                    if !f.fields.is_empty() {
                        write!(writer, " {{{}}}", f.fields)?;
                    }
                }
            }
        }
        writeln!(writer)
    }
}

/// (v4.5.0) **Daily** logs with 30-day retention — user request.
/// Each day a new file `simfleet.<YYYY-MM-DD>.log` is created
/// and `tracing-appender` automatically deletes the oldest when
/// there are more than `LOG_RETENTION_DAYS`. That way one day of logs doesn't pollute
/// the next and the history stays bounded (~1 month) without growing
/// endlessly.
///
/// (Before: a single `simfleet.log` with size-based rotation.)
const LOG_FILE_PREFIX: &str = "simfleet";
const LOG_FILE_SUFFIX: &str = "log";
const LOG_RETENTION_DAYS: usize = 30;

/// (v3.4.0) Guard against double init. Before we used `try_init()` which
/// is idempotent but SILENT — if by mistake we invoked
/// `logger::init` twice (e.g. a plugin that also does it, Tauri
/// hot reload in dev), the second attempt failed without warning and
/// we had confusing behavior. With this flag we at least
/// report via `eprintln!` (we can't use `tracing::warn!`
/// because that is what we are initializing) and abort.
static LOGGER_INITIALIZED: AtomicBool = AtomicBool::new(false);

pub fn init(app_data_dir: &Path) -> anyhow::Result<()> {
    if LOGGER_INITIALIZED
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        eprintln!(
            "[logger] init() called twice — ignoring the second attempt. This suggests a bug; report it if you see it."
        );
        return Ok(());
    }
    let logs_dir = app_data_dir.join("logs");
    std::fs::create_dir_all(&logs_dir)?;

    // (v4.5.0) Daily appender with retention of 30 files. Generates
    // `simfleet.<YYYY-MM-DD>.log` and prunes the oldest automatically.
    let file_appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix(LOG_FILE_PREFIX)
        .filename_suffix(LOG_FILE_SUFFIX)
        .max_log_files(LOG_RETENTION_DAYS)
        .build(&logs_dir)?;

    // Development builds log everything at debug. Release builds log at info,
    // keeping debug only for downloads and installs, where a support case
    // needs the detail (the update scan alone wrote thousands of debug lines
    // a day). `RUST_LOG` overrides both.
    let default_filter = if cfg!(debug_assertions) {
        "info,msfs_addons_browser_lib=debug,cmd=trace,scan=debug,download=debug,install=debug,updates=debug,airports=debug"
    } else {
        "info,download=debug,install=debug"
    };
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_filter));

    // (v3.2.0) Custom compact format: `[LEVEL] YY/MM/DD HH:MM:SS
    // target:line message`. Applied to stdout and to the file.
    let stdout_layer = fmt::layer().event_format(CompactFormat);
    let file_layer = fmt::layer()
        .with_ansi(false)
        .event_format(CompactFormat)
        .with_writer(file_appender);

    // (v3.4.0) `try_init` used to be silent on failure. Now
    // we check the `Result` and log it to stderr — if the global
    // dispatcher was already set (e.g. another plugin registered it before
    // us), we know about the conflict. We do NOT reset the guard
    // because the subscription didn't end up "ours".
    if let Err(e) = tracing_subscriber::registry()
        .with(filter)
        .with(stdout_layer)
        .with(file_layer)
        // (29/11) Errors kept for the fleet report.
        .with(crate::error_capture::Layer)
        .try_init()
    {
        eprintln!(
            "[logger] try_init failed — global dispatcher already set: {e:#}"
        );
    }

    tracing::info!(
        "logger initialized — daily logs (retention {} days) in {}",
        LOG_RETENTION_DAYS,
        logs_dir.display()
    );
    Ok(())
}

/// Macro to log Tauri commands with a standardized pattern.
/// Generates a message on entry and another on exit with the duration.
///
/// Usage:
///   ```ignore
///   #[tauri::command]
///   pub async fn foo(...) -> Result<X, String> {
///       crate::cmd_log!("foo", "param1={}", v1);
///       let _t = crate::CmdTimer::start("foo");
///       // ... logic ...
///   }
///   ```
///
/// On leaving scope (drop) the `_t` logs the duration.
#[macro_export]
macro_rules! cmd_log {
    ($cmd:literal) => {
        tracing::info!(target: "cmd", "▶ {}", $cmd);
    };
    ($cmd:literal, $($arg:tt)+) => {
        tracing::info!(target: "cmd", "▶ {} | {}", $cmd, format_args!($($arg)+));
    };
}

/// (v3.37.0 #11) Logs a SUCCESS line — synthetic SUCCESS level.
/// It is an `info!` with the marker field `success = true` that
/// `CompactFormat` paints as `[SUCCESS]`. Usage identical to
/// `tracing::info!`:
///   `success!(target: "cloud_sync", "Upload OK: {}", id);`
#[macro_export]
macro_rules! success {
    (target: $target:expr, $($arg:tt)+) => {
        tracing::info!(target: $target, success = true, $($arg)+);
    };
    ($($arg:tt)+) => {
        tracing::info!(success = true, $($arg)+);
    };
}

/// RAII timer — logs the command's duration on drop.
/// Built with `CmdTimer::start("name")` at the start of the command.
pub struct CmdTimer {
    name: &'static str,
    start: std::time::Instant,
}

impl CmdTimer {
    pub fn start(name: &'static str) -> Self {
        Self {
            name,
            start: std::time::Instant::now(),
        }
    }
}

impl Drop for CmdTimer {
    fn drop(&mut self) {
        let elapsed = self.start.elapsed();
        let level = if elapsed.as_millis() > 1000 {
            tracing::Level::WARN
        } else {
            tracing::Level::INFO
        };
        if level == tracing::Level::WARN {
            tracing::warn!(
                target: "cmd",
                "◀ {} ({}ms — SLOW)",
                self.name,
                elapsed.as_millis()
            );
        } else {
            tracing::info!(
                target: "cmd",
                "◀ {} ({}ms)",
                self.name,
                elapsed.as_millis()
            );
        }
    }
}
