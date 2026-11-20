//! Download orchestration.
//!
//! Every user action ("download this mirror", "grab this torrent")
//! becomes a [`DownloadJob`] managed by [`manager::DownloadManager`].
//! State transitions and progress are pushed to the frontend via the
//! Tauri event channel [`manager::EVENT_JOB_UPDATE`] so the UI is a
//! pure view over the backend truth.

pub mod manager;
pub mod torrent;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DownloadPhase {
    /// Waiting for its turn in the queue.
    Queued,
    /// Asking the mirror for a magnet / redirect target.
    Resolving,
    /// Bytes are flowing.
    Downloading,
    /// Paused by the user; can be resumed (torrents, SimFleet's direct
    /// downloads and the hoster window's browser download).
    Paused,
    /// Archive is being extracted + copied to Community.
    Installing,
    /// Install complete.
    Completed,
    /// User cancelled.
    Cancelled,
    /// Terminal error — see `error`.
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadJob {
    pub id: String,
    pub addon_id: String,
    pub addon_title: String,
    pub source: String,
    /// "torrent" | "mirror" | "direct"
    pub method_kind: String,
    pub method_name: String,
    pub url: String,
    pub phase: DownloadPhase,
    pub bytes_total: u64,
    pub bytes_done: u64,
    pub speed_bps: u64,
    pub eta_seconds: Option<u64>,
    /// Human-readable status line for the UI (overrides phase label when set).
    pub message: Option<String>,
    /// Terminal error message when `phase == Error`.
    pub error: Option<String>,
    /// Final install path when `phase == Completed` (torrent flow only).
    pub install_path: Option<String>,
    pub created_at: String,
    /// (25/10) Addon image in its catalog (row of the Downloads panel).
    #[serde(default)]
    pub image_url: Option<String>,
    /// (25/10) It can be paused right now: torrent or direct download
    /// in progress, or the hoster window's browser download.
    #[serde(default)]
    pub pausable: bool,
    /// (25/10) Continues from what was already downloaded, also after a restart or after a
    /// failure (torrents and SimFleet's direct downloads).
    #[serde(default)]
    pub resumable: bool,
    /// (25/10) How to resume a SimFleet direct download (JSON of
    /// `livery::ResumeSpec`). Backend only.
    #[serde(skip)]
    pub resume: Option<String>,
    /// (04/11) Community folder that this download replaces (Reinstall and
    /// Update). It stays there until the new one is installed.
    #[serde(default)]
    pub replaces: Option<String>,
}

impl DownloadJob {
    /// (25/10) Recalculates `resumable` and, for what is resumable, `pausable` (the
    /// browser downloads mark it separately while their operation lives).
    pub fn refresh_flags(&mut self) {
        self.resumable = self.method_kind == "torrent" || self.resume.is_some();
        if self.resumable {
            self.pausable = self.phase == DownloadPhase::Downloading;
        }
    }
}
