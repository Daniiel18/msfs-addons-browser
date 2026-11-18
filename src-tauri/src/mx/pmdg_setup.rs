//! (16/11) Lo que pide PMDG para que SimFleet use su SDK.
//!
//!   · Su EULA (1.t): una app que use el SDK tiene que enseñarla y el usuario
//!     aceptarla a mano. Se lee de la instalación del propio PMDG (no se
//!     distribuye con SimFleet) y, sin aceptarla, no se toca ningún PMDG.
//!   · Sus opciones: la CDU sólo publica su pantalla con
//!     `EnableCDUBroadcast.<n>=1` en la sección `[SDK]` de `737_Options.ini` /
//!     `777_Options.ini`. SimFleet lo añade con el simulador cerrado (el avión
//!     lee el archivo al cargarse), guardando antes una copia.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::Utc;
use serde::Serialize;
use sqlx::SqlitePool;

const EULA_SETTING: &str = "pmdg_eula_accepted";
const EULA_FILE: &str = "END-USER SOFTWARE LICENSE AGREEMENT.txt";
const BACKUP_EXT: &str = "simfleet-backup";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    B737,
    B777,
}

impl Model {
    pub const ALL: [Model; 2] = [Model::B737, Model::B777];

    fn packages(self) -> &'static [&'static str] {
        match self {
            Model::B737 => &["pmdg-aircraft-736", "pmdg-aircraft-737", "pmdg-aircraft-738", "pmdg-aircraft-739"],
            Model::B777 => &["pmdg-aircraft-77er", "pmdg-aircraft-77f", "pmdg-aircraft-77l", "pmdg-aircraft-77w"],
        }
    }

    fn options_file(self) -> &'static str {
        match self {
            Model::B737 => "737_Options.ini",
            Model::B777 => "777_Options.ini",
        }
    }
}

// ---------------------------------------------------------------------------
// EULA
// ---------------------------------------------------------------------------

/// Fecha en que el usuario aceptó la EULA de PMDG, si la aceptó.
pub async fn eula_accepted_at(pool: &SqlitePool) -> Option<String> {
    sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?1")
        .bind(EULA_SETTING)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .filter(|v| !v.is_empty())
}

pub async fn accept_eula(pool: &SqlitePool) -> Result<()> {
    sqlx::query("INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .bind(EULA_SETTING)
        .bind(Utc::now().to_rfc3339())
        .execute(pool)
        .await?;
    tracing::info!(target: "mx", "EULA de PMDG aceptada por el usuario");
    Ok(())
}

/// La EULA tal como viene con el PMDG instalado.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Eula {
    /// Paquete del que se leyó (`pmdg-aircraft-738`).
    pub package: String,
    pub text: String,
}

/// Lee la EULA de la carpeta `Documentation` del primer PMDG instalado.
pub fn eula() -> Option<Eula> {
    let mut roots: Vec<PathBuf> = crate::community::detect_all_community_folders()
        .unwrap_or_default()
        .into_iter()
        .map(|c| PathBuf::from(c.path))
        .collect();
    roots.extend(crate::community::secondary_community_folders());
    for root in roots {
        for model in Model::ALL {
            for pkg in model.packages() {
                let file = root.join(pkg).join("Documentation").join(EULA_FILE);
                if let Ok(bytes) = std::fs::read(&file) {
                    let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
                    if !text.trim().is_empty() {
                        return Some(Eula { package: pkg.to_string(), text });
                    }
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// EnableCDUBroadcast
// ---------------------------------------------------------------------------

/// Carpetas `WASM\…` / `Packages` donde el PMDG guarda su `work`. En el
/// entorno de pruebas sólo una falsa (`SIMFLEET_PMDG_WORK_ROOT`): nunca las reales.
fn work_roots() -> Vec<PathBuf> {
    if crate::test_env::is_active() {
        return std::env::var_os("SIMFLEET_PMDG_WORK_ROOT").map(PathBuf::from).into_iter().collect();
    }
    crate::community::addon_work_roots_all()
}

/// Archivos de opciones de ese PMDG en todos los perfiles del simulador.
pub fn options_files(model: Model) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in work_roots() {
        for pkg in model.packages() {
            let file = root.join(pkg).join("work").join(model.options_file());
            if file.is_file() {
                out.push(file);
            }
        }
    }
    out
}

/// El archivo con `EnableCDUBroadcast.<cdu>=1` en `[SDK]`, o `None` si ya lo tiene.
fn with_cdu_broadcast(content: &str, cdu: u8) -> Option<String> {
    let nl = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let key = format!("EnableCDUBroadcast.{cdu}");
    let line = format!("{key}=1");
    let mut lines: Vec<String> = content.lines().map(String::from).collect();
    let header = lines.iter().position(|l| l.trim().eq_ignore_ascii_case("[SDK]"));
    match header {
        Some(h) => {
            let end = lines[h + 1..].iter().position(|l| l.trim_start().starts_with('[')).map_or(lines.len(), |i| h + 1 + i);
            let existing = (h + 1..end).find(|i| {
                lines[*i].split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(&key))
            });
            match existing {
                Some(i) if lines[i].split_once('=').is_some_and(|(_, v)| v.trim() == "1") => return None,
                Some(i) => lines[i] = line,
                None => lines.insert(h + 1, line),
            }
        }
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("[SDK]".into());
            lines.push(line);
        }
    }
    let mut out = lines.join(nl);
    if content.ends_with('\n') {
        out.push_str(nl);
    }
    Some(out)
}

/// Añade la línea si falta; antes guarda una copia (la primera vez). `true` si escribió.
pub fn ensure_cdu_broadcast(path: &Path, cdu: u8) -> Result<bool> {
    let bytes = std::fs::read(path).with_context(|| format!("leer {}", path.display()))?;
    let content = String::from_utf8(bytes).with_context(|| format!("{} no es texto UTF-8", path.display()))?;
    let Some(updated) = with_cdu_broadcast(&content, cdu) else { return Ok(false) };
    let backup = path.with_extension(format!("ini.{BACKUP_EXT}"));
    if !backup.exists() {
        std::fs::copy(path, &backup).with_context(|| format!("copia de {}", path.display()))?;
    }
    std::fs::write(path, updated).with_context(|| format!("escribir {}", path.display()))?;
    tracing::info!(target: "mx", "EnableCDUBroadcast.{cdu}=1 añadido a {} (copia en {})", path.display(), backup.display());
    Ok(true)
}

/// ¿Está abierto el simulador (2020 o 2024)? El de verdad, también en pruebas.
pub fn sim_open() -> bool {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::new());
    sys.processes().values().any(|p| {
        let name = p.name().to_string_lossy().to_lowercase();
        name == "flightsimulator.exe" || name == "flightsimulator2024.exe"
    })
}

/// Con el simulador cerrado: activa la CDU `cdu` en las opciones de todos los
/// PMDG instalados. Devuelve los archivos cambiados.
pub fn ensure_all(cdu: u8) -> Vec<PathBuf> {
    if sim_open() {
        return Vec::new();
    }
    let mut changed = Vec::new();
    for model in Model::ALL {
        for file in options_files(model) {
            match ensure_cdu_broadcast(&file, cdu) {
                Ok(true) => changed.push(file),
                Ok(false) => {}
                Err(e) => tracing::warn!(target: "mx", "opciones del PMDG: {e:#}"),
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_is_added_once_to_the_sdk_section() {
        // Sin sección [SDK]: se añade al final.
        let ini = "[IRS]\r\nIRS_QuickAlign=1\r\n";
        let out = with_cdu_broadcast(ini, 1).unwrap();
        assert_eq!(out, "[IRS]\r\nIRS_QuickAlign=1\r\n\r\n[SDK]\r\nEnableCDUBroadcast.1=1\r\n");
        assert!(with_cdu_broadcast(&out, 1).is_none(), "ya está: no se toca");

        // Con [SDK] y otras líneas: va justo debajo y no toca el resto.
        let ini = "[SDK]\nEnableDataBroadcast=1\n\n[IRS]\nIRS_QuickAlign=1\n";
        let out = with_cdu_broadcast(ini, 1).unwrap();
        assert_eq!(out, "[SDK]\nEnableCDUBroadcast.1=1\nEnableDataBroadcast=1\n\n[IRS]\nIRS_QuickAlign=1\n");

        // Puesta a 0: pasa a 1. La de otra CDU no cuenta.
        let ini = "[SDK]\nEnableCDUBroadcast.0=1\nenablecdubroadcast.1 = 0\n";
        assert_eq!(with_cdu_broadcast(ini, 1).unwrap(), "[SDK]\nEnableCDUBroadcast.0=1\nEnableCDUBroadcast.1=1\n");
        assert!(with_cdu_broadcast("[SDK]\nEnableCDUBroadcast.1 = 1\n", 1).is_none());
        // La de la CDU 1 en otra sección no vale.
        let ini = "[Other]\nEnableCDUBroadcast.1=1\n[SDK]\n";
        assert_eq!(with_cdu_broadcast(ini, 1).unwrap(), "[Other]\nEnableCDUBroadcast.1=1\n[SDK]\nEnableCDUBroadcast.1=1\n");
    }

    #[test]
    fn the_file_is_backed_up_before_the_first_change() {
        let dir = tempfile::tempdir().unwrap();
        let ini = dir.path().join("737_Options.ini");
        std::fs::write(&ini, "[IRS]\r\nIRS_QuickAlign=1\r\n").unwrap();
        assert!(ensure_cdu_broadcast(&ini, 1).unwrap());
        let backup = dir.path().join("737_Options.ini.simfleet-backup");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "[IRS]\r\nIRS_QuickAlign=1\r\n");
        assert!(std::fs::read_to_string(&ini).unwrap().contains("[SDK]\r\nEnableCDUBroadcast.1=1"));
        // Ya está: no escribe ni pisa la copia.
        assert!(!ensure_cdu_broadcast(&ini, 1).unwrap());
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "[IRS]\r\nIRS_QuickAlign=1\r\n");
    }
}
