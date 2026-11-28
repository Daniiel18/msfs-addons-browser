//! Landing clips the webview can't play, found and fixed.
//!
//! Windows' trimming (`clip_trim`) sometimes starts the audio track with a
//! partial AAC packet (848 or 314 samples instead of 1,024). Windows' own
//! player skips it, but WebView2 fails on it ("Failed to send audio packet
//! for decoding") and the whole clip stays black. Dropping that packet from
//! the sample tables fixes it; the media data is not touched.
//!
//! Only the `moov` box is rewritten, and only when it is the file's last box
//! (as Media Foundation writes it): the new one goes where the old one was
//! and the file is cut after it. The old `moov` is kept in `backup_dir`.
//!
//! A clip whose video track has no frames (recorded while the sim hung) can't
//! be fixed: it is reported as [`Check::NoVideo`].

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use anyhow::{bail, Context, Result};

/// Samples in one AAC frame: a shorter first packet is a partial one.
const AAC_FRAME: u32 = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// Plays as it is (or isn't a file this module understands).
    Fine,
    /// The partial first audio packet was dropped.
    Repaired,
    /// No video frames: nothing to play.
    NoVideo,
}

/// Checks a clip and fixes it when its first audio packet is partial.
pub fn check_and_repair(path: &Path, backup_dir: &Path) -> Result<Check> {
    let mut file = OpenOptions::new().read(true).write(true).open(path).with_context(|| path.display().to_string())?;
    let len = file.metadata()?.len();
    let Some((moov_at, moov_len)) = last_moov(&mut file, len)? else {
        return Ok(Check::Fine);
    };
    let mut moov = vec![0u8; moov_len as usize];
    file.seek(SeekFrom::Start(moov_at))?;
    file.read_exact(&mut moov)?;
    let mut tree = parse(&moov[8..])?;
    if video_samples(&tree) == Some(0) {
        return Ok(Check::NoVideo);
    }
    if !drop_partial_audio_head(&mut tree)? {
        return Ok(Check::Fine);
    }
    let fixed = serialize_box(b"moov", &tree);
    std::fs::create_dir_all(backup_dir)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let backup = backup_dir.join(format!("{name}.moov"));
    if !backup.exists() {
        std::fs::write(&backup, &moov)?;
    }
    file.seek(SeekFrom::Start(moov_at))?;
    file.write_all(&fixed)?;
    file.set_len(moov_at + fixed.len() as u64)?;
    file.sync_all()?;
    Ok(Check::Repaired)
}

/// Offset and size of the `moov` box when it is the file's last top-level box.
fn last_moov(file: &mut File, len: u64) -> Result<Option<(u64, u64)>> {
    let mut at = 0u64;
    let mut last = None;
    while at + 8 <= len {
        let mut head = [0u8; 16];
        file.seek(SeekFrom::Start(at))?;
        let n = file.read(&mut head)?;
        if n < 8 {
            break;
        }
        let mut size = u32::from_be_bytes(head[0..4].try_into().unwrap()) as u64;
        if size == 1 && n >= 16 {
            size = u64::from_be_bytes(head[8..16].try_into().unwrap());
        } else if size == 0 {
            size = len - at;
        }
        if size < 8 {
            return Ok(None);
        }
        last = Some((&head[4..8] == b"moov", at, size));
        at += size;
    }
    Ok(match last {
        Some((true, at_, size)) if at_ + size == len && size < 64 * 1024 * 1024 => Some((at_, size)),
        _ => None,
    })
}

// ------------------------------------------------------------------ box tree

#[derive(Debug, Clone)]
struct Node {
    kind: [u8; 4],
    body: Body,
}

#[derive(Debug, Clone)]
enum Body {
    Leaf(Vec<u8>),
    Kids(Vec<Node>),
}

const CONTAINERS: [&[u8; 4]; 7] = [b"moov", b"trak", b"mdia", b"minf", b"stbl", b"edts", b"dinf"];

fn parse(mut b: &[u8]) -> Result<Vec<Node>> {
    let mut out = Vec::new();
    while b.len() >= 8 {
        let size = u32::from_be_bytes(b[0..4].try_into().unwrap()) as usize;
        if size < 8 || size > b.len() {
            bail!("bad box size");
        }
        let kind: [u8; 4] = b[4..8].try_into().unwrap();
        let inner = &b[8..size];
        let body = if CONTAINERS.contains(&&kind) { Body::Kids(parse(inner)?) } else { Body::Leaf(inner.to_vec()) };
        out.push(Node { kind, body });
        b = &b[size..];
    }
    Ok(out)
}

fn serialize_box(kind: &[u8; 4], kids: &[Node]) -> Vec<u8> {
    let mut body = Vec::new();
    for k in kids {
        body.extend(serialize_node(k));
    }
    let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend(body);
    out
}

fn serialize_node(n: &Node) -> Vec<u8> {
    match &n.body {
        Body::Kids(k) => serialize_box(&n.kind, k),
        Body::Leaf(b) => {
            let mut out = ((b.len() + 8) as u32).to_be_bytes().to_vec();
            out.extend_from_slice(&n.kind);
            out.extend_from_slice(b);
            out
        }
    }
}

fn kids(n: &Node) -> &[Node] {
    match &n.body {
        Body::Kids(k) => k,
        Body::Leaf(_) => &[],
    }
}

fn kids_mut(n: &mut Node) -> &mut [Node] {
    match &mut n.body {
        Body::Kids(k) => k,
        Body::Leaf(_) => &mut [],
    }
}

fn child<'a>(n: &'a Node, kind: &[u8; 4]) -> Option<&'a Node> {
    kids(n).iter().find(|k| &k.kind == kind)
}

fn leaf<'a>(n: &'a Node, kind: &[u8; 4]) -> Option<&'a [u8]> {
    match &child(n, kind)?.body {
        Body::Leaf(b) => Some(b),
        Body::Kids(_) => None,
    }
}

fn leaf_mut<'a>(n: &'a mut Node, kind: &[u8; 4]) -> Option<&'a mut Vec<u8>> {
    match &mut kids_mut(n).iter_mut().find(|k| &k.kind == kind)?.body {
        Body::Leaf(b) => Some(b),
        Body::Kids(_) => None,
    }
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The `stbl` of the first track whose handler is `handler`.
fn stbl_of<'a>(tree: &'a [Node], handler: &[u8; 4]) -> Option<&'a Node> {
    tree.iter().filter(|n| &n.kind == b"trak").find_map(|trak| {
        let mdia = child(trak, b"mdia")?;
        (leaf(mdia, b"hdlr")?.get(8..12)? == handler).then(|| child(child(mdia, b"minf")?, b"stbl"))?
    })
}

fn stbl_of_mut<'a>(tree: &'a mut [Node], handler: &[u8; 4]) -> Option<&'a mut Node> {
    let idx = tree.iter().position(|n| {
        &n.kind == b"trak"
            && child(n, b"mdia").and_then(|m| leaf(m, b"hdlr")).and_then(|h| h.get(8..12)) == Some(&handler[..])
    })?;
    let mdia = kids_mut(&mut tree[idx]).iter_mut().find(|k| &k.kind == b"mdia")?;
    let minf = kids_mut(mdia).iter_mut().find(|k| &k.kind == b"minf")?;
    kids_mut(minf).iter_mut().find(|k| &k.kind == b"stbl")
}

/// Frames in the video track (`None` without one).
fn video_samples(tree: &[Node]) -> Option<u32> {
    be32(leaf(stbl_of(tree, b"vide")?, b"stsz")?, 8)
}

/// Drops the audio track's first sample when it is a partial AAC packet.
/// `false` when there is nothing to do or the layout isn't the expected one.
fn drop_partial_audio_head(tree: &mut [Node]) -> Result<bool> {
    let Some(stbl) = stbl_of_mut(tree, b"soun") else { return Ok(false) };
    // stts: (count, delta) entries.
    let Some(stts) = leaf(stbl, b"stts").map(<[u8]>::to_vec) else { return Ok(false) };
    let (Some(n_stts), Some(count0), Some(delta0)) = (be32(&stts, 4), be32(&stts, 8), be32(&stts, 12)) else {
        return Ok(false);
    };
    if n_stts == 0 || delta0 >= AAC_FRAME {
        return Ok(false);
    }
    // stsz: per-sample sizes only (a fixed size isn't what Media Foundation writes).
    let Some(stsz) = leaf(stbl, b"stsz").map(<[u8]>::to_vec) else { return Ok(false) };
    let (Some(fixed), Some(n_samples), Some(size0)) = (be32(&stsz, 4), be32(&stsz, 8), be32(&stsz, 12)) else {
        return Ok(false);
    };
    if fixed != 0 || n_samples < 2 {
        return Ok(false);
    }
    // stsc: (first_chunk, samples_per_chunk, desc) entries.
    let Some(stsc) = leaf(stbl, b"stsc").map(<[u8]>::to_vec) else { return Ok(false) };
    let n_stsc = be32(&stsc, 4).unwrap_or(0) as usize;
    let entries: Vec<(u32, u32, u32)> = (0..n_stsc)
        .filter_map(|i| Some((be32(&stsc, 8 + 12 * i)?, be32(&stsc, 12 + 12 * i)?, be32(&stsc, 16 + 12 * i)?)))
        .collect();
    let Some(&(1, per_chunk, desc)) = entries.first() else { return Ok(false) };
    if per_chunk < 2 {
        // One sample per chunk would need the chunk list renumbered.
        return Ok(false);
    }
    let co64 = leaf(stbl, b"co64").is_some();
    if !co64 && leaf(stbl, b"stco").is_none() {
        return Ok(false);
    }

    // stsz without the first size.
    let mut new_stsz = stsz[..8].to_vec();
    new_stsz.extend((n_samples - 1).to_be_bytes());
    new_stsz.extend_from_slice(&stsz[16..]);
    // stts without the first sample.
    let mut new_stts = stts[..4].to_vec();
    if count0 == 1 {
        new_stts.extend((n_stts - 1).to_be_bytes());
        new_stts.extend_from_slice(&stts[16..]);
    } else {
        new_stts.extend(n_stts.to_be_bytes());
        new_stts.extend((count0 - 1).to_be_bytes());
        new_stts.extend(delta0.to_be_bytes());
        new_stts.extend_from_slice(&stts[16..]);
    }
    // stsc: the first chunk holds one sample less.
    let mut new_entries = vec![(1, per_chunk - 1, desc)];
    if entries.get(1).map(|e| e.0) != Some(2) {
        new_entries.push((2, per_chunk, desc));
    }
    new_entries.extend_from_slice(&entries[1..]);
    let mut new_stsc = stsc[..4].to_vec();
    new_stsc.extend((new_entries.len() as u32).to_be_bytes());
    for (a, b, c) in new_entries {
        new_stsc.extend(a.to_be_bytes());
        new_stsc.extend(b.to_be_bytes());
        new_stsc.extend(c.to_be_bytes());
    }

    *leaf_mut(stbl, b"stsz").unwrap() = new_stsz;
    *leaf_mut(stbl, b"stts").unwrap() = new_stts;
    *leaf_mut(stbl, b"stsc").unwrap() = new_stsc;
    // The first chunk now starts after the dropped sample.
    if co64 {
        let b = leaf_mut(stbl, b"co64").unwrap();
        let v = u64::from_be_bytes(b[8..16].try_into()?) + u64::from(size0);
        b[8..16].copy_from_slice(&v.to_be_bytes());
    } else {
        let b = leaf_mut(stbl, b"stco").unwrap();
        let v = u32::from_be_bytes(b[8..12].try_into()?).checked_add(size0).context("chunk offset")?;
        b[8..12].copy_from_slice(&v.to_be_bytes());
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(body);
        v
    }

    fn words(w: &[u32]) -> Vec<u8> {
        w.iter().flat_map(|x| x.to_be_bytes()).collect()
    }

    fn trak(handler: &[u8; 4], stbl: Vec<u8>) -> Vec<u8> {
        let mut hdlr = vec![0u8; 8];
        hdlr.extend_from_slice(handler);
        hdlr.extend([0u8; 13]);
        let minf = bx(b"minf", &stbl);
        let mdia = bx(b"mdia", &[bx(b"hdlr", &hdlr), minf].concat());
        bx(b"trak", &mdia)
    }

    /// ftyp + mdat (4 audio samples of 10 bytes, in 2 chunks) + moov.
    fn clip(first_delta: u32, video_frames: u32) -> Vec<u8> {
        let ftyp = bx(b"ftyp", b"mp42\0\0\0\0");
        let mdat = bx(b"mdat", &[7u8; 40]);
        let data_at = (ftyp.len() + 8) as u32;
        let video = bx(b"stbl", &bx(b"stsz", &words(&[0, 0, video_frames])));
        let audio = bx(
            b"stbl",
            &[
                bx(b"stts", &words(&[0, 2, 1, first_delta, 3, 1024])),
                bx(b"stsc", &words(&[0, 1, 1, 2, 1])),
                bx(b"stsz", &words(&[0, 0, 4, 10, 10, 10, 10])),
                bx(b"stco", &words(&[0, 2, data_at, data_at + 20])),
            ]
            .concat(),
        );
        let moov = bx(b"moov", &[trak(b"vide", video), trak(b"soun", audio)].concat());
        [ftyp, mdat, moov].concat()
    }

    fn audio_tables(path: &Path) -> (Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>) {
        let raw = std::fs::read(path).unwrap();
        let mut f = File::open(path).unwrap();
        let (at, len) = last_moov(&mut f, raw.len() as u64).unwrap().unwrap();
        let tree = parse(&raw[at as usize + 8..(at + len) as usize]).unwrap();
        let stbl = stbl_of(&tree, b"soun").unwrap();
        let get = |k: &[u8; 4]| leaf(stbl, k).unwrap().to_vec();
        (get(b"stts"), get(b"stsc"), get(b"stsz"), get(b"stco"))
    }

    #[test]
    fn a_partial_first_audio_packet_is_dropped() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("c.mp4");
        std::fs::write(&p, clip(848, 30)).unwrap();
        assert_eq!(check_and_repair(&p, &tmp.path().join("bak")).unwrap(), Check::Repaired);
        let (stts, stsc, stsz, stco) = audio_tables(&p);
        assert_eq!(stts, words(&[0, 1, 3, 1024]));
        assert_eq!(stsc, words(&[0, 2, 1, 1, 1, 2, 2, 1]), "chunk 1 keeps one sample, the rest two");
        assert_eq!(stsz, words(&[0, 0, 3, 10, 10, 10]));
        assert_eq!(stco, words(&[0, 2, 34, 44]), "the first chunk starts after the dropped sample");
        assert!(tmp.path().join("bak/c.mp4.moov").exists(), "the old moov is kept");
        assert_eq!(check_and_repair(&p, &tmp.path().join("bak")).unwrap(), Check::Fine, "only once");
        assert_eq!(&std::fs::read(&p).unwrap()[..64], &clip(848, 30)[..64], "media data untouched");
    }

    #[test]
    fn a_normal_clip_and_one_without_video() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("c.mp4");
        std::fs::write(&p, clip(1024, 30)).unwrap();
        assert_eq!(check_and_repair(&p, tmp.path()).unwrap(), Check::Fine);
        assert_eq!(std::fs::read(&p).unwrap(), clip(1024, 30), "untouched");
        std::fs::write(&p, clip(848, 0)).unwrap();
        assert_eq!(check_and_repair(&p, tmp.path()).unwrap(), Check::NoVideo);
        std::fs::write(&p, b"not a video").unwrap();
        assert_eq!(check_and_repair(&p, tmp.path()).unwrap(), Check::Fine);
    }
}
