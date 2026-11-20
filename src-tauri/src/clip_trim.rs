//! (8.4.0) Landing clip trimming to [touch − 30 s, touch + 10 s].
//!
//! The capture records the whole approach to disk (from when it is armed) and on
//! saving we keep only that stretch. Copying the samples as is doesn't
//! work: Windows' hardware H.264 encoder emits ONE single keyframe at the
//! start (measured in a real clip: 1 IDR and 9,421 P frames in 314 s), so
//! the video can only be decoded from second 0. That is why the
//! stretch is re-encoded with Windows' `MediaTranscoder` (the same stack
//! that records, by hardware and at the same bitrate): it cuts at the exact frame and
//! takes ~10 s for a 5 min approach (decodes from the start at
//! ~30× real time and encodes only the clip's 40 s).
#![cfg(windows)]

use std::path::Path;

use anyhow::{anyhow, bail, Context};
use windows::core::HSTRING;
use windows::Foundation::TimeSpan;
use windows::Media::MediaProperties::{MediaEncodingProfile, VideoEncodingQuality};
use windows::Media::Transcoding::MediaTranscoder;
use windows::Storage::StorageFile;

/// `TimeSpan` units (100 ns) per second.
const TICKS: f64 = 10_000_000.0;
/// Below this it isn't worth trimming (or re-encoding).
const SLACK_S: f64 = 0.5;

/// What has to be cut from a `total_s` recording to keep
/// [`from_s`, `to_s`]: `(start, end)` in seconds, `None` at each end
/// that doesn't need touching. `None` overall = the recording already is the stretch.
fn cut(from_s: f64, to_s: f64, total_s: f64) -> Option<(Option<f64>, Option<f64>)> {
    let start = (from_s > SLACK_S && from_s < total_s).then_some(from_s);
    let stop = (to_s < total_s - SLACK_S && to_s > from_s.max(0.0)).then_some(to_s);
    (start.is_some() || stop.is_some()).then_some((start, stop))
}

/// `StorageFile` of a local path (WinRT doesn't accept the `\\?\` prefix).
pub(crate) fn storage_file(path: &Path) -> anyhow::Result<StorageFile> {
    let abs = std::fs::canonicalize(path).with_context(|| format!("{}", path.display()))?;
    let s = abs.to_string_lossy();
    let plain = match s.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => s.strip_prefix(r"\\?\").unwrap_or(&s).to_string(),
    };
    StorageFile::GetFileFromPathAsync(&HSTRING::from(plain))
        .and_then(|op| op.get())
        .map_err(|e| anyhow!("{}: {e}", path.display()))
}

/// Video duration according to Windows (file properties).
fn duration_s(file: &StorageFile) -> anyhow::Result<f64> {
    let props = file.Properties()?.GetVideoPropertiesAsync()?.get()?;
    Ok(props.Duration()?.Duration as f64 / TICKS)
}

/// Output profile = the recording's (H.264 + AAC, same dimensions,
/// fps and bitrate), so the trimmed clip looks the same as the original.
fn profile_like(src: &StorageFile) -> anyhow::Result<MediaEncodingProfile> {
    let source = MediaEncodingProfile::CreateFromFileAsync(src)?.get()?;
    let profile = MediaEncodingProfile::CreateMp4(VideoEncodingQuality::HD1080p)?;
    let (sv, v) = (source.Video()?, profile.Video()?);
    v.SetWidth(sv.Width()?)?;
    v.SetHeight(sv.Height()?)?;
    v.SetBitrate(sv.Bitrate()?)?;
    v.FrameRate()?.SetNumerator(sv.FrameRate()?.Numerator()?)?;
    v.FrameRate()?.SetDenominator(sv.FrameRate()?.Denominator()?)?;
    match source.Audio() {
        Ok(sa) => {
            let a = profile.Audio()?;
            a.SetSampleRate(sa.SampleRate()?)?;
            a.SetChannelCount(sa.ChannelCount()?)?;
            if sa.Bitrate()? > 0 {
                a.SetBitrate(sa.Bitrate()?)?;
            }
        }
        // Recording without audio (incompatible device): clip without audio.
        Err(_) => profile.SetAudio(None)?,
    }
    Ok(profile)
}

/// Writes to `dst` the stretch [`from_s`, `to_s`] (seconds from the start of
/// `src`). Returns the clip's duration, or `None` if the recording already was
/// the requested stretch (nothing is written: moving `src` is enough). Blocking.
pub fn trim(src: &Path, dst: &Path, from_s: f64, to_s: f64) -> anyhow::Result<Option<f64>> {
    let source = storage_file(src)?;
    let total = duration_s(&source).context("duración de la grabación")?;
    let Some((start, stop)) = cut(from_s, to_s, total) else {
        return Ok(None);
    };
    let profile = profile_like(&source).context("perfil de la grabación")?;

    std::fs::File::create(dst).with_context(|| format!("crear {}", dst.display()))?;
    let target = storage_file(dst)?;
    let tr = MediaTranscoder::new()?;
    tr.SetHardwareAccelerationEnabled(true)?;
    // Careful: `TrimStopTime` is the END POSITION (not "how much to remove from the end").
    if let Some(s) = start {
        tr.SetTrimStartTime(TimeSpan { Duration: (s * TICKS) as i64 })?;
    }
    if let Some(s) = stop {
        tr.SetTrimStopTime(TimeSpan { Duration: (s * TICKS) as i64 })?;
    }
    let prepared = tr.PrepareFileTranscodeAsync(&source, &target, &profile)?.get()?;
    if !prepared.CanTranscode()? {
        bail!("Windows no puede recortar el clip ({:?})", prepared.FailureReason()?);
    }
    prepared.TranscodeAsync()?.get()?;

    let expected = stop.unwrap_or(total) - start.unwrap_or(0.0);
    Ok(Some(duration_s(&target).unwrap_or(expected)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_only_what_is_outside_the_window() {
        // 5 min approach: touch at 302 s → [272, 312] of 314.
        assert_eq!(cut(272.0, 312.0, 314.0), Some((Some(272.0), Some(312.0))));
        // Armed late (touch at 20 s): there are no 30 s before → only the end.
        assert_eq!(cut(-10.0, 30.0, 33.0), Some((None, Some(30.0))));
        // The end is already within the margin: only the start.
        assert_eq!(cut(100.0, 140.0, 140.2), Some((Some(100.0), None)));
        // The recording already is the stretch: nothing to do.
        assert_eq!(cut(0.2, 40.0, 40.1), None);
        // Window outside the recording (odd clock): nothing to cut.
        assert_eq!(cut(500.0, 540.0, 300.0), None);
    }

    /// Manual trim of a real clip (it only READS it; writes to `CLIP_OUT`):
    /// `CLIP=<mp4> CLIP_OUT=<mp4> CLIP_FROM=272 CLIP_TO=312 cargo test --lib
    /// clip_trim_probe -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn clip_trim_probe() {
        let src = std::path::PathBuf::from(std::env::var("CLIP").expect("CLIP"));
        let out = std::path::PathBuf::from(std::env::var("CLIP_OUT").expect("CLIP_OUT"));
        let num = |k: &str| std::env::var(k).ok().and_then(|s| s.parse::<f64>().ok());
        let from = num("CLIP_FROM").unwrap_or(10.0);
        let to = num("CLIP_TO").unwrap_or(from + 40.0);
        let t0 = std::time::Instant::now();
        let d = trim(&src, &out, from, to).unwrap();
        eprintln!("recorte {from}..{to} → {d:?} s en {:?}", t0.elapsed());
    }
}
