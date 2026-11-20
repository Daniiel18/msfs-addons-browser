//! Drag & Drop universal (v2.1.0).
//!
//! Reemplaza el flujo anterior de `install_archive`-only por uno que
//! soporta:
//!
//!   · **Perfiles GSX** (`.ini` / `.py` sueltos o dentro de `.zip`/`.rar`).
//!   · **Paquetes Community** (carpetas con `manifest.json` dentro de
//!     `.zip`/`.rar` o `.7z`).
//!   · **Mixtos** — un archivo puede tener perfiles GSX + escenarios.
//!
//! Flujo:
//!
//!   1. **Inspect** — el frontend llama `drop_inspect(path)`. Extraemos
//!      a un tempdir persistente (vive en `AppState::drop_sessions`) y
//!      clasificamos cada item. Devolvemos `DropInspection` con la
//!      lista de items + `session_id` para referenciar el tempdir.
//!   2. **Commit** — el frontend muestra modal de selección si hay
//!      >1 item. Después llama `drop_commit(session_id, selected_ids)`
//!      que copia cada item a su destino real (GSX folder / Community
//!      folder).
//!   3. **Cleanup** — al cerrar el modal el frontend llama
//!      `drop_cancel(session_id)` para liberar el tempdir.
//!      Auto-cleanup tras 10 min sin commit como red de seguridad.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use tempfile::TempDir;

/// Sesión de drop pendiente. Mantenemos el `TempDir` vivo hasta el
/// commit/cancel — al dropear el TempDir, sus archivos se borran.
pub struct DropSession {
    pub _tempdir: Option<TempDir>,
    pub archive_path: String,
    pub items: Vec<DropItem>,
    pub created_at: std::time::Instant,
    /// (v8.3) Contraseña con la que se pudo extraer (la recibida o una de las
    /// conocidas). `save_external` re-extrae el original con ella.
    pub password: Option<String>,
}

/// Holder en AppState. Mutex sync porque sólo se toca desde comandos
/// tauri sync (cortos), no se hace I/O dentro del lock.
#[derive(Default)]
pub struct DropSessions(pub Mutex<HashMap<String, DropSession>>);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DropItem {
    /// "gsx_profile" | "community_package" | "pmdg_livery" | "ifly_livery" |
    /// "pmdg_config" | "ifly_config" | (v8.3) "external_content" (nada va a
    /// MSFS: todo se guarda en la carpeta que elija el usuario) |
    /// "external_rest" (lo que sobra junto a contenido de MSFS: exe, readme…).
    pub kind: String,
    /// Texto humano enriquecido: "EDDF · Aerosoft (VDGS · python handler)".
    pub label: String,
    /// ICAO detectado (sólo para gsx_profile y community_package).
    pub icao: Option<String>,
    /// (v2.1.1) Variantes detectadas: ["vdgs", "novdgs", "handler",
    /// "es", "v2", ...]. Sirve para que la UI muestre chips diferenciados
    /// cuando un .zip trae varias copias del mismo perfil.
    pub variants: Vec<String>,
    /// Path absoluto del archivo extraído (o el original si no se
    /// extrajo). Lo usa el commit.
    pub source_path: String,
    /// Path relativo dentro del archivo original — para mostrar al
    /// usuario, no para abrir.
    pub relative_path: String,
    /// Tamaño en bytes — para mostrar al usuario.
    pub size_bytes: u64,
    /// (v2.1.1) Primeras líneas relevantes del .ini (comentarios,
    /// secciones) — útil para distinguir variantes que sólo difieren
    /// en el contenido pero comparten nombre.
    pub description: Option<String>,
    /// (v8.3) Marcado por defecto en el modal. Todo sí, salvo un
    /// `external_rest` sin ejecutables (p.ej. sólo un readme).
    pub preselect: bool,
}

/// (v8.3) Resultado de guardar contenido externo en la carpeta del usuario.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedExternal {
    /// Carpeta creada (o archivo copiado, si `is_file`).
    pub path: String,
    pub is_file: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DropInspection {
    pub session_id: String,
    /// Path original del archivo dropeado.
    pub archive_path: String,
    /// Lista de items detectados. Vacía → el archivo no es válido.
    pub items: Vec<DropItem>,
    /// True si el archivo era un .ini/.py suelto. El frontend puede
    /// skip el modal e instalar directo.
    pub is_single: bool,
    /// (v5.2.0) True si lo dropeado era una CARPETA (no un archivo). El
    /// frontend NO ofrece "borrar el original" en este caso.
    #[serde(default)]
    pub is_folder: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DropCommitReport {
    pub installed_gsx: Vec<String>,
    pub installed_packages: Vec<String>,
    /// (v6.1) Configs de avión (iFly/PMDG) instaladas en su carpeta `work`.
    #[serde(default)]
    pub installed_configs: Vec<String>,
    /// (v6.2.45) Liveries PMDG/iFly instaladas en Community (formato abierto).
    #[serde(default)]
    pub installed_liveries: Vec<String>,
    /// (v7.2.0) Rutas absolutas de los PAQUETES Community creados para las
    /// liveries (`pmdg-livery-*` / `ifly-livery-*`), una por paquete tocado.
    /// A diferencia de `installed_liveries` (labels humanos), esto trae la
    /// carpeta real → lo usa el tracking de updates de flightsim.to para
    /// registrar cada livery por su `folder_name` (igual que installed_packages).
    #[serde(default)]
    pub installed_livery_packages: Vec<String>,
    pub errors: Vec<String>,
}

/// Inspecciona el archivo dropeado y devuelve la lista de items
/// instalables dentro. Crea una sesión que mantiene el tempdir.
pub fn inspect(
    archive_path: &Path,
    password: Option<&str>,
    sessions: &DropSessions,
) -> anyhow::Result<DropInspection> {
    tracing::info!(target: "drop", "inspect: path={}", archive_path.display());
    cleanup_stale(sessions);
    if !archive_path.exists() {
        anyhow::bail!("{}", crate::tr!("dropInstall.pathNotExist", path = archive_path.display()));
    }

    let session_id = uuid::Uuid::new_v4().to_string();
    let archive_str = archive_path.to_string_lossy().into_owned();

    // (v5.2.0) CARPETA arrastrada: la escaneamos directamente (sin
    // extraer) y enrutamos sus paquetes a Community y/o perfiles a GSX.
    // Igual para MSFS 2020 y 2024.
    if archive_path.is_dir() {
        let mut items = scan_extracted(archive_path)?;
        if items.is_empty() {
            anyhow::bail!("{}", crate::tr!("dropInstall.folderNoContent"));
        }
        label_external(&mut items, archive_path);
        let is_single = items.len() == 1;
        let session = DropSession {
            _tempdir: None,
            archive_path: archive_str.clone(),
            items: items.clone(),
            created_at: std::time::Instant::now(),
            password: None,
        };
        sessions
            .0
            .lock()
            .map_err(|e| anyhow::anyhow!("{}", crate::tr!("dropInstall.mutexPoisoned", e = e)))?
            .insert(session_id.clone(), session);
        tracing::info!(
            target: "drop",
            "sesión {} creada desde CARPETA con {} items",
            session_id, items.len()
        );
        return Ok(DropInspection {
            session_id,
            archive_path: archive_str,
            items,
            is_single,
            is_folder: true,
        });
    }

    let ext = archive_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    tracing::info!(target: "drop", "extension detectada: .{}", ext);

    // .ini / .py sueltos → un solo item, sin extracción.
    if ext == "ini" || ext == "py" {
        // Para archivos sueltos no hay extract_root real — usamos el
        // padre del archivo como referencia para calcular relative.
        let root = archive_path.parent().unwrap_or(Path::new(""));
        let item = classify_gsx_file(archive_path, root)?;
        let session = DropSession {
            _tempdir: None,
            archive_path: archive_str.clone(),
            items: vec![item.clone()],
            created_at: std::time::Instant::now(),
            password: None,
        };
        sessions
            .0
            .lock()
            .map_err(|e| anyhow::anyhow!("{}", crate::tr!("dropInstall.mutexPoisoned", e = e)))?
            .insert(session_id.clone(), session);
        tracing::info!(
            target: "drop",
            "sesión {} creada con 1 item (GSX suelto): {}",
            session_id, item.label
        );
        return Ok(DropInspection {
            session_id,
            archive_path: archive_str,
            items: vec![item],
            is_single: true,
            is_folder: false,
        });
    }

    // (v6.2.56) App / instalador SUELTO (.exe/.msi/...) → NO va a Community; el
    // front pedirá carpeta. Un solo item, sin extracción.
    if is_executable(archive_path) {
        let item = external_file_item(archive_path);
        let session = DropSession {
            _tempdir: None,
            archive_path: archive_str.clone(),
            items: vec![item.clone()],
            created_at: std::time::Instant::now(),
            password: None,
        };
        sessions
            .0
            .lock()
            .map_err(|e| anyhow::anyhow!("{}", crate::tr!("dropInstall.mutexPoisoned", e = e)))?
            .insert(session_id.clone(), session);
        return Ok(DropInspection {
            session_id,
            archive_path: archive_str,
            items: vec![item],
            is_single: true,
            is_folder: false,
        });
    }

    // .zip / .rar / .7z → extraer y enumerar.
    if !matches!(ext.as_str(), "zip" | "rar" | "7z") {
        anyhow::bail!("{}", crate::tr!("dropInstall.unsupportedExt", ext = ext));
    }

    let tempdir = tempfile::tempdir()
        .map_err(|e| anyhow::anyhow!("{}", crate::tr!("dropInstall.tempdirFailed", e = e)))?;
    let temp_path = tempdir.path().to_path_buf();
    tracing::info!(
        target: "drop",
        "extrayendo .{} a {}",
        ext, temp_path.display()
    );

    // (v7) Chequeo de ESPACIO en disco ANTES de extraer. Un addon de alta
    // fidelidad puede pesar >12 GB descomprimido (p.ej. el TFDi MD-11); si no
    // cabe, la extracción muere a mitad con un críptico "rar extract: Write
    // error". Estimamos el tamaño real (suma sin comprimir, sólo lee headers)
    // y, si falta espacio, avisamos claro con un sentinela que el frontend
    // formatea a GB. Sólo RAR/ZIP se estiman barato; .7z se salta el proactivo.
    if let Some(needed) = estimate_uncompressed(archive_path, &ext, password) {
        if let Some(free) = free_disk_bytes(&temp_path) {
            let margin: u64 = 1024 * 1024 * 1024; // 1 GB de colchón (FS + copia a Community)
            if free < needed.saturating_add(margin) {
                tracing::warn!(
                    target: "drop",
                    "sin espacio para extraer: necesita {} bytes, libres {}",
                    needed, free
                );
                anyhow::bail!("NO_SPACE:{needed}:{free}");
            }
            tracing::info!(
                target: "drop",
                "espacio OK: necesita {} bytes, libres {}",
                needed, free
            );
        }
    }

    let do_extract = |pw: Option<&str>| match ext.as_str() {
        "zip" => extract_zip(archive_path, &temp_path, pw),
        "rar" => extract_rar(archive_path, &temp_path, pw),
        "7z" => extract_7z(archive_path, &temp_path, pw),
        _ => unreachable!(),
    };
    let mut extract_result = do_extract(password);
    // (v8.3) La clave que funcionó (la recibida o una conocida) queda en la
    // sesión: `save_external` re-extrae el original con ella.
    let mut used_password = password.map(str::to_string);
    // (v6.2.42 / v7) Si falló por contraseña, probamos AUTOMÁTICAMENTE las
    // contraseñas conocidas (p.ej. la de Skybound, "https://skybound.cx") antes
    // de pedirla. Ahora corre TAMBIÉN cuando ya vino una `password` (la que
    // Skybound lee de la ficha): si esa falla, la lista conocida es el fallback
    // — así una descarga del navegador embebido se instala sin pedir clave.
    if extract_result.is_err() {
        for pw in crate::install::known_archive_passwords() {
            // No re-intentes la MISMA clave que ya falló.
            if password == Some(pw) {
                continue;
            }
            // Limpia lo extraído a medias antes de reintentar.
            if let Ok(rd) = std::fs::read_dir(&temp_path) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        let _ = std::fs::remove_dir_all(&p);
                    } else {
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
            let r = do_extract(Some(pw));
            if r.is_ok() {
                tracing::info!(target: "drop", "extracción OK con contraseña conocida");
                extract_result = r;
                used_password = Some(pw.to_string());
                break;
            }
        }
    }
    if let Err(e) = extract_result {
        let msg = e.to_string().to_lowercase();
        // (v7) Fallo de escritura a mitad de extracción → backstop del chequeo
        // proactivo (que se salta .7z o si no pudo listar, como el MD-11). Cubre
        // unrar ("Write error"), y el io StorageFull de Windows que emiten zip/7z
        // ("not enough space" / "os error 112"). CLAVE: sólo lo llamamos "disco
        // lleno" si el espacio libre AHORA es realmente insuficiente — así un
        // fallo de escritura por OTRA causa (antivirus que bloquea un archivo
        // recién escrito, permiso, IO transitorio) con disco de sobra NO se
        // reporta como falta de espacio (evita el mensaje contradictorio
        // "necesita 3 GB y tienes 200 GB"). Al llenarse el disco, `free` ≈ 0 en
        // el momento del fallo, así que el gate lo distingue de forma fiable.
        let looks_write = msg.contains("write error")
            || msg.contains("write failed")
            || msg.contains("no space")
            || msg.contains("not enough space")
            || msg.contains("storagefull")
            || msg.contains("disk full")
            || msg.contains("os error 112"); // ERROR_DISK_FULL (Windows)
        if looks_write {
            let free = free_disk_bytes(&temp_path);
            let needed = estimate_uncompressed(archive_path, &ext, password);
            let margin: u64 = 1024 * 1024 * 1024; // 1 GB
            // Confirma disco lleno: libre < necesario+margen. Con needed=None
            // (no se pudo estimar) colapsa a libre < 1 GB, que sólo se cumple
            // cuando el disco está de verdad lleno. Si no pudimos leer el disco
            // (free=None) NO afirmamos "sin espacio".
            let is_full = free.map_or(false, |f| f < needed.unwrap_or(0).saturating_add(margin));
            if is_full {
                tracing::warn!(target: "drop", "extracción falló por disco lleno: {}", msg);
                anyhow::bail!("NO_SPACE:{}:{}", needed.unwrap_or(0), free.unwrap_or(0));
            }
        }
        // (v5.2.0) Si el fallo es por contraseña, devolvemos un sentinela
        // que el frontend reconoce para pedirla (o avisar que es errónea).
        let pw_related = msg.contains("password")
            || msg.contains("encrypted")
            || msg.contains("decrypt")
            || msg.contains("wrong");
        if pw_related {
            if password.is_some() {
                anyhow::bail!("WRONG_PASSWORD");
            }
            anyhow::bail!("NEEDS_PASSWORD");
        }
        return Err(e);
    }
    tracing::info!(target: "drop", "extracción completada");

    // (v6.2.46) Aplanar archivos anidados (zip-of-zips): los packs de liveries
    // de flightsim.to vienen como un .zip contenedor con un .zip por matrícula.
    // Solo sobre el TEMP (nunca sobre carpetas del usuario).
    flatten_nested_archives(&temp_path);

    let mut items = scan_extracted(&temp_path)?;
    label_external(&mut items, archive_path);
    tracing::info!(
        target: "drop",
        "scan: {} items detectados ({} GSX + {} Community + {} otros)",
        items.len(),
        items.iter().filter(|i| i.kind == "gsx_profile").count(),
        items.iter().filter(|i| i.kind == "community_package").count(),
        items
            .iter()
            .filter(|i| !matches!(i.kind.as_str(), "gsx_profile" | "community_package"))
            .count(),
    );

    let session = DropSession {
        _tempdir: Some(tempdir),
        archive_path: archive_str.clone(),
        items: items.clone(),
        created_at: std::time::Instant::now(),
        password: used_password,
    };
    sessions
        .0
        .lock()
        .map_err(|e| anyhow::anyhow!("{}", crate::tr!("dropInstall.mutexPoisoned", e = e)))?
        .insert(session_id.clone(), session);

    Ok(DropInspection {
        session_id,
        archive_path: archive_str,
        items,
        is_single: false,
        is_folder: false,
    })
}

/// Instala los items seleccionados. `selected_paths` debe contener
/// los `source_path` (absolutos) de los items a instalar.
///
/// (v2.2.0) Al terminar (con o sin errores), ELIMINA la sesión y su
/// tempdir asociado. Antes el tempdir se quedaba colgado hasta el
/// timeout de 10min o un drop_cancel explícito, lo cual no siempre
/// pasaba si la UI hacía algo inesperado.
pub fn commit(
    session_id: &str,
    selected_paths: &[String],
    community_path: &Path,
    // (v6.1) Versión de MSFS activa del usuario (`pref_sim_version` contiene
    // "2024"). Decide la carpeta de estado `work` de los configs iFly/PMDG.
    prefer_2024: bool,
    sessions: &DropSessions,
) -> anyhow::Result<DropCommitReport> {
    tracing::info!(
        target: "drop",
        "commit: session={} ({} items seleccionados)",
        session_id, selected_paths.len()
    );

    let items = {
        let map = sessions
            .0
            .lock()
            .map_err(|e| anyhow::anyhow!("{}", crate::tr!("dropInstall.mutexPoisoned", e = e)))?;
        match map.get(session_id) {
            Some(s) => s.items.clone(),
            None => anyhow::bail!("{}", crate::tr!("dropInstall.sessionMissing", id = session_id)),
        }
    };

    let mut report = DropCommitReport {
        installed_gsx: Vec::new(),
        installed_packages: Vec::new(),
        installed_configs: Vec::new(),
        installed_liveries: Vec::new(),
        installed_livery_packages: Vec::new(),
        errors: Vec::new(),
    };

    // (v6.2.45) Paquetes manager de liveries tocados en este commit → al
    // final regeneramos su `layout.json` UNA sola vez (aunque se instalen
    // varias liveries en el mismo paquete).
    let mut livery_pkgs_to_relayout: Vec<PathBuf> = Vec::new();

    for path_str in selected_paths {
        let Some(item) = items.iter().find(|i| i.source_path == *path_str) else {
            report
                .errors
                .push(crate::tr!("dropInstall.itemNotInSession", path = path_str));
            tracing::warn!(target: "drop", "item no en sesión: {}", path_str);
            continue;
        };
        match item.kind.as_str() {
            "gsx_profile" => match install_gsx(&PathBuf::from(&item.source_path)) {
                Ok(dest) => {
                    tracing::info!(
                        target: "drop",
                        "GSX instalado: {} → {}",
                        item.label, dest
                    );
                    report.installed_gsx.push(dest);
                }
                Err(e) => {
                    tracing::error!(target: "drop", "GSX falló ({}): {}", item.label, e);
                    report.errors.push(format!("{}: {}", item.label, e));
                }
            },
            "ifly_config" | "pmdg_config" => {
                match install_addon_config(
                    &PathBuf::from(&item.source_path),
                    &item.kind,
                    prefer_2024,
                ) {
                    Ok(dest) => {
                        tracing::info!(
                            target: "drop",
                            "config de avión instalada: {} → {}",
                            item.label, dest
                        );
                        report.installed_configs.push(dest);
                    }
                    Err(e) => {
                        tracing::error!(target: "drop", "config falló ({}): {}", item.label, e);
                        report.errors.push(format!("{}: {}", item.label, e));
                    }
                }
            }
            "pmdg_livery" | "ifly_livery" => {
                let src_dir = PathBuf::from(&item.source_path);
                match crate::pmdg_install::install_livery(&src_dir, community_path) {
                    Ok(manager) => {
                        tracing::info!(
                            target: "drop",
                            "livery instalada: {} → {}",
                            item.label, manager.display()
                        );
                        report.installed_liveries.push(item.label.clone());
                        if !livery_pkgs_to_relayout.contains(&manager) {
                            livery_pkgs_to_relayout.push(manager);
                        }
                    }
                    Err(e) => {
                        tracing::error!(target: "drop", "livery falló ({}): {}", item.label, e);
                        report.errors.push(format!("{}: {}", item.label, e));
                    }
                }
            }
            "community_package" => {
                let src_dir = PathBuf::from(&item.source_path);
                match install_community_package(&src_dir, community_path) {
                    Ok(dest) => {
                        tracing::info!(
                            target: "drop",
                            "Community instalado: {} → {}",
                            item.label, dest
                        );
                        report.installed_packages.push(dest);
                    }
                    Err(e) => {
                        tracing::error!(
                            target: "drop",
                            "Community falló ({}): {}",
                            item.label, e
                        );
                        report.errors.push(format!("{}: {}", item.label, e));
                    }
                }
            }
            other => {
                tracing::warn!(target: "drop", "tipo no instalable: {}", other);
                report
                    .errors
                    .push(crate::tr!("dropInstall.notInstallableType", kind = item.kind));
            }
        }
    }

    // (v6.2.45) Regenerar layout.json de cada paquete manager tocado, una
    // vez, tras copiar todas las liveries seleccionadas.
    for pkg in &livery_pkgs_to_relayout {
        if let Err(e) = crate::pmdg_install::regenerate_layout(pkg) {
            tracing::error!(target: "drop", "layout.json falló ({}): {}", pkg.display(), e);
            report
                .errors
                .push(format!("layout.json {}: {}", pkg.display(), e));
        }
    }

    // (v7.2.0) Exponemos las carpetas de paquete de las liveries (ya
    // deduplicadas en `livery_pkgs_to_relayout`) para que el tracking de
    // updates de flightsim.to las registre por `folder_name`.
    report.installed_livery_packages = livery_pkgs_to_relayout
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();

    // (v2.2.0) Cleanup explícito del tempdir + sesión tras commit.
    // El TempDir se elimina del filesystem cuando hacemos drop() de él
    // (lo trae `tempfile::TempDir`). Quitarlo del HashMap libera la
    // memoria + dispara el cleanup en cascada.
    if let Ok(mut map) = sessions.0.lock() {
        if let Some(removed) = map.remove(session_id) {
            tracing::info!(
                target: "drop",
                "cleanup: tempdir + sesión {} eliminados ({} archivos extraídos liberados)",
                session_id, removed.items.len()
            );
        }
    }

    Ok(report)
}

pub fn cancel(session_id: &str, sessions: &DropSessions) {
    tracing::info!(target: "drop", "cancel: session={}", session_id);
    if let Ok(mut map) = sessions.0.lock() {
        map.remove(session_id);
    }
}

/// Limpia sesiones que llevan > 10 min sin commit/cancel. Llamado
/// periódicamente desde un timer en lib.rs (best-effort, no crítico).
#[allow(dead_code)]
pub fn cleanup_stale(sessions: &DropSessions) {
    if let Ok(mut map) = sessions.0.lock() {
        let now = std::time::Instant::now();
        map.retain(|_, s| now.duration_since(s.created_at).as_secs() < 600);
    }
}

// =============================================================================
// Extracción
// =============================================================================

fn extract_zip(src: &Path, dest: &Path, password: Option<&str>) -> anyhow::Result<()> {
    let file = std::fs::File::open(src)?;
    let mut archive = zip::ZipArchive::new(file)?;
    match password {
        None => archive
            .extract(dest)
            .map_err(|e| anyhow::anyhow!("zip extract: {e}"))?,
        Some(pw) => {
            // Extracción manual con descifrado por entrada (ZipCrypto/AES).
            for i in 0..archive.len() {
                let mut entry = archive
                    .by_index_decrypt(i, pw.as_bytes())
                    .map_err(|e| anyhow::anyhow!("zip decrypt: {e}"))?;
                let Some(rel) = entry.enclosed_name() else { continue };
                let out = dest.join(rel);
                if entry.is_dir() {
                    std::fs::create_dir_all(&out)?;
                } else {
                    if let Some(parent) = out.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    let mut sink = std::fs::File::create(&out)?;
                    std::io::copy(&mut entry, &mut sink)?;
                }
            }
        }
    }
    Ok(())
}

/// Bytes libres en el volumen donde vive `path`. El path puede no existir aún
/// (subimos al ancestro existente — lo que importa es el volumen). `None` si no
/// se pudo consultar (no bloqueamos la extracción por eso).
#[cfg(windows)]
fn free_disk_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut dir = path.to_path_buf();
    while !dir.exists() {
        if !dir.pop() {
            return None;
        }
    }
    let wide: Vec<u16> = dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free_avail: u64 = 0;
    // SAFETY: `wide` es NUL-terminado y vive durante la llamada; `free_avail`
    // es un u64 válido en el stack.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free_avail), None, None).ok()? };
    Some(free_avail)
}
#[cfg(not(windows))]
fn free_disk_bytes(_path: &Path) -> Option<u64> {
    None
}

/// Tamaño TOTAL sin comprimir del archivo (para chequear espacio antes de
/// extraer). RAR y ZIP se listan barato (sólo headers, sin descomprimir); .7z
/// no expone la suma fácilmente → `None` (se salta el chequeo proactivo, pero
/// el backstop reactivo sobre "Write error" igual cubre el disco lleno).
fn estimate_uncompressed(archive: &Path, ext: &str, password: Option<&str>) -> Option<u64> {
    match ext {
        "rar" => {
            let opened = match password {
                Some(pw) => unrar::Archive::with_password(archive, pw).open_for_listing(),
                None => unrar::Archive::new(archive).open_for_listing(),
            }
            .ok()?;
            let mut total: u64 = 0;
            for e in opened {
                match e {
                    Ok(h) => total = total.saturating_add(h.unpacked_size),
                    // Un header ilegible corta el conteo; devolvemos lo sumado
                    // (mejor una estimación parcial que ninguna).
                    Err(_) => break,
                }
            }
            Some(total)
        }
        "zip" => {
            let f = std::fs::File::open(archive).ok()?;
            let mut z = zip::ZipArchive::new(f).ok()?;
            let mut total: u64 = 0;
            for i in 0..z.len() {
                if let Ok(e) = z.by_index(i) {
                    total = total.saturating_add(e.size());
                }
            }
            Some(total)
        }
        _ => None,
    }
}

pub(crate) fn rar_entry_path_is_unsafe(p: &Path) -> bool {
    use std::path::Component;
    if p.is_absolute() {
        return true;
    }
    for c in p.components() {
        match c {
            Component::ParentDir => return true,
            Component::Prefix(_) => return true,
            Component::Normal(s) => {
                if let Some(s) = s.to_str() {
                    if s.contains(':') {
                        return true;
                    }
                }
            }
            _ => {}
        }
    }
    false
}

fn extract_rar(src: &Path, dest: &Path, password: Option<&str>) -> anyhow::Result<()> {
    let mut iter = match password {
        Some(pw) => unrar::Archive::with_password(src, pw)
            .open_for_processing()
            .map_err(|e| anyhow::anyhow!("rar open: {e}"))?,
        None => unrar::Archive::new(src)
            .open_for_processing()
            .map_err(|e| anyhow::anyhow!("rar open: {e}"))?,
    };
    loop {
        let header = match iter.read_header() {
            Ok(Some(h)) => h,
            Ok(None) => break,
            Err(e) => anyhow::bail!("rar read header: {e}"),
        };
        if rar_entry_path_is_unsafe(&header.entry().filename) {
            tracing::warn!(
                target: "drop",
                "entrada RAR con ruta insegura omitida: {}",
                header.entry().filename.display()
            );
            iter = header
                .skip()
                .map_err(|e| anyhow::anyhow!("rar skip: {e}"))?;
            continue;
        }
        iter = header
            .extract_with_base(dest)
            .map_err(|e| anyhow::anyhow!("rar extract: {e}"))?;
    }
    Ok(())
}

fn extract_7z(src: &Path, dest: &Path, password: Option<&str>) -> anyhow::Result<()> {
    // (v7) Usa el guard anti "7z-slip" compartido (rechaza entradas `..`/
    // absolutas/con drive) — el extractor por defecto del crate no valida rutas.
    match password {
        Some(pw) => {
            let file = std::fs::File::open(src).map_err(|e| anyhow::anyhow!("7z open: {e}"))?;
            sevenz_rust2::decompress_with_extract_fn_and_password(
                file,
                dest,
                sevenz_rust2::Password::from(pw),
                crate::install::safe_7z_entry,
            )
            .map_err(|e| anyhow::anyhow!("7z extract: {e}"))?;
        }
        None => sevenz_rust2::decompress_file_with_extract_fn(src, dest, crate::install::safe_7z_entry)
            .map_err(|e| anyhow::anyhow!("7z extract: {e}"))?,
    }
    Ok(())
}

// =============================================================================
// Aplanado de archivos anidados (zip-of-zips)
// =============================================================================

fn is_archive_ext(p: &Path) -> bool {
    matches!(
        p.extension()
            .and_then(|s| s.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("zip") | Some("rar") | Some("7z")
    )
}

fn extract_any(src: &Path, dest: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dest)?;
    match src
        .extension()
        .and_then(|s| s.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("zip") => extract_zip(src, dest, None),
        Some("rar") => extract_rar(src, dest, None),
        Some("7z") => extract_7z(src, dest, None),
        _ => anyhow::bail!("extensión no soportada"),
    }
}

/// Directorios que contienen `manifest.json` (paquetes Community). Sus
/// archivos internos NO se aplanan (podrían ser assets del paquete).
fn collect_manifest_dirs(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in walkdir::WalkDir::new(root).into_iter().flatten() {
        if entry.file_type().is_file() && entry.file_name() == "manifest.json" {
            if let Some(p) = entry.path().parent() {
                out.push(p.to_path_buf());
            }
        }
    }
    out
}

/// (v6.2.46) Extrae en sitio cada `.zip/.rar/.7z` anidado que NO esté dentro
/// de un paquete Community, e itera hasta que no queden (tope de seguridad).
/// Solo debe llamarse sobre un directorio TEMPORAL — nunca sobre carpetas del
/// usuario, porque borra los archivos comprimidos tras extraerlos.
fn flatten_nested_archives(root: &Path) {
    let mut failed: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    for _ in 0..128 {
        let manifest_dirs = collect_manifest_dirs(root);
        let next = walkdir::WalkDir::new(root)
            .into_iter()
            .flatten()
            .map(|e| e.path().to_path_buf())
            .find(|p| {
                p.is_file()
                    && !failed.contains(p)
                    && is_archive_ext(p)
                    && !manifest_dirs.iter().any(|d| p.starts_with(d))
            });
        let Some(arc) = next else { break };
        let parent = arc.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| root.to_path_buf());
        let stem = arc
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("nested")
            .to_string();
        let mut dest = parent.join(&stem);
        let mut n = 1;
        while dest.exists() {
            dest = parent.join(format!("{stem}_{n}"));
            n += 1;
        }
        match extract_any(&arc, &dest) {
            Ok(()) => {
                let _ = std::fs::remove_file(&arc);
                tracing::info!(
                    target: "drop",
                    "archivo anidado extraído: {} → {}",
                    arc.display(), dest.display()
                );
            }
            Err(e) => {
                tracing::warn!(
                    target: "drop",
                    "no pude extraer anidado {}: {} (se ignora)",
                    arc.display(), e
                );
                failed.insert(arc);
            }
        }
    }
}

// =============================================================================
// Scan + classify
// =============================================================================

fn scan_extracted(root: &Path) -> anyhow::Result<Vec<DropItem>> {
    let mut items = Vec::new();
    // Paso 1 — encontrar TODOS los manifest.json de Community.
    let mut community_dirs: Vec<PathBuf> = Vec::new();
    for entry in walkdir::WalkDir::new(root) {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        if !entry.file_type().is_file() {
            continue;
        }
        if entry.file_name() != "manifest.json" {
            continue;
        }
        if let Some(parent) = entry.path().parent() {
            community_dirs.push(parent.to_path_buf());
        }
    }
    tracing::debug!(
        target: "drop",
        "scan: {} manifest.json encontrados",
        community_dirs.len()
    );

    for dir in &community_dirs {
        match classify_community_dir(dir, root) {
            Ok(item) => items.push(item),
            Err(e) => {
                tracing::warn!(
                    target: "drop",
                    "manifest inválido en {}: {}",
                    dir.display(), e
                );
            }
        }
    }

    // (v6.2.48) Liveries PMDG/iFly detectadas ANTES del scan de `.ini` — para
    // poder excluir sus `.ini` internos. Excluimos las que viven dentro de un
    // paquete Community (con manifest): se instalan con él.
    let liveries: Vec<crate::pmdg_install::LiveryInfo> =
        crate::pmdg_install::find_liveries(root)
            .into_iter()
            .filter(|liv| !community_dirs.iter().any(|d| liv.path.starts_with(d)))
            .collect();
    let livery_dirs: Vec<PathBuf> = liveries.iter().map(|l| l.path.clone()).collect();

    // Paso 2 — .ini/.py de GSX. Excluimos los que estén DENTRO de un
    // community_dir o de una livery.
    for entry in walkdir::WalkDir::new(root) {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let ext = entry
            .path()
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext != "ini" && ext != "py" {
            continue;
        }
        // (v6.2.48) `.ini` DENTRO de una livery (p.ej. `options.ini`) NO es un
        // config de `work`: es parte de la livery y se instala CON ella a
        // Community (PMDG lo lee de ahí). El `.ini` que va a `work\Aircraft` es
        // el nombrado con la MATRÍCULA, que viene SUELTO (fuera de la livery).
        if livery_dirs.iter().any(|d| entry.path().starts_with(d)) {
            continue;
        }
        if community_dirs.iter().any(|d| entry.path().starts_with(d)) {
            // (v6.1) Las .ini DENTRO de un paquete normalmente van con él a
            // Community. EXCEPCIÓN: configs de avión iFly/PMDG (por firma de
            // contenido) — esas SÍ las separamos y enrutamos a la carpeta `work`
            // del addon. Es el caso de los livery packs que traen el .ini de
            // iFly dentro: el texturizado va a Community y el config a `work`.
            if ext == "ini" {
                let owner = detect_ini_owner(entry.path());
                if owner == "ifly_config" || owner == "pmdg_config" {
                    if let Ok(item) = classify_gsx_file(entry.path(), root) {
                        items.push(item);
                    }
                }
            }
            continue;
        }
        if let Ok(item) = classify_gsx_file(entry.path(), root) {
            items.push(item);
        }
    }

    // Paso 3 (v6.2.45) — liveries PMDG/iFly en formato abierto (una por item).
    for liv in &liveries {
        items.push(livery_to_item(liv, root));
    }

    // Paso 4 (v8.3) — lo que NO va a MSFS (apps, instaladores, navdata,
    // readmes…). Sin nada de MSFS → UN item `external_content`: todo el archivo
    // se guarda en la carpeta que elija el usuario. Con contenido de MSFS → un
    // item `external_rest` con lo que sobra, marcado por defecto sólo si trae
    // ejecutables (un readme suelto no merece pedir carpeta).
    let has_msfs_content = !items.is_empty();
    let claimed: Vec<PathBuf> = items.iter().map(|i| PathBuf::from(&i.source_path)).collect();
    let leftovers = leftover_files(root, &claimed);
    if !leftovers.is_empty() {
        items.push(external_item(root, &leftovers, has_msfs_content));
    }

    // A06: variantes con el mismo destino → sólo preseleccionar la primera.
    {
        let mut seen_folders = std::collections::HashSet::new();
        for item in items.iter_mut() {
            if item.kind != "community_package" { continue; }
            let dest = PathBuf::from(&item.source_path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !seen_folders.insert(dest) {
                item.preselect = false;
            }
        }
    }

    // (v2.1.1) Ordenar items por relative_path para que las variantes
    // del mismo perfil queden agrupadas visualmente.
    items.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

    Ok(items)
}

// =============================================================================
// (v8.3) Contenido que no va a MSFS → carpeta del usuario
// =============================================================================

/// Ejecutable / instalador de Windows (por extensión).
fn is_executable(p: &Path) -> bool {
    matches!(
        p.extension()
            .and_then(|s| s.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("exe" | "msi" | "msix" | "msixbundle" | "appx" | "bat" | "cmd")
    )
}

/// Archivos que no aportan nada (metadatos de Windows/macOS, accesos directos
/// a webs): ni cuentan como "resto" ni se copian.
fn is_junk(p: &Path) -> bool {
    if p.components().any(|c| c.as_os_str().eq_ignore_ascii_case("__MACOSX")) {
        return true;
    }
    let name = p
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(name.as_str(), "thumbs.db" | "desktop.ini" | ".ds_store")
        || name.ends_with(".url")
        || name.ends_with(".lnk")
}

/// Archivos de `root` que no pertenecen a ningún item de MSFS (`claimed` son
/// sus `source_path`: carpetas de paquete/livery o archivos .ini/.py).
fn leftover_files(root: &Path, claimed: &[PathBuf]) -> Vec<PathBuf> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| !is_junk(p.strip_prefix(root).unwrap_or(p)))
        .filter(|p| !claimed.iter().any(|c| p.starts_with(c)))
        .collect()
}

/// Item `external_content` / `external_rest` para los archivos sobrantes.
/// `source_path` es la raíz (clave única en la sesión); el label definitivo
/// de `external_content` lo pone `label_external` con el nombre del archivo.
fn external_item(root: &Path, files: &[PathBuf], is_rest: bool) -> DropItem {
    let rel = |p: &Path| p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/");
    let mut exes: Vec<&PathBuf> = files.iter().filter(|p| is_executable(p)).collect();
    // Primero los de menos profundidad y los que parecen instaladores.
    exes.sort_by_key(|p| {
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        let installer = name.contains("setup") || name.contains("install");
        (p.components().count(), !installer, name)
    });
    let mut variants: Vec<String> = exes
        .iter()
        .take(3)
        .filter_map(|p| p.file_name().and_then(|s| s.to_str()).map(String::from))
        .collect();
    if exes.len() > 3 {
        variants.push(format!("+{}", exes.len() - 3));
    }
    variants.push(crate::tr!("dropInstall.notForCommunity"));

    let mut listing: Vec<String> = files.iter().map(|p| rel(p)).collect();
    listing.sort();
    const PREVIEW: usize = 15;
    let mut description = listing.iter().take(PREVIEW).cloned().collect::<Vec<_>>().join("\n");
    if listing.len() > PREVIEW {
        description.push_str(&format!("\n… (+{})", listing.len() - PREVIEW));
    }
    let size_bytes = files
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .sum();
    DropItem {
        kind: if is_rest { "external_rest" } else { "external_content" }.to_string(),
        label: if is_rest {
            crate::tr!("dropInstall.restLabel")
        } else {
            root.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string()
        },
        icao: None,
        variants,
        source_path: root.to_string_lossy().into_owned(),
        relative_path: crate::tr!("dropInstall.filesCount", n = files.len()),
        size_bytes,
        description: Some(description),
        preselect: !is_rest || !exes.is_empty(),
    }
}

/// `external_content` de un ejecutable suelto (.exe/.msi/…): se copia tal cual.
fn external_file_item(file: &Path) -> DropItem {
    let file_name = file.file_name().and_then(|s| s.to_str()).unwrap_or("app.exe").to_string();
    DropItem {
        kind: "external_content".to_string(),
        label: file_name.clone(),
        icao: None,
        variants: vec![file_name, crate::tr!("dropInstall.notForCommunity")],
        source_path: file.to_string_lossy().into_owned(),
        relative_path: crate::tr!("dropInstall.filesCount", n = 1),
        size_bytes: std::fs::metadata(file).map(|m| m.len()).unwrap_or(0),
        description: None,
        preselect: true,
    }
}

/// El `external_content` de un archivo/carpeta se llama como él (sin extensión).
fn label_external(items: &mut [DropItem], original: &Path) {
    let stem = if original.is_dir() {
        original.file_name()
    } else {
        original.file_stem()
    }
    .and_then(|s| s.to_str())
    .unwrap_or("")
    .to_string();
    for it in items.iter_mut().filter(|i| i.kind == "external_content") {
        if !stem.is_empty() {
            it.label = stem.clone();
        }
    }
}

/// Lo que `save_external` necesita de la sesión, copiado para soltar el lock
/// y trabajar en un hilo aparte (extraer/copiar puede tardar con GB).
pub struct ExternalJob {
    archive_path: PathBuf,
    password: Option<String>,
    root: PathBuf,
    item: DropItem,
    /// `source_path` de los demás items (los de MSFS) — fuera del "resto".
    claimed: Vec<PathBuf>,
}

pub fn external_job(
    session_id: &str,
    source_path: &str,
    sessions: &DropSessions,
) -> anyhow::Result<ExternalJob> {
    let map = sessions
        .0
        .lock()
        .map_err(|e| anyhow::anyhow!("{}", crate::tr!("dropInstall.mutexPoisoned", e = e)))?;
    let s = map
        .get(session_id)
        .ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("dropInstall.sessionMissing", id = session_id)))?;
    let item = s
        .items
        .iter()
        .find(|i| i.source_path == source_path)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("dropInstall.itemNotInSession", path = source_path)))?;
    if !matches!(item.kind.as_str(), "external_content" | "external_rest") {
        anyhow::bail!("{}", crate::tr!("dropInstall.notInstallableType", kind = item.kind));
    }
    let archive_path = PathBuf::from(&s.archive_path);
    let root = match &s._tempdir {
        Some(t) => t.path().to_path_buf(),
        None if archive_path.is_dir() => archive_path.clone(),
        None => archive_path.parent().map(Path::to_path_buf).unwrap_or_default(),
    };
    let claimed = s
        .items
        .iter()
        .filter(|i| i.source_path != source_path)
        .map(|i| PathBuf::from(&i.source_path))
        .collect();
    Ok(ExternalJob { archive_path, password: s.password.clone(), root, item, claimed })
}

/// Guarda el contenido externo en `dest_folder` SIN tocar Community:
///   · ejecutable suelto → se copia tal cual (`is_file`);
///   · archivo comprimido → se RE-EXTRAE el original (sin abrir los .zip de
///     dentro: el navdata de Fenix, p.ej., debe quedar como .zip);
///   · carpeta arrastrada → se copia;
///   · `external_rest` → se copian los sobrantes de la extracción.
/// Se trabaja en una carpeta temporal dentro del destino y al final se le da
/// nombre: si el archivo trae UNA carpeta, se usa la suya (evita
/// "Addon/Addon/…"); si no (y siempre en el "resto"), `name` (o el label).
/// Nunca sobrescribe: si el nombre existe se usa "Nombre (2)".
pub fn save_external(
    job: &ExternalJob,
    dest_folder: &Path,
    name: Option<&str>,
) -> anyhow::Result<SavedExternal> {
    std::fs::create_dir_all(dest_folder)?;
    let src = &job.archive_path;
    let is_content = job.item.kind == "external_content";

    if is_content && src.is_file() && !is_archive_ext(src) {
        check_free_space(dest_folder, job.item.size_bytes)?;
        let file_name = src
            .file_name()
            .ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("dropInstall.fileNoName")))?;
        let target = unique_path(&dest_folder.join(file_name));
        std::fs::copy(src, &target)?;
        tracing::info!(target: "drop", "externo copiado: {} → {}", src.display(), target.display());
        return Ok(SavedExternal { path: target.to_string_lossy().into_owned(), is_file: true });
    }

    check_free_space(dest_folder, job.item.size_bytes)?;
    let staging = dest_folder.join(format!(".simfleet-guardando-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&staging)?;
    let filled = if !is_content {
        copy_filtered(&job.root, &staging, &job.claimed)
    } else if src.is_dir() {
        copy_filtered(src, &staging, &[])
    } else {
        extract_original(src, &staging, job.password.as_deref())
    };
    if let Err(e) = filled {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }

    let entries: Vec<PathBuf> = std::fs::read_dir(&staging)?
        .flatten()
        .map(|e| e.path())
        .collect();
    if entries.is_empty() {
        let _ = std::fs::remove_dir_all(&staging);
        anyhow::bail!("{}", crate::tr!("dropInstall.externalEmpty"));
    }
    // El "resto" siempre lleva el nombre del addon: su única carpeta suele ser
    // genérica ("Crack", "Tools").
    let (from, base) = if is_content && entries.len() == 1 && entries[0].is_dir() {
        let n = entries[0].file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        (entries[0].clone(), sanitize_folder_name(&n))
    } else {
        (staging.clone(), sanitize_folder_name(name.unwrap_or(&job.item.label)))
    };
    let target = unique_path(&dest_folder.join(base));
    std::fs::rename(&from, &target)?;
    if from != staging {
        let _ = std::fs::remove_dir_all(&staging);
    }
    tracing::info!(
        target: "drop",
        "externo guardado ({}): {} → {}",
        job.item.kind, src.display(), target.display()
    );
    Ok(SavedExternal { path: target.to_string_lossy().into_owned(), is_file: false })
}

/// Re-extrae el archivo original tal cual (con la clave de la sesión y, si
/// falla, las conocidas). Sin aplanar archivos anidados.
fn extract_original(src: &Path, dest: &Path, password: Option<&str>) -> anyhow::Result<()> {
    let ext = src
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let run = |pw: Option<&str>| match ext.as_str() {
        "zip" => extract_zip(src, dest, pw),
        "rar" => extract_rar(src, dest, pw),
        "7z" => extract_7z(src, dest, pw),
        other => anyhow::bail!("{}", crate::tr!("dropInstall.unsupportedExt", ext = other)),
    };
    let mut result = run(password);
    if result.is_err() {
        for pw in crate::install::known_archive_passwords() {
            if password == Some(*pw) {
                continue;
            }
            if let Ok(rd) = std::fs::read_dir(dest) {
                for e in rd.flatten() {
                    let p = e.path();
                    let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
                }
            }
            result = run(Some(pw));
            if result.is_ok() {
                break;
            }
        }
    }
    result
}

/// Copia el árbol `src` → `dest` saltando basura y lo que cuelgue de `skip`.
fn copy_filtered(src: &Path, dest: &Path, skip: &[PathBuf]) -> anyhow::Result<()> {
    for path in leftover_files(src, skip) {
        let rel = path.strip_prefix(src).unwrap_or(&path);
        let target = dest.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&path, &target)?;
    }
    Ok(())
}

/// Falla con el sentinela `NO_SPACE:<necesario>:<libre>` (el frontend lo
/// formatea) si el destino no tiene sitio para `needed` + 256 MB.
fn check_free_space(dest: &Path, needed: u64) -> anyhow::Result<()> {
    const MARGIN: u64 = 256 * 1024 * 1024;
    if let Some(free) = free_disk_bytes(dest) {
        if free < needed.saturating_add(MARGIN) {
            anyhow::bail!("NO_SPACE:{needed}:{free}");
        }
    }
    Ok(())
}

/// `p` si no existe; si no, "nombre (2)", "nombre (3)"… (conserva la extensión
/// de los archivos).
fn unique_path(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    let parent = p.parent().unwrap_or(Path::new(""));
    let is_file_like = p.is_file();
    let stem = if is_file_like { p.file_stem() } else { p.file_name() }
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = if is_file_like {
        p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default()
    } else {
        String::new()
    };
    (2..)
        .map(|n| parent.join(format!("{stem} ({n}){ext}")))
        .find(|c| !c.exists())
        .expect("rango infinito")
}

/// Nombre de carpeta válido en Windows.
fn sanitize_folder_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed: String = collapsed.trim_end_matches(['.', ' ']).chars().take(100).collect();
    let trimmed = trimmed.trim().to_string();
    if trimmed.is_empty() { "SimFleet".to_string() } else { trimmed }
}

/// (v6.2.45) Convierte una livery detectada en un `DropItem` selectable.
fn livery_to_item(liv: &crate::pmdg_install::LiveryInfo, root: &Path) -> DropItem {
    use crate::pmdg_install::AcType;
    let kind = match liv.ac_type {
        AcType::Pmdg => "pmdg_livery",
        AcType::Ifly => "ifly_livery",
    };
    let relative_path = liv
        .path
        .strip_prefix(root)
        .unwrap_or(&liv.path)
        .to_string_lossy()
        .into_owned();
    let size_bytes = dir_size(&liv.path);
    // Chips: avión + variante. La aerolínea (si hay) va en el label.
    let mut variants = vec![liv.ac_key.clone()];
    if let Some(v) = &liv.variant_label {
        variants.push(v.clone());
    }
    let label = match &liv.airline {
        Some(a) => format!("{} · {}", a, liv.ac_key),
        None => format!("{} · {}", liv.name, liv.ac_key),
    };
    DropItem {
        kind: kind.to_string(),
        label,
        icao: None,
        variants,
        source_path: liv.path.to_string_lossy().into_owned(),
        relative_path,
        size_bytes,
        description: None,
        preselect: true,
    }
}

/// Tamaño total (bytes) de un directorio, best-effort.
fn dir_size(dir: &Path) -> u64 {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

/// (v2.1.1) Construye un label detallado para un archivo GSX.
/// Detecta variantes (VDGS / noVDGS / handler / locale) a partir de:
///   1. Filename suffixes (`-vdgs`, `_novdgs`, `_handler`, `-es`, etc.)
///   2. Subcarpeta (`novdgs/EDDF.ini` → variant "noVDGS folder")
///   3. Comentarios al inicio del .ini (`; Variant: VDGS`, etc.)
/// (v6.1) Dueño real de un `.ini`/`.py` suelto. Antes la app asumía que TODO
/// `.ini` era un perfil de GSX y lo metía en `%APPDATA%\Virtuali\GSX\MSFS` —
/// pero a veces son CONFIGS de aviones (iFly, PMDG) que van a la carpeta `work`
/// del paquete. Detectamos el dueño por la FIRMA de contenido (claves/secciones
/// propias de cada addon), no por el nombre.
///
///   · iFly: `[CabinAnno]`, `JoystickSensitivity`, `IRU_Alignment`,
///     `IntelligentCruise…`, `Engine_Type=` → `<pkg ifly>/work/`.
///   · PMDG: `[Displays]` + `PFD_…`/`Glass_…`, `LastPosValid` → per-matrícula
///     a `<pkg pmdg>/work/Aircraft/`.
///   · Resto → perfil de GSX (comportamiento original).
fn detect_ini_owner(file_path: &Path) -> &'static str {
    // .py siempre es script de GSX.
    if file_path.extension().and_then(|s| s.to_str()).map(|e| e.eq_ignore_ascii_case("py")).unwrap_or(false) {
        return "gsx_profile";
    }
    let content = match std::fs::read_to_string(file_path) {
        Ok(s) => s,
        // Algunos .ini de PMDG/iFly traen bytes no-UTF8: leemos lossy.
        Err(_) => match std::fs::read(file_path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(_) => return "unknown_ini",
        },
    };
    let c = content.to_ascii_lowercase();
    // iFly — secciones/claves inconfundibles.
    if c.contains("[cabinanno")
        || c.contains("joysticksensitivity")
        || c.contains("iru_alignment")
        || c.contains("intelligentcruise")
        || c.contains("engine_type=")
        || c.contains("acarsweather")
        || c.contains("soundvolumecockpit")
    {
        return "ifly_config";
    }
    // PMDG — displays/opciones del FMC.
    if c.contains("pfd_")
        || c.contains("glass_pfd")
        || c.contains("lastposvalid")
        || c.contains("[displays]")
        || c.contains("[wxr]")
        || c.contains("[cdu]")
    {
        return "pmdg_config";
    }
    // GSX — secciones típicas de un perfil de aeropuerto.
    if c.contains("[departure]")
        || c.contains("[arrival]")
        || c.contains("[refueling]")
        || c.contains("[deboarding]")
        || c.contains("[boarding]")
        || c.contains("pushbacktype")
        || c.contains("latitude=")
    {
        return "gsx_profile";
    }
    "unknown_ini"
}

fn classify_gsx_file(file_path: &Path, extract_root: &Path) -> anyhow::Result<DropItem> {
    let file_name = file_path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| crate::tr!("drop.fallbackFile"));
    let stem = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&file_name)
        .to_string();
    let ext = file_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let icao = leading_icao_from_filename(&stem);
    let size = std::fs::metadata(file_path).map(|m| m.len()).unwrap_or(0);

    // (v2.1.1) FIX del bug del relative_path — antes hacía strip_prefix
    // sobre `archive_path.parent()` que está en otro directorio (Downloads
    // vs Temp), y siempre fallaba → fallback a file_name solo. Ahora
    // strip_prefix sobre el extract_root (donde realmente vive el archivo)
    // y devolvemos el path COMPLETO dentro del archive (e.g.
    // "novdgs/EDDF-Aerosoft.ini").
    let rel_path: PathBuf = file_path
        .strip_prefix(extract_root)
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|_| PathBuf::from(&file_name));
    let rel = rel_path.to_string_lossy().replace('\\', "/");

    // ─── Variant detection ──────────────────────────────────────────
    let mut variants: Vec<String> = Vec::new();
    let stem_lower = stem.to_ascii_lowercase();

    // Por extensión.
    if ext == "py" {
        if stem_lower.contains("handler") {
            variants.push("python handler".to_string());
        } else {
            variants.push("python script".to_string());
        }
    }

    // Por filename suffix.
    if stem_lower.contains("novdgs") || stem_lower.contains("no_vdgs") || stem_lower.contains("no-vdgs") {
        variants.push(crate::tr!("dropInstall.withoutVdgs"));
    } else if stem_lower.contains("vdgs") {
        variants.push(crate::tr!("dropInstall.withVdgs"));
    }
    if stem_lower.contains("safedock") {
        variants.push("Safedock".to_string());
    }
    // Locale codes: -es, -en, -de, -fr, -it, -pt
    let locale_re = ["-es", "_es", "-en", "_en", "-de", "_de", "-fr", "_fr"];
    for suffix in locale_re {
        if stem_lower.ends_with(suffix) || stem_lower.contains(&format!("{}-", suffix)) {
            let code = suffix.trim_start_matches(['-', '_']);
            variants.push(crate::tr!("dropInstall.language", code = code.to_ascii_uppercase()));
            break;
        }
    }
    // Versión inline: -v1, _v2, etc.
    if let Some(cap) = regex::Regex::new(r"[-_]v(\d+(?:\.\d+)*)")
        .ok()
        .and_then(|r| r.captures(&stem_lower))
    {
        if let Some(v) = cap.get(1) {
            variants.push(format!("v{}", v.as_str()));
        }
    }

    // Por subfolder en el archive.
    if let Some(parent_rel) = rel_path.parent() {
        let parent_str = parent_rel.to_string_lossy().to_ascii_lowercase();
        if !parent_str.is_empty() && parent_str != "/" && parent_str != "." {
            // Si el subfolder contiene VDGS/noVDGS/etc, ya lo añadimos
            // arriba via filename — evitamos duplicar.
            let normalized_parent = parent_str.replace(['/', '_'], "-");
            if !variants.iter().any(|v| normalized_parent.contains(&v.to_ascii_lowercase())) {
                // Mostramos el subfolder como variant si tiene info útil.
                if normalized_parent.contains("vdgs")
                    || normalized_parent.contains("novdgs")
                    || normalized_parent.contains("safedock")
                    || normalized_parent.contains("aerosoft")
                    || normalized_parent.contains("mkstudios")
                    || normalized_parent.contains("flytampa")
                    || normalized_parent.len() <= 30
                {
                    variants.push(crate::tr!("dropInstall.folder", name = parent_str));
                }
            }
        }
    }

    // ─── Inspect file content (sólo .ini, primeras ~2KB) ────────────
    let description = if ext == "ini" {
        read_ini_header(file_path)
    } else {
        None
    };

    // Si el contenido aporta "Variant: X" lo metemos como variant.
    if let Some(ref desc) = description {
        for line in desc.lines() {
            let lower = line.to_ascii_lowercase();
            if let Some(rest) = lower.strip_prefix(";").and_then(|s| s.trim_start().strip_prefix("variant")).or_else(|| {
                lower.strip_prefix("#").and_then(|s| s.trim_start().strip_prefix("variant"))
            }) {
                let cleaned: String = rest
                    .trim_start_matches([':', '=', ' '])
                    .chars()
                    .take(40)
                    .collect();
                if !cleaned.is_empty() {
                    variants.push(format!("variant: {}", cleaned));
                }
            }
        }
    }

    // Deduplicate.
    variants.dedup();

    // (v6.1) Detecta el dueño real del .ini (GSX / iFly / PMDG).
    let kind = detect_ini_owner(file_path);

    // ─── Build label ─────────────────────────────────────────────────
    // Para configs de avión la matrícula/ICAO de aeropuerto no aplica; el
    // prefijo deja claro que NO es un perfil de GSX.
    let prefix = match kind {
        "ifly_config" => Some("iFly"),
        "pmdg_config" => Some("PMDG"),
        _ => None,
    };
    let base_label = match (prefix, &icao) {
        (Some(p), _) => format!("{} · {}", p, file_name),
        (None, Some(i)) => format!("{} · {}", i, file_name),
        (None, None) => file_name.clone(),
    };
    let label = if variants.is_empty() {
        base_label
    } else {
        format!("{}  —  {}", base_label, variants.join(" · "))
    };

    Ok(DropItem {
        kind: kind.to_string(),
        label,
        // El ICAO de aeropuerto solo aplica a perfiles GSX.
        icao: if kind == "gsx_profile" { icao } else { None },
        variants,
        source_path: file_path.to_string_lossy().into_owned(),
        relative_path: rel,
        size_bytes: size,
        description,
        preselect: true,
    })
}

/// Lee los primeros bytes del .ini y devuelve hasta 8 líneas no vacías
/// como descripción para mostrar al usuario.
fn read_ini_header(path: &Path) -> Option<String> {
    use std::io::{BufRead, BufReader};
    let file = std::fs::File::open(path).ok()?;
    let reader = BufReader::new(file);
    let mut lines = Vec::new();
    for line in reader.lines().take(40) {
        let line = line.ok()?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        lines.push(trimmed.to_string());
        if lines.len() >= 8 {
            break;
        }
    }
    if lines.is_empty() {
        return None;
    }
    Some(lines.join("\n"))
}

fn classify_community_dir(dir: &Path, root: &Path) -> anyhow::Result<DropItem> {
    let folder_name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| crate::tr!("drop.fallbackPackage"));
    let manifest_path = dir.join("manifest.json");
    let manifest_text = std::fs::read_to_string(&manifest_path)?;
    let manifest: serde_json::Value = serde_json::from_str(&manifest_text)?;
    let title = manifest
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or(&folder_name)
        .to_string();
    let content_type = manifest
        .get("content_type")
        .and_then(|v| v.as_str())
        .map(String::from);
    let icao = extract_icao(&folder_name).or_else(|| extract_icao(&title));
    let size = directory_size(dir).unwrap_or(0);
    let rel = dir
        .strip_prefix(root)
        .ok()
        .and_then(|p| p.to_str())
        .map(String::from)
        .unwrap_or_else(|| folder_name.to_string());
    let ct = content_type
        .as_deref()
        .map(|s| s.to_string())
        .unwrap_or_else(|| crate::tr!("dropInstall.package"));
    let label = format!("{} ({})", title, ct);
    Ok(DropItem {
        kind: "community_package".to_string(),
        label,
        icao,
        variants: Vec::new(),
        source_path: dir.to_string_lossy().into_owned(),
        relative_path: rel,
        size_bytes: size,
        description: None,
        preselect: true,
    })
}

// =============================================================================
// Install actions
// =============================================================================

fn install_gsx(src: &Path) -> anyhow::Result<String> {
    let folder = gsx_profiles_folder().ok_or_else(|| {
        anyhow::anyhow!("{}", crate::tr!("dropInstall.gsxPathUnresolved"))
    })?;
    std::fs::create_dir_all(&folder)?;
    let file_name = src
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("dropInstall.fileNoName")))?;
    let dest = folder.join(file_name);
    tracing::info!(
        target: "drop",
        "copiando GSX {} → {}",
        src.display(), dest.display()
    );
    crate::user_backup::copy_over(src, &dest, "gsx-profiles")?;
    Ok(dest.to_string_lossy().into_owned())
}

/// (v6.1, ampliado v6.2.45) Instala una config de avión (iFly/PMDG) en la
/// carpeta `work` de su paquete, dentro del PERFIL DE ESTADO de MSFS (NO en
/// Community):
///   · iFly  → `<root>/ifly-aircraft-*/work/<archivo>`
///   · PMDG  → `<root>/pmdg-aircraft-*/work/Aircraft/<matrícula>.ini`
///     (nombramos por `atc_id` del `livery.cfg` adyacente, como la app de
///     doguer27; con varias variantes PMDG preferimos la que ya tiene la matrícula).
///
/// (v6.2.45) Ya NO asumimos una sola raíz: buscamos el paquete en TODAS las
/// raíces candidatas (`community::addon_work_roots_all` — `Packages`,
/// `WASM\MSFS2024`, `WASM\MSFS2020`) e instalamos donde el addon la creó
/// realmente. `prefer_2024` sólo prioriza el orden de búsqueda.
fn install_addon_config(
    src: &Path,
    kind: &str,
    prefer_2024: bool,
) -> anyhow::Result<String> {
    let file_name = src
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("dropInstall.fileNoName")))?;

    let (prefix, sub): (&str, &[&str]) = match kind {
        "ifly_config" => ("ifly-aircraft", &["work"]),
        "pmdg_config" => ("pmdg-aircraft", &["work", "Aircraft"]),
        other => anyhow::bail!("{}", crate::tr!("dropInstall.unknownConfigKind", kind = other)),
    };

    // (v6.2.46) PMDG con `livery.cfg` adyacente → ruta DETERMINISTA, igual que
    // la app de doguer27: el avión sale del `required_tags`, y el archivo va a
    // `<perfil2024>\WASM\MSFS2024\{wasm}\work\Aircraft\{atc_id}.ini`. Así no
    // dependemos de qué carpetas existan ni de en qué raíz cayó otra matrícula.
    if kind == "pmdg_config" {
        if let Some(wasm) = src
            .parent()
            .and_then(crate::pmdg_install::pmdg_wasm_from_dir)
        {
            if let Some(root2024) = crate::community::pmdg_2024_work_root() {
                let dest_dir = root2024.join(wasm).join("work").join("Aircraft");
                std::fs::create_dir_all(&dest_dir)?;
                let dest_name = src
                    .parent()
                    .and_then(crate::pmdg_install::atc_id_in_dir)
                    .filter(|id| !id.is_empty())
                    .map(|id| format!("{id}.ini"))
                    .unwrap_or_else(|| file_name.to_string_lossy().into_owned());
                let dest = dest_dir.join(&dest_name);
                crate::user_backup::copy_over(src, &dest, "aircraft-configs")?;
                tracing::info!(
                    target: "drop",
                    "config PMDG (determinista, {wasm}) {} → {}",
                    src.display(), dest.display()
                );
                return Ok(dest.to_string_lossy().into_owned());
            }
        }
    }

    // (v6.2.54) iFly: la carpeta `work` depende de la VERSIÓN ACTIVA de MSFS:
    //   · 2024 → `<perfil 2024>\WASM\MSFS2020\ifly-aircraft-*\work`
    //   · 2020 → `<perfil 2020>\Packages\ifly-aircraft-*\work`
    // (BUG previo: en 2024 caía en el `Packages` del perfil 2020.) Resolvemos la
    // raíz por versión con `addon_work_root(prefer_2024)`, tomamos el nombre de
    // la carpeta iFly de donde exista (es el mismo en ambas versiones) y creamos
    // la carpeta si aún no está.
    if kind == "ifly_config" {
        if let Some(vroot) = crate::community::addon_work_root(prefer_2024) {
            let ifly_name = crate::community::addon_work_roots_all()
                .iter()
                .filter_map(|r| std::fs::read_dir(r).ok())
                .flatten()
                .flatten()
                .find_map(|e| {
                    let n = e.file_name();
                    let is_ifly = n
                        .to_str()
                        .map(|s| s.to_ascii_lowercase().starts_with("ifly-aircraft"))
                        .unwrap_or(false);
                    if is_ifly {
                        Some(n)
                    } else {
                        None
                    }
                });
            if let Some(ifly_name) = ifly_name {
                let dest_dir = vroot.join(&ifly_name).join("work");
                std::fs::create_dir_all(&dest_dir)?;
                let dest = dest_dir.join(file_name);
                crate::user_backup::copy_over(src, &dest, "aircraft-configs")?;
                tracing::info!(
                    target: "drop",
                    "config iFly ({}) {} → {}",
                    if prefer_2024 { "2024" } else { "2020" },
                    src.display(), dest.display()
                );
                return Ok(dest.to_string_lossy().into_owned());
            }
        }
    }

    // (v6.2.45) Fallback: buscamos el paquete `{prefix}-*` en TODAS las raíces
    // candidatas (2020 `Packages`, 2024 `WASM\MSFS2024` —donde PMDG 2024 escribe,
    // como la app de doguer27— y 2024 `WASM\MSFS2020` —donde deja iFly su work—),
    // e instalamos donde el addon REALMENTE creó su carpeta. Así no dependemos de
    // una única suposición de ruta. `prefer_2024` sólo prioriza el orden.
    let mut roots = crate::community::addon_work_roots_all();
    if kind == "pmdg_config" {
        // PMDG (config suelto, sin livery.cfg): priorizamos SIEMPRE `WASM\MSFS2024`
        // (donde PMDG 2024 escribe) sobre `Packages` — evita el bug de que dos
        // matrículas del mismo pack caigan en raíces distintas.
        roots.sort_by_key(|p| {
            let s = p.to_string_lossy().to_ascii_lowercase();
            u8::from(!s.contains("msfs2024"))
        });
    } else if !prefer_2024 {
        // iFly con usuario en 2020: priorizamos las raíces `Packages`.
        roots.sort_by_key(|p| {
            let s = p.to_string_lossy().to_ascii_lowercase();
            u8::from(s.contains("wasm"))
        });
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    for root in &roots {
        if let Ok(rd) = std::fs::read_dir(root) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir()
                    && p.file_name()
                        .and_then(|s| s.to_str())
                        .map(|n| n.to_ascii_lowercase().starts_with(prefix))
                        .unwrap_or(false)
                {
                    candidates.push(p);
                }
            }
        }
    }
    if candidates.is_empty() {
        anyhow::bail!("{}", crate::tr!("dropInstall.packageNotFound", prefix = prefix));
    }

    // PMDG: si varias variantes, preferir la que ya tiene esta matrícula.
    if kind == "pmdg_config" && candidates.len() > 1 {
        if let Some(owner) = candidates.iter().find(|p| {
            let mut t = (*p).clone();
            for s in sub {
                t = t.join(s);
            }
            t.join(file_name).exists()
        }) {
            candidates = vec![owner.clone()];
        }
    }

    let pkg = &candidates[0];
    let mut dest_dir = pkg.clone();
    for s in sub {
        dest_dir = dest_dir.join(s);
    }
    std::fs::create_dir_all(&dest_dir)?;
    // (v6.2.45) PMDG: si el .ini viene JUNTO a un `livery.cfg` con `atc_id`,
    // lo instalamos como `{atc_id}.ini` (como hace la app de doguer27) para que
    // PMDG lo asocie a esa matrícula. Si no, conservamos el nombre original.
    let dest_name: PathBuf = if kind == "pmdg_config" {
        src.parent()
            .and_then(crate::pmdg_install::atc_id_in_dir)
            .filter(|id| !id.is_empty())
            .map(|id| PathBuf::from(format!("{id}.ini")))
            .unwrap_or_else(|| PathBuf::from(file_name))
    } else {
        PathBuf::from(file_name)
    };
    let dest = dest_dir.join(&dest_name);
    tracing::info!(
        target: "drop",
        "copiando config {} → {}",
        src.display(), dest.display()
    );
    crate::user_backup::copy_over(src, &dest, "aircraft-configs")?;
    Ok(dest.to_string_lossy().into_owned())
}

fn install_community_package(src_dir: &Path, community_path: &Path) -> anyhow::Result<String> {
    let raw_name = src_dir
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("dropInstall.folderNoName")))?
        .to_string();

    // A05: cuando el paquete está en la raíz del archivo, src_dir es el
    // tempdir mismo y file_name() devuelve un nombre aleatorio como
    // ".tmpXYZ". Derivamos un nombre del título del manifest.
    let folder_name = if raw_name.starts_with(".tmp") || raw_name.starts_with("tmp") {
        let manifest = src_dir.join("manifest.json");
        if manifest.exists() {
            let text = std::fs::read_to_string(&manifest).unwrap_or_default();
            serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| v.get("title").and_then(|t| t.as_str()).map(String::from))
                .map(|t| sanitize_folder_name(&t))
                .filter(|s| !s.is_empty())
                .unwrap_or(raw_name)
        } else {
            raw_name
        }
    } else {
        raw_name
    };
    let dest = community_path.join(&folder_name);
    // (v7) Guard "src == dest": si arrastran una carpeta que YA vive en Community
    // (o la propia carpeta Community), `src_dir` y `dest` resuelven al MISMO
    // directorio: copiarla sobre sí misma no tiene sentido. No-op en ese caso.
    if let (Ok(cs), Ok(cd)) = (
        std::fs::canonicalize(src_dir),
        std::fs::canonicalize(&dest),
    ) {
        if cs == cd {
            tracing::info!(
                target: "drop",
                "Community package ya está en destino (src==dest) — no-op: {}",
                dest.display()
            );
            return Ok(dest.to_string_lossy().into_owned());
        }
    }
    tracing::info!(
        target: "drop",
        "copiando Community {} → {}",
        src_dir.display(), dest.display()
    );
    crate::install::place_package(src_dir, community_path, &folder_name)?;
    Ok(dest.to_string_lossy().into_owned())
}

fn directory_size(path: &Path) -> std::io::Result<u64> {
    let mut total = 0u64;
    for entry in walkdir::WalkDir::new(path).into_iter().flatten() {
        if entry.file_type().is_file() {
            if let Ok(m) = entry.metadata() {
                total = total.saturating_add(m.len());
            }
        }
    }
    Ok(total)
}

// =============================================================================
// Helpers
// =============================================================================

pub fn gsx_profiles_folder() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("Virtuali").join("GSX").join("MSFS"))
}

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

fn extract_icao(text: &str) -> Option<String> {
    let upper = text.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    if bytes.len() < 4 {
        return None;
    }
    let mut candidates: Vec<(usize, String)> = Vec::new();
    for i in 0..=bytes.len() - 4 {
        let cand = &bytes[i..i + 4];
        if !cand.iter().all(|b| b.is_ascii_alphabetic()) {
            continue;
        }
        let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        let after_ok = i + 4 == bytes.len() || !bytes[i + 4].is_ascii_alphanumeric();
        if before_ok && after_ok {
            if let Ok(s) = String::from_utf8(cand.to_vec()) {
                candidates.push((i, s));
            }
        }
    }
    if candidates.is_empty() {
        return None;
    }
    // Prefer matches preceded by "AIRPORT-".
    for (i, c) in &candidates {
        if *i >= 8 {
            let prefix = &bytes[i - 8..*i];
            if prefix.starts_with(b"AIRPORT") && matches!(prefix[7], b'-' | b'_' | b' ') {
                return Some(c.clone());
            }
        }
    }
    candidates.into_iter().next().map(|(_, c)| c)
}

#[cfg(test)]
mod external_tests {
    use super::*;
    use std::io::Write;

    /// Zip con `(ruta, contenido)`; un contenido `None` crea un .zip anidado.
    fn make_zip(path: &Path, entries: &[(&str, Option<&[u8]>)]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            zw.start_file(*name, opts).unwrap();
            match data {
                Some(d) => zw.write_all(d).unwrap(),
                None => {
                    // .zip anidado con un archivo dentro.
                    let mut inner = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
                    inner.start_file("cycle.s3db", opts).unwrap();
                    inner.write_all(b"navdata").unwrap();
                    zw.write_all(&inner.finish().unwrap().into_inner()).unwrap();
                }
            }
        }
        zw.finish().unwrap();
    }

    #[test]
    fn external_archive_is_reextracted_without_opening_nested_zips() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("fenix-navdata.zip");
        make_zip(
            &archive,
            &[("Navdata/Setup.exe", Some(b"MZ")), ("Navdata/2610-r001.zip", None)],
        );
        let sessions = DropSessions::default();
        let insp = inspect(&archive, None, &sessions).unwrap();
        assert_eq!(insp.items.len(), 1);
        let item = &insp.items[0];
        assert_eq!(item.kind, "external_content");
        assert_eq!(item.label, "fenix-navdata");
        assert!(item.preselect);
        assert!(item.variants.iter().any(|v| v == "Setup.exe"));

        let dest = tmp.path().join("Destino");
        let job = external_job(&insp.session_id, &item.source_path, &sessions).unwrap();
        let saved = save_external(&job, &dest, Some("Fenix Navdata")).unwrap();
        // Una sola carpeta en la raíz → se usa la suya.
        assert_eq!(PathBuf::from(&saved.path), dest.join("Navdata"));
        assert!(!saved.is_file);
        assert!(dest.join("Navdata").join("Setup.exe").is_file());
        // El .zip interno queda como .zip (no se aplana).
        assert!(dest.join("Navdata").join("2610-r001.zip").is_file());
        assert!(!dest.join("Navdata").join("2610-r001").exists());

        // Segundo guardado: no sobrescribe.
        let again = save_external(&job, &dest, None).unwrap();
        assert_eq!(PathBuf::from(&again.path), dest.join("Navdata (2)"));
    }

    #[test]
    fn mixed_archive_offers_the_rest_and_never_copies_the_package() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("addon.zip");
        make_zip(
            &archive,
            &[
                ("Pkg/manifest.json", Some(br#"{"title":"Test","content_type":"AIRCRAFT"}"#)),
                ("Pkg/layout.json", Some(br#"{"content":[]}"#)),
                ("Crack/Patch.exe", Some(b"MZ")),
                ("Visit site.url", Some(b"[InternetShortcut]")),
            ],
        );
        let sessions = DropSessions::default();
        let insp = inspect(&archive, None, &sessions).unwrap();
        let kinds: Vec<&str> = insp.items.iter().map(|i| i.kind.as_str()).collect();
        assert!(kinds.contains(&"community_package"));
        let rest = insp.items.iter().find(|i| i.kind == "external_rest").unwrap();
        assert!(rest.preselect, "trae un .exe → marcado");

        let dest = tmp.path().join("Destino");
        let job = external_job(&insp.session_id, &rest.source_path, &sessions).unwrap();
        let saved = save_external(&job, &dest, Some("Mi addon: extras")).unwrap();
        let out = PathBuf::from(&saved.path);
        // Aunque sólo haya UNA carpeta ("Crack"), el resto lleva el nombre dado.
        assert_eq!(out, dest.join("Mi addon extras"));
        assert!(out.join("Crack").join("Patch.exe").is_file());
        assert!(!out.join("Pkg").exists(), "el paquete va a Community, no aquí");
        assert!(!out.join("Visit site.url").exists(), "basura fuera");
    }

    #[test]
    fn rest_with_only_a_readme_is_offered_unselected() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("scenery.zip");
        make_zip(
            &archive,
            &[
                ("Pkg/manifest.json", Some(br#"{"title":"KXYZ","content_type":"SCENERY"}"#)),
                ("Pkg/layout.json", Some(br#"{"content":[]}"#)),
                ("readme.txt", Some(b"hola")),
            ],
        );
        let sessions = DropSessions::default();
        let insp = inspect(&archive, None, &sessions).unwrap();
        let rest = insp.items.iter().find(|i| i.kind == "external_rest").unwrap();
        assert!(!rest.preselect);
    }

    #[test]
    fn loose_executable_is_copied_as_a_file() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("Installer.exe");
        std::fs::write(&exe, b"MZ").unwrap();
        let sessions = DropSessions::default();
        let insp = inspect(&exe, None, &sessions).unwrap();
        assert_eq!(insp.items[0].kind, "external_content");
        let dest = tmp.path().join("Destino");
        let job = external_job(&insp.session_id, &insp.items[0].source_path, &sessions).unwrap();
        let saved = save_external(&job, &dest, None).unwrap();
        assert!(saved.is_file);
        assert_eq!(PathBuf::from(&saved.path), dest.join("Installer.exe"));
    }

    #[test]
    fn folder_names_are_windows_safe() {
        assert_eq!(sanitize_folder_name("a:b*c?. "), "a b c");
        assert_eq!(sanitize_folder_name("   "), "SimFleet");
    }
}
