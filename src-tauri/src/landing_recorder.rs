//! (v6 #2b · v6.2.17) Native "Best Landings" recording.
//!
//! Engine: **windows-capture 2.x** (Windows Graphics Capture + HARDWARE
//! H.264 encoder via Media Foundation) + its own WASAPI **loopback** capture
//! for system audio. It is the SAME stack that ScreenRecorderLib
//! (LandingToast's library) uses.
//!
//! History: the previous engine (windows-record 0.1) had a replay buffer
//! in RAM that at 60fps accumulated memory without control (up to 20 GB → OOM →
//! crashed the sim). With this engine the encoder **drains straight to disk**:
//! flat RAM at any fps and configurable high quality.
//!
//! Semantics: when armed (approach) it records TO DISK continuously to a
//! temp file (in a hidden subfolder); 10 s after touchdown it is finalized and
//! (8.4.0) trimmed to [touchdown − 30 s, touchdown + 10 s] with Windows'
//! transcoder (`clip_trim`) → the clip is only the last 30 s of the
//! approach + the rollout. The clip index lives in SimFleet's data,
//! not next to the videos.
//!
//! The capture target is a **window by title** (substring): MSFS for
//! real landings, and the app's own window ("SimFleet") for the
//! TEST recording (testable without the sim). Fallback: primary monitor.
//!
//! This module does NOT touch the `simconnect_watcher` (which processes the live flight).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use sqlx::SqlitePool;

/// (8.4.0) Clip index, in SimFleet's data. Up to 8.3.3 it was
/// `simfleet_landings.json` next to the videos, within anyone's reach.
const INDEX: &str = "landing_clips.json";
/// Old manifest (≤ 8.3.3) in the videos folder: it is migrated to the index.
const LEGACY_MANIFEST: &str = "simfleet_landings.json";
/// (8.4.0) The clip is the last 30 s before touchdown…
const PRE_TOUCHDOWN: std::time::Duration = std::time::Duration::from_secs(30);
/// …and at most 10 s after.
const POST_TOUCHDOWN: std::time::Duration = std::time::Duration::from_secs(10);

/// Substring of the MSFS window title (covers 2020 and 2024).
pub const MSFS_WINDOW: &str = "Microsoft Flight Simulator";
/// Title of the app's own window: target of the test recording.
pub const SELF_WINDOW: &str = "SimFleet";

// ─────────────────────────────────────────────────────────────────────────
// (v6.2.17) Capture engine: WGC + Media Foundation (hardware) + WASAPI
// loopback. See the module doc. The whole session lives behind
// `CaptureSession` with three operations: start / finish_and_save / abort.
// ─────────────────────────────────────────────────────────────────────────
#[cfg(windows)]
mod capture_engine {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant, SystemTime};

    use anyhow::anyhow;
    use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
    use windows_capture::graphics_capture_api::InternalCaptureControl;
    use windows_capture::encoder::{
        AudioSettingsBuilder, ContainerSettingsBuilder, VideoEncoder, VideoSettingsBuilder,
        VideoSettingsSubType,
    };
    use windows_capture::frame::Frame;
    use windows_capture::monitor::Monitor;
    use windows_capture::settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
        GraphicsCaptureItemType, MinimumUpdateIntervalSettings, SecondaryWindowSettings,
        Settings,
    };
    use windows_capture::window::Window;

    type HandlerError = Box<dyn std::error::Error + Send + Sync>;

    /// State shared between the capture thread (frames), the audio thread
    /// (WASAPI loopback) and whoever controls the session.
    struct Shared {
        fps: u32,
        bitrate: u32,
        temp_path: PathBuf,
        /// (sample_rate, channels) that the audio thread negotiated with WASAPI;
        /// the encoder is configured with this when created (first frame).
        audio_fmt: Mutex<Option<(u32, u32)>>,
        /// The encoder is created LAZILY on the first frame (that is when we know
        /// the real dimensions of the sim window).
        encoder: Mutex<Option<VideoEncoder>>,
        first_frame: AtomicBool,
        /// (8.4.0) Time of the first frame = second 0 of the video (the encoder
        /// counts times from there). It is used to trim when saving.
        first_frame_at: Mutex<Option<SystemTime>>,
        /// "Finalize the container and stop" signal; the handler processes it
        /// on the next frame (the encoder lives on its thread).
        finish: AtomicBool,
        done_tx: Mutex<Option<mpsc::Sender<Result<(), String>>>>,
        /// (v8.3.2) The encoder was created WITHOUT audio (the device's audio did not
        /// work for it): the audio thread stops pushing samples.
        audio_off: AtomicBool,
        /// (v8.3.2) REAL reason the handler stopped (folder, encoder…).
        /// Before it was lost and the log only said "no frames".
        last_error: Mutex<Option<String>>,
    }

    impl Shared {
        /// Finalizes the encoder (if it exists) and reports the result.
        fn finalize_encoder(&self) {
            if let Some(enc) = self.encoder.lock().unwrap().take() {
                let res = enc.finish().map_err(|e| format!("{e:?}"));
                if let Some(tx) = self.done_tx.lock().unwrap().take() {
                    let _ = tx.send(res);
                }
            }
        }
    }

    struct Handler {
        shared: Arc<Shared>,
    }

    impl GraphicsCaptureApiHandler for Handler {
        type Flags = Arc<Shared>;
        type Error = HandlerError;

        fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
            Ok(Self { shared: ctx.flags })
        }

        fn on_frame_arrived(
            &mut self,
            frame: &mut Frame,
            capture_control: InternalCaptureControl,
        ) -> Result<(), Self::Error> {
            let sh = &self.shared;
            if sh.finish.load(Ordering::Relaxed) {
                sh.finalize_encoder();
                capture_control.stop();
                return Ok(());
            }
            let mut guard = sh.encoder.lock().unwrap();
            if guard.is_none() {
                // EVEN dimensions (typical H.264/NV12 requirement).
                let w = frame.width() & !1;
                let h = frame.height() & !1;
                let make = |audio: AudioSettingsBuilder| {
                    VideoEncoder::new(
                        VideoSettingsBuilder::new(w, h)
                            .frame_rate(sh.fps)
                            .bitrate(sh.bitrate)
                            .sub_type(VideoSettingsSubType::H264),
                        audio,
                        ContainerSettingsBuilder::new(),
                        &sh.temp_path,
                    )
                };
                let fmt = *sh.audio_fmt.lock().unwrap();
                let created = match fmt {
                    Some((rate, ch)) => make(
                        AudioSettingsBuilder::new()
                            .sample_rate(rate)
                            .channel_count(ch)
                            .bit_per_sample(16),
                    )
                    .or_else(|e| {
                        // (v8.3.2) Audio the encoder does not accept must not
                        // cost the video: clip without audio.
                        tracing::warn!(target: "rec", "encoder with audio failed ({e}) — continuing without audio");
                        sh.audio_off.store(true, Ordering::Relaxed);
                        make(AudioSettingsBuilder::new().disabled(true))
                    }),
                    None => make(AudioSettingsBuilder::new().disabled(true)),
                };
                let enc = match created {
                    Ok(enc) => enc,
                    Err(e) => {
                        let msg = crate::tr!("recorder.encoderFailed", e = e);
                        *sh.last_error.lock().unwrap() = Some(msg.clone());
                        return Err(msg.into());
                    }
                };
                *guard = Some(enc);
                *sh.first_frame_at.lock().unwrap() = Some(SystemTime::now());
                sh.first_frame.store(true, Ordering::Release);
                tracing::info!(
                    target: "rec",
                    "encoder created {w}x{h} @{}fps {} kbps (hardware MF)",
                    sh.fps,
                    sh.bitrate / 1000
                );
            }
            if let Some(enc) = guard.as_mut() {
                if let Err(e) = enc.send_frame(frame) {
                    let msg = crate::tr!("recorder.encoderFailed", e = e);
                    *sh.last_error.lock().unwrap() = Some(msg.clone());
                    return Err(msg.into());
                }
            }
            Ok(())
        }

        fn on_closed(&mut self) -> Result<(), Self::Error> {
            // The captured window was closed: we finalize so as not to corrupt
            // the mp4 (whoever waits for the Save will get the result).
            self.shared.finalize_encoder();
            Ok(())
        }
    }

    /// Active recording session (capture + audio + encoder).
    pub struct CaptureSession {
        shared: Arc<Shared>,
        control: Option<CaptureControl<Handler, HandlerError>>,
        audio_stop: Arc<AtomicBool>,
        audio_join: Option<JoinHandle<()>>,
        done_rx: mpsc::Receiver<Result<(), String>>,
        /// (v7.4.2) Sim window being captured (None = monitor).
        window: Option<Window>,
        interval: Duration,
        started_at: Instant,
        /// (v8.3.2) This session's failure was already reported (once is enough).
        pub reported: bool,
    }

    /// (v7.4.2) Simulator processes (the same as `simconnect_watcher`).
    const SIM_PROCESSES: &[&str] = &["flightsimulator.exe", "flightsimulator2024.exe"];
    /// (v7.4.2) If in this time NO frame at all arrived from the window, we switch
    /// to capturing the monitor where the sim is.
    const NO_FRAMES_FALLBACK: Duration = Duration::from_secs(6);

    /// (v7.4.2) The simulator's main window: the LARGEST visible window
    /// of `FlightSimulator(2024).exe`; if there is none, the first whose title
    /// contains `title`. Before it was only the latter and it took the first
    /// match in Z-order, which could be an auxiliary window of the sim or
    /// of another app with "Microsoft Flight Simulator" in the title → the capture
    /// received NO frame (0 clips saved in the logs).
    fn find_sim_window(title: &str) -> Option<Window> {
        let windows = Window::enumerate().ok()?;
        let by_process = windows
            .iter()
            .filter(|w| {
                w.process_name()
                    .map(|n| SIM_PROCESSES.contains(&n.to_ascii_lowercase().as_str()))
                    .unwrap_or(false)
            })
            .max_by_key(|w| {
                i64::from(w.width().unwrap_or(0)) * i64::from(w.height().unwrap_or(0))
            })
            .copied();
        by_process.or_else(|| {
            windows
                .into_iter()
                .find(|w| w.title().map(|t| t.contains(title)).unwrap_or(false))
        })
    }

    fn start_capture<T: TryInto<GraphicsCaptureItemType> + Send + 'static>(
        item: T,
        interval: Duration,
        shared: &Arc<Shared>,
    ) -> Result<CaptureControl<Handler, HandlerError>, String> {
        Handler::start_free_threaded(Settings::new(
            item,
            CursorCaptureSettings::WithoutCursor,
            DrawBorderSettings::WithoutBorder,
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Custom(interval),
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            shared.clone(),
        ))
        .map_err(|e| format!("{e:?}"))
    }

    impl CaptureSession {
        /// Starts capturing the window whose title contains
        /// `target_title` (fallback: primary monitor), recording to
        /// `temp_path`. It does not block.
        pub fn start(
            target_title: &str,
            fps: u32,
            bitrate: u32,
            temp_path: PathBuf,
            capture_audio: bool,
        ) -> anyhow::Result<Self> {
            // (v8.3.2) The temp file's folder MUST exist: the encoder
            // creates the file on the first frame and, if the folder was missing (new
            // PC, deleted folder), it failed silently → "no frames".
            if let Some(dir) = temp_path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| {
                    anyhow!("{}", crate::tr!("recorder.folderFailed", path = dir.display(), e = e))
                })?;
                // (8.4.0) The recording in progress is not a clip: its folder, hidden.
                if dir.file_name().is_some_and(|n| n == super::REC_TEMP_DIR) {
                    super::set_hidden(dir, true);
                }
            }
            let _ = std::fs::remove_file(&temp_path);
            let (done_tx, done_rx) = mpsc::channel();
            let shared = Arc::new(Shared {
                fps: fps.max(1),
                bitrate,
                temp_path,
                audio_fmt: Mutex::new(None),
                encoder: Mutex::new(None),
                first_frame: AtomicBool::new(false),
                first_frame_at: Mutex::new(None),
                finish: AtomicBool::new(false),
                done_tx: Mutex::new(Some(done_tx)),
                audio_off: AtomicBool::new(false),
                last_error: Mutex::new(None),
            });

            // ── Audio (WASAPI loopback) ── initialized on ITS thread (COM) and
            // sends us the negotiated format before starting the capture.
            let audio_stop = Arc::new(AtomicBool::new(false));
            let mut audio_join = None;
            if capture_audio {
                let (fmt_tx, fmt_rx) = mpsc::channel();
                let sh = shared.clone();
                let stop = audio_stop.clone();
                audio_join = Some(std::thread::spawn(move || {
                    audio_thread_main(sh, stop, fmt_tx);
                }));
                match fmt_rx.recv_timeout(Duration::from_secs(3)) {
                    Ok(Some(fmt)) => {
                        *shared.audio_fmt.lock().unwrap() = Some(fmt);
                    }
                    _ => tracing::warn!(
                        target: "rec",
                        "audio loopback not available — the clip will have no audio"
                    ),
                }
            }

            // ── Capture ── frame throttle to the requested fps (less GPU/encoder).
            let interval = Duration::from_micros(1_000_000u64 / shared.fps as u64);
            let window = find_sim_window(target_title);
            let control = match window {
                Some(win) => {
                    tracing::info!(
                        target: "rec",
                        "capturing window «{}» ({})",
                        win.title().unwrap_or_default(),
                        win.process_name().unwrap_or_default()
                    );
                    start_capture(win, interval, &shared)
                        .map_err(|e| anyhow!("{}", crate::tr!("recorder.captureStartWindowFailed", target = target_title, e = e)))?
                }
                None => {
                    let mon = Monitor::primary()
                        .map_err(|e| anyhow!("{}", crate::tr!("recorder.noWindowNoMonitor", target = target_title, e = format!("{e:?}"))))?;
                    tracing::warn!(
                        target: "rec",
                        "window «{target_title}» not found — capturing the primary monitor"
                    );
                    start_capture(mon, interval, &shared)
                        .map_err(|e| anyhow!("{}", crate::tr!("recorder.captureMonitorFailed", e = e)))?
                }
            };

            Ok(Self {
                shared,
                control: Some(control),
                audio_stop,
                audio_join,
                done_rx,
                window,
                interval,
                started_at: Instant::now(),
                reported: false,
            })
        }

        /// (v8.3.2) Reason for the failure that stopped the capture, if any.
        pub fn last_error(&self) -> Option<String> {
            self.shared.last_error.lock().unwrap().clone()
        }

        /// (v7.4.2) Plan B against "0 frames": if the WINDOW capture
        /// did not deliver a single frame within `NO_FRAMES_FALLBACK` (sim in
        /// exclusive fullscreen, window minimized/occluded…), we swap it for
        /// the MONITOR where the sim is. The encoder is created with the first
        /// frame, so changing source before it corrupts nothing.
        /// The recorder thread calls it once per second.
        ///
        /// (v8.3.2) Returns the reason if the capture has just STOPPED because of an
        /// error in the handler (folder, encoder…): switching to the monitor does not
        /// fix it, so it is reported instead of waiting for "no frames".
        pub fn watchdog(&mut self) -> Option<String> {
            let stopped = self.control.as_ref().is_some_and(|c| c.is_finished());
            if stopped {
                if let Some(c) = self.control.take() {
                    let _ = c.wait();
                }
                if let Some(e) = self.last_error() {
                    if self.reported {
                        return None;
                    }
                    self.reported = true;
                    tracing::warn!(target: "rec", "capture stopped: {e}");
                    return Some(e);
                }
            }
            if self.shared.first_frame.load(Ordering::Acquire)
                || (!stopped && self.started_at.elapsed() < NO_FRAMES_FALLBACK)
            {
                return None;
            }
            // No window = we are already on the monitor.
            let win = self.window.take()?;
            let mon = win.monitor().or_else(|| Monitor::primary().ok())?;
            if let Some(c) = self.control.take() {
                let _ = c.stop();
            }
            match start_capture(mon, self.interval, &self.shared) {
                Ok(c) => {
                    tracing::warn!(
                        target: "rec",
                        "the sim window delivered no frames in {}s — capturing its monitor",
                        NO_FRAMES_FALLBACK.as_secs()
                    );
                    self.control = Some(c);
                    None
                }
                Err(e) => {
                    tracing::warn!(target: "rec", "plan B (monitor) failed: {e}");
                    let msg = crate::tr!("recorder.captureMonitorFailed", e = e);
                    *self.shared.last_error.lock().unwrap() = Some(msg.clone());
                    self.reported = true;
                    Some(msg)
                }
            }
        }

        /// Finalizes the container and leaves the clip at `final_path`. (8.4.0) With
        /// `keep` = (from, to) in real time, only that stretch (trimmed);
        /// it then returns its duration. Without `keep` or if the trim fails,
        /// the full recording (`None`).
        pub fn finish_and_save(
            mut self,
            final_path: &Path,
            keep: Option<(SystemTime, SystemTime)>,
        ) -> anyhow::Result<Option<f64>> {
            self.shared.finish.store(true, Ordering::Relaxed);
            // The handler finalizes on the next frame; if no frames arrive
            // (window minimized / closed), we fall back to plan B after a timeout.
            // If the capture has already stopped, there is no frame to wait for.
            let alive = self.control.as_ref().is_some_and(|c| !c.is_finished());
            let wait = if alive { Duration::from_secs(10) } else { Duration::ZERO };
            let res = self.done_rx.recv_timeout(wait);
            self.audio_stop.store(true, Ordering::Relaxed);
            if let Some(j) = self.audio_join.take() {
                let _ = j.join();
            }
            if let Some(c) = self.control.take() {
                let _ = c.stop();
            }
            match res {
                Ok(Ok(())) => {}
                Ok(Err(e)) => return Err(anyhow!("encoder: {e}")),
                Err(_) => {
                    // Plan B: we finalize directly (no threads touch the encoder
                    // anymore: audio stopped and capture halted).
                    match self.shared.encoder.lock().unwrap().take() {
                        Some(enc) => enc
                            .finish()
                            .map_err(|e| anyhow!("finish (plan B): {e:?}"))?,
                        None => {
                            let why = self.last_error().unwrap_or_else(|| crate::tr!("recorder.noFrames"));
                            return Err(anyhow!("{why}"));
                        }
                    }
                }
            }
            // Margin for Media Foundation to release the file.
            std::thread::sleep(Duration::from_millis(300));
            let tmp = &self.shared.temp_path;
            let t0 = *self.shared.first_frame_at.lock().unwrap();
            if let (Some((from, to)), Some(t0)) = (keep, t0) {
                // Seconds since the start of the video (negative = before).
                let at = |t: SystemTime| match t.duration_since(t0) {
                    Ok(d) => d.as_secs_f64(),
                    Err(e) => -e.duration().as_secs_f64(),
                };
                let started = Instant::now();
                match crate::clip_trim::trim(tmp, final_path, at(from), at(to)) {
                    Ok(Some(dur)) => {
                        tracing::info!(
                            target: "rec",
                            "clip trimmed to {dur:.1}s ({:.1}..{:.1}s of the recording) in {:.1}s",
                            at(from).max(0.0),
                            at(to),
                            started.elapsed().as_secs_f64()
                        );
                        super::remove_temp(tmp);
                        return Ok(Some(dur));
                    }
                    Ok(None) => {}
                    Err(e) => {
                        tracing::warn!(target: "rec", "could not trim ({e:#}) — keeping the full recording");
                        let _ = std::fs::remove_file(final_path);
                    }
                }
            }
            if std::fs::rename(tmp, final_path).is_err() {
                std::fs::copy(tmp, final_path)
                    .map_err(|e| anyhow!("{}", crate::tr!("recorder.clipMoveFailed", e = e)))?;
            }
            super::remove_temp(tmp);
            Ok(None)
        }

        /// Discards the recording (no clip) and deletes the temp file.
        pub fn abort(mut self) {
            self.shared.finish.store(true, Ordering::Relaxed);
            self.audio_stop.store(true, Ordering::Relaxed);
            if let Some(j) = self.audio_join.take() {
                let _ = j.join();
            }
            if let Some(c) = self.control.take() {
                let _ = c.stop();
            }
            drop(self.shared.encoder.lock().unwrap().take());
            std::thread::sleep(Duration::from_millis(200));
            super::remove_temp(&self.shared.temp_path);
        }
    }

    // ─────────────────────────────────────────────────────────────────────
    // WASAPI loopback (system audio). It runs on its own thread with COM
    // MTA. It converts the device's mix format (typically float32
    // 48 kHz N channels) to STEREO PCM16 and pushes it to the encoder, filling
    // the gaps with silence to keep A/V sync (the encoder uses a
    // monotonic audio clock based on samples).
    // ─────────────────────────────────────────────────────────────────────

    struct Loopback {
        client: windows::Win32::Media::Audio::IAudioClient,
        capture: windows::Win32::Media::Audio::IAudioCaptureClient,
        rate: u32,
        channels: usize,
        is_float: bool,
    }

    unsafe fn loopback_new() -> anyhow::Result<Loopback> {
        use windows::Win32::Media::Audio::{
            eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
            MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
            WAVEFORMATEXTENSIBLE,
        };
        use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| anyhow!("MMDeviceEnumerator: {e}"))?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|e| anyhow!("GetDefaultAudioEndpoint: {e}"))?;
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| anyhow!("IAudioClient::Activate: {e}"))?;
        let fmt_ptr = client
            .GetMixFormat()
            .map_err(|e| anyhow!("GetMixFormat: {e}"))?;
        let fmt = *fmt_ptr;
        let rate = fmt.nSamplesPerSec;
        let channels = fmt.nChannels as usize;
        let bits = fmt.wBitsPerSample;
        // wFormatTag: 1 = PCM · 3 = IEEE float · 0xFFFE = EXTENSIBLE (check
        // the SubFormat: data1 == 3 → float, == 1 → PCM).
        let tag = fmt.wFormatTag as u32;
        let is_float = match tag {
            3 => true,
            0xFFFE => {
                let ext = &*(fmt_ptr as *const WAVEFORMATEXTENSIBLE);
                ext.SubFormat.data1 == 3
            }
            _ => false,
        };
        if !(is_float && bits == 32) && !(!is_float && bits == 16) {
            CoTaskMemFree(Some(fmt_ptr as *const _));
            return Err(anyhow!(
                "unsupported mix format (tag={tag} bits={bits})"
            ));
        }
        // 200 ms buffer (100 ns units).
        client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                2_000_000,
                0,
                fmt_ptr,
                None,
            )
            .map_err(|e| anyhow!("IAudioClient::Initialize(loopback): {e}"))?;
        CoTaskMemFree(Some(fmt_ptr as *const _));
        let capture: IAudioCaptureClient = client
            .GetService()
            .map_err(|e| anyhow!("IAudioCaptureClient: {e}"))?;
        Ok(Loopback {
            client,
            capture,
            rate,
            channels,
            is_float,
        })
    }

    impl Loopback {
        /// Converts `frames` interleaved samples of the mix format to
        /// little-endian STEREO PCM16 (takes the first 2 channels).
        unsafe fn to_stereo_i16(&self, data: *const u8, frames: usize) -> Vec<u8> {
            let ch = self.channels.max(1);
            let mut out = Vec::with_capacity(frames * 4);
            if self.is_float {
                let src = std::slice::from_raw_parts(data as *const f32, frames * ch);
                for f in 0..frames {
                    let l = src[f * ch];
                    let r = if ch > 1 { src[f * ch + 1] } else { l };
                    out.extend_from_slice(
                        &((l.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes(),
                    );
                    out.extend_from_slice(
                        &((r.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes(),
                    );
                }
            } else {
                let src = std::slice::from_raw_parts(data as *const i16, frames * ch);
                for f in 0..frames {
                    let l = src[f * ch];
                    let r = if ch > 1 { src[f * ch + 1] } else { l };
                    out.extend_from_slice(&l.to_le_bytes());
                    out.extend_from_slice(&r.to_le_bytes());
                }
            }
            out
        }
    }

    fn push_audio(shared: &Shared, bytes: &[u8]) {
        if bytes.is_empty() || shared.audio_off.load(Ordering::Relaxed) {
            return;
        }
        if let Some(enc) = shared.encoder.lock().unwrap().as_mut() {
            // The timestamp is ignored (the encoder's internal monotonic clock).
            let _ = enc.send_audio_buffer(bytes, 0);
        }
    }

    fn audio_thread_main(
        shared: Arc<Shared>,
        stop: Arc<AtomicBool>,
        fmt_tx: mpsc::Sender<Option<(u32, u32)>>,
    ) {
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let lb = match unsafe { loopback_new() } {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!(target: "rec", "WASAPI loopback failed: {e:#}");
                let _ = fmt_tx.send(None);
                unsafe { CoUninitialize() };
                return;
            }
        };
        // The encoder ALWAYS receives stereo PCM16. (v8.3.2) Windows' AAC
        // only accepts 44.1/48 kHz: a device at 96/192 kHz (USB DACs,
        // some headsets) is resampled to 48 kHz instead of breaking the clip.
        let out_rate = super::encoder_sample_rate(lb.rate);
        let mut resampler = (out_rate != lb.rate).then(|| super::Resampler::new(lb.rate, out_rate));
        if resampler.is_some() {
            tracing::info!(target: "rec", "audio at {} Hz → resampled to {out_rate} Hz", lb.rate);
        }
        let _ = fmt_tx.send(Some((out_rate, 2)));

        // Wait for the first video frame: the encoder's audio clock
        // starts at the first sample, so starting earlier desyncs it.
        while !stop.load(Ordering::Relaxed) && !shared.first_frame.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(10));
        }
        if stop.load(Ordering::Relaxed) {
            unsafe { CoUninitialize() };
            return;
        }
        if unsafe { lb.client.Start() }.is_err() {
            tracing::warn!(target: "rec", "IAudioClient::Start failed — clip without audio");
            unsafe { CoUninitialize() };
            return;
        }

        let started = Instant::now();
        let mut sent: u64 = 0; // samples (audio frames) sent
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(10));
            // Drain all the pending packets.
            loop {
                let pkt = unsafe { lb.capture.GetNextPacketSize() }.unwrap_or(0);
                if pkt == 0 {
                    break;
                }
                let mut data: *mut u8 = std::ptr::null_mut();
                let mut frames: u32 = 0;
                let mut flags: u32 = 0;
                if unsafe {
                    lb.capture
                        .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                }
                .is_err()
                {
                    break;
                }
                if frames > 0 {
                    // AUDCLNT_BUFFERFLAGS_SILENT = 0x2 → the packet is silence.
                    let bytes = if flags & 0x2 != 0 {
                        vec![0u8; frames as usize * 4]
                    } else {
                        unsafe { lb.to_stereo_i16(data, frames as usize) }
                    };
                    let bytes = match resampler.as_mut() {
                        Some(r) => r.process(&bytes),
                        None => bytes,
                    };
                    sent += (bytes.len() / 4) as u64;
                    push_audio(&shared, &bytes);
                }
                let _ = unsafe { lb.capture.ReleaseBuffer(frames) };
            }
            // Silence fill if WASAPI delivered nothing (no active audio
            // sessions): it keeps the monotonic clock's A/V sync.
            // (`sent` counts samples already at the encoder's rate.)
            let expected = (started.elapsed().as_secs_f64() * f64::from(out_rate)) as u64;
            if expected > sent + u64::from(out_rate) / 5 {
                let deficit = (expected - sent).min(u64::from(out_rate));
                push_audio(&shared, &vec![0u8; deficit as usize * 4]);
                sent += deficit;
            }
        }
        unsafe {
            let _ = lb.client.Stop();
        }
        drop(lb);
        unsafe { CoUninitialize() };
    }

    #[cfg(test)]
    mod probe {
        use super::*;

        /// Manual diagnostics: `REC_TARGET=<title> REC_AUDIO=0|1 cargo test
        /// --lib rec_probe -- --ignored --nocapture`.
        #[test]
        #[ignore]
        fn rec_probe() {
            let dir = std::env::var_os("REC_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
            let out = dir.join("simfleet-rec-probe.mp4");
            let _ = std::fs::remove_file(&out);
            let target = std::env::var("REC_TARGET").unwrap_or_else(|_| "__none__".into());
            let audio = std::env::var("REC_AUDIO").map(|v| v == "1").unwrap_or(true);
            let mut s = CaptureSession::start(
                &target,
                30,
                8_000_000,
                super::super::temp_path(&dir, "simfleet-rec-probe.part.mp4"),
                audio,
            )
            .expect("start");
            eprintln!("audio_fmt={:?} window={:?}", s.shared.audio_fmt.lock().unwrap(), s.window.map(|w| w.title()));
            // (8.4.0) REC_SECS=n records n s; REC_KEEP=a,b keeps only [a, b] s
            // (real time since the start): tests the trim end to end.
            let secs: u64 = std::env::var("REC_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(8);
            let started = SystemTime::now();
            let keep = std::env::var("REC_KEEP").ok().and_then(|v| {
                let (a, b) = v.split_once(',')?;
                let at = |x: &str| x.trim().parse::<f64>().ok().map(|s| started + Duration::from_secs_f64(s));
                Some((at(a)?, at(b)?))
            });
            for i in 0..secs {
                if i == 2 {
                    use std::os::windows::fs::MetadataExt;
                    let dir = s.shared.temp_path.parent().unwrap().to_path_buf();
                    let attrs = std::fs::metadata(&dir).map(|m| m.file_attributes());
                    eprintln!("hidden temp folder: {:?}", attrs.map(|a| a & 0x2 != 0));
                }
                std::thread::sleep(Duration::from_secs(1));
                s.watchdog();
                let finished = s.control.as_ref().map(|c| c.is_finished()).unwrap_or(true);
                eprintln!("t={} first_frame={} capture_finished={finished}", i + 1, s.shared.first_frame.load(Ordering::Acquire));
                if finished {
                    if let Some(c) = s.control.take() {
                        eprintln!("capture thread ended: {:?}", c.wait().err());
                    }
                }
            }
            let r = s.finish_and_save(&out, keep);
            eprintln!("result={r:?} size={:?}", std::fs::metadata(&out).map(|m| m.len()));
        }
    }
}

/// (v8.3.2) Sample rate given to the encoder: the device's if Windows'
/// AAC accepts it (44.1/48 kHz); otherwise 48 kHz (it gets resampled).
fn encoder_sample_rate(device_rate: u32) -> u32 {
    if matches!(device_rate, 44_100 | 48_000) {
        device_rate
    } else {
        48_000
    }
}

/// (8.4.0) HIDDEN subfolder of the clips folder where it records: the
/// recording in progress is not seen (nor touched) as a clip, and since it is on the
/// same disk moving the result is instant. The folder is hidden and not
/// the file because WinRT does not open hidden files to trim them.
const REC_TEMP_DIR: &str = ".simfleet-rec";

fn temp_path(output_dir: &Path, name: &str) -> PathBuf {
    output_dir.join(REC_TEMP_DIR).join(name)
}

/// Deletes the temp recording and, if it is left empty, its hidden subfolder.
fn remove_temp(tmp: &Path) {
    let _ = std::fs::remove_file(tmp);
    if let Some(dir) = tmp.parent().filter(|d| d.file_name().is_some_and(|n| n == REC_TEMP_DIR)) {
        let _ = std::fs::remove_dir(dir);
    }
}

/// (8.4.0) Marks or unmarks a file or folder as hidden. Best
/// effort: if it fails, it just stays visible.
fn set_hidden(path: &Path, hidden: bool) {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::Storage::FileSystem::{
            GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN,
            FILE_FLAGS_AND_ATTRIBUTES, INVALID_FILE_ATTRIBUTES,
        };
        let p = HSTRING::from(path);
        let attrs = unsafe { GetFileAttributesW(&p) };
        if attrs == INVALID_FILE_ATTRIBUTES {
            return;
        }
        let new = if hidden {
            attrs | FILE_ATTRIBUTE_HIDDEN.0
        } else {
            attrs & !FILE_ATTRIBUTE_HIDDEN.0
        };
        if new != attrs {
            let _ = unsafe { SetFileAttributesW(&p, FILE_FLAGS_AND_ATTRIBUTES(new)) };
        }
    }
    #[cfg(not(windows))]
    let _ = (path, hidden);
}

/// (v8.3.2) Linear resampling of interleaved stereo PCM16, with state between
/// packets (fractional position + last sample) to avoid introducing clicks.
/// More than enough quality for a sim clip's audio.
struct Resampler {
    /// Input samples per output sample.
    step: f64,
    /// Position in the current packet's input; -1 = last of the previous one.
    pos: f64,
    prev: (i16, i16),
}

impl Resampler {
    fn new(from: u32, to: u32) -> Self {
        Self {
            step: f64::from(from) / f64::from(to.max(1)),
            pos: 0.0,
            prev: (0, 0),
        }
    }

    fn process(&mut self, input: &[u8]) -> Vec<u8> {
        let n = input.len() / 4;
        if n == 0 {
            return Vec::new();
        }
        let prev = self.prev;
        let at = |i: isize| -> (i16, i16) {
            if i < 0 {
                return prev;
            }
            let o = i as usize * 4;
            (
                i16::from_le_bytes([input[o], input[o + 1]]),
                i16::from_le_bytes([input[o + 2], input[o + 3]]),
            )
        };
        let mut out = Vec::with_capacity(((n as f64 / self.step) as usize + 2) * 4);
        let mut pos = self.pos;
        while pos < (n - 1) as f64 {
            let i = pos.floor();
            let frac = pos - i;
            let (a, b) = (at(i as isize), at(i as isize + 1));
            let lerp = |x: i16, y: i16| (f64::from(x) + (f64::from(y) - f64::from(x)) * frac).round() as i16;
            out.extend_from_slice(&lerp(a.0, b.0).to_le_bytes());
            out.extend_from_slice(&lerp(a.1, b.1).to_le_bytes());
            pos += self.step;
        }
        self.prev = at(n as isize - 1);
        self.pos = pos - n as f64;
        out
    }
}

// ─────────────────────────────────────────────────────────────────────────
// Config
// ─────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingConfig {
    pub enabled: bool,
    /// OSD position: 0 = Top · 1 = Bottom (same as LandingToast).
    pub osd_position: i64,
    pub output_path: String,
    // (v6.2.18) `clip_seconds` and `unlimited` REMOVED: the new engine records
    // the whole final approach to disk (there is no buffer to trim) and
    // `unlimited` was never used in any engine.
    /// Also capture the microphone (not supported by the new engine).
    pub capture_microphone: bool,
    pub max_clips: i64,
    /// Show the landing OSD (toast with the FPM) at touchdown.
    pub osd_enabled: bool,
    /// Recording FPS (30 = performance, 60 = smooth). Clamp 24..120.
    pub fps: i64,
}

async fn kv(pool: &SqlitePool, key: &str) -> Option<String> {
    crate::settings_kv::get(pool, key).await.filter(|s| !s.trim().is_empty())
}

async fn kv_i64(pool: &SqlitePool, key: &str, default: i64) -> i64 {
    kv(pool, key)
        .await
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

/// Default output folder (inherits from LandingToast if it exists).
fn default_output_path(fallback_data: &Path) -> String {
    // (v7.4.2) In the test environment NEVER the real folder: the clip cap
    // (`max_clips`) deletes the oldest ones and would take real clips with it.
    if !crate::test_env::is_active() {
        if let Some(p) = landingtoast_video_path() {
            return p;
        }
    }
    if let Some(p) = videos_landings_dir() {
        return p.to_string_lossy().into_owned();
    }
    fallback_data
        .join("landings")
        .to_string_lossy()
        .into_owned()
}

/// (v8.3.2) The REAL Windows Videos folder, also if the user moved it to
/// another disk or OneDrive (`User Shell Folders\My Video`; `RegGetValueW`
/// expands `%USERPROFILE%`). Before, `%USERPROFILE%\Videos` was assumed.
fn videos_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
        let mut buf = [0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        let ok = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders"),
                &HSTRING::from("My Video"),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
                Some(&mut size),
            )
        }
        .is_ok();
        if ok {
            let len = (size as usize / 2).saturating_sub(1);
            let s = String::from_utf16_lossy(&buf[..len.min(buf.len())]);
            let s = s.trim();
            if !s.is_empty() && !s.contains('%') {
                return Some(PathBuf::from(s));
            }
        }
    }
    std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Videos"))
}

/// (v8.3.2) `Videos\SimFleet Landings`: default and fallback folder.
fn videos_landings_dir() -> Option<PathBuf> {
    // Tests never touch the user's real Videos folder.
    if cfg!(test) {
        return Some(std::env::temp_dir().join(format!("simfleet-videos-test-{}", std::process::id())));
    }
    videos_dir().map(|v| v.join(crate::test_env::landings_folder_name()))
}

/// (v8.3.2) Folder where it REALLY records: the configured one (creating it if
/// missing; on a new PC or if it was deleted, recording used to fail
/// silently) or, if that is not possible (disconnected disk…), the Videos one. It also
/// returns the notice for the user when the fallback had to be used.
pub fn resolve_output_dir(
    configured: &str,
    fallback_data: &Path,
) -> Result<(PathBuf, Option<String>), String> {
    let cfg = PathBuf::from(configured);
    let err = match std::fs::create_dir_all(&cfg) {
        Ok(()) => return Ok((cfg, None)),
        Err(e) => e,
    };
    let backup = videos_landings_dir().unwrap_or_else(|| fallback_data.join("landings"));
    if backup != cfg && std::fs::create_dir_all(&backup).is_ok() {
        tracing::warn!(
            target: "rec",
            "folder «{}» unavailable ({err}) — recording to «{}»",
            cfg.display(),
            backup.display()
        );
        let notice = crate::tr!("recorder.folderFallback", from = cfg.display(), to = backup.display());
        return Ok((backup, Some(notice)));
    }
    Err(crate::tr!("recorder.folderFailed", path = cfg.display(), e = err))
}

/// (v8.3.2) Folders that may have clips: the configured one and the fallback.
pub fn clip_dirs(configured: &str) -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from(configured)];
    if let Some(b) = videos_landings_dir() {
        if !dirs.contains(&b) {
            dirs.push(b);
        }
    }
    dirs
}

fn landingtoast_config() -> Option<serde_json::Value> {
    let appdata = std::env::var("APPDATA").ok()?;
    let cfg = PathBuf::from(appdata).join("LandingToast").join("config.json");
    serde_json::from_str(&std::fs::read_to_string(cfg).ok()?).ok()
}

fn landingtoast_video_path() -> Option<String> {
    landingtoast_config()?
        .get("VideoOutputPath")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty())
}

fn lt_i64(lt: &Option<serde_json::Value>, key: &str, fallback: i64) -> i64 {
    lt.as_ref()
        .and_then(|j| j.get(key))
        .and_then(|v| v.as_i64())
        .unwrap_or(fallback)
}

pub async fn load_config(pool: &SqlitePool, fallback_data: &Path) -> RecordingConfig {
    let lt = landingtoast_config();
    RecordingConfig {
        enabled: kv(pool, "rec_enabled")
            .await
            .map(|s| matches!(s.as_str(), "1" | "true" | "yes"))
            .unwrap_or(false),
        osd_position: match kv(pool, "rec_osd_position").await {
            Some(s) => s.parse().unwrap_or(0),
            None => lt_i64(&lt, "Position", 0),
        },
        output_path: kv(pool, "rec_output_path")
            .await
            .unwrap_or_else(|| default_output_path(fallback_data)),
        capture_microphone: kv(pool, "rec_microphone")
            .await
            .map(|s| matches!(s.as_str(), "1" | "true" | "yes"))
            .unwrap_or(false),
        max_clips: kv_i64(pool, "rec_max_clips", 20).await,
        osd_enabled: kv(pool, "rec_osd_enabled")
            .await
            .map(|s| matches!(s.as_str(), "1" | "true" | "yes"))
            .unwrap_or(true),
        fps: kv_i64(pool, "rec_fps", DEFAULT_FPS).await.clamp(24, 120),
    }
}

// ─────────────────────────────────────────────────────────────────────────
// Recording engine
// ─────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineStatus {
    /// true if the recording engine is available (Windows).
    pub available: bool,
    pub engine: String,
}

pub fn engine_status() -> EngineStatus {
    EngineStatus {
        available: cfg!(windows),
        engine: "windows-record".into(),
    }
}

/// Default capture FPS. 30 = safer (less capture/GPU-copy load
/// competing with MSFS in heavy sceneries). The user can raise it to 60.
const DEFAULT_FPS: i64 = 30;

/// (v6 #2b) There can only be ONE active recording at a time. Desktop Duplication
/// allows a single duplication per monitor: if the auto-trigger (replay buffer)
/// is recording and the test is launched, the 2nd capture gets disconnected
/// ("Error receiving video sample: Disconnected"). This flag serializes them.
static RECORDING_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// CROSS-PROCESS recording lock file. The `AtomicBool` above only
/// serializes within ONE process; if the user runs TWO SimFleet
/// instances (e.g. dev:safe + the installed build), each has its own
/// flag and both try to capture MSFS → the 2nd fails when arming ("file in use")
/// or the 1st saves "No video frames" due to Desktop Duplication contention.
/// A file handle opened in EXCLUSIVE mode (share_mode 0) acts as a
/// mutex between processes: while one instance holds it, the others cannot
/// open it. It is crash-safe: the OS closes the handle when the process ends,
/// so an abrupt close does not leave the lock hanging.
static RECORDING_LOCK_FILE: std::sync::Mutex<Option<std::fs::File>> =
    std::sync::Mutex::new(None);

/// (v7.4.2) Lock path, SHARED by all the instances. Before it lived
/// in `temp_dir()`, but since v3.2.0 each instance redirects its TEMP to its
/// own data dir → each had ITS lock and the "cross-process" one excluded
/// nothing (the main one and the test one recorded at once over the same sim).
#[cfg(target_os = "windows")]
fn shared_lock_path(name: &str) -> PathBuf {
    let dir = std::env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("SimFleet"))
        .unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&dir);
    dir.join(name)
}

#[cfg(target_os = "windows")]
const MAIN_LOCK: &str = "simfleet_recorder.lock";
#[cfg(target_os = "windows")]
const TEST_LOCK: &str = "simfleet_recorder.pruebas.lock";

/// (v7.4.2) Is the MAIN instance recording right now? The test one
/// yields the capture to it: it does not arm while the main one records and aborts if the
/// main one starts (there is only one sim to capture and its clip is the real one).
pub fn main_instance_recording() -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let path = shared_lock_path(MAIN_LOCK);
        // Without `create`: if the file does not exist, nobody holds it. If it exists and
        // the main one has it open exclusively, opening it fails.
        path.exists()
            && std::fs::OpenOptions::new()
                .write(true)
                .share_mode(0)
                .open(&path)
                .is_err()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Tries to take the cross-process lock. `true` if we got it.
fn acquire_cross_process_lock() -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let test = crate::test_env::is_active();
        if test && main_instance_recording() {
            return false;
        }
        let path = shared_lock_path(if test { TEST_LOCK } else { MAIN_LOCK });
        match std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .share_mode(0) // 0 = no sharing → exclusive between processes
            .open(&path)
        {
            Ok(f) => {
                *RECORDING_LOCK_FILE.lock().unwrap() = Some(f);
                true
            }
            Err(_) => false, // another SimFleet instance is already recording
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

/// Releases the cross-process lock (closes the handle).
fn release_cross_process_lock() {
    *RECORDING_LOCK_FILE.lock().unwrap() = None;
}

/// Tries to reserve the recording. `false` if one is already in progress, in THIS
/// process (flag) or in ANOTHER SimFleet instance (lock file).
pub fn try_acquire_recording() -> bool {
    if RECORDING_BUSY
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
        )
        .is_err()
    {
        return false;
    }
    // MSFS capture = only one per machine. If another instance has it, we do not
    // arm (avoids the double-instance conflict: "file in use" / 0 frames).
    if !acquire_cross_process_lock() {
        RECORDING_BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
        return false;
    }
    true
}

/// Releases the recording reservation (flag + cross-process lock).
pub fn release_recording() {
    release_cross_process_lock();
    RECORDING_BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
}

/// Video bitrate by resolution and fps (~0.30 bpp). The crate's default
/// (5 Mbps) leaves the video pixelated in motion; since 0.1.0 only exposes
/// a fixed bitrate (CBR, no VBR/Quality like LandingToast's ScreenRecorderLib),
/// we compensate with a HIGH bitrate so that scenes with a lot of motion
/// don't lose detail. E.g.: 1080p60 ≈ 37 Mbps, 1440p60 ≈ 66 Mbps.
fn compute_bitrate(width: u32, height: u32, fps: u32) -> u32 {
    // (v6.2.17) ~0.12 bits/pixel/frame: high quality for hardware H.264:
    // 1080p30 ≈ 8 Mbps · 1080p60 ≈ 15 Mbps · 1440p60 ≈ 26 Mbps · 4K60 → cap 45.
    // The previous value (0.30 bpp, min 25 Mbps) was disproportionate and helped
    // inflate the old engine's encoder queue.
    let raw = (width as u64) * (height as u64) * (fps as u64) * 12 / 100;
    raw.clamp(8_000_000, 45_000_000) as u32
}

/// Resolution of the target monitor, to match the output to the NATIVE one and NOT
/// rescale (rescaling blurs). `prefer_current`=true uses the monitor
/// where the app's window is (for the test); false uses the primary one
/// (best bet for where MSFS runs). Fallback 1920x1080.
#[cfg(windows)]
pub fn target_monitor_size(app: &tauri::AppHandle, prefer_current: bool) -> (u32, u32) {
    use tauri::Manager;
    // (v8.3) `get_window`: also with the flightsim.to webview inside.
    let Some(win) = app.get_window("main") else {
        return (1920, 1080);
    };
    let mon = if prefer_current {
        win.current_monitor().ok().flatten()
    } else {
        None
    }
    .or_else(|| win.primary_monitor().ok().flatten())
    .or_else(|| win.current_monitor().ok().flatten());
    mon.map(|m| (m.size().width, m.size().height))
        .filter(|(w, h)| *w > 0 && *h > 0)
        .unwrap_or((1920, 1080))
}

#[cfg(not(windows))]
pub fn target_monitor_size(_app: &tauri::AppHandle, _prefer_current: bool) -> (u32, u32) {
    (1920, 1080)
}

/// Records `duration_s` s of the window whose title contains `target_title`
/// (substring, case-insensitive), with system audio. Blocking
/// (~duration_s): call from `spawn_blocking`.
///
/// (v6.2.17) New engine (WGC + MF hardware): `width`/`height` are only used
/// to compute the bitrate; the real size comes from the first frame. The
/// microphone is not supported by the new engine (system audio only).
#[cfg(windows)]
pub fn record_window_clip(
    target_title: &str,
    out: &Path,
    duration_s: i64,
    capture_microphone: bool,
    width: u32,
    height: u32,
    fps: u32,
) -> anyhow::Result<()> {
    use std::time::Duration;

    if capture_microphone {
        tracing::warn!(
            target: "rec",
            "microphone not yet supported by the new engine — only system audio is recorded"
        );
    }
    let name = out.with_extension("part.mp4");
    let temp = temp_path(
        out.parent().unwrap_or(Path::new(".")),
        &name.file_name().unwrap_or_default().to_string_lossy(),
    );
    let session = capture_engine::CaptureSession::start(
        target_title,
        fps,
        compute_bitrate(width, height, fps),
        temp,
        true,
    )?;

    std::thread::sleep(Duration::from_secs(duration_s.clamp(2, 600) as u64));

    session.finish_and_save(out, None)?;

    if !out.is_file() {
        anyhow::bail!("{}", crate::tr!("recorder.noOutputFile"));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn record_window_clip(
    _target_title: &str,
    _out: &Path,
    _duration_s: i64,
    _capture_microphone: bool,
    _width: u32,
    _height: u32,
    _fps: u32,
) -> anyhow::Result<()> {
    anyhow::bail!("{}", crate::tr!("recorder.windowsOnly"))
}

// ─────────────────────────────────────────────────────────────────────────
// Clip library: (8.4.0) JSON index in SimFleet's data (`data`),
// with absolute paths: it works for clips from any folder.
// ─────────────────────────────────────────────────────────────────────────

/// Folder (in the data folder) with the original `moov` of repaired clips.
pub const CLIP_REPAIR_DIR: &str = "clip-repair";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LandingClip {
    pub id: String,
    pub path: String,
    pub recorded_at: String,
    pub fpm: Option<i64>,
    pub grade: Option<String>,
    pub airport_icao: Option<String>,
    pub airport_name: Option<String>,
    pub model: Option<String>,
    pub registration: Option<String>,
    pub favorite: bool,
    pub duration_s: i64,
    /// Test clip ("record test" button), not from a real landing.
    pub is_test: bool,
    /// (8.4.x) FlightBook flight it belongs to (set by the
    /// enrichment after landing). Old clips do not have it.
    #[serde(default)]
    pub flight_id: Option<i64>,
}

fn read_clips(path: &Path) -> Option<Vec<LandingClip>> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Clips from the index that still exist on disk.
pub fn load_clips(data: &Path) -> Vec<LandingClip> {
    let mut clips = read_clips(&data.join(INDEX)).unwrap_or_default();
    clips.retain(|c| Path::new(&c.path).is_file());
    clips
}

fn save_clips(data: &Path, clips: &[LandingClip]) -> anyhow::Result<()> {
    std::fs::create_dir_all(data)?;
    // Atomic write: a half-done cut does not leave the index broken.
    let tmp = data.join(format!("{INDEX}.tmp"));
    std::fs::write(&tmp, serde_json::to_string_pretty(clips)?)?;
    std::fs::rename(&tmp, data.join(INDEX))?;
    Ok(())
}

/// (8.4.0) Moves the old manifests (`simfleet_landings.json`) from `dirs`
/// into the index and deletes them from there. A clip that was already there keeps its favorite
/// if it was one in either of the two. If the index cannot be saved nothing is
/// deleted. Returns how many new clips came in.
pub fn migrate_legacy_manifests(data: &Path, dirs: &[PathBuf]) -> usize {
    let found: Vec<(PathBuf, Vec<LandingClip>)> = dirs
        .iter()
        .map(|d| d.join(LEGACY_MANIFEST))
        .filter(|p| p.is_file())
        // An unreadable one is left where it is (there is nothing to rescue blindly).
        .filter_map(|p| read_clips(&p).map(|c| (p, c)))
        .collect();
    if found.is_empty() {
        return 0;
    }
    let mut clips = read_clips(&data.join(INDEX)).unwrap_or_default();
    let mut added = 0;
    for (_, old) in &found {
        for c in old {
            match clips.iter_mut().find(|x| x.id == c.id) {
                Some(x) => x.favorite |= c.favorite,
                None => {
                    clips.push(c.clone());
                    added += 1;
                }
            }
        }
    }
    clips.retain(|c| Path::new(&c.path).is_file());
    if let Err(e) = save_clips(data, &clips) {
        tracing::warn!(target: "rec", "could not migrate the clip index: {e:#}");
        return 0;
    }
    for (p, _) in found {
        let _ = std::fs::remove_file(&p);
        tracing::info!(target: "rec", "clip index migrated from {}", p.display());
    }
    added
}

pub fn add_clip(data: &Path, clip: LandingClip, max_clips: i64) -> anyhow::Result<()> {
    let mut clips = load_clips(data);
    clips.push(clip);
    apply_retention(&mut clips, max_clips);
    save_clips(data, &clips)
}

/// Keeps favorites + test clips; of the rest, those with the best FPM up to
/// `max_clips`. Deletes the discarded ones from disk.
fn apply_retention(clips: &mut Vec<LandingClip>, max_clips: i64) {
    let max = max_clips.max(1) as usize;
    let newest_idx = clips.len().saturating_sub(1);
    let mut prunable: Vec<usize> = clips
        .iter()
        .enumerate()
        .filter(|(i, c)| !c.favorite && !c.is_test && *i != newest_idx)
        .map(|(i, _)| i)
        .collect();
    let keep_real =
        max.saturating_sub(clips.iter().filter(|c| c.favorite || c.is_test).count());
    if prunable.len() <= keep_real {
        return;
    }
    // Worst FPM (most negative) first = first to go.
    prunable.sort_by(|&a, &b| {
        clips[a]
            .fpm
            .unwrap_or(i64::MIN)
            .cmp(&clips[b].fpm.unwrap_or(i64::MIN))
    });
    let remove_count = prunable.len().saturating_sub(keep_real);
    let remove_set: std::collections::HashSet<usize> =
        prunable.into_iter().take(remove_count).collect();
    let mut idx = 0;
    clips.retain(|c| {
        let keep = !remove_set.contains(&idx);
        if !keep {
            let _ = std::fs::remove_file(&c.path);
        }
        idx += 1;
        keep
    });
}

pub fn set_favorite(data: &Path, id: &str, favorite: bool) -> anyhow::Result<()> {
    let mut clips = load_clips(data);
    if let Some(c) = clips.iter_mut().find(|c| c.id == id) {
        c.favorite = favorite;
    }
    save_clips(data, &clips)
}

pub fn delete_clip(data: &Path, id: &str) -> anyhow::Result<()> {
    let mut clips = load_clips(data);
    if let Some(pos) = clips.iter().position(|c| c.id == id) {
        let _ = std::fs::remove_file(&clips[pos].path);
        clips.remove(pos);
    }
    save_clips(data, &clips)
}

#[allow(clippy::too_many_arguments)]
fn update_clip_meta(
    data: &Path,
    id: &str,
    flight_id: Option<i64>,
    fpm: Option<i64>,
    grade: Option<String>,
    icao: Option<String>,
    name: Option<String>,
    model: Option<String>,
    reg: Option<String>,
) -> anyhow::Result<()> {
    let mut clips = load_clips(data);
    if let Some(c) = clips.iter_mut().find(|c| c.id == id) {
        if c.flight_id.is_none() {
            c.flight_id = flight_id;
        }
        if c.fpm.is_none() {
            c.fpm = fpm;
        }
        if c.grade.is_none() {
            c.grade = grade;
        }
        if c.airport_icao.is_none() {
            c.airport_icao = icao;
        }
        if c.airport_name.is_none() {
            c.airport_name = name;
        }
        if c.model.is_none() {
            c.model = model;
        }
        if c.registration.is_none() {
            c.registration = reg;
        }
    }
    save_clips(data, &clips)
}

// ─────────────────────────────────────────────────────────────────────────
// (v6 #2b) Auto-trigger: replay buffer armed on approach → on detecting
// touchdown the clip is saved. It does NOT touch the watcher: an async task polls the
// shared `FlightStatus` (phase/on_ground/altitude) and sends commands to a
// dedicated thread that owns the `Recorder` (windows-record is !Send / COM).
// Opt-in: it only runs if recording is enabled in Settings.
// ─────────────────────────────────────────────────────────────────────────

#[cfg(windows)]
enum RecCmd {
    Arm {
        output_path: String,
        width: u32,
        height: u32,
        fps: u32,
    },
    Save {
        path: String,
        /// (8.4.0) Stretch to keep (real time); the rest is trimmed.
        keep: Option<(std::time::SystemTime, std::time::SystemTime)>,
        /// Clip duration if it was trimmed.
        reply: tokio::sync::oneshot::Sender<Result<Option<f64>, String>>,
    },
    Stop,
}

/// Dedicated thread that owns the capture session. It receives commands over a
/// sync channel; isolating the session here avoids `Send`/COM trouble with tokio.
///
/// (v6.2.17) With the new engine there is NO replay buffer in RAM: `Arm` starts
/// recording TO DISK to a temp file; `Save` finalizes the container and renames it
/// as a clip (it covers the whole final approach); `Stop` discards and deletes.
/// (v8.3.2) In-app notice inside SimFleet (toast): the user chose to be told
/// about recording failures only in the app. `kind`: "error" | "folder".
#[cfg(windows)]
fn notify(app: &tauri::AppHandle, kind: &str, message: String) {
    use tauri::Emitter;
    let _ = app.emit(
        "recorder://notice",
        serde_json::json!({ "kind": kind, "message": message }),
    );
}

#[cfg(windows)]
fn recorder_thread(rx: std::sync::mpsc::Receiver<RecCmd>, app: tauri::AppHandle) {
    let mut session: Option<capture_engine::CaptureSession> = None;
    loop {
        // (v7.4.2) We wake up every second for the "0 frames" watchdog.
        let cmd = match rx.recv_timeout(std::time::Duration::from_secs(1)) {
            Ok(cmd) => cmd,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if let Some(e) = session.as_mut().and_then(|s| s.watchdog()) {
                    notify(&app, "error", e);
                }
                continue;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        match cmd {
            RecCmd::Arm {
                output_path,
                width,
                height,
                fps,
            } => {
                if session.is_some() {
                    continue;
                }
                // We only arm if there is no other recording (e.g. a test).
                if !try_acquire_recording() {
                    tracing::warn!(target: "rec", "a recording is already active; not arming the capture");
                    continue;
                }
                let base = temp_path(Path::new(&output_path), "simfleet_buffer.mp4");
                match capture_engine::CaptureSession::start(
                    MSFS_WINDOW,
                    fps,
                    compute_bitrate(width, height, fps),
                    base,
                    true,
                ) {
                    Ok(s) => {
                        tracing::info!(target: "rec", "captura armada (MSFS, {fps} fps, disco)");
                        session = Some(s);
                    }
                    Err(e) => {
                        release_recording();
                        tracing::warn!(target: "rec", "could not arm the capture: {e:#}");
                        notify(&app, "error", format!("{e:#}"));
                    }
                }
            }
            RecCmd::Save { path, keep, reply } => {
                let res = match session.take() {
                    Some(s) => {
                        let reported = s.reported;
                        let r = s
                            .finish_and_save(Path::new(&path), keep)
                            .map_err(|e| format!("{e:#}"));
                        release_recording();
                        // (v7.4.2) Before, "clip saved" was ALWAYS logged,
                        // also when the save failed.
                        match &r {
                            Ok(_) => tracing::info!(target: "rec", "clip saved: {path}"),
                            // (v8.3.2) If the watchdog already reported the reason, do not repeat.
                            Err(e) if !reported => notify(&app, "error", e.clone()),
                            Err(_) => {}
                        }
                        r
                    }
                    None => Err("recorder no armado".to_string()),
                };
                let _ = reply.send(res);
            }
            RecCmd::Stop => {
                if let Some(s) = session.take() {
                    s.abort();
                    release_recording();
                    tracing::info!(target: "rec", "capture stopped (no clip)");
                }
            }
        }
    }
}

#[cfg(windows)]
pub fn spawn_controller(pool: SqlitePool, app: tauri::AppHandle, data_dir: PathBuf) {
    let (tx, rx) = std::sync::mpsc::channel::<RecCmd>();
    let app_rec = app.clone();
    let _ = std::thread::Builder::new()
        .name("landing-recorder".into())
        .spawn(move || recorder_thread(rx, app_rec));
    tokio::spawn(controller_loop(pool, app, data_dir, tx));
}

#[cfg(windows)]
async fn controller_loop(
    pool: SqlitePool,
    app: tauri::AppHandle,
    data_dir: PathBuf,
    tx: std::sync::mpsc::Sender<RecCmd>,
) {
    use std::time::Duration;
    use tauri::Manager;

    let mut armed = false;
    let mut prev_on_ground = true;
    let mut saved = false;
    // (v6.2.14) Critical RAM bug: the altitude fallback (`alt < 3000`) also
    // holds on the CLIMB after takeoff, so the recorder armed
    // on the way up and ran the WHOLE flight (windows-record 0.1 leaks memory → OOM →
    // crashes the sim). Two defenses:
    //  · `reached_cruise`: we only allow the altitude fallback AFTER
    //    having been high (>6000ft) on this flight, so the climb-out never
    //    triggers it, only the descent back down.
    //  · `armed_at`: cap on armed time; if it has been armed too long (long holding or
    //    a phase that does not transition) we stop it to bound the native leak.
    let mut reached_cruise = false;
    let mut armed_at: Option<std::time::Instant> = None;
    const MAX_ARMED: Duration = Duration::from_secs(12 * 60);
    // (v6.2.16) Fix "save_replay failed: recorder not armed" (seen in the logs
    // ON EVERY landing): `schedule_save` sleeps ~12s after touchdown so
    // the rollout gets into the buffer, but the phase went to taxi_in earlier and
    // the Stop arrived FIRST → the Save found the recorder off
    // and the clip was lost. While a save is pending it is NOT disarmed.
    let mut save_pending_until: Option<std::time::Instant> = None;
    // (8.4.0) The Save goes out at POST_TOUCHDOWN (10 s) after touchdown.
    const SAVE_GRACE: Duration = Duration::from_secs(14);
    // (v8.3.2) Folder where the recording was armed (the configured one or the
    // fallback): the clip is saved THERE. And if no folder was possible, it is not
    // retried (nor re-warned) every second until touching down.
    let mut armed_dir: Option<PathBuf> = None;
    let mut arm_blocked = false;
    // (8.4.0) While armed we look at the state 4 times per second (the watcher
    // refreshes it at ~4 Hz): the touchdown time (the basis of the trim) thus comes out
    // within ±0.25 s instead of ±1 s. Settings are still read once per second.
    let mut cfg = load_config(&pool, &data_dir).await;
    let mut cfg_at = std::time::Instant::now();
    // Clips from old versions: their manifest moves to the index (once).
    migrate_legacy_manifests(&data_dir, &clip_dirs(&cfg.output_path));

    loop {
        let tick = if armed { Duration::from_millis(250) } else { Duration::from_secs(1) };
        tokio::time::sleep(tick).await;

        if cfg_at.elapsed() >= Duration::from_secs(1) {
            cfg = load_config(&pool, &data_dir).await;
            cfg_at = std::time::Instant::now();
        }

        let status = match app.try_state::<crate::simconnect_watcher::SharedState>() {
            Some(s) => s.lock().await.status.clone(),
            None => continue,
        };
        // Is there a clip save in flight? (it blocks any disarm)
        let save_pending =
            save_pending_until.map_or(false, |t| std::time::Instant::now() < t);
        if !save_pending {
            save_pending_until = None;
        }
        if !status.sim_running {
            if armed && !save_pending {
                let _ = tx.send(RecCmd::Stop);
                armed = false;
                armed_at = None;
                saved = false;
                crate::diagnostics::note_recorder_armed(false);
            }
            prev_on_ground = true;
            reached_cruise = false;
            continue;
        }

        let phase = status.phase_label.clone().unwrap_or_default();
        let on_ground = status.on_ground.unwrap_or(true);
        // Marks that the aircraft really climbed (this flight): it distinguishes the
        // descent back down from the initial climb-out. Reset on touching ground.
        if status.current_alt_ft.map_or(false, |a| a > 6_000) {
            reached_cruise = true;
        }
        if on_ground {
            reached_cruise = false;
            arm_blocked = false;
        }
        // (v6.1 perf · v6.2.14) We arm AS LATE as possible: only on a real
        // approach. The watcher's "approach"/"descent" phase is by HEIGHT ABOVE
        // GROUND. The MSL altitude fallback (<3000ft) ONLY applies if we have already been
        // at cruise (`reached_cruise`) and are NOT in the climb phase, so
        // passing through 3000ft after takeoff never arms the recorder.
        let descending_phase = matches!(phase.as_str(), "approach" | "descent");
        let climb_phase = matches!(phase.as_str(), "takeoff" | "climbing" | "cruise");
        let approaching = descending_phase
            || (!on_ground
                && reached_cruise
                && !climb_phase
                && status.current_alt_ft.map_or(false, |a| a < 3_000));

        // (v7.4.2) In the test environment the main instance has
        // priority over the sim capture (see `main_instance_recording`).
        let yield_to_main = crate::test_env::is_active() && main_instance_recording();

        // ── Recording (only if enabled) ──
        if cfg.enabled {
            if armed && !save_pending && yield_to_main {
                let _ = tx.send(RecCmd::Stop);
                armed = false;
                armed_at = None;
                saved = false;
                crate::diagnostics::note_recorder_armed(false);
                tracing::warn!(target: "rec", "tests: the main instance is recording — yielding the capture");
            }
            // Arm the replay buffer on entering the approach.
            if approaching && !on_ground && !armed && !yield_to_main && !arm_blocked {
                match resolve_output_dir(&cfg.output_path, &data_dir) {
                    Ok((dir, notice)) => {
                        if let Some(n) = notice {
                            notify(&app, "folder", n);
                        }
                        let (w, h) = target_monitor_size(&app, false);
                        let _ = tx.send(RecCmd::Arm {
                            output_path: dir.to_string_lossy().into_owned(),
                            width: w,
                            height: h,
                            // (v6.2.17) 60 fps is back: the new engine (WGC + hardware
                            // encoder) drains to disk, with no RAM buffer to
                            // accumulate. The 30 cap belonged to the old engine (windows-record).
                            fps: cfg.fps.clamp(24, 60) as u32,
                        });
                        armed_dir = Some(dir);
                        armed = true;
                        armed_at = Some(std::time::Instant::now());
                        saved = false;
                        crate::diagnostics::note_recorder_armed(true);
                    }
                    Err(e) => {
                        tracing::warn!(target: "rec", "not arming the capture: {e}");
                        notify(&app, "error", e);
                        arm_blocked = true;
                    }
                }
            }
            // Armed-time cap: if it has been going too long without landing (holding,
            // stuck phase), we stop to free the recorder's memory. It will
            // re-arm on the next tick if we are still on approach.
            if armed
                && !save_pending
                && armed_at.map_or(false, |t| t.elapsed() > MAX_ARMED)
            {
                let _ = tx.send(RecCmd::Stop);
                armed = false;
                armed_at = None;
                saved = false;
                crate::diagnostics::note_recorder_armed(false);
                tracing::warn!(target: "rec", "replay buffer stopped by armed-time limit (anti-leak)");
            }
        } else if armed && !save_pending {
            let _ = tx.send(RecCmd::Stop);
            armed = false;
            armed_at = None;
            saved = false;
            crate::diagnostics::note_recorder_armed(false);
        }

        // ── Touchdown: airborne → on_ground transition ──
        if on_ground && !prev_on_ground {
            // (The OSD is emitted by the watcher instantly; here only recording.)
            // Save the clip if the replay buffer is armed.
            if armed && !saved {
                saved = true;
                // (8.4.0) Touchdown time: the clip is [touchdown − 30 s, touchdown + 10 s].
                let touchdown = std::time::SystemTime::now();
                // The real Save runs at 10 s (rollout): we protect the
                // recording from any Stop until it goes out (SAVE_GRACE).
                save_pending_until = Some(std::time::Instant::now() + SAVE_GRACE);
                // Duration if it could not be trimmed: the whole recording
                // (since it was armed) + the rollout.
                let duration_s = armed_at
                    .map(|t| (t.elapsed() + POST_TOUCHDOWN).as_secs() as i64)
                    .unwrap_or(60);
                let out_dir = armed_dir
                    .clone()
                    .unwrap_or_else(|| PathBuf::from(&cfg.output_path));
                schedule_save(
                    &pool,
                    &tx,
                    &data_dir,
                    &out_dir,
                    touchdown,
                    duration_s,
                    cfg.max_clips,
                    status.destination_icao.clone(),
                    status.destination_name.clone(),
                    status.aircraft_icao.clone(),
                );
            }
        }

        // Disarm the recording after reaching the ground (taxi/parking), but
        // NEVER while the clip save is still pending (v6.2.16).
        if armed
            && !save_pending
            && on_ground
            && matches!(phase.as_str(), "taxi_in" | "parking" | "deboarding")
        {
            let _ = tx.send(RecCmd::Stop);
            armed = false;
            armed_at = None;
            saved = false;
            crate::diagnostics::note_recorder_armed(false);
        }
        prev_on_ground = on_ground;
    }
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn schedule_save(
    pool: &SqlitePool,
    tx: &std::sync::mpsc::Sender<RecCmd>,
    data_dir: &Path,
    out_dir: &Path,
    touchdown: std::time::SystemTime,
    // Duration of the entire recording (armed→touchdown + rollout): the one that
    // remains if the trim fails.
    clip_seconds: i64,
    max_clips: i64,
    dest_icao: Option<String>,
    dest_name: Option<String>,
    aircraft_icao: Option<String>,
) {
    use std::time::Duration;
    let pool = pool.clone();
    let tx = tx.clone();
    let data_dir = data_dir.to_path_buf();
    let out_dir = out_dir.to_path_buf();
    tokio::spawn(async move {
        // (8.4.0) 10 s of rollout after touchdown and it is cut: the clip ends there.
        tokio::time::sleep(POST_TOUCHDOWN).await;
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let path = out_dir
            .join(format!("simfleet_landing_{millis}.mp4"))
            .to_string_lossy()
            .into_owned();
        let (rtx, rrx) = tokio::sync::oneshot::channel();
        let keep = Some((
            touchdown.checked_sub(PRE_TOUCHDOWN).unwrap_or(touchdown),
            touchdown + POST_TOUCHDOWN,
        ));
        if tx.send(RecCmd::Save { path: path.clone(), keep, reply: rtx }).is_err() {
            return;
        }
        match rrx.await {
            Ok(Ok(trimmed)) => {
                // A clip without video frames (the sim hung while recording) is
                // not kept; a partial first audio packet is fixed so the
                // webview can play it.
                let (clip_path, backups) = (PathBuf::from(&path), data_dir.join(CLIP_REPAIR_DIR));
                let checked = tokio::task::spawn_blocking(move || crate::clip_repair::check_and_repair(&clip_path, &backups)).await;
                match checked {
                    Ok(Ok(crate::clip_repair::Check::NoVideo)) => {
                        tracing::warn!(target: "rec", "landing clip has no video frames (sim not rendering?) — discarded");
                        let _ = std::fs::remove_file(&path);
                        return;
                    }
                    Ok(Ok(crate::clip_repair::Check::Repaired)) => {
                        tracing::info!(target: "rec", "landing clip: partial first audio packet dropped");
                    }
                    Ok(Ok(crate::clip_repair::Check::Fine)) => {}
                    Ok(Err(e)) => tracing::warn!(target: "rec", "landing clip check failed: {e:#}"),
                    Err(e) => tracing::warn!(target: "rec", "landing clip check failed: {e}"),
                }
                let recorded_at = chrono::Utc::now().to_rfc3339();
                let clip = LandingClip {
                    id: uuid::Uuid::new_v4().to_string(),
                    path,
                    recorded_at,
                    fpm: None,
                    grade: None,
                    airport_icao: dest_icao,
                    airport_name: dest_name,
                    model: aircraft_icao,
                    registration: None,
                    favorite: false,
                    duration_s: trimmed.map_or(clip_seconds, |d| d.round() as i64),
                    is_test: false,
                    flight_id: None,
                };
                let id = clip.id.clone();
                migrate_legacy_manifests(&data_dir, std::slice::from_ref(&out_dir));
                if let Err(e) = add_clip(&data_dir, clip, max_clips) {
                    tracing::warn!(target: "rec", "add_clip failed: {e:#}");
                }
                tracing::info!(target: "rec", "Best Landing saved ({id})");
                // Enrich with metadata from the already finalized flight_log (~20s).
                tokio::time::sleep(Duration::from_secs(20)).await;
                enrich_clip_from_flightlog(&pool, &data_dir, &id).await;
            }
            Ok(Err(e)) => tracing::warn!(target: "rec", "save_replay failed: {e}"),
            Err(_) => tracing::warn!(target: "rec", "recorder did not respond to save"),
        }
    });
}

#[cfg(windows)]
async fn enrich_clip_from_flightlog(pool: &SqlitePool, data_dir: &Path, id: &str) {
    // (8.4.x) The flight that JUST landed: it stays open until the engines are shut down,
    // so it is not filtered by `completed` (before, the PREVIOUS flight was taken
    // and the clip inherited its FPM and its aircraft).
    let row = sqlx::query_as::<
        _,
        (
            i64,
            Option<i64>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        ),
    >(
        "SELECT id, landing_fpm, destination_icao, destination_name, \
                aircraft_model, aircraft_atc_type, aircraft_registration \
         FROM flight_log WHERE status IS NULL OR status != 'partial' ORDER BY started_at DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();
    let Some((flight_id, fpm, dico, dname, model, atc, reg)) = row else {
        return;
    };
    let grade = fpm.map(|f| crate::flight_log::landing_grade(f).to_string());
    let model = model.or(atc);
    let _ = update_clip_meta(data_dir, id, Some(flight_id), fpm, grade, dico, dname, model, reg);
}

#[cfg(not(windows))]
pub fn spawn_controller(_pool: SqlitePool, _app: tauri::AppHandle, _data_dir: PathBuf) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm(frames: &[(i16, i16)]) -> Vec<u8> {
        frames
            .iter()
            .flat_map(|(l, r)| l.to_le_bytes().into_iter().chain(r.to_le_bytes()))
            .collect()
    }

    fn frames(bytes: &[u8]) -> Vec<(i16, i16)> {
        bytes
            .chunks_exact(4)
            .map(|c| (i16::from_le_bytes([c[0], c[1]]), i16::from_le_bytes([c[2], c[3]])))
            .collect()
    }

    #[test]
    fn encoder_rate_only_changes_unsupported_rates() {
        assert_eq!(encoder_sample_rate(48_000), 48_000);
        assert_eq!(encoder_sample_rate(44_100), 44_100);
        assert_eq!(encoder_sample_rate(96_000), 48_000);
        assert_eq!(encoder_sample_rate(192_000), 48_000);
        assert_eq!(encoder_sample_rate(32_000), 48_000);
    }

    #[test]
    fn resampler_halves_96k_across_packets_without_gaps() {
        let mut r = Resampler::new(96_000, 48_000);
        // Ramp 0..2000 split into packets of odd sizes.
        let ramp: Vec<(i16, i16)> = (0..2000).map(|i| (i as i16, -(i as i16))).collect();
        let mut out = Vec::new();
        for chunk in ramp.chunks(333) {
            out.extend(frames(&r.process(&pcm(chunk))));
        }
        // ~half the samples, and the ramp is still continuous (step 2).
        assert!((out.len() as i64 - 1000).abs() <= 1, "len {}", out.len());
        for w in out.windows(2) {
            assert_eq!(w[1].0 - w[0].0, 2);
            assert_eq!(w[1].1, -w[1].0);
        }
    }

    #[test]
    fn resampler_upsamples_32k_to_48k() {
        let mut r = Resampler::new(32_000, 48_000);
        let input: Vec<(i16, i16)> = (0..3200).map(|i| (i as i16, 0)).collect();
        let out = frames(&r.process(&pcm(&input)));
        assert!((out.len() as i64 - 4800).abs() <= 2, "len {}", out.len());
        assert!(out.windows(2).all(|w| w[1].0 >= w[0].0));
    }

    #[test]
    fn output_dir_is_created_when_missing() {
        let base = std::env::temp_dir().join(format!("simfleet-rec-test-{}", std::process::id()));
        let missing = base.join("Videos").join("SimFleet Landings");
        let _ = std::fs::remove_dir_all(&base);
        let (dir, notice) = resolve_output_dir(&missing.to_string_lossy(), &base).unwrap();
        assert_eq!(dir, missing);
        assert!(notice.is_none());
        assert!(dir.is_dir());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn unavailable_output_dir_falls_back_with_notice() {
        // An impossible path: a FILE acts as the parent folder.
        let base = std::env::temp_dir().join(format!("simfleet-rec-fb-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let file = base.join("no-soy-carpeta");
        std::fs::write(&file, b"x").unwrap();
        let bad = file.join("clips");
        let (dir, notice) = resolve_output_dir(&bad.to_string_lossy(), &base).unwrap();
        assert_ne!(dir, bad);
        assert!(dir.is_dir());
        assert!(notice.is_some());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&base);
    }

    fn clip(id: &str, path: &Path, favorite: bool) -> LandingClip {
        LandingClip {
            id: id.into(),
            path: path.to_string_lossy().into_owned(),
            recorded_at: "2026-10-26 12:00:00".into(),
            fpm: Some(-150),
            grade: None,
            airport_icao: Some("KATL".into()),
            airport_name: None,
            model: None,
            registration: None,
            favorite,
            duration_s: 40,
            is_test: false,
            flight_id: None,
        }
    }

    #[test]
    fn legacy_manifests_move_to_the_index_keeping_favorites() {
        let base = std::env::temp_dir().join(format!("simfleet-rec-idx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (data, videos, backup) = (base.join("data"), base.join("videos"), base.join("backup"));
        for d in [&data, &videos, &backup] {
            std::fs::create_dir_all(d).unwrap();
        }
        let (a, b, gone) = (videos.join("a.mp4"), backup.join("b.mp4"), videos.join("gone.mp4"));
        std::fs::write(&a, b"x").unwrap();
        std::fs::write(&b, b"x").unwrap();
        // The index already had "a" WITHOUT favorite; the old manifest has it WITH.
        save_clips(&data, &[clip("a", &a, false)]).unwrap();
        let legacy = |dir: &Path, clips: &[LandingClip]| {
            std::fs::write(dir.join(LEGACY_MANIFEST), serde_json::to_string(clips).unwrap()).unwrap()
        };
        legacy(&videos, &[clip("a", &a, true), clip("gone", &gone, false)]);
        legacy(&backup, &[clip("b", &b, false)]);

        let added = migrate_legacy_manifests(&data, &[videos.clone(), backup.clone()]);
        // "b" is new; "gone" no longer exists on disk and does not come in.
        assert_eq!(added, 2);
        let clips = load_clips(&data);
        assert_eq!(clips.len(), 2);
        assert!(clips.iter().find(|c| c.id == "a").unwrap().favorite);
        assert!(clips.iter().any(|c| c.id == "b"));
        // The old manifests are no longer next to the videos.
        assert!(!videos.join(LEGACY_MANIFEST).exists());
        assert!(!backup.join(LEGACY_MANIFEST).exists());
        // A second pass does nothing.
        assert_eq!(migrate_legacy_manifests(&data, &[videos.clone()]), 0);

        // Favorite and delete on the central index.
        set_favorite(&data, "b", true).unwrap();
        assert!(load_clips(&data).iter().find(|c| c.id == "b").unwrap().favorite);
        delete_clip(&data, "a").unwrap();
        assert!(!a.exists());
        assert_eq!(load_clips(&data).len(), 1);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn unreadable_legacy_manifest_is_left_alone() {
        let base = std::env::temp_dir().join(format!("simfleet-rec-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (data, videos) = (base.join("data"), base.join("videos"));
        std::fs::create_dir_all(&videos).unwrap();
        std::fs::write(videos.join(LEGACY_MANIFEST), b"{ no es json").unwrap();
        assert_eq!(migrate_legacy_manifests(&data, &[videos.clone()]), 0);
        assert!(videos.join(LEGACY_MANIFEST).exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(windows)]
    #[test]
    fn hidden_flag_round_trips() {
        let f = std::env::temp_dir().join(format!("simfleet-rec-hidden-{}.mp4", std::process::id()));
        std::fs::write(&f, b"x").unwrap();
        let hidden = |p: &Path| {
            use std::os::windows::fs::MetadataExt;
            std::fs::metadata(p).unwrap().file_attributes() & 0x2 != 0
        };
        set_hidden(&f, true);
        assert!(hidden(&f));
        set_hidden(&f, false);
        assert!(!hidden(&f));
        std::fs::remove_file(&f).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn videos_dir_is_expanded() {
        let v = videos_dir().expect("videos dir");
        assert!(!v.to_string_lossy().contains('%'));
        assert!(v.is_absolute());
    }
}
