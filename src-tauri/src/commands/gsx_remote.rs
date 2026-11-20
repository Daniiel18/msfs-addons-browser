//! (v6.2.38) Remote GSX: GSX Pro can expose its state on the LAN via
//! HTTP on port 8744, but the IP changes. That is why we DISCOVER it by
//! probing: we try the last good IP and, if it fails, we scan the local
//! /24 subnet looking for who answers on 8744. From there we get the state
//! (phase: boarding/deboarding/…) and the percentage to show it on top.
//!
//! The port is fixed (8744). The response FORMAT is resolved by
//! probing: we try to parse JSON with common field names and, if not,
//! we return the raw one (`raw`) so the parser can be tuned with a
//! real sample.

use std::sync::Mutex;
use std::time::Duration;

use futures_util::{stream, StreamExt};
use once_cell::sync::Lazy;
use serde::Serialize;

const GSX_PORT: u16 = 8744;

/// Last IP where we found GSX: it is tried first to avoid rescanning.
static LAST_HOST: Lazy<Mutex<Option<String>>> = Lazy::new(|| Mutex::new(None));

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GsxRemoteStatus {
    /// Did any host answer on 8744?
    pub connected: bool,
    /// IP:port where it answered.
    pub host: Option<String>,
    /// Detected phase/state (boarding, deboarding, pushback, …).
    pub status: Option<String>,
    /// Percentage 0..100 if it could be extracted.
    pub percent: Option<i64>,
    /// Raw body (trimmed), to tune the parser with real data.
    pub raw: Option<String>,
}

/// IPv4 IP of the LAN interface (UDP connect trick: it sends nothing).
fn local_ipv4() -> Option<[u8; 4]> {
    let sock = std::net::UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    sock.connect(("8.8.8.8", 80)).ok()?;
    match sock.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(v4) => Some(v4.octets()),
        _ => None,
    }
}

/// Is anything listening on `ip:8744`? TCP connect with a short timeout.
async fn port_open(ip: String) -> Option<String> {
    let addr = format!("{ip}:{GSX_PORT}");
    match tokio::time::timeout(
        Duration::from_millis(350),
        tokio::net::TcpStream::connect(&addr),
    )
    .await
    {
        Ok(Ok(_)) => Some(ip),
        _ => None,
    }
}

/// Scans the local /24 looking for the first host with 8744 open.
async fn discover_host() -> Option<String> {
    let octets = local_ipv4()?;
    let base = [octets[0], octets[1], octets[2]];
    let candidates: Vec<String> =
        (1..=254u16).map(|h| format!("{}.{}.{}.{}", base[0], base[1], base[2], h)).collect();
    // `collect` does not require `Unpin` (unlike `next`), and with 64 in
    // parallel and a 350ms timeout the sweep takes ~1-1.5 s.
    let results: Vec<Option<String>> = stream::iter(candidates)
        .map(port_open)
        .buffer_unordered(64)
        .collect()
        .await;
    results.into_iter().flatten().next()
}

/// Downloads GSX's state from `ip` trying common routes.
async fn fetch_status(client: &reqwest::Client, ip: &str) -> Option<GsxRemoteStatus> {
    for path in ["/", "/status", "/api/status", "/gsx", "/state"] {
        let url = format!("http://{ip}:{GSX_PORT}{path}");
        let resp = client
            .get(&url)
            .timeout(Duration::from_millis(1500))
            .send()
            .await;
        let Ok(resp) = resp else { continue };
        if !resp.status().is_success() {
            continue;
        }
        let body = resp.text().await.unwrap_or_default();
        if body.trim().is_empty() {
            continue;
        }
        let (status, percent) = parse_status(&body);
        return Some(GsxRemoteStatus {
            connected: true,
            host: Some(format!("{ip}:{GSX_PORT}")),
            status,
            percent,
            raw: Some(body.chars().take(2000).collect()),
        });
    }
    None
}

/// Best-effort parser: it tries JSON with common field names; if not,
/// it looks for phase keywords and a % number. It will be tuned with real data.
fn parse_status(body: &str) -> (Option<String>, Option<i64>) {
    // 1) JSON.
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        let status = ["status", "state", "phase", "service", "activity"]
            .iter()
            .find_map(|k| v.get(*k).and_then(|x| x.as_str()).map(|s| s.to_string()));
        let percent = ["percent", "progress", "percentage", "pct", "value"]
            .iter()
            .find_map(|k| {
                v.get(*k).and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)))
            })
            .filter(|p| (0..=100).contains(p));
        if status.is_some() || percent.is_some() {
            return (status, percent);
        }
    }
    // 2) Heuristic over plain text.
    let lower = body.to_lowercase();
    let phase = [
        "deboarding", "boarding", "pushback", "refuel", "refuelling", "catering",
        "loading", "unloading", "parked", "departure", "arrival",
    ]
    .iter()
    .find(|kw| lower.contains(**kw))
    .map(|kw| kw.to_string());
    let percent = {
        // first integer 0..100 followed by '%'
        let re = regex::Regex::new(r"(\d{1,3})\s*%").ok();
        re.and_then(|re| {
            re.captures(body)
                .and_then(|c| c.get(1))
                .and_then(|m| m.as_str().parse::<i64>().ok())
        })
        .filter(|p| (0..=100).contains(p))
    };
    (phase, percent)
}

#[tauri::command]
pub async fn gsx_remote_status(
    state: tauri::State<'_, crate::AppState>,
) -> Result<GsxRemoteStatus, String> {
    let client = &state.http;
    // 1) Try the last good IP.
    let last = LAST_HOST.lock().ok().and_then(|g| g.clone());
    if let Some(ip) = last {
        if port_open(ip.clone()).await.is_some() {
            if let Some(st) = fetch_status(client, &ip).await {
                return Ok(st);
            }
        }
    }
    // 2) Discover by probing.
    if let Some(ip) = discover_host().await {
        if let Ok(mut g) = LAST_HOST.lock() {
            *g = Some(ip.clone());
        }
        if let Some(st) = fetch_status(client, &ip).await {
            return Ok(st);
        }
        // Port open but no parseable body: reports connected.
        return Ok(GsxRemoteStatus {
            connected: true,
            host: Some(format!("{ip}:{GSX_PORT}")),
            ..Default::default()
        });
    }
    Ok(GsxRemoteStatus::default())
}
