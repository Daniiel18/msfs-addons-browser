//! (29/11) The errors SimFleet logs (level ERROR), kept in memory so the
//! fleet report (`fleet_report.rs`) can send them to the owner's admin
//! website. Personal paths are removed first: the Windows user folder and
//! user name become placeholders.

use std::collections::VecDeque;
use std::sync::Mutex;

use serde::Serialize;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::Context;

/// How many errors are kept until the next report.
const CAPACITY: usize = 200;
const MAX_TEXT: usize = 600;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CapturedError {
    /// Increasing number: what the report has already sent.
    #[serde(skip)]
    pub seq: u64,
    /// RFC 3339, UTC.
    pub at: String,
    pub target: String,
    pub message: String,
    /// The same error repeated right after (counted, not stored again).
    pub count: u32,
}

struct Buffer {
    next: u64,
    items: VecDeque<CapturedError>,
}

static BUFFER: Mutex<Buffer> = Mutex::new(Buffer { next: 1, items: VecDeque::new() });

/// Removes what identifies the person: the user folder and the user name.
pub fn scrub(text: &str) -> String {
    let mut out = scrub_full(text);
    if out.chars().count() > MAX_TEXT {
        out = out.chars().take(MAX_TEXT).collect::<String>() + "…";
    }
    out
}

/// [`scrub`] without shortening the text (whole log lines, `bug_report`).
pub fn scrub_full(text: &str) -> String {
    let mut out = text.to_string();
    for var in ["USERPROFILE", "LOCALAPPDATA", "APPDATA"] {
        if let Some(p) = std::env::var_os(var).map(|p| p.to_string_lossy().to_string()) {
            if p.len() > 3 {
                out = replace_ci(&out, &p, &format!("%{var}%"));
                out = replace_ci(&out, &p.replace('\\', "/"), &format!("%{var}%"));
            }
        }
    }
    if let Ok(user) = std::env::var("USERNAME") {
        if user.len() >= 3 {
            out = replace_ci(&out, &user, "<user>");
        }
    }
    out
}

fn replace_ci(haystack: &str, needle: &str, with: &str) -> String {
    let lower = haystack.to_lowercase();
    let n = needle.to_lowercase();
    if n.is_empty() || !lower.contains(&n) || lower.len() != haystack.len() {
        return if haystack.contains(needle) { haystack.replace(needle, with) } else { haystack.to_string() };
    }
    let mut out = String::with_capacity(haystack.len());
    let mut i = 0;
    while let Some(pos) = lower[i..].find(&n) {
        out.push_str(&haystack[i..i + pos]);
        out.push_str(with);
        i += pos + n.len();
    }
    out.push_str(&haystack[i..]);
    out
}

pub fn record(target: &str, message: &str) {
    let message = scrub(message);
    let Ok(mut b) = BUFFER.lock() else { return };
    if let Some(last) = b.items.back_mut() {
        if last.message == message && last.target == target {
            last.count = last.count.saturating_add(1);
            return;
        }
    }
    let seq = b.next;
    b.next += 1;
    b.items.push_back(CapturedError {
        seq,
        at: chrono::Utc::now().to_rfc3339(),
        target: target.to_string(),
        message,
        count: 1,
    });
    while b.items.len() > CAPACITY {
        b.items.pop_front();
    }
}

/// The errors after `seq` and the newest seq among them.
pub fn since(seq: u64) -> (Vec<CapturedError>, u64) {
    let Ok(b) = BUFFER.lock() else { return (Vec::new(), seq) };
    let list: Vec<CapturedError> = b.items.iter().filter(|e| e.seq > seq).cloned().collect();
    let last = list.last().map_or(seq, |e| e.seq);
    (list, last)
}

#[derive(Default)]
struct MessageVisitor(String);

impl Visit for MessageVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.0.push_str(value);
        }
    }
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            use std::fmt::Write;
            let _ = write!(self.0, "{value:?}");
        }
    }
}

/// Tracing layer that keeps the ERROR events.
pub struct Layer;

impl<S: Subscriber> tracing_subscriber::Layer<S> for Layer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        if *event.metadata().level() != Level::ERROR {
            return;
        }
        let mut v = MessageVisitor::default();
        event.record(&mut v);
        let target = event.metadata().target();
        let target = target.rsplit("::").next().unwrap_or(target);
        record(target, &v.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_paths_are_removed() {
        let home = std::env::var("USERPROFILE").unwrap_or_else(|_| r"C:\Users\pilot".into());
        let text = format!(r"cannot open {home}\Documents\x.json");
        let s = scrub(&text);
        assert!(!s.contains(&home), "{s}");
        if let Ok(user) = std::env::var("USERNAME") {
            if user.len() >= 3 {
                assert!(!s.to_lowercase().contains(&user.to_lowercase()), "{s}");
            }
        }
        assert_eq!(scrub(&"x".repeat(1000)).chars().count(), MAX_TEXT + 1);
    }

    #[test]
    fn repeats_are_counted_and_since_follows_the_sequence() {
        let (_, start) = since(0);
        let (_, start) = since(start);
        record("test_capture", "boom one");
        record("test_capture", "boom one");
        record("test_capture", "boom two");
        let (list, last) = since(start);
        let mine: Vec<_> = list.iter().filter(|e| e.target == "test_capture").collect();
        assert_eq!(mine.len(), 2);
        assert_eq!(mine[0].count, 2);
        assert!(last > start);
        assert!(since(last).0.iter().all(|e| e.target != "test_capture"));
    }
}
