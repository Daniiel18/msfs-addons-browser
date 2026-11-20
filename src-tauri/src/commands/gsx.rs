use std::path::{Path, PathBuf};

use crate::db::repo;
use crate::gsx::{self, GsxClient, GsxProfile};
use crate::AppState;

/// Fuente para la fila de baseline en `update_check_cache`.
const GSX_SOURCE: &str = "gsx";

/// Devuelve los perfiles GSX Pro disponibles para un ICAO (vacío si no
/// hay coincidencias). El comando es idempotente y respeta el caché de
/// 24h en SQLite — una segunda llamada con el mismo ICAO no toca la
/// red. ICAOs vacíos o blancos se cortocircuitan a `[]`.
#[tauri::command]
pub async fn gsx_lookup(
    icao: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<GsxProfile>, String> {
    let trimmed = icao.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    gsx::lookup_with_cache(&state.gsx, &state.db, trimmed)
        .await
        .map_err(|e| e.to_string())
}

/// Lista los ICAOs que tienen al menos un perfil GSX instalado
/// localmente en `%APPDATA%\Virtuali\GSX\MSFS`. Se usa para
/// mostrar un check en cada card de escenario cuando hay perfil
/// instalado.
///
/// Estrategia de detección:
///   1. **Nombre del archivo**: la mayoría siguen `ICAO-devname.ini`.
///   2. **`afcad_path` dentro del .ini**: si el nombre no empieza
///      por 4 letras + guión, abrimos el .ini y buscamos un
///      `MHTG.bgl` (cualquier ICAO seguido de `.bgl`).
/// (19/10) Una posición (gate/parking) del perfil GSX de un aeropuerto.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsxParkingDto {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub kind: &'static str,
    /// (26/10) `airlinecodes` del perfil (vacío = cualquier aerolínea).
    pub airlines: Vec<String>,
}

/// (19/10) Gates y parkings del perfil GSX instalado de un aeropuerto.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsxAirportParkings {
    pub icao: String,
    /// Nombre del INI de GSX del que salen (el más reciente de ese ICAO).
    pub file_name: String,
    pub parkings: Vec<GsxParkingDto>,
}

/// (19/10) Scenery map: gates y parkings que tiene el perfil GSX
/// instalado para `icao` (`%APPDATA%\Virtuali\GSX\MSFS`), con su
/// coordenada exacta. `None` si GSX no está o no hay perfil para él.
/// Las sub-posiciones MARS repiten nombre: nos quedamos con la primera.
#[tauri::command]
pub async fn gsx_airport_parkings(icao: String) -> Result<Option<GsxAirportParkings>, String> {
    tokio::task::spawn_blocking(move || {
        let icao = icao.trim().to_uppercase();
        let dir = crate::gsx_parking::find_gsx_dir()?;
        let path = crate::gsx_parking::find_ini_for_airport(&dir, &icao)?;
        // (26/10) De las repetidas sólo cuenta la posición de la primera,
        // pero sus aerolíneas se suman.
        let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        let mut parkings: Vec<GsxParkingDto> = Vec::new();
        for p in crate::gsx_parking::parse_ini(&path) {
            match index.get(&p.name.to_uppercase()) {
                Some(&i) => {
                    for a in p.airlines {
                        if !parkings[i].airlines.contains(&a) {
                            parkings[i].airlines.push(a);
                        }
                    }
                }
                None => {
                    index.insert(p.name.to_uppercase(), parkings.len());
                    parkings.push(GsxParkingDto {
                        name: p.name,
                        lat: p.lat,
                        lon: p.lon,
                        kind: p.kind,
                        airlines: p.airlines,
                    });
                }
            }
        }
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        tracing::info!(
            target: "gsx_parking",
            "{icao}: {} posiciones del perfil GSX {file_name}",
            parkings.len()
        );
        Some(GsxAirportParkings {
            icao,
            file_name,
            parkings,
        })
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn gsx_list_installed_icaos() -> Result<Vec<String>, String> {
    tokio::task::spawn_blocking(|| {
        let folder = gsx_profiles_folder().ok_or_else(|| {
            crate::tr!("gsx.resolveAppdataFailed")
        })?;
        if !folder.is_dir() {
            return Ok::<Vec<String>, String>(Vec::new());
        }
        let mut out: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let dir = std::fs::read_dir(&folder).map_err(|e| e.to_string())?;
        for entry in dir.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let stem = match path.file_stem().and_then(|s| s.to_str()) {
                Some(s) => s,
                None => continue,
            };
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            if !ext.eq_ignore_ascii_case("ini") {
                continue;
            }

            // Camino 1 — prefijo del nombre. `MHTG-pdqiuo.ini` → MHTG.
            if let Some(icao) = leading_icao_from_filename(stem) {
                out.insert(icao);
                continue;
            }

            // Camino 2 — leer el contenido. Buscar ICAO.bgl.
            if let Ok(content) = std::fs::read_to_string(&path) {
                if let Some(icao) = icao_from_afcad_path(&content) {
                    out.insert(icao);
                }
            }
        }
        Ok(out.into_iter().collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// (05/11) Un perfil GSX del disco.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsxLocalProfile {
    pub icao: String,
    pub file: String,
    pub path: String,
    /// Autor del perfil (`creator` de `[general]`).
    pub creator: Option<String>,
    /// Desarrollador de escenario que nombra el archivo, según el catálogo.
    pub scenery_dev: Option<String>,
}

/// El autor que declara el `.ini`.
fn profile_creator(content: &str) -> Option<String> {
    content
        .lines()
        .take_while(|line| !line.trim_start().starts_with("[gate"))
        .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            let value = value.trim();
            (key.trim().eq_ignore_ascii_case("creator") && !value.is_empty()).then(|| value.to_string())
        })
}

/// Nombre de un desarrollador para buscarlo en un archivo: «Flightbeam Studios»
/// aparece como `flightbeam`.
fn dev_key(dev: &str) -> String {
    let key = crate::updates::canon_dev(dev);
    for suffix in ["studios", "studio", "simulations", "simulation", "designs", "design"] {
        if let Some(short) = key.strip_suffix(suffix) {
            if short.len() >= 4 {
                return short.to_string();
            }
        }
    }
    key
}

/// El desarrollador de `devs` que nombra el archivo, si alguno lo hace. El ICAO
/// del principio no cuenta. El nombre más largo gana.
fn named_dev(file_stem: &str, icao: &str, devs: &[String]) -> Option<String> {
    let name = file_stem
        .get(..icao.len())
        .filter(|start| start.eq_ignore_ascii_case(icao))
        .map_or(file_stem, |start| &file_stem[start.len()..]);
    let rest = crate::updates::canon_dev(name);
    let mut keyed: Vec<(String, &String)> = devs.iter().map(|d| (dev_key(d), d)).collect();
    keyed.sort_by_key(|(key, _)| std::cmp::Reverse(key.len()));
    keyed
        .into_iter()
        .find(|(key, _)| key.len() >= 4 && rest.contains(key.as_str()))
        .map(|(_, dev)| dev.clone())
}

/// (05/11) Perfiles del disco, con su autor y el escenario que nombran.
#[tauri::command]
pub async fn gsx_local_profiles(state: tauri::State<'_, AppState>) -> Result<Vec<GsxLocalProfile>, String> {
    let devs: Vec<(String, String)> = sqlx::query_as(
        "SELECT DISTINCT icao, developer FROM addons WHERE icao IS NOT NULL AND developer IS NOT NULL",
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    let mut by_icao: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    for (icao, dev) in devs {
        by_icao.entry(icao.to_ascii_uppercase()).or_default().push(dev);
    }
    tokio::task::spawn_blocking(move || {
        let folder = gsx_profiles_folder().ok_or_else(|| crate::tr!("gsx.resolveAppdataFailed"))?;
        if !folder.is_dir() {
            return Ok::<Vec<GsxLocalProfile>, String>(Vec::new());
        }
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&folder).map_err(|e| e.to_string())?.flatten() {
            let path = entry.path();
            let is_ini = path.extension().and_then(|s| s.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("ini"));
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()).filter(|_| is_ini && path.is_file()) else {
                continue;
            };
            let content = std::fs::read_to_string(&path).unwrap_or_default();
            let Some(icao) = leading_icao_from_filename(stem).or_else(|| icao_from_afcad_path(&content)) else {
                continue;
            };
            let scenery_dev = by_icao.get(&icao).and_then(|devs| named_dev(stem, &icao, devs));
            out.push(GsxLocalProfile {
                creator: profile_creator(&content),
                scenery_dev,
                file: entry.file_name().to_string_lossy().into_owned(),
                path: path.to_string_lossy().into_owned(),
                icao,
            });
        }
        out.sort_by(|a, b| (&a.icao, &a.file).cmp(&(&b.icao, &b.file)));
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// (v6.2.44) Aviso de update de un perfil GSX instalado. El badge del
/// mapa pasa a ámbar y el pre-vuelo lo indica, con link para re-descargar.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsxProfileUpdate {
    pub icao: String,
    pub has_update: bool,
    pub latest_version: Option<String>,
    pub link: String,
    /// (26/10) Título e imagen del perfil en flightsim.to (de la cuenta),
    /// para su tarjeta en el modal de actualizaciones.
    pub title: Option<String>,
    pub thumbnail: Option<String>,
}

/// ICAOs instalados con el mtime (epoch secs) del .ini MÁS RECIENTE de
/// cada uno — la "fecha de descarga" local que comparamos con la fecha
/// de actualización publicada en flightsim.to.
fn installed_profiles_mtimes() -> Vec<(String, String, i64)> {
    let Some(folder) = gsx_profiles_folder() else {
        return Vec::new();
    };
    if !folder.is_dir() {
        return Vec::new();
    }
    // icao → (stem del .ini más nuevo, mtime). Guardamos el stem para poder
    // matchear el perfil ESPECÍFICO (vendor) en el catálogo, no el top match.
    let mut map: std::collections::HashMap<String, (String, i64)> =
        std::collections::HashMap::new();
    let Ok(dir) = std::fs::read_dir(&folder) else {
        return Vec::new();
    };
    for entry in dir.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        if !ext.eq_ignore_ascii_case("ini") {
            continue;
        }
        let icao = leading_icao_from_filename(stem).or_else(|| {
            std::fs::read_to_string(&path)
                .ok()
                .and_then(|c| icao_from_afcad_path(&c))
        });
        let Some(icao) = icao else { continue };
        let mtime = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let e = map.entry(icao).or_insert((String::new(), 0));
        if mtime > e.1 {
            *e = (stem.to_string(), mtime);
        }
    }
    map.into_iter()
        .map(|(icao, (stem, mt))| (icao, stem, mt))
        .collect()
}

/// (v6.2.58) Resuelve el perfil de catálogo ESPECÍFICO para un ICAO+stem
/// instalado: extrae tokens distintivos del filename (el vendor, p.ej.
/// "flytampa" de `eham-flytampa`) y busca el perfil cuyo título los contiene.
/// Si no hay match de vendor, cae al primero del catálogo.
async fn resolve_specific_profile(
    gsx: &GsxClient,
    db: &sqlx::SqlitePool,
    icao: &str,
    stem: &str,
) -> Option<GsxProfile> {
    let profiles = gsx::lookup_with_cache(gsx, db, icao)
        .await
        .unwrap_or_default();
    if profiles.is_empty() {
        return None;
    }
    let icao_low = icao.to_ascii_lowercase();
    let tokens: Vec<String> = stem
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| {
            t.len() >= 4
                && *t != icao_low
                && *t != "handler"
                && *t != "afcad"
                && *t != "profile"
        })
        .map(|s| s.to_string())
        .collect();
    profiles
        .iter()
        .find(|p| {
            let title = p.title.to_ascii_lowercase();
            tokens.iter().any(|t| title.contains(t.as_str()))
        })
        .cloned()
        .or_else(|| profiles.into_iter().next())
}

/// (v6.2.58) Revisa si hay updates para los perfiles GSX instalados usando
/// una **línea base** (no la fecha del .ini local, que daba falsos positivos
/// como el de EHAM). La primera vez que vemos un perfil instalado guardamos el
/// `updatedAt` actual del catálogo como baseline y NO marcamos nada; sólo
/// marcamos update cuando el catálogo AVANZA más allá de ese baseline —
/// entonces sí hubo una versión nueva de verdad. El baseline se limpia con
/// `gsx_ack_update` al pulsar el badge.
#[tauri::command]
pub async fn gsx_check_profile_updates(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<GsxProfileUpdate>, String> {
    let installed = tokio::task::spawn_blocking(installed_profiles_mtimes)
        .await
        .map_err(|e| e.to_string())?;
    // (26/10) Con sesión en flightsim.to manda la cuenta ("My Downloads": lo
    // que descargaste y tiene versión nueva), sin red y al instante. La línea
    // base de abajo sólo sembraba la PRIMERA vez que veía un perfil, así que
    // nunca marcaba los que ya traían versiones nuevas.
    if let Some(acct) = crate::fsto_account::logged_in(&state.db).await {
        let items = crate::fsto_account::active_items(&state.db, &acct).await;
        let pairs: Vec<(String, String)> = installed.iter().map(|(i, s, _)| (i.clone(), s.clone())).collect();
        return Ok(crate::fsto_account::gsx_matches(&items, &pairs)
            .into_iter()
            .map(|(icao, item)| GsxProfileUpdate {
                icao,
                has_update: true,
                latest_version: item.latest_version,
                link: item.link,
                title: Some(item.title),
                thumbnail: item.thumbnail,
            })
            .collect());
    }
    let mut out = Vec::with_capacity(installed.len());
    for (icao, stem, _mtime) in installed {
        let Some(prof) =
            resolve_specific_profile(&state.gsx, &state.db, &icao, &stem).await
        else {
            continue;
        };
        // Señal comparable = `updatedAt` del catálogo en epoch. Sin fecha no se
        // puede comparar de forma fiable → no marcamos.
        let cur = prof.updated_at.as_deref().and_then(parse_iso_secs);
        // Baseline persistido en `update_check_cache` (last_known_version = el
        // epoch que vimos la primera vez).
        let baseline = repo::get_update_check_cache(&state.db, &icao, GSX_SOURCE)
            .await
            .ok()
            .flatten()
            .and_then(|r| r.last_known_version)
            .and_then(|s| s.parse::<i64>().ok());
        let has_update = match (baseline, cur) {
            // Ya teníamos baseline → update genuino si el catálogo avanzó.
            (Some(base), Some(cur)) => cur > base,
            // Primera vez que vemos este perfil → sembrar baseline, sin marcar.
            (None, Some(cur)) => {
                let id_s = prof.id.to_string();
                let _ = repo::set_update_check_cache(
                    &state.db,
                    &icao,
                    GSX_SOURCE,
                    Some(&cur.to_string()),
                    Some(&id_s),
                )
                .await;
                false
            }
            _ => false,
        };
        out.push(GsxProfileUpdate {
            icao,
            has_update,
            latest_version: prof.version.clone(),
            link: prof.link.clone(),
            title: None,
            thumbnail: None,
        });
    }
    Ok(out)
}

/// (v6.2.58) "Ya lo estoy manejando": avanza el baseline del perfil GSX al
/// `updatedAt` actual del catálogo, de modo que el badge ámbar se limpie tras
/// pulsarlo (el clic abre flightsim.to para re-descargar). Si luego sale una
/// versión aún más nueva, volverá a marcarse.
#[tauri::command]
pub async fn gsx_ack_update(
    icao: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let icao_up = icao.trim().to_ascii_uppercase();
    if icao_up.is_empty() {
        return Ok(());
    }
    // Necesitamos el stem del .ini instalado para resolver el perfil específico.
    let installed = tokio::task::spawn_blocking(installed_profiles_mtimes)
        .await
        .map_err(|e| e.to_string())?;
    let stem = installed
        .into_iter()
        .find(|(ic, _, _)| ic.eq_ignore_ascii_case(&icao_up))
        .map(|(_, stem, _)| stem)
        .unwrap_or_default();
    // (26/10) Si lo marcó la cuenta de flightsim.to: ignorado ahí también
    // (hasta la próxima versión).
    if let Some(acct) = crate::fsto_account::logged_in(&state.db).await {
        let ids: Vec<i64> = crate::fsto_account::gsx_matches(&acct.items, &[(icao_up.clone(), stem.clone())])
            .into_iter()
            .map(|(_, i)| i.file_id)
            .collect();
        crate::fsto_account::dismiss(&state.db, &ids).await;
    }
    if let Some(prof) =
        resolve_specific_profile(&state.gsx, &state.db, &icao_up, &stem).await
    {
        if let Some(cur) = prof.updated_at.as_deref().and_then(parse_iso_secs) {
            let id_s = prof.id.to_string();
            repo::set_update_check_cache(
                &state.db,
                &icao_up,
                GSX_SOURCE,
                Some(&cur.to_string()),
                Some(&id_s),
            )
            .await
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Parsea un ISO-8601 (`2026-07-19T12:14:01Z`) a epoch secs.
fn parse_iso_secs(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s.trim())
        .ok()
        .map(|dt| dt.timestamp())
}

/// (v2.0.0) Resultado de instalar perfil(es) GSX desde un archivo.
/// Si la fuente era un solo .ini/.py, `installed_files.len() == 1`
/// y `archive_kind = "single"`. Si era .zip/.rar, refleja cuántos
/// `.ini`/`.py` válidos se extrajeron + copiaron.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GsxInstallReport {
    pub archive_kind: String,
    pub installed_files: Vec<String>,
    /// Lista de archivos del archivo que se IGNORARON (no eran .ini/.py).
    pub skipped_files: Vec<String>,
}

/// Instala perfil(es) GSX desde un archivo. Acepta:
///   · `.ini`/`.py` sueltos — se copian tal cual (1 perfil).
///   · `.zip` — extrae a temp, escanea recursivo y copia cada .ini/.py.
///   · `.rar` — idem usando `unrar`.
///
/// Reglas:
///   · El nombre original del archivo se conserva en destino — GSX
///     no es estricto con la extensión, sólo necesita que el ICAO
///     esté en el filename o en `afcad_path` del .ini.
///   · A file already in the folder is replaced (an intended reinstall);
///     the old one is kept first in `<data>/backups/gsx-profiles`.
///   · Se ignoran subdirectorios al copiar — todos los .ini/.py van
///     directamente al folder raíz `Virtuali\GSX\MSFS\`. GSX no usa
///     subfolders.
///
/// Razón de empezar a soportar .zip/.rar (v2.0.0): el usuario reportó
/// "no soporta .rar cuando son perfiles de gsx comprimidos". Antes
/// fallaba con "sólo .ini y .py son válidos" — ahora explota el
/// archivo y copia lo que encuentre.
#[tauri::command]
pub async fn gsx_install_profile(
    source_path: String,
) -> Result<GsxInstallReport, String> {
    tokio::task::spawn_blocking(move || {
        let src = Path::new(&source_path);
        if !src.is_file() {
            return Err(crate::tr!("gsx.fileNotFound", path = src.display()));
        }
        let ext = src
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let folder = gsx_profiles_folder().ok_or_else(|| {
            crate::tr!("gsx.resolveAppdataFailed")
        })?;
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;

        match ext.as_str() {
            "ini" | "py" => {
                let file_name = src
                    .file_name()
                    .ok_or_else(|| crate::tr!("gsx.fileNoName"))?;
                let dest = folder.join(file_name);
                crate::user_backup::copy_over(src, &dest, "gsx-profiles").map_err(|e| e.to_string())?;
                Ok(GsxInstallReport {
                    archive_kind: "single".to_string(),
                    installed_files: vec![dest.to_string_lossy().into_owned()],
                    skipped_files: Vec::new(),
                })
            }
            "zip" => install_from_zip(src, &folder),
            "rar" => install_from_rar(src, &folder),
            other => Err(crate::tr!("gsx.unsupportedExt", ext = other)),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Extrae un .zip a un tempdir y copia todos los .ini/.py encontrados
/// (incluso en subfolders) al destino. Devuelve el reporte con la
/// lista de archivos instalados y los que ignoró.
fn install_from_zip(src: &Path, dest_folder: &Path) -> Result<GsxInstallReport, String> {
    let file = std::fs::File::open(src).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    archive
        .extract(temp.path())
        .map_err(|e| crate::tr!("gsx.zipExtractError", e = e))?;
    collect_and_copy_profiles(temp.path(), dest_folder, "zip")
}

/// Idem para .rar usando el crate `unrar`. La librería se hace cargo
/// de volúmenes múltiples (`foo.part1.rar` + `foo.part2.rar`).
fn install_from_rar(src: &Path, dest_folder: &Path) -> Result<GsxInstallReport, String> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    // `unrar::Archive` extrae todo al directorio actual; cambiamos
    // a `temp.path()` via `process()` que acepta destination path.
    let archive = unrar::Archive::new(src)
        .open_for_processing()
        .map_err(|e| crate::tr!("gsx.rarOpenError", e = e))?;
    let mut iter = archive;
    loop {
        let header = match iter.read_header() {
            Ok(Some(h)) => h,
            Ok(None) => break,
            Err(e) => return Err(crate::tr!("gsx.rarReadError", e = e)),
        };
        if crate::drop_install::rar_entry_path_is_unsafe(&header.entry().filename) {
            tracing::warn!(
                target: "gsx",
                "entrada RAR con ruta insegura omitida: {}",
                header.entry().filename.display()
            );
            iter = header
                .skip()
                .map_err(|e| crate::tr!("gsx.rarReadError", e = e))?;
            continue;
        }
        iter = header
            .extract_with_base(temp.path())
            .map_err(|e| crate::tr!("gsx.rarExtractError", e = e))?;
    }
    collect_and_copy_profiles(temp.path(), dest_folder, "rar")
}

/// Walks recursive sobre `extracted_root` buscando .ini/.py y los
/// copia a `dest_folder` con su filename original. Subdirs se ignoran
/// (sólo nos interesa el filename final). Si un archivo aparece varias
/// veces con el mismo nombre en distintas subcarpetas, el último gana
/// (no es común en profile packs reales).
fn collect_and_copy_profiles(
    extracted_root: &Path,
    dest_folder: &Path,
    kind: &str,
) -> Result<GsxInstallReport, String> {
    let mut installed = Vec::new();
    let mut skipped = Vec::new();
    for entry in walkdir::WalkDir::new(extracted_root)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let p = entry.path();
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        if ext != "ini" && ext != "py" {
            if !name.is_empty() {
                skipped.push(name);
            }
            continue;
        }
        let dest = dest_folder.join(p.file_name().unwrap());
        crate::user_backup::copy_over(p, &dest, "gsx-profiles").map_err(|e| {
            crate::tr!("gsx.copyError", path = p.display(), e = e)
        })?;
        installed.push(dest.to_string_lossy().into_owned());
    }
    if installed.is_empty() {
        return Err(crate::tr!("gsx.noProfilesInArchive", kind = kind));
    }
    Ok(GsxInstallReport {
        archive_kind: kind.to_string(),
        installed_files: installed,
        skipped_files: skipped,
    })
}

/// (v1.1.4) Lee un archivo de texto plano y lo devuelve como string.
/// Usado por el modal "Importar inventario" para leer los CSV/TXT/JSON
/// que el usuario seleccionó con el file picker — sin la dep de
/// tauri-plugin-fs (que añadiría +500KB al bundle por sólo esto).
///
/// Cap de seguridad: 10MB. Un export normal tiene <100KB. Cualquier
/// archivo mayor probablemente no es un export válido.
#[tauri::command]
pub async fn read_text_file(path: String) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        let p = Path::new(&path);
        if !p.is_file() {
            return Err(crate::tr!("gsx.fileNotFound", path = p.display()));
        }
        let meta = std::fs::metadata(p).map_err(|e| e.to_string())?;
        if meta.len() > 10 * 1024 * 1024 {
            return Err(crate::tr!("gsx.fileTooLarge", bytes = meta.len()));
        }
        std::fs::read_to_string(p).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// `%APPDATA%\Virtuali\GSX\MSFS` resuelto en runtime. Devuelve None
/// si `APPDATA` no existe (no debería pasar en Windows real).
fn gsx_profiles_folder() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("Virtuali").join("GSX").join("MSFS"))
}

/// `MHTG-pdqiuo` → `Some("MHTG")`. Acepta 4 letras ASCII seguidas
/// de un separador no-alfanumérico (`-`, `_`, ` `, `.`).
fn leading_icao_from_filename(stem: &str) -> Option<String> {
    let bytes = stem.as_bytes();
    if bytes.len() < 5 {
        return None;
    }
    if !bytes[..4].iter().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    if !matches!(bytes[4], b'-' | b'_' | b' ' | b'.') {
        return None;
    }
    Some(stem[..4].to_ascii_uppercase())
}

/// Busca un `afcad_path = ...XXXX.bgl` dentro del contenido del .ini
/// y extrae XXXX. Fallback cuando el filename no expone el ICAO.
fn icao_from_afcad_path(content: &str) -> Option<String> {
    let lower = content.to_ascii_lowercase();
    let key = "afcad_path";
    let idx = lower.find(key)?;
    let line_end = lower[idx..]
        .find('\n')
        .map(|n| idx + n)
        .unwrap_or(content.len());
    let line = &content[idx..line_end];
    // Busca cualquier secuencia "XXXX.bgl" (4 letras + .bgl) — el ICAO
    // típicamente aparece como nombre del BGL del AFCAD.
    let upper = line.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    if bytes.len() < 8 {
        return None;
    }
    for i in 0..=bytes.len() - 8 {
        if &bytes[i + 4..i + 8] != b".BGL" {
            continue;
        }
        let icao = &bytes[i..i + 4];
        if !icao.iter().all(|b| b.is_ascii_alphabetic()) {
            continue;
        }
        let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if before_ok {
            return Some(String::from_utf8(icao.to_vec()).ok()?);
        }
    }
    None
}

#[cfg(test)]
mod local_profile_tests {
    use super::*;

    fn devs(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_file_name_can_tell_which_scenery_a_profile_is_for() {
        let known = devs(&["Simaddons", "Roman Design"]);
        assert_eq!(named_dev("cyow-Simaddons-Montreuil", "CYOW", &known).as_deref(), Some("Simaddons"));
        assert_eq!(named_dev("cyow-Roman-Design-v2", "CYOW", &known).as_deref(), Some("Roman Design"));
        assert_eq!(named_dev("cyow-ee7mjp", "CYOW", &known), None, "nombre sin pista");
        assert_eq!(
            named_dev("Simaddons-Ottawa", "CYOW", &known).as_deref(),
            Some("Simaddons"),
            "el ICAO salió de dentro del perfil: el nombre va entero"
        );
    }

    #[test]
    fn studio_words_and_punctuation_do_not_hide_a_developer() {
        assert_eq!(
            named_dev("ksfo-flightbeam-v3", "KSFO", &devs(&["Flightbeam Studios"])).as_deref(),
            Some("Flightbeam Studios")
        );
        assert_eq!(named_dev("efhk-MKStudios-GSX", "EFHK", &devs(&["MK–STUDIOS"])).as_deref(), Some("MK–STUDIOS"));
    }

    #[test]
    fn short_names_and_the_icao_do_not_count() {
        assert_eq!(named_dev("kjfk-abc-test", "KJFK", &devs(&["ABC"])), None, "demasiado corto");
        assert_eq!(named_dev("orbx-profile", "ORBX", &devs(&["Orbx"])), None, "el ICAO del principio no cuenta");
    }

    #[test]
    fn the_creator_comes_from_the_general_section() {
        let ini = "[general]\ncreator = MontreuilSimulations\nmsfs2024only = 0\n\n[gate 1]\ncreator = otro\n";
        assert_eq!(profile_creator(ini).as_deref(), Some("MontreuilSimulations"));
        assert_eq!(profile_creator("[general]\ncreator =\n[gate 1]\n"), None);
    }
}
