use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use sqlx::SqlitePool;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{RwLock, Semaphore};
use tokio_util::sync::CancellationToken;

use super::torrent::{resolve_magnet_from_url, TorrentEngine, TorrentProgress};
use super::{DownloadJob, DownloadPhase};
use crate::community;
use crate::db::repo;
use crate::install;
use crate::package_ops::{self, PackageOpError};
use crate::sources::{DownloadKind, DownloadMethod};

/// Minimum interval between DB writes for the same job when
/// the change is **progress only** (bytes/speed/eta). Phase
/// transitions are always persisted, with no throttle.
///
/// 3 seconds is a good balance: enough granularity for the
/// user to see "it was at 4.2 GB" after a crash, and cheap (~120
/// writes in a 6-minute download vs ~720 without throttle).
const PERSIST_PROGRESS_THROTTLE_SECS: u64 = 3;

/// (04/11) How removing what a download replaced ended: note for the job or
/// notice that both were left.
type ReplaceOutcome = Option<Result<String, String>>;

fn note_replaced(job: &mut DownloadJob, outcome: ReplaceOutcome) {
    match outcome {
        Some(Ok(note)) => {
            job.message = Some(match job.message.take() {
                Some(message) => format!("{message} · {note}"),
                None => note,
            });
        }
        Some(Err(failure)) => job.error = Some(failure),
        None => {}
    }
}

/// (25/10) Deletes what is in `dir` except the files in `keep` (and the
/// folders that contain them, of which only the rest is deleted).
fn purge_except(dir: &std::path::Path, keep: &[PathBuf]) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        if keep.iter().any(|k| k == &path) {
            continue;
        }
        if keep.iter().any(|k| k.starts_with(&path)) {
            purge_except(&path, keep);
            continue;
        }
        let _ = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
    }
}

/// (25/10) Days the download history is kept (finished,
/// cancelled or errored).
const HISTORY_DAYS: i64 = 7;

/// Tauri event name the manager emits on every job state change.
pub const EVENT_JOB_UPDATE: &str = "download://update";

/// (v8.3) State of a download from the hoster window for the Downloads
/// panel: the window is HIDDEN as soon as it starts downloading, so the
/// progress and the result are seen here.
pub enum HosterStatus {
    /// Waiting for the user's click in the window ("Part 2 of 2" if applicable).
    Waiting(Option<String>),
    /// Bytes downloading (`total` 0 if the server gives no size).
    Progress { done: u64, total: u64, bps: u64, part: Option<String> },
    /// Downloaded: the main window's installer processes it.
    Downloaded,
    Failed(String),
    Cancelled,
    /// (v8.3) The frontend counts this when processing what was downloaded: extracting…
    Processing,
    /// … ready, waiting for the user (install modal / choose folder) …
    Ready,
    /// … and the end: installed in Community or saved in a folder.
    Installed,
    Saved,
}

#[derive(Clone)]
pub struct DownloadManager {
    inner: Arc<Inner>,
}

struct Inner {
    jobs: RwLock<HashMap<String, DownloadJob>>,
    /// Per-job cancel tokens — dropped (and the job removed from the map)
    /// once the job reaches a terminal state so cancelling a completed
    /// job is a no-op rather than a confusing new event.
    cancels: RwLock<HashMap<String, CancellationToken>>,
    app: AppHandle,
    torrent_engine: Arc<TorrentEngine>,
    /// Shared pool to persist the install history.
    /// It is injected from `init_state` instead of looking it up via
    /// `app.state::<AppState>()` to avoid the cycle: the manager is
    /// built before `AppState` exists.
    db: SqlitePool,
    /// Semaphore that serializes the *real* torrent work (resolve →
    /// download → install). Concurrency 1: only one torrent can be
    /// working at a time. Queued tasks stay in
    /// `DownloadPhase::Queued` while they wait their turn and enter
    /// `Resolving` when the permit is released. Without this serialization
    /// bandwidth and disk got saturated with several concurrent downloads
    /// and the later installation tripped over itself.
    torrent_slot: Semaphore,
    /// Last time we persisted each job to the `download_jobs` table.
    /// Used by the throttle to avoid writing to the DB on every progress
    /// tick (without it, a 5min download makes ~600 inserts).
    /// Phase changes ignore this map and always persist.
    last_persisted: RwLock<HashMap<String, Instant>>,
    /// (v6 #1 fix) Simulator compatibility per job_id (e.g.
    /// "MSFS 2020/2024"). The job's `addon_title` is the CLEAN name
    /// (without the years), so it is no use for detecting dual compatibility; the
    /// frontend passes us the authoritative `simulator` field and we
    /// store it here for the cross-link offer after installing.
    sim_compat: RwLock<HashMap<String, String>>,
}

impl DownloadManager {
    pub fn new(app: AppHandle, torrent_data_dir: PathBuf, db: SqlitePool) -> Self {
        Self {
            inner: Arc::new(Inner {
                jobs: RwLock::default(),
                cancels: RwLock::default(),
                app,
                torrent_engine: Arc::new(TorrentEngine::new(torrent_data_dir)),
                db,
                torrent_slot: Semaphore::new(1),
                last_persisted: RwLock::default(),
                sim_compat: RwLock::default(),
            }),
        }
    }

    pub async fn list(&self) -> Vec<DownloadJob> {
        let map = self.inner.jobs.read().await;
        let mut v: Vec<_> = map.values().cloned().collect();
        // newest first — UI wants a stack-ordered list.
        v.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        v
    }

    pub async fn start(
        &self,
        addon_id: String,
        addon_title: String,
        source: String,
        method: DownloadMethod,
        addon_simulator: String,
        replaces: Option<String>,
    ) -> anyhow::Result<DownloadJob> {
        let id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Utc::now().to_rfc3339();

        // (v6 #1 fix) We remember the simulator compatibility for the post-install
        // cross-link offer (the addon_title comes without the years).
        if !addon_simulator.trim().is_empty() {
            self.inner
                .sim_compat
                .write()
                .await
                .insert(id.clone(), addon_simulator);
        }

        let kind_is_torrent = matches!(method.kind, DownloadKind::Torrent);
        let addon_id_img = addon_id.clone();
        let kind_str = match method.kind {
            DownloadKind::Torrent => "torrent",
            DownloadKind::Mirror => "mirror",
            DownloadKind::Direct => "direct",
        }
        .to_string();

        let job = DownloadJob {
            id: id.clone(),
            addon_id,
            addon_title,
            source,
            method_kind: kind_str,
            method_name: method.name.clone(),
            url: method.url.clone(),
            phase: DownloadPhase::Queued,
            bytes_total: 0,
            bytes_done: 0,
            speed_bps: 0,
            eta_seconds: None,
            message: None,
            error: None,
            install_path: None,
            created_at: now,
            image_url: repo::addon_image(&self.inner.db, &addon_id_img).await,
            pausable: false,
            resumable: kind_is_torrent,
            resume: None,
            replaces,
        };

        self.set_job(job.clone()).await;

        match method.kind {
            DownloadKind::Mirror | DownloadKind::Direct => {
                // (v7) Instead of opening the system browser and having the
                // user download + install by hand, we open an EMBEDDED
                // browser (with ad blocker + popup blocking) that captures the
                // download and auto-installs it in the right Community. If the method
                // carries `parts` (multi-part Skybound), it downloads all of them in
                // order and joins them before installing.
                self.run_embedded_download(&id, method.url, method.parts, method.password)
                    .await;
            }
            DownloadKind::Torrent => {
                // Asynchronous: the torrent flow runs in the background so
                // the UI can track multiple concurrent jobs. `start` returns
                // as soon as the job is registered and transitioned to
                // Resolving.
                let cancel = CancellationToken::new();
                self.inner
                    .cancels
                    .write()
                    .await
                    .insert(id.clone(), cancel.clone());

                let this = self.clone();
                let job_id = id.clone();
                // `method.url` may be either a direct `magnet:?` URI or an
                // HTTPS hoster URL that resolves to one — `run_torrent`
                // handles both cases.
                let torrent_url = method.url.clone();
                tauri::async_runtime::spawn(async move {
                    this.run_torrent(&job_id, torrent_url, cancel).await;
                    // Clean up the cancel token regardless of outcome.
                    this.inner.cancels.write().await.remove(&job_id);
                });
            }
        }

        // Return the post-dispatch snapshot so synchronous Mirror/Direct
        // callers see the terminal state; Torrent callers see `Resolving`
        // set by `run_torrent`'s first update.
        let map = self.inner.jobs.read().await;
        Ok(map.get(&id).cloned().unwrap_or(job))
    }

    pub async fn cancel(&self, id: &str) -> anyhow::Result<()> {
        // A paused torrent won't be sitting inside librqbit's download
        // loop, so the cancel token alone isn't enough to unstick it —
        // unpause first so the regular cancellation path can run.
        // Best-effort: ignore errors (e.g. already not paused).
        let _ = self.inner.torrent_engine.unpause(id).await;

        // Trigger any per-job cancel token first — the torrent flow
        // watches this and unwinds cleanly.
        if let Some(tok) = self.inner.cancels.read().await.get(id).cloned() {
            tok.cancel();
        }
        // Also flip the UI state immediately for synchronous flows
        // (Mirror/Direct) where there's no cancel token to honour.
        self.update(id, |j| {
            if !matches!(
                j.phase,
                DownloadPhase::Completed | DownloadPhase::Error | DownloadPhase::Cancelled
            ) {
                j.phase = DownloadPhase::Cancelled;
                j.message = Some(crate::tr!("manager.cancelledByUser"));
            }
        })
        .await;
        // (v8.3) Embedded browser download: closing its window (hidden
        // while downloading) cuts it, also the reqwest one, which watches the window.
        // AFTER marking "cancelled": the cut arrives as a failure and a
        // cancelled job no longer changes (no "download failed" shows up).
        let label = format!("hoster-dl-{id}");
        if let Some(w) = self.inner.app.get_webview_window(&label) {
            let _ = w.close();
            let _ = std::fs::remove_dir_all(crate::commands::livery::hoster_dl_dir(&label));
        }
        // (v8.3) Download from the flightsim.to site: its progress
        // handler cuts it as soon as it sees the request.
        crate::commands::livery::request_external_cancel(id);
        // (25/10) Direct download paused (no live task): out with what was downloaded.
        if let Some(spec) = self.inner.jobs.read().await.get(id).and_then(|j| j.resume.clone()) {
            crate::commands::livery::forget_direct(id, &spec);
        }
        Ok(())
    }

    /// Pause the active torrent for `id`. Only meaningful for torrent
    /// jobs that have reached the `Downloading` phase — for everything
    /// else this is a no-op that still returns Ok (the UI button is
    /// only shown in the downloading state, but racing a phase change
    /// shouldn't surface a scary error).
    pub async fn pause(&self, id: &str) -> anyhow::Result<()> {
        let Some(job) = self.inner.jobs.read().await.get(id).cloned() else { return Ok(()) };
        if job.phase != DownloadPhase::Downloading {
            return Ok(());
        }
        // (25/10) Torrent (librqbit), direct SimFleet download (cuts the
        // byte loop; what was downloaded stays) or the hoster
        // window's browser one (WebView2 truly pauses it).
        let paused = if job.method_kind == "torrent" {
            // Engine errors are informative but not fatal — log and keep
            // the UI state honest.
            match self.inner.torrent_engine.pause(id).await {
                Ok(()) => true,
                Err(e) => {
                    tracing::warn!("pause({id}) failed: {e:#}");
                    false
                }
            }
        } else if job.resume.is_some() {
            crate::commands::livery::pause_direct(id);
            true
        } else {
            crate::commands::livery::set_webview_download_paused(&self.inner.app, id, true).await
        };
        if paused {
            self.update(id, |j| {
                if j.phase == DownloadPhase::Downloading {
                    j.phase = DownloadPhase::Paused;
                    j.speed_bps = 0;
                    j.eta_seconds = None;
                    j.message = Some(crate::tr!("manager.paused"));
                }
            })
            .await;
        }
        Ok(())
    }

    /// Resume a paused download. (25/10) Also retries a direct download that
    /// failed, from what was already downloaded.
    pub async fn resume(&self, id: &str) -> anyhow::Result<()> {
        let Some(job) = self.inner.jobs.read().await.get(id).cloned() else { return Ok(()) };
        let resumed = if job.method_kind == "torrent" {
            if job.phase != DownloadPhase::Paused {
                return Ok(());
            }
            if let Err(e) = self.inner.torrent_engine.unpause(id).await {
                // No live torrent (paused before restarting SimFleet): it is
                // relaunched; librqbit continues from the partial files.
                tracing::info!("resume({id}): sin torrent vivo ({e:#}) → lo relanzo");
                self.spawn_torrent(&job);
            }
            true
        } else if let Some(spec) = job.resume.clone() {
            if !matches!(job.phase, DownloadPhase::Paused | DownloadPhase::Error) {
                return Ok(());
            }
            crate::commands::livery::resume_direct(&self.inner.app, id, &spec)
        } else {
            job.phase == DownloadPhase::Paused
                && crate::commands::livery::set_webview_download_paused(&self.inner.app, id, false).await
        };
        if resumed {
            self.update(id, |j| {
                j.phase = DownloadPhase::Downloading;
                j.message = None;
                j.error = None;
            })
            .await;
        }
        Ok(())
    }

    /// (25/10) Startup purge of the downloads' temporary folders
    /// (`simfleet-mirror-dl`, `simfleet-livery-dl`) without touching the partial
    /// files of those still pending.
    pub async fn purge_temp(&self, temp_dir: &std::path::Path) {
        let keep: Vec<PathBuf> = self
            .inner
            .jobs
            .read()
            .await
            .values()
            .filter(|j| !matches!(j.phase, DownloadPhase::Completed | DownloadPhase::Cancelled | DownloadPhase::Error)
                || j.resume.is_some() && j.phase == DownloadPhase::Error)
            .filter_map(|j| j.resume.as_deref().and_then(crate::commands::livery::resume_target))
            .collect();
        for dir in ["simfleet-mirror-dl", "simfleet-livery-dl"] {
            purge_except(&temp_dir.join(dir), &keep);
        }
    }

    /// (25/10) Saves how to resume direct download `id` (JSON of
    /// `livery::ResumeSpec`): pausable, resumable and it continues after a restart.
    pub async fn set_resume(&self, id: &str, spec: Option<String>) {
        self.update_with(id, true, |j| j.resume = spec).await;
    }

    /// (25/10) The browser download of `id` can (or can no longer) be paused.
    pub async fn set_pausable(&self, id: &str, pausable: bool) {
        self.update(id, |j| j.pausable = pausable).await;
    }

    fn spawn_torrent(&self, job: &DownloadJob) {
        let this = self.clone();
        let job_id = job.id.clone();
        let torrent_url = job.url.clone();
        tauri::async_runtime::spawn(async move {
            let cancel = CancellationToken::new();
            this.inner.cancels.write().await.insert(job_id.clone(), cancel.clone());
            this.run_torrent(&job_id, torrent_url, cancel).await;
            this.inner.cancels.write().await.remove(&job_id);
        });
    }

    pub async fn clear(&self, id: &str) {
        let removed = {
            let mut map = self.inner.jobs.write().await;
            map.remove(id)
        };
        if let Some(mut job) = removed {
            // (25/10) A direct download that did not finish: out with what was downloaded.
            if let Some(spec) = job.resume.as_deref().filter(|_| job.phase != DownloadPhase::Completed) {
                crate::commands::livery::forget_direct(id, spec);
            }
            // Emit one last update with a synthetic "removed" marker so
            // the UI reconciliation logic can drop the row.
            job.phase = DownloadPhase::Cancelled;
            job.message = Some("__removed__".into());
            let _ = self.inner.app.emit(EVENT_JOB_UPDATE, &job);
        }
        // Also drop any lingering cancel token (defensive).
        self.inner.cancels.write().await.remove(id);
        // Best-effort: deletes the persisted row. If it fails, we only log;
        // the user will see the row reappear on the next restart, which is
        // better than crashing the clear.
        if let Err(e) = repo::delete_download_job(&self.inner.db, id).await {
            tracing::warn!("clear: no se pudo borrar download_job {id} de DB: {e:#}");
        }
        self.inner.last_persisted.write().await.remove(id);
    }

    /// Restores the persisted jobs when the app starts: it loads them
    /// into memory, emits the update event so the UI
    /// draws them and re-launches `run_torrent` for those that were active.
    ///
    /// Called ONCE from `init_state` after building the
    /// manager. Idempotent only in the sense that running it twice
    /// persists each job twice; it does not spawn duplicate downloads
    /// because the second call would see the jobs already in the
    /// HashMap, but the re-spawn logic does not check that. That is why
    /// calling it twice is a bug, not idempotent. **Don't call it
    /// twice.**
    ///
    /// Restoration policy by phase:
    /// - `Queued | Resolving | Downloading | Paused | Installing`:
    ///   torrent → re-spawn `run_torrent`. librqbit detects the
    ///   partial files in `job-{id}/` and resumes (thanks to
    ///   `overwrite: true`).
    /// - Non-terminal Mirror/Direct: they went through `run_open_url`, which
    ///   completes instantly. If we see them non-terminal it is because
    ///   the app crashed *during* the opener; we mark them as
    ///   `Error` with an explanatory message and let the user
    ///   click again if they want.
    /// - Terminal (`Completed | Cancelled | Error`): they stay in
    ///   memory as visible history; nothing is acted on.
    pub async fn restore_persisted(&self) -> anyhow::Result<usize> {
        let jobs = repo::list_download_jobs(&self.inner.db).await?;
        // (25/10) The history (finished, cancelled, errored) is kept for one
        // week; the oldest is deleted.
        let cutoff = chrono::Utc::now() - chrono::Duration::days(HISTORY_DAYS);
        let (jobs, old): (Vec<_>, Vec<_>) = jobs.into_iter().partition(|j| {
            let terminal = matches!(
                j.phase,
                DownloadPhase::Completed | DownloadPhase::Cancelled | DownloadPhase::Error
            );
            let at = chrono::DateTime::parse_from_rfc3339(&j.created_at).map(|d| d.with_timezone(&chrono::Utc));
            !terminal || at.map_or(true, |d| d >= cutoff)
        });
        for j in &old {
            let _ = repo::delete_download_job(&self.inner.db, &j.id).await;
        }
        let count = jobs.len();
        tracing::info!(
            "downloads: restaurando {} job(s) persistido(s) ({} del historial de más de {HISTORY_DAYS} días borrado(s))",
            count,
            old.len()
        );

        for mut job in jobs {
            // (25/10) Jobs from before the image was saved: the catalog's.
            if job.image_url.is_none() && !job.addon_id.is_empty() {
                job.image_url = repo::addon_image(&self.inner.db, &job.addon_id).await;
            }
            // Load into memory + emit so the frontend
            // shows the entry immediately when the panel opens.
            {
                let mut map = self.inner.jobs.write().await;
                map.insert(job.id.clone(), job.clone());
            }
            let _ = self.inner.app.emit(EVENT_JOB_UPDATE, &job);

            let is_terminal = matches!(
                job.phase,
                DownloadPhase::Completed | DownloadPhase::Cancelled | DownloadPhase::Error
            );
            if is_terminal {
                continue;
            }

            // (25/10) Paused before closing: it stays paused (Resume relaunches it).
            if job.phase == DownloadPhase::Paused && job.resumable {
                tracing::info!("downloads: {} sigue en pausa ({})", job.id, job.method_kind);
                continue;
            }
            // (25/10) Direct SimFleet download: continues from what was already downloaded.
            if let Some(spec) = job.resume.clone() {
                tracing::info!("downloads: reanudo la descarga directa {} (bytes_done={})", job.id, job.bytes_done);
                self.update(&job.id, |j| {
                    j.phase = DownloadPhase::Downloading;
                    j.message = None;
                })
                .await;
                if !crate::commands::livery::resume_direct(&self.inner.app, &job.id, &spec) {
                    self.update(&job.id, |j| {
                        j.phase = DownloadPhase::Error;
                        j.error = Some(crate::tr!("manager.interruptedRestart"));
                    })
                    .await;
                }
                continue;
            }

            match job.method_kind.as_str() {
                "torrent" => {
                    tracing::info!(
                        "downloads: resume torrent {} (phase={:?}, bytes_done={})",
                        job.id, job.phase, job.bytes_done
                    );
                    let cancel = CancellationToken::new();
                    self.inner
                        .cancels
                        .write()
                        .await
                        .insert(job.id.clone(), cancel.clone());

                    let this = self.clone();
                    let job_id = job.id.clone();
                    let torrent_url = job.url.clone();
                    tauri::async_runtime::spawn(async move {
                        this.run_torrent(&job_id, torrent_url, cancel).await;
                        this.inner.cancels.write().await.remove(&job_id);
                    });
                }
                _ => {
                    // Mirror/Direct: there is nothing to resume, an
                    // open_url has no intermediate state. We mark it
                    // as Error so as not to leave the user staring at an
                    // eternal spinner.
                    tracing::warn!(
                        "downloads: job {} ({}) estaba en phase={:?} pero no es resumible — marcado Error",
                        job.id, job.method_kind, job.phase
                    );
                    // (25/10) The hoster window's browser one cannot be continued
                    // (its link was single-use): "Retry".
                    self.update(&job.id, |j| {
                        j.phase = DownloadPhase::Error;
                        j.error = Some(crate::tr!("manager.interruptedRestart"));
                    })
                    .await;
                }
            }
        }
        Ok(count)
    }

    // ───────────────── internals ─────────────────

    async fn set_job(&self, job: DownloadJob) {
        {
            let mut map = self.inner.jobs.write().await;
            map.insert(job.id.clone(), job.clone());
        }
        // Always persist on creation: the throttle does not apply
        // because it is the first time we see the job.
        self.persist(&job, true).await;
        let _ = self.inner.app.emit(EVENT_JOB_UPDATE, &job);
    }

    /// (v8.3) Reflects in the job the state of its hoster window (see
    /// `HosterStatus`). A cancelled job no longer changes.
    pub async fn hoster_status(&self, id: &str, status: HosterStatus) {
        self.update(id, |j| {
            if j.phase == DownloadPhase::Cancelled {
                return;
            }
            match status {
                HosterStatus::Waiting(part) => {
                    j.phase = DownloadPhase::Resolving;
                    j.bytes_done = 0;
                    j.bytes_total = 0;
                    j.speed_bps = 0;
                    j.eta_seconds = None;
                    j.error = None;
                    j.message = Some(match part {
                        Some(p) => crate::tr!("manager.partWaiting", part = p),
                        None => crate::tr!("manager.waitingInWindow"),
                    });
                }
                // (25/10) A bytes notice that arrives right after pausing does not
                // unpause it.
                HosterStatus::Progress { done, total, .. } if j.phase == DownloadPhase::Paused => {
                    j.bytes_done = done;
                    j.bytes_total = total;
                }
                HosterStatus::Progress { done, total, bps, part } => {
                    j.phase = DownloadPhase::Downloading;
                    j.bytes_done = done;
                    j.bytes_total = total;
                    j.speed_bps = bps;
                    j.eta_seconds = (total > done && bps > 0).then(|| (total - done) / bps);
                    j.message = part;
                }
                HosterStatus::Downloaded => {
                    j.phase = DownloadPhase::Completed;
                    if j.bytes_total > 0 {
                        j.bytes_done = j.bytes_total;
                    }
                    j.speed_bps = 0;
                    j.eta_seconds = None;
                    j.message = Some(crate::tr!("manager.downloadedProcessing"));
                }
                HosterStatus::Failed(msg) => {
                    j.phase = DownloadPhase::Error;
                    j.error = Some(msg);
                    j.message = None;
                }
                HosterStatus::Cancelled => {
                    j.phase = DownloadPhase::Cancelled;
                    j.error = None;
                    j.message = Some(crate::tr!("manager.cancelledByUser"));
                }
                HosterStatus::Processing => {
                    j.phase = DownloadPhase::Installing;
                    j.speed_bps = 0;
                    j.eta_seconds = None;
                    j.message = Some(crate::tr!("manager.processing"));
                }
                HosterStatus::Ready => {
                    j.phase = DownloadPhase::Installing;
                    j.message = Some(crate::tr!("manager.readyForYou"));
                }
                HosterStatus::Installed => {
                    j.phase = DownloadPhase::Completed;
                    j.message = Some(crate::tr!("manager.installedDone"));
                }
                HosterStatus::Saved => {
                    j.phase = DownloadPhase::Completed;
                    j.message = Some(crate::tr!("manager.savedDone"));
                }
            }
        })
        .await;
    }

    /// (04/11) The new thing is already installed in `installed`: removes what this
    /// download replaced. Before notifying the frontend, which rereads Community.
    async fn remove_replaced(&self, id: &str, installed: &[String]) -> ReplaceOutcome {
        let job = self.snapshot(id).await?;
        let old = package_ops::folder_to_remove(job.replaces.as_deref(), installed)?;
        let failed = |reason: String| {
            tracing::warn!(target: "install", "sustituir '{old}': {reason}");
            Err(crate::tr!("manager.replaceFailed", folder = old, reason = reason))
        };
        // What was replaced goes away entirely: if it was a link, its real folder too.
        Some(match package_ops::uninstall_by_folder(&self.inner.db, old, true).await {
            Ok(report) if report.failed_paths.is_empty() => {
                tracing::info!(target: "install", "'{old}' sustituido por {installed:?}");
                Ok(crate::tr!("manager.replaced", folder = old))
            }
            Ok(report) => {
                let reasons: Vec<String> = report.failed_paths.into_iter().map(|f| f.error).collect();
                failed(reasons.join(" · "))
            }
            Err(PackageOpError::NothingToRemove(_)) => return None,
            Err(e) => failed(e.localized()),
        })
    }

    /// (04/11) The same for the downloads the main window installs.
    /// `install_error`: something could not be installed; it could be exactly what
    /// is being replaced, so it stays where it is.
    pub async fn finish_replace(&self, id: &str, installed: &[String], install_error: Option<String>) {
        let outcome = match install_error {
            Some(failure) => Some(Err(failure)),
            None => self.remove_replaced(id, installed).await,
        };
        if outcome.is_some() {
            self.update_with(id, true, |j| note_replaced(j, outcome)).await;
        }
    }

    /// (v8.3) Job for a download that this manager did NOT start (the embedded
    /// flightsim.to site / the liveries window): this way it also shows in
    /// the Downloads panel, with its progress, and can be cancelled.
    pub async fn register_external(
        &self,
        id: String,
        title: String,
        source: String,
        method_name: String,
        url: String,
    ) {
        let job = DownloadJob {
            id,
            addon_id: String::new(),
            addon_title: title,
            source,
            method_kind: "direct".to_string(),
            method_name,
            url,
            phase: DownloadPhase::Downloading,
            bytes_total: 0,
            bytes_done: 0,
            speed_bps: 0,
            eta_seconds: None,
            message: None,
            error: None,
            install_path: None,
            created_at: chrono::Utc::now().to_rfc3339(),
            image_url: None,
            pausable: false,
            resumable: false,
            resume: None,
            replaces: None,
        };
        self.set_job(job).await;
    }

    async fn update<F>(&self, id: &str, mutate: F)
    where
        F: FnOnce(&mut DownloadJob),
    {
        self.update_with(id, false, mutate).await;
    }

    /// `update` that also persists without throttle if `force`.
    async fn update_with<F>(&self, id: &str, force: bool, mutate: F)
    where
        F: FnOnce(&mut DownloadJob),
    {
        // We capture the previous phase to decide whether persisting
        // to the DB is a "phase change" (always) or "progress only"
        // (throttled).
        let (snapshot, phase_changed) = {
            let mut map = self.inner.jobs.write().await;
            match map.get_mut(id) {
                Some(j) => {
                    let prev = j.phase;
                    mutate(j);
                    j.refresh_flags();
                    let changed = j.phase != prev;
                    (Some(j.clone()), changed)
                }
                None => (None, false),
            }
        };
        if let Some(job) = snapshot {
            self.persist(&job, phase_changed || force).await;
            let _ = self.inner.app.emit(EVENT_JOB_UPDATE, &job);
        }
    }

    /// Persists the job to the DB respecting the progress throttle.
    /// `force=true` skips the throttle, used on phase
    /// transitions (Queued→Resolving→Downloading→Completed/Error/etc.).
    async fn persist(&self, job: &DownloadJob, force: bool) {
        if !force {
            let mut map = self.inner.last_persisted.write().await;
            let now = Instant::now();
            if let Some(prev) = map.get(&job.id) {
                if now.duration_since(*prev).as_secs() < PERSIST_PROGRESS_THROTTLE_SECS {
                    return;
                }
            }
            map.insert(job.id.clone(), now);
        } else {
            self.inner
                .last_persisted
                .write()
                .await
                .insert(job.id.clone(), Instant::now());
        }
        if let Err(e) = repo::upsert_download_job(&self.inner.db, job).await {
            tracing::warn!("persist: upsert download_job {} falló: {e:#}", job.id);
        }
    }

    /// (v7) Mirror & Direct handler: opens the download in an EMBEDDED
    /// SimFleet browser (not the system one). That browser has an ad
    /// blocker + popup blocking, captures the download and emits
    /// `embedded-download://finished` → the drop installer installs it on its own
    /// in the right Community and deletes the temp file.
    ///
    /// The `DownloadJob` only reflects "opened": we cannot follow the progress
    /// inside the WebView (WebView2 does not expose bytes), and the installation is
    /// reported by the drop installer itself in the main window. That is why
    /// we mark `Completed` with a clear message as soon as the window opens,
    /// just like the old flow, but now everything happens inside the app.
    async fn run_embedded_download(
        &self,
        id: &str,
        url: String,
        parts: Vec<String>,
        password: Option<String>,
    ) {
        self.update(id, |j| {
            j.phase = DownloadPhase::Downloading;
            j.message = Some(if parts.is_empty() {
                crate::tr!("manager.openingDownload")
            } else {
                crate::tr!("manager.openingDownloadParts", n = parts.len() + 1)
            });
        })
        .await;

        let win_label = format!("hoster-dl-{id}");
        let title = crate::tr!("manager.hosterWindowTitle");
        // App language for the overlay texts.
        let lang: String = sqlx::query_as::<_, (String,)>(
            "SELECT value FROM settings WHERE key='pref_language'",
        )
        .fetch_optional(&self.inner.db)
        .await
        .ok()
        .flatten()
        .map(|r| r.0)
        .unwrap_or_default();
        let result = crate::commands::livery::open_hoster_download(
            &self.inner.app,
            win_label,
            url,
            title,
            &lang,
            parts,
            password,
        );

        match result {
            // (v8.3) The window is open waiting for the user; the progress
            // and the end are reported by the window (`hoster_status`).
            Ok(()) => self.hoster_status(id, HosterStatus::Waiting(None)).await,
            Err(e) => {
                self.update(id, |j| {
                    j.phase = DownloadPhase::Error;
                    j.error = Some(crate::tr!("manager.openDownloadFailed", e = e));
                })
                .await;
            }
        }
    }

    /// Torrent + auto-install pipeline:
    /// 1. Hand the magnet to `TorrentEngine` and stream progress into
    ///    the job state (UI re-renders reactively via emitted events).
    /// 2. On completion, look for the primary archive in the output
    ///    folder and run the installer in a blocking task (it does zip
    ///    extraction + file copy, both CPU/IO-bound).
    /// 3. Always wipe the torrent output folder so the user's AppData
    ///    doesn't grow forever — fixes the legacy "dangling %TEMP%" bug
    ///    for this code path too.
    async fn run_torrent(&self, id: &str, url: String, cancel: CancellationToken) {
        // Waits for the global torrent slot: concurrency 1.
        // While we wait, we show the user that the job is
        // queued with an explicit message. If the job is cancelled
        // while waiting for the permit, we exit without touching anything.
        self.update(id, |j| {
            j.phase = DownloadPhase::Queued;
            j.message = Some(crate::tr!("manager.queuedWaiting"));
        })
        .await;

        let permit = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                self.update(id, |j| {
                    j.phase = DownloadPhase::Cancelled;
                    j.message = Some(crate::tr!("manager.cancelledBeforeStart"));
                })
                .await;
                return;
            }
            permit = self.inner.torrent_slot.acquire() => permit,
        };
        // The permit is kept alive while `_permit` is in
        // scope. On leaving the function (return or panic) it is released and
        // the next queued job starts automatically.
        let _permit = match permit {
            Ok(p) => p,
            Err(e) => {
                tracing::error!("torrent_slot cerrado: {e}");
                self.update(id, |j| {
                    j.phase = DownloadPhase::Error;
                    j.error = Some(crate::tr!("manager.mgrUnavailable"));
                })
                .await;
                return;
            }
        };

        self.update(id, |j| {
            j.phase = DownloadPhase::Resolving;
            // SceneryAddons gates this behind a ~10 s "Read First"
            // countdown — set the message up-front so the UI doesn't
            // look like it's stuck for those 10 seconds.
            j.message = Some(crate::tr!("manager.resolvingMagnet"));
        })
        .await;

        // Both SceneryAddons and Simplaza hand us an HTTPS redirector URL
        // (`.../get.php?hoster=torrent&…`) that renders an HTML page with
        // the real magnet inside it. Only actual `magnet:?` URIs can be
        // passed straight to librqbit; anything else needs scraping first.
        let magnet = if url.starts_with("magnet:") {
            url
        } else {
            match resolve_magnet_from_url(&url, cancel.clone()).await {
                Ok(m) => m,
                Err(e) => {
                    let cancelled = cancel.is_cancelled();
                    self.update(id, |j| {
                        if cancelled {
                            j.phase = DownloadPhase::Cancelled;
                            j.message = Some(crate::tr!("manager.cancelledByUser"));
                        } else {
                            j.phase = DownloadPhase::Error;
                            j.error =
                                Some(crate::tr!("manager.magnetResolveFailed", e = format!("{e:#}")));
                        }
                    })
                    .await;
                    return;
                }
            }
        };

        // Resolution succeeded — reflect the next stage in the UI.
        self.update(id, |j| {
            j.message = Some(crate::tr!("manager.connectingPeers"));
        })
        .await;

        let subfolder = format!("job-{id}");
        let engine = self.inner.torrent_engine.clone();

        // Download phase. The engine pushes progress snapshots on each
        // poll; we translate them into job-state updates inline so the
        // UI sees live bytes/speed.
        let download_result = {
            let this = self.clone();
            let id_for_progress = id.to_string();
            let first_byte_seen = std::sync::atomic::AtomicBool::new(false);
            engine
                .download_magnet(
                    id,
                    &magnet,
                    &subfolder,
                    cancel.clone(),
                    move |p: TorrentProgress| {
                        let id = id_for_progress.clone();
                        let this = this.clone();
                        // Promote to `Downloading` on the first progress tick
                        // with real bytes — keeps "Resolving…" visible until
                        // metadata + first peer are actually live.
                        let promote = p.bytes_done > 0
                            && !first_byte_seen.swap(true, std::sync::atomic::Ordering::Relaxed);
                        // The closure is sync, but `update` is async — spawn
                        // to avoid blocking the poll loop on state locks.
                        tauri::async_runtime::spawn(async move {
                            this.update(&id, |j| {
                                if promote || j.phase == DownloadPhase::Resolving {
                                    j.phase = DownloadPhase::Downloading;
                                    j.message = None;
                                }
                                // Don't stomp a user-initiated pause with
                                // a stale progress tick — librqbit keeps
                                // polling stats while paused. Byte counts
                                // still update so the UI shows how far we
                                // got before the pause.
                                if j.phase != DownloadPhase::Paused {
                                    j.bytes_done = p.bytes_done;
                                    j.bytes_total = p.bytes_total;
                                    j.speed_bps = p.speed_bps;
                                    j.eta_seconds = p.eta_seconds;
                                } else {
                                    // While paused, only update totals
                                    // (if they just became known) and
                                    // zero speed/eta to match reality.
                                    if j.bytes_total == 0 {
                                        j.bytes_total = p.bytes_total;
                                    }
                                    j.speed_bps = 0;
                                    j.eta_seconds = None;
                                }
                            })
                            .await;
                        });
                    },
                )
                .await
        };

        // Check cancellation explicitly: the engine also returns
        // "Cancelled by user" via Err, but keeping the phase correct
        // here means we don't briefly flash "Error" before reconciling.
        let cancelled = cancel.is_cancelled();

        let torrent_result = match download_result {
            Ok(res) => res,
            Err(e) => {
                engine.cleanup_job_folder(&subfolder);
                self.update(id, |j| {
                    if cancelled {
                        j.phase = DownloadPhase::Cancelled;
                        j.message = Some(crate::tr!("manager.cancelledByUser"));
                    } else {
                        j.phase = DownloadPhase::Error;
                        j.error = Some(format!("{e:#}"));
                    }
                })
                .await;
                return;
            }
        };

        // Install phase.
        self.update(id, |j| {
            j.phase = DownloadPhase::Installing;
            j.message = Some(crate::tr!("manager.extracting"));
        })
        .await;

        let Some(archive) = torrent_result.primary_archive.clone() else {
            engine.cleanup_job_folder(&subfolder);
            self.update(id, |j| {
                j.phase = DownloadPhase::Error;
                j.error = Some(crate::tr!("manager.noArchiveInTorrent"));
            })
            .await;
            return;
        };

        // Community folder is required for install. Surface a clear
        // error (not a panic) if detection fails.
        let community_path = match community::detect_community_folder() {
            Ok(Some(info)) => {
                if !info.exists {
                    // Best-effort create so a freshly installed sim
                    // without addons still works.
                    let _ = std::fs::create_dir_all(&info.path);
                }
                std::path::PathBuf::from(&info.path)
            }
            _ => {
                engine.cleanup_job_folder(&subfolder);
                self.update(id, |j| {
                    j.phase = DownloadPhase::Error;
                    j.error = Some(crate::tr!("manager.communityNotDetected"));
                })
                .await;
                return;
            }
        };

        // `install_archive` is synchronous (fs IO + zip extraction).
        // `spawn_blocking` keeps it off the async reactor.
        let archive_for_task = archive.clone();
        let community_for_task = community_path.clone();
        let install_outcome = tokio::task::spawn_blocking(move || {
            install::install_archive(&archive_for_task, &community_for_task)
        })
        .await;

        // Clean up the torrent output folder regardless of install
        // outcome — the archive is either already copied into Community
        // or irrelevant on failure.
        engine.cleanup_job_folder(&subfolder);

        match install_outcome {
            Ok(Ok(res)) => {
                let primary = res.packages.first().cloned();

                // **Persist BEFORE emitting `Completed`**.
                //
                // The frontend listens to the `download://update` event. When it sees
                // phase=Completed, it refreshes `installed_addons` and `community_packages`
                // to show the new package immediately. If we emitted the
                // event before the INSERT, the frontend's refresh would read the table
                // before the row exists, and the user would have to press F5
                // to see it. Persisting first guarantees that the frontend's
                // query finds what it is looking for.
                if let Some(snapshot) = self.snapshot(id).await {
                    for pkg in &res.packages {
                        let rec = repo::InstallRecord {
                            id: uuid::Uuid::new_v4().to_string(),
                            addon_id: Some(snapshot.addon_id.clone()),
                            source: Some(snapshot.source.clone()),
                            title: snapshot.addon_title.clone(),
                            // Fine fields: in the torrent flow we
                            // do not have developer/version here; the `addons`
                            // row with that `addon_id` has them
                            // and can be joined if needed. We do
                            // know `name`: it is the package's directory
                            // inside Community.
                            name: Some(pkg.name.clone()),
                            developer: None,
                            version: None,
                            install_path: pkg.install_path.clone(),
                            size_bytes: Some(pkg.size_bytes as i64),
                        };
                        if let Err(e) = repo::record_install(&self.inner.db, &rec).await {
                            tracing::warn!(
                                "no se pudo registrar instalación en DB ({}): {e:#}",
                                pkg.name
                            );
                        }
                    }
                    // (02/11) Which catalog version ended up in each folder.
                    let paths: Vec<String> = res.packages.iter().map(|p| p.install_path.clone()).collect();
                    crate::updates::record_installed_packages(
                        &self.inner.db,
                        &snapshot.addon_id,
                        Some(&snapshot.source),
                        &paths,
                    )
                    .await;
                }

                // (04/11) What was replaced goes away now that the new one is in place.
                let folders: Vec<String> = res.packages.iter().map(|p| p.name.clone()).collect();
                let replaced = self.remove_replaced(id, &folders).await;

                // Now we emit the Completed event with the row already
                // visible in the DB.
                self.update(id, |j| {
                    j.phase = DownloadPhase::Completed;
                    if res.packages.is_empty() && res.installer_payload.is_some() {
                        // (fix) The torrent brought an INSTALLER (.exe/.msi), not a
                        // self-installable package. Before it reported "0 packages
                        // were installed" (it looked like success) and the installer was deleted
                        // by the cleanup. Now it is clearly reported and redirected to the
                        // Mirror/Direct method, which DOES handle installers (it
                        // opens them in SimFleet and lets you save/run them).
                        j.message = Some(crate::tr!("manager.torrentIsInstaller"));
                    } else {
                        j.message = Some(crate::tr!(
                            "manager.installedPackages",
                            n = res.packages.len(),
                            mb = format!("{:.1}", (res.total_bytes as f64) / (1024.0 * 1024.0)),
                        ));
                    }
                    j.install_path = primary.map(|p| p.install_path);
                    note_replaced(j, replaced);
                })
                .await;

                // (v6 #1) 2020/2024 cross-link: if the addon is dual-compat
                // ("MSFS 2020/2024") and the user has BOTH versions, it emits
                // an offer to link the package to the other Community via
                // NTFS junction. The frontend shows a post-install modal.
                if let Some(snapshot) = self.snapshot(id).await {
                    // The authoritative compatibility label is the `simulator`
                    // field ("MSFS 2020/2024"); the addon_title is the clean
                    // name. We fall back to the title only if it was not saved.
                    let compat = self
                        .inner
                        .sim_compat
                        .read()
                        .await
                        .get(id)
                        .cloned()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| snapshot.addon_title.clone());
                    if let Some(offer) = crate::cross_link::build_offer(&compat, &res.packages) {
                        let _ = self.inner.app.emit("cross-link://offer", &offer);
                    }
                }
                // We release this job's compat record (already consumed).
                self.inner.sim_compat.write().await.remove(id);

                // (v5.0.0) Performance engine: when DOWNLOADING an airport
                // we fetch the "Optional Configuration" note from its SceneryAddons
                // page and write `config/simfleet_perf.json`
                // (only if the note exists). It NEVER renames files: the
                // addon stays in its creator's default state. Invisible flow;
                // it ALWAYS logs the result.
                if let Some(snapshot) = self.snapshot(id).await {
                    let db = self.inner.db.clone();
                    let addon_id = snapshot.addon_id.clone();
                    let packages: Vec<(String, String)> = res
                        .packages
                        .iter()
                        .map(|p| (p.install_path.clone(), p.name.clone()))
                        .collect();
                    tokio::task::spawn(async move {
                        // Resolve the catalog addon's page + ICAO.
                        let page = repo::get_addon_page(&db, &addon_id)
                            .await
                            .ok()
                            .flatten();
                        let Some((page_url, icao)) = page else {
                            for (_, folder) in &packages {
                                tracing::info!(
                                    "perf: {folder} descargado sin página de catálogo — sin nota"
                                );
                            }
                            return;
                        };
                        // Download the page's HTML (best-effort).
                        let http = reqwest::Client::builder()
                            .user_agent("SimFleet")
                            .build()
                            .unwrap_or_default();
                        let html = match http.get(&page_url).send().await {
                            Ok(r) => r.text().await.unwrap_or_default(),
                            Err(e) => {
                                tracing::warn!("perf: no se pudo bajar {page_url}: {e}");
                                String::new()
                            }
                        };
                        for (install_path, folder) in packages {
                            let dir = std::path::PathBuf::from(&install_path);
                            let icao2 = icao.clone();
                            let html2 = html.clone();
                            let folder2 = folder.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                if html2.is_empty() {
                                    crate::perf_config::generate_on_install(
                                        &dir, &folder2, icao2, None,
                                    );
                                } else {
                                    match crate::perf_config::enrich_page_note_only(
                                        &dir, &folder2, icao2, &html2,
                                    ) {
                                        Some(cfg) => tracing::info!(
                                            "perf: nota OK al descargar {folder2} → {} opción(es)",
                                            cfg.options.len()
                                        ),
                                        None => tracing::info!(
                                            "perf: {folder2} sin 'Optional Configuration' en su página"
                                        ),
                                    }
                                }
                            })
                            .await;
                        }
                    });
                }
            }
            Ok(Err(e)) => {
                self.update(id, |j| {
                    j.phase = DownloadPhase::Error;
                    j.error = Some(crate::tr!("manager.installFailed", e = format!("{e:#}")));
                })
                .await;
            }
            Err(join_err) => {
                self.update(id, |j| {
                    j.phase = DownloadPhase::Error;
                    j.error = Some(crate::tr!("manager.installTaskFailed", err = join_err));
                })
                .await;
            }
        }
    }

    /// Returns a copy of the current job without borrowing the
    /// structure; useful when we need to read several fields to
    /// build a DB record.
    async fn snapshot(&self, id: &str) -> Option<DownloadJob> {
        let map = self.inner.jobs.read().await;
        map.get(id).cloned()
    }

    /// (02/11) A job by its id (which catalog entry it installed).
    pub async fn job(&self, id: &str) -> Option<DownloadJob> {
        self.snapshot(id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(replaces: Option<&str>) -> DownloadJob {
        DownloadJob {
            id: "job-1".into(),
            addon_id: "sceneryaddons-1".into(),
            addon_title: "CYOW Ottawa".into(),
            source: "sceneryaddons".into(),
            method_kind: "torrent".into(),
            method_name: "Torrent".into(),
            url: "magnet:?x".into(),
            phase: DownloadPhase::Downloading,
            bytes_total: 0,
            bytes_done: 0,
            speed_bps: 0,
            eta_seconds: None,
            message: None,
            error: None,
            install_path: None,
            created_at: "2026-11-04T00:00:00Z".into(),
            image_url: None,
            pausable: false,
            resumable: true,
            resume: None,
            replaces: replaces.map(str::to_string),
        }
    }

    /// (04/11) A download resumed after closing SimFleet still knows what
    /// it replaces: otherwise both addons would stay installed.
    #[tokio::test]
    async fn a_resumed_download_remembers_what_it_replaces() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();

        repo::upsert_download_job(&pool, &job(Some("simaddons-airport-cyow-ottawa"))).await.unwrap();

        let saved = repo::list_download_jobs(&pool).await.unwrap();
        assert_eq!(saved[0].replaces.as_deref(), Some("simaddons-airport-cyow-ottawa"));
    }

    #[test]
    fn the_job_tells_how_the_replacement_went() {
        let mut done = job(Some("vieja"));
        done.message = Some("Instalado".into());
        note_replaced(&mut done, Some(Ok("Sustituyó a vieja".into())));
        assert_eq!(done.message.as_deref(), Some("Instalado · Sustituyó a vieja"));
        assert_eq!(done.error, None);

        let mut failed = job(Some("vieja"));
        failed.message = Some("Instalado".into());
        note_replaced(&mut failed, Some(Err("no se pudo".into())));
        assert_eq!(failed.message.as_deref(), Some("Instalado"));
        assert_eq!(failed.error.as_deref(), Some("no se pudo"));

        let mut same = job(None);
        note_replaced(&mut same, None);
        assert_eq!(same.message, None);
    }

    /// (25/10) The startup purge respects what was already downloaded of a
    /// pending download and its folder, and deletes everything else.
    #[test]
    fn the_startup_purge_keeps_pending_partial_files() {
        let base = std::env::temp_dir().join(format!("simfleet-purge-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let job_dir = base.join("hoster-dl-abc");
        std::fs::create_dir_all(&job_dir).unwrap();
        std::fs::create_dir_all(base.join("hoster-dl-old")).unwrap();
        let keep = job_dir.join("pmdg-aircraft-77f.rar");
        std::fs::write(&keep, b"partial").unwrap();
        std::fs::write(job_dir.join("leftover.tmp"), b"x").unwrap();
        std::fs::write(base.join("hoster-dl-old").join("a.zip"), b"x").unwrap();
        std::fs::write(base.join("loose.zip"), b"x").unwrap();
        purge_except(&base, std::slice::from_ref(&keep));
        assert!(keep.exists());
        assert!(!job_dir.join("leftover.tmp").exists());
        assert!(!base.join("hoster-dl-old").exists() && !base.join("loose.zip").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
