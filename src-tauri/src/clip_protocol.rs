//! `clip://` — serves landing videos to the webview with HTTP range support.
//!
//! The built-in asset protocol answers every range with at most ~1 MB. For a
//! video larger than roughly 30 MB, WebView2 stopped after that first answer
//! and the player stayed black (MEDIA_ERR_SRC_NOT_SUPPORTED), while smaller
//! clips played. This handler answers ranges with bigger chunks.
//!
//! It serves only files the asset-protocol scope already allows (each clip is
//! granted when the clip list is read), so it opens nothing new.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

use tauri::http::{header, Request, Response, StatusCode};
use tauri::{Manager, Runtime, UriSchemeContext, UriSchemeResponder};

pub const SCHEME: &str = "clip";

/// Largest chunk sent for one range request.
const MAX_CHUNK: u64 = 8 * 1024 * 1024;

pub fn handle<R: Runtime>(ctx: UriSchemeContext<'_, R>, request: Request<Vec<u8>>, responder: UriSchemeResponder) {
    let app = ctx.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let response = respond(&app, &request).unwrap_or_else(|e| {
            tracing::warn!(target: "rec", "clip protocol: {e:#}");
            status(StatusCode::INTERNAL_SERVER_ERROR)
        });
        responder.respond(response);
    });
}

fn status(code: StatusCode) -> Response<Vec<u8>> {
    Response::builder().status(code).body(Vec::new()).unwrap()
}

fn respond<R: Runtime>(app: &tauri::AppHandle<R>, request: &Request<Vec<u8>>) -> anyhow::Result<Response<Vec<u8>>> {
    let raw = request.uri().path().trim_start_matches('/');
    let path = PathBuf::from(urlencoding::decode(raw)?.into_owned());
    if path.as_os_str().is_empty() || !app.asset_protocol_scope().is_allowed(&path) {
        return Ok(status(StatusCode::FORBIDDEN));
    }
    let mut file = match File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(status(StatusCode::NOT_FOUND)),
        Err(e) => return Err(e.into()),
    };
    let len = file.metadata()?.len();
    let range = request.headers().get(header::RANGE).and_then(|v| v.to_str().ok());
    let mut builder = Response::builder()
        .header(header::CONTENT_TYPE, mime_of(&path))
        .header(header::ACCEPT_RANGES, "bytes");
    if let Some(origin) = request.headers().get(header::ORIGIN) {
        builder = builder
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin)
            .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, "content-range");
    }
    let Some(range) = range else {
        // A whole-file request (no range): only its size, the player then asks by range.
        if request.method() == tauri::http::Method::HEAD || len > MAX_CHUNK {
            let (start, end) = (0, len.min(MAX_CHUNK).saturating_sub(1));
            if request.method() == tauri::http::Method::HEAD {
                return Ok(builder.header(header::CONTENT_LENGTH, len).body(Vec::new())?);
            }
            let body = read_range(&mut file, start, end)?;
            return Ok(builder
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"))
                .body(body)?);
        }
        let body = read_range(&mut file, 0, len.saturating_sub(1))?;
        return Ok(builder.body(body)?);
    };
    let Some((start, end)) = parse_range(range, len) else {
        return Ok(Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{len}"))
            .body(Vec::new())?);
    };
    let end = end.min(start + MAX_CHUNK - 1);
    let body = read_range(&mut file, start, end)?;
    Ok(builder
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"))
        .body(body)?)
}

fn read_range(file: &mut File, start: u64, end: u64) -> std::io::Result<Vec<u8>> {
    if end < start {
        return Ok(Vec::new());
    }
    let mut buf = Vec::with_capacity((end - start + 1) as usize);
    file.seek(SeekFrom::Start(start))?;
    file.take(end - start + 1).read_to_end(&mut buf)?;
    Ok(buf)
}

/// One `bytes=` range (`a-b`, `a-` or `-n`), clamped to the file. Several
/// ranges are not used by media players; the first one is served.
fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = spec.split_once('-')?;
    if len == 0 {
        return None;
    }
    let (start, end) = match (a.trim(), b.trim()) {
        ("", n) => {
            let n: u64 = n.parse().ok()?;
            (len.saturating_sub(n), len - 1)
        }
        (a, "") => (a.parse().ok()?, len - 1),
        (a, b) => (a.parse().ok()?, b.parse::<u64>().ok()?.min(len - 1)),
    };
    (start <= end && start < len).then_some((start, end))
}

fn mime_of(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("mp4") | Some("m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mkv") => "video/x-matroska",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::parse_range;

    #[test]
    fn ranges_are_clamped_to_the_file() {
        assert_eq!(parse_range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(parse_range("bytes=90-500", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=0-9, 20-29", 100), Some((0, 9)), "the first of several");
        assert_eq!(parse_range("bytes=100-", 100), None);
        assert_eq!(parse_range("bytes=5-1", 100), None);
        assert_eq!(parse_range("items=0-1", 100), None);
        assert_eq!(parse_range("bytes=0-", 0), None);
    }
}
