//! What each step says as it goes (like the script's lines). Saved with the
//! text key and its data, and translated when shown.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Title of a step.
    Step,
    /// It was already fine.
    Ok,
    Info,
    Warn,
    Fail,
    /// It would have to be changed (review).
    Would,
    /// Changed.
    Done,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub k: Kind,
    pub key: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub a: Vec<(String, String)>,
}

impl Line {
    /// The text in the app's language.
    pub fn text(&self) -> String {
        let mut s = crate::i18n::tr(&self.key);
        for (n, v) in &self.a {
            s = s.replace(&format!("{{{n}}}"), v);
        }
        s
    }
}

#[derive(Default, Debug)]
pub struct Report {
    pub lines: Vec<Line>,
    /// The review found something to change.
    pub pending: bool,
    /// Something was changed.
    pub changed: bool,
    /// Something went wrong.
    pub failed: bool,
}

impl Report {
    fn push(&mut self, k: Kind, key: &str, a: &[(&str, &str)]) {
        self.lines.push(Line {
            k,
            key: key.to_string(),
            a: a.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
        });
    }
    pub fn step(&mut self, key: &str, a: &[(&str, &str)]) {
        self.push(Kind::Step, key, a);
    }
    pub fn ok(&mut self, key: &str, a: &[(&str, &str)]) {
        self.push(Kind::Ok, key, a);
    }
    pub fn info(&mut self, key: &str, a: &[(&str, &str)]) {
        self.push(Kind::Info, key, a);
    }
    pub fn warn(&mut self, key: &str, a: &[(&str, &str)]) {
        self.push(Kind::Warn, key, a);
    }
    pub fn fail(&mut self, key: &str, a: &[(&str, &str)]) {
        self.failed = true;
        self.push(Kind::Fail, key, a);
    }
    pub fn would(&mut self, key: &str, a: &[(&str, &str)]) {
        self.pending = true;
        self.push(Kind::Would, key, a);
    }
    pub fn done(&mut self, key: &str, a: &[(&str, &str)]) {
        self.changed = true;
        self.push(Kind::Done, key, a);
    }
    /// Adds what comes from another pass.
    pub fn absorb(&mut self, other: Report) {
        self.lines.extend(other.lines);
        self.pending |= other.pending;
        self.changed |= other.changed;
        self.failed |= other.failed;
    }
    /// The keys of the lines of a type (for the tests).
    #[cfg(test)]
    pub fn keys(&self, k: Kind) -> Vec<&str> {
        self.lines.iter().filter(|l| l.k == k).map(|l| l.key.as_str()).collect()
    }
}
