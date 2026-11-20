//! Backup and export of the Community folder.
//!
//! · `backup_community` — compresses the Community folder into a .zip
//!   with a timestamp in the name, at a path the user chooses.
//!   Useful before updating MSFS or installing experimental packs.
//!
//! · `export_addons_list` — exports the `community_packages`
//!   inventory to CSV / TXT / JSON. So the user
//!   can share "what I have installed" or audit what
//!   takes up disk space.
//!
//! Both commands do the heavy work in `spawn_blocking` so as not
//! to block Tauri's reactor during the zip or the I/O.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::AppState;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupResult {
    pub output_path: String,
    pub package_count: usize,
    pub total_bytes: u64,
    pub elapsed_ms: u128,
}

/// Compresses the Community folder into `dest_path`. If `dest_path` is
/// a directory, we generate a name `community-backup-YYYYMMDD-HHMMSS.zip`
/// inside it. If it is a specific file (.zip), we respect the name.
#[tauri::command]
pub async fn backup_community(
    dest_path: String,
    state: tauri::State<'_, AppState>,
) -> Result<BackupResult, String> {
    let community = match crate::community::detect_community_folder()
        .map_err(|e| e.to_string())?
    {
        Some(info) if info.exists => PathBuf::from(info.path),
        _ => return Err(crate::tr!("backup.communityNotDetected")),
    };

    let dest = PathBuf::from(&dest_path);
    let final_path = if dest.is_dir() || !dest_path.to_lowercase().ends_with(".zip") {
        let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let dir = if dest.is_dir() { dest.clone() } else { dest };
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        dir.join(format!("community-backup-{ts}.zip"))
    } else {
        dest
    };

    // The zip can take minutes on a large Community — off
    // the reactor.
    let started = std::time::Instant::now();
    let output_clone = final_path.clone();
    let result = tokio::task::spawn_blocking(move || {
        zip_directory(&community, &output_clone)
    })
    .await
    .map_err(|e| format!("backup task join: {e}"))?
    .map_err(|e| e.to_string())?;
    let elapsed_ms = started.elapsed().as_millis();

    // Package count — out of curiosity, to show the user.
    let pkg_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM community_packages")
        .fetch_one(&state.db)
        .await
        .unwrap_or(0);

    Ok(BackupResult {
        output_path: final_path.to_string_lossy().into_owned(),
        package_count: pkg_count as usize,
        total_bytes: result,
        elapsed_ms,
    })
}

/// (v6.2.30 / R7) Writes bytes (base64) to `path`. Used by the export of
/// shareable cards and the Wrapped: the frontend rasterizes the SVG
/// to PNG in a canvas and sends us the data-URL in base64. Generic and
/// reusable for any "save image/binary to disk".
#[tauri::command]
pub async fn save_binary_file(path: String, base64: String) -> Result<(), String> {
    use base64::Engine;
    // We accept both a full data-URL (`data:image/png;base64,AAAA`)
    // and bare base64.
    let payload = base64
        .split_once("base64,")
        .map(|(_, b)| b)
        .unwrap_or(&base64);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .map_err(|e| crate::tr!("backup.invalidBase64", e = e))?;
    let p = PathBuf::from(&path);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&p, &bytes).map_err(|e| e.to_string())?;
    Ok(())
}

/// Recursively compresses `src` into `dest`. Returns the total
/// bytes written. Uses `zip` with Deflate compression.
fn zip_directory(src: &Path, dest: &Path) -> anyhow::Result<u64> {
    use zip::write::SimpleFileOptions;
    use zip::CompressionMethod;

    let file = std::fs::File::create(dest)?;
    let mut zip = zip::ZipWriter::new(file);
    let opts: SimpleFileOptions = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o755);

    let mut total: u64 = 0;
    // (fix) ROBUST backup: a file locked by MSFS/antivirus (sharing
    // violation) or without permission must NOT abort the whole backup or leave a
    // corrupt .zip. Failing ones are skipped (logged) and we carry on. The
    // very moment of the backup is usually with MSFS open locking scenery.
    let mut skipped: u64 = 0;
    // (v7) `follow_links(true)`: many users link addons into Community with
    // junctions/symlinks (the app's own cross-link). Without this walkdir sees
    // them as a "link" and does NOT descend → the backup would silently omit those
    // addons. By following links, their real files are backed up.
    for entry in walkdir::WalkDir::new(src).follow_links(true) {
        // An unreadable entry (permission in a subfolder) → skip, do not abort.
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!(target: "backup", "entrada ilegible saltada: {e}");
                skipped += 1;
                continue;
            }
        };
        let path = entry.path();
        let rel = match path.strip_prefix(src) {
            Ok(p) => p,
            Err(_) => continue,
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        if entry.file_type().is_file() {
            // We read BEFORE starting the zip entry: if it fails, we skip
            // cleanly without leaving an empty/corrupt entry.
            let bytes = match std::fs::read(path) {
                Ok(b) => b,
                Err(e) => {
                    tracing::warn!(
                        target: "backup",
                        "archivo bloqueado/ilegible saltado: {} ({e})",
                        path.display()
                    );
                    skipped += 1;
                    continue;
                }
            };
            let name = rel.to_string_lossy().replace('\\', "/");
            zip.start_file(name, opts)?;
            zip.write_all(&bytes)?;
            total += bytes.len() as u64;
        } else if entry.file_type().is_dir() {
            let name = format!("{}/", rel.to_string_lossy().replace('\\', "/"));
            zip.add_directory(name, opts)?;
        }
    }
    zip.finish()?;
    if skipped > 0 {
        tracing::warn!(
            target: "backup",
            "backup finished with {skipped} file(s) skipped due to lock/permission"
        );
    }
    Ok(total)
}

// ---------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Csv,
    Txt,
    Json,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub output_path: String,
    pub row_count: usize,
}

/// Exports the Community inventory to the indicated file, in the
/// indicated format.
///
///   · CSV — opens cleanly in Excel/Numbers/Sheets.
///   · TXT — readable tabular format, aligned columns.
///   · JSON — for scripts / integrations.
#[tauri::command]
pub async fn export_addons(
    dest_path: String,
    format: ExportFormat,
    state: tauri::State<'_, AppState>,
) -> Result<ExportResult, String> {
    let rows = fetch_export_rows(&state.db).await.map_err(|e| e.to_string())?;
    let path = PathBuf::from(&dest_path);
    let serialized = match format {
        ExportFormat::Csv => serialize_csv(&rows),
        ExportFormat::Txt => serialize_txt(&rows),
        ExportFormat::Json => serialize_json(&rows).map_err(|e| e.to_string())?,
    };
    std::fs::write(&path, serialized).map_err(|e| e.to_string())?;
    Ok(ExportResult {
        output_path: path.to_string_lossy().into_owned(),
        row_count: rows.len(),
    })
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct ExportRow {
    folder_name: String,
    title: String,
    creator: Option<String>,
    content_type: Option<String>,
    package_version: Option<String>,
    icao: Option<String>,
    size_bytes: Option<i64>,
    folder_modified_at: Option<String>,
}

async fn fetch_export_rows(pool: &SqlitePool) -> anyhow::Result<Vec<ExportRow>> {
    let rows = sqlx::query_as::<_, ExportRow>(
        r#"
        SELECT folder_name, title, creator, content_type, package_version,
               icao, size_bytes, folder_modified_at
        FROM community_packages
        ORDER BY title COLLATE NOCASE ASC
        "#,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

fn serialize_csv(rows: &[ExportRow]) -> String {
    let mut out = String::new();
    out.push_str("folder_name,title,creator,content_type,version,icao,size_bytes,modified_at\n");
    for r in rows {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{}\n",
            csv_escape(&r.folder_name),
            csv_escape(&r.title),
            csv_escape(r.creator.as_deref().unwrap_or("")),
            csv_escape(r.content_type.as_deref().unwrap_or("")),
            csv_escape(r.package_version.as_deref().unwrap_or("")),
            csv_escape(r.icao.as_deref().unwrap_or("")),
            r.size_bytes.unwrap_or(0),
            csv_escape(r.folder_modified_at.as_deref().unwrap_or("")),
        ));
    }
    out
}

fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn serialize_txt(rows: &[ExportRow]) -> String {
    let mut out = String::new();
    out.push_str(&crate::tr!("backup.txt.title"));
    out.push('\n');
    out.push_str(&crate::tr!(
        "backup.txt.header",
        date = chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
        n = rows.len()
    ));
    out.push_str("\n\n");
    out.push_str(
        "------------------------------------------------------------------------------\n",
    );
    for r in rows {
        out.push_str(&format!("· {}\n", r.title));
        let unknown = crate::tr!("backup.txt.unknown");
        out.push_str(&crate::tr!(
            "backup.txt.entry",
            folder = r.folder_name,
            creator = r.creator.as_deref().unwrap_or(&unknown),
            kind = r.content_type.as_deref().unwrap_or("—"),
            version = r.package_version.as_deref().unwrap_or("—"),
            icao = r.icao.as_deref().unwrap_or("—"),
            size = human_bytes(r.size_bytes.unwrap_or(0)),
            modified = r.folder_modified_at.as_deref().unwrap_or("—")
        ));
        out.push_str("\n\n");
    }
    out
}

fn serialize_json(rows: &[ExportRow]) -> anyhow::Result<String> {
    #[derive(Serialize)]
    struct ExportJson<'a> {
        folder_name: &'a str,
        title: &'a str,
        creator: Option<&'a str>,
        content_type: Option<&'a str>,
        package_version: Option<&'a str>,
        icao: Option<&'a str>,
        size_bytes: i64,
        folder_modified_at: Option<&'a str>,
    }
    let mapped: Vec<_> = rows
        .iter()
        .map(|r| ExportJson {
            folder_name: &r.folder_name,
            title: &r.title,
            creator: r.creator.as_deref(),
            content_type: r.content_type.as_deref(),
            package_version: r.package_version.as_deref(),
            icao: r.icao.as_deref(),
            size_bytes: r.size_bytes.unwrap_or(0),
            folder_modified_at: r.folder_modified_at.as_deref(),
        })
        .collect();
    Ok(serde_json::to_string_pretty(&mapped)?)
}

fn human_bytes(n: i64) -> String {
    let mut v = n as f64;
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut i = 0;
    while v >= 1024.0 && i < units.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    format!("{:.1} {}", v, units[i])
}
