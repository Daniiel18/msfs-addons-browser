//! Saved MSFS graphics settings (`Documentos\Arreglo-Adrenalin\perfil-<id>`,
//! the same folder and format as the script): options of the library
//! entry, the game's profile in `GExDb.blb` and the driver's store
//! (`User.blb`). If Adrenalin loses them, they are restored.

use std::path::{Path, PathBuf};

use regex::bytes::{NoExpand, Regex};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::json_text;
use super::library::{self, json_str, str_of};
use super::report::Report;
use super::{Mode, Paths, Sim};

/// Fields of the game's library entry that are part of its
/// graphics settings (the same ones as the script).
pub const FIELDS: [&str; 24] = [
    "framegen_enabled",
    "UFG_Algo",
    "UFG_FallbackMode",
    "UFG_PerfMode",
    "UFG_SearchMode",
    "upscaling_enabled",
    "upscaling_sharpness",
    "upscaling_target_resolution",
    "upscaling_use_borderless",
    "UniversalVRSMode",
    "appDisplayScalingSet",
    "auto_enable_ps_state",
    "color_enabled",
    "eyefinity_enabled",
    "useEyefinity",
    "freeSyncForceSet",
    "smartshift_enabled",
    "overdrive_enabled",
    "has_framegen_profile",
    "has_upscaling_profile",
    "profileCustomized",
    "profileEnabled",
    "userprofiletype",
    "revertuserprofiletype",
];

pub fn dir(paths: &Paths, sim: &Sim) -> PathBuf {
    paths.fix_dir.join(format!("perfil-{}", sim.steam_id))
}

/// A `perfil.json` that has been read.
pub struct Saved {
    pub date: String,
    pub drivers: Vec<String>,
    pub library: Map<String, Value>,
    pub gexdb: Option<Value>,
    /// The `GExDb` profile just as it is in the file (without spaces).
    pub gexdb_raw: Vec<u8>,
    pub signature: String,
}

pub enum Load {
    Missing,
    Damaged,
    Ok(Box<Saved>),
}

pub fn load(dir: &Path) -> Load {
    let Ok(bytes) = std::fs::read(dir.join("perfil.json")) else {
        return Load::Missing;
    };
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").map(<[u8]>::to_vec).unwrap_or(bytes);
    let Some(v) = library::parse(&bytes) else { return Load::Damaged };
    let Some(lib) = v.get("Biblioteca").and_then(Value::as_object) else { return Load::Damaged };
    if !dir.join("User.blb").is_file() {
        return Load::Damaged;
    }
    let gexdb_raw = json_text::member(&bytes, "GExDb")
        .map(|m| json_text::minify(&bytes[m.value_start..m.value_end]))
        .unwrap_or_default();
    Load::Ok(Box::new(Saved {
        date: ps_str(v.get("Fecha")),
        drivers: v
            .get("Drivers")
            .map(|d| as_list(Some(d)).map(|x| ps_str(Some(x))).collect())
            .unwrap_or_default(),
        library: lib.clone(),
        gexdb: v.get("GExDb").cloned(),
        gexdb_raw,
        signature: ps_str(v.get("FirmaUserBlb")),
    }))
}

/// A value as PowerShell would put it in a string (`"$x"`).
pub fn ps_str(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => if *b { "True" } else { "False" }.into(),
        Some(Value::Number(n)) => match n.as_i64() {
            Some(i) => i.to_string(),
            None => n.as_f64().map(|f| f.to_string()).unwrap_or_else(|| n.to_string()),
        },
        Some(other) => other.to_string(),
    }
}

fn ps_int(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n.as_i64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0).round() as i64),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0),
        Some(Value::Bool(b)) => *b as i64,
        _ => 0,
    }
}

/// PowerShell's `@($x)`: a list, or the single value as a one-item list.
fn as_list(v: Option<&Value>) -> Box<dyn Iterator<Item = &Value> + '_> {
    match v {
        None | Some(Value::Null) => Box::new(std::iter::empty()),
        Some(Value::Array(a)) => Box::new(a.iter()),
        Some(one) => Box::new(std::iter::once(one)),
    }
}

/// Comparable text of the `GExDb` profile: GPUs by BDF and settings by
/// FeatureID, regardless of order.
pub fn canonical(p: Option<&Value>) -> String {
    let Some(Value::Object(p)) = p else { return String::new() };
    let mut lines = Vec::new();
    for prof in as_list(p.get("Profiles")).filter_map(Value::as_object) {
        lines.push(format!("perfil {} {}", ps_str(prof.get("ProfileID")), ps_str(prof.get("ProfileName"))));
        let mut gpus: Vec<_> = as_list(prof.get("GPUS")).filter_map(Value::as_object).collect();
        gpus.sort_by_key(|g| ps_int(g.get("GPUBDF")));
        for g in gpus {
            let mut feats: Vec<_> = as_list(g.get("GraphicsFeatures")).filter_map(Value::as_object).collect();
            feats.sort_by_key(|f| ps_int(f.get("FeatureID")));
            for f in feats {
                lines.push(format!(
                    "gpu {} id {} = {}",
                    ps_str(g.get("GPUBDF")),
                    ps_str(f.get("FeatureID")),
                    ps_str(f.get("FeatureValue"))
                ));
            }
        }
    }
    lines.join("\n")
}

/// Fingerprint of the values stored in `User.blb` ("0x0300::55", one per
/// setting). If Adrenalin only adds a program to the profile, it does not change; if a
/// value changes, it does.
pub fn signature(bytes: &[u8]) -> String {
    static RE: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"0x[0-9A-Fa-f]{4}::[\x20-\x7e]+").unwrap());
    let mut values: Vec<String> = Vec::new();
    for offset in [0usize, 1] {
        if bytes.len() <= offset {
            continue;
        }
        let rest = &bytes[offset..];
        let units = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]));
        let mut text: String = char::decode_utf16(units).map(|r| r.unwrap_or('\u{FFFD}')).collect();
        if rest.len() % 2 == 1 {
            text.push('\u{FFFD}');
        }
        values.extend(RE.find_iter(&text).map(|m| m.as_str().to_string()));
    }
    values.sort();
    Sha256::digest(values.join("\n").as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Fingerprint of the `User.blb` in use ("" if it does not exist). It is read from a copy: the
/// driver may have it open.
pub fn file_signature(path: &Path) -> anyhow::Result<String> {
    if !path.is_file() {
        return Ok(String::new());
    }
    let tmp = std::env::temp_dir().join(format!("User-{}.blb", uuid::Uuid::new_v4()));
    let copied = super::stats::copy_with_retries(path, &tmp);
    let bytes = if copied { std::fs::read(&tmp).ok() } else { None };
    let _ = std::fs::remove_file(&tmp);
    let bytes = bytes.ok_or_else(|| anyhow::anyhow!(crate::tr!("adr.profile.blbBusy", path = path.display())))?;
    Ok(signature(&bytes))
}

/// JSON literal of a saved value, as the script writes it.
fn literal(v: &Value) -> String {
    match v {
        Value::String(s) => json_str(s),
        other => other.to_string(),
    }
}

/// `GExDb.blb` with the `guid` profile replaced by the saved one (or added).
fn spliced_gexdb(text: &[u8], guid: &str, saved_min: &[u8]) -> Option<(Vec<u8>, bool)> {
    let members = json_text::members(text)?;
    let body = json_text::indent_qt(saved_min, 1);
    let mut out;
    let added = match members.iter().find(|(k, _)| k == guid) {
        Some((_, m)) => {
            out = text[..m.value_start].to_vec();
            out.extend_from_slice(&body);
            out.extend_from_slice(&text[m.value_end..]);
            false
        }
        None => {
            let end = members.last()?.1.value_end;
            out = text[..end].to_vec();
            out.extend_from_slice(b",\n    ");
            out.extend_from_slice(serde_json::to_string(guid).ok()?.as_bytes());
            out.extend_from_slice(b": ");
            out.extend_from_slice(&body);
            out.extend_from_slice(&text[end..]);
            true
        }
    };
    Some((out, added))
}

/// Restore-PerfilJuego: compares the current settings with the saved ones and, with
/// `apply`, restores them. `drivers` = AMD graphics cards and their driver right now.
pub fn review(paths: &Paths, sim: &Sim, drivers: &Result<Vec<String>, String>, apply: bool, rep: &mut Report) {
    let dir = dir(paths, sim);
    let saved = match load(&dir) {
        Load::Missing => {
            rep.info("adr.profile.none", &[("sim", sim.name)]);
            return;
        }
        Load::Damaged => {
            rep.warn("adr.profile.damaged", &[("sim", sim.name)]);
            return;
        }
        Load::Ok(s) => s,
    };
    let now = match drivers {
        Ok(d) => d.join("; "),
        Err(e) => {
            rep.warn("adr.profile.driversUnknown", &[("e", e)]);
            return;
        }
    };
    if now.is_empty() {
        // Windows shows no AMD card: the driver is not loaded (being installed).
        rep.info("adr.profile.noDriverNow", &[]);
        return;
    }
    let driver_changed = saved.drivers.join("; ").to_lowercase() != now.to_lowercase();

    let gmdb_path = paths.cn.join("gmdb.blb");
    let gexdb_path = paths.cn.join("GExDb.blb");
    let gmdb = library::read(&gmdb_path);
    let gexdb_bytes = std::fs::read(&gexdb_path).ok();
    let gexdb = gexdb_bytes.as_deref().and_then(library::parse);
    if gexdb_bytes.is_some() && gexdb.is_none() {
        rep.warn("adr.profile.gexdbDamaged", &[]);
    }
    let entry = gmdb.as_ref().and_then(|g| library::entries(g, sim.steam_id).first().map(|e| (*e).clone()));
    let only_driver = entry.is_none() || gexdb.is_none();

    let mut fields: Vec<String> = Vec::new();
    let mut profile_differs = false;
    if let Some(e) = &entry {
        for (c, v) in &saved.library {
            if e.contains_key(c) && ps_str(e.get(c)) != ps_str(Some(v)) {
                fields.push(c.clone());
            }
        }
        if let Some(g) = &gexdb {
            profile_differs = canonical(g.get(str_of(e, "guid"))) != canonical(saved.gexdb.as_ref());
        }
    } else if gmdb.is_some() {
        rep.warn("adr.profile.notInLibrary", &[("sim", sim.name)]);
    }
    let driver_differs = match file_signature(&paths.user_blb) {
        Ok(sig) => sig != saved.signature,
        Err(e) => {
            rep.fail("adr.error", &[("e", &e.to_string())]);
            return;
        }
    };

    if fields.is_empty() && !profile_differs && !driver_differs {
        let key = if only_driver { "adr.profile.sameDriverOnly" } else { "adr.profile.same" };
        rep.ok(key, &[("date", &saved.date)]);
        // (28/11) The driver was updated and kept everything: from now on the
        // saved settings belong to this driver (no warning every hour).
        if driver_changed && !only_driver && paths.mode != Mode::ReadOnly {
            match adopt_drivers(&dir, drivers.as_ref().map(Vec::as_slice).unwrap_or_default()) {
                Ok(()) => rep.ok("adr.profile.driverAdopted", &[]),
                Err(e) => rep.info("adr.profile.driverNotAdopted", &[("e", &e)]),
            }
        }
        return;
    }
    if driver_changed {
        // Settings made for another driver are not copied over the new one.
        // It says so once per driver (the next checks only note it).
        let marker = dir.join(DRIVER_NOTICE);
        let told = std::fs::read_to_string(&marker).is_ok_and(|t| t.trim().eq_ignore_ascii_case(&now));
        if told {
            rep.info("adr.profile.driverChangedAgain", &[("date", &saved.date)]);
        } else {
            rep.warn("adr.profile.driverChanged", &[("date", &saved.date)]);
            rep.warn("adr.profile.saveAgain", &[]);
            if paths.mode != Mode::ReadOnly {
                let _ = std::fs::write(&marker, &now);
            }
        }
        return;
    }
    if !fields.is_empty() {
        rep.info("adr.profile.fieldsChanged", &[("fields", &fields.join(", "))]);
    }
    if profile_differs {
        rep.info("adr.profile.profileDiffers", &[]);
    }
    if driver_differs {
        rep.info("adr.profile.driverDiffers", &[]);
    }
    if !apply {
        rep.would("adr.profile.would", &[("date", &saved.date)]);
        return;
    }

    if !fields.is_empty() {
        restore_fields(&gmdb_path, sim, &saved, &fields, rep);
    }
    if profile_differs {
        // `entry` and `gexdb` exist: otherwise there would be no profile difference.
        let guid = entry.as_ref().map(|e| str_of(e, "guid").to_string()).unwrap_or_default();
        restore_profile(&gexdb_path, gexdb_bytes.as_deref().unwrap_or_default(), &guid, &saved, rep);
    }
    if driver_differs {
        let copied = paths
            .user_blb
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::copy(dir.join("User.blb"), &paths.user_blb));
        match copied {
            Ok(_) => rep.done("adr.profile.driverDone", &[]),
            Err(e) => rep.fail("adr.profile.driverFailed", &[("e", &e.to_string())]),
        }
    }
}

fn restore_fields(gmdb_path: &Path, sim: &Sim, saved: &Saved, fields: &[String], rep: &mut Report) {
    let Ok(text) = std::fs::read(gmdb_path) else {
        rep.fail("adr.profile.fieldsUnknownFormat", &[]);
        return;
    };
    let Some((a, b)) = library::entry_span(&text, sim.steam_id) else {
        rep.fail("adr.profile.fieldsUnknownFormat", &[]);
        return;
    };
    let mut obj = text[a..b].to_vec();
    for c in fields {
        let Some(v) = saved.library.get(c) else { continue };
        let re = Regex::new(&format!(r#""{}": (?:"(?:[^"\\]|\\.)*"|-?\d+(?:\.\d+)?)"#, regex::escape(c))).unwrap();
        let with = format!("\"{c}\": {}", literal(v));
        obj = re.replacen(&obj, 1, NoExpand(with.as_bytes())).into_owned();
    }
    let mut new = text[..a].to_vec();
    new.extend_from_slice(&obj);
    new.extend_from_slice(&text[b..]);
    let check = library::parse(&new);
    let entry = check.as_ref().and_then(|c| library::entries(c, sim.steam_id).first().map(|e| (*e).clone()));
    let bad: Vec<&str> = match &entry {
        Some(e) => fields
            .iter()
            .filter(|c| ps_str(e.get(c.as_str())) != ps_str(saved.library.get(c.as_str())))
            .map(String::as_str)
            .collect(),
        None => vec!["?"],
    };
    if !bad.is_empty() {
        rep.fail("adr.profile.fieldsFailed", &[("fields", &bad.join(", "))]);
        return;
    }
    match std::fs::write(gmdb_path, &new) {
        Ok(()) => rep.done("adr.profile.fieldsDone", &[]),
        Err(e) => rep.fail("adr.lib.writeFailed", &[("e", &e.to_string())]),
    }
}

fn restore_profile(gexdb_path: &Path, text: &[u8], guid: &str, saved: &Saved, rep: &mut Report) {
    let target = canonical(saved.gexdb.as_ref());
    let spliced = (!guid.is_empty() && saved.gexdb.as_ref().is_some_and(Value::is_object))
        .then(|| spliced_gexdb(text, guid, &saved.gexdb_raw))
        .flatten();
    let good = spliced.as_ref().is_some_and(|(new, added)| {
        let before = json_text::members(text).map_or(0, |m| m.len());
        library::parse(new).is_some_and(|v| {
            canonical(v.get(guid)) == target && v.as_object().map_or(0, Map::len) == before + *added as usize
        })
    });
    let Some((new, _)) = spliced.filter(|_| good) else {
        rep.fail("adr.profile.profileUnknownFormat", &[]);
        return;
    };
    match std::fs::write(gexdb_path, &new) {
        Ok(()) => rep.done("adr.profile.profileDone", &[]),
        Err(e) => rep.fail("adr.lib.writeFailed", &[("e", &e.to_string())]),
    }
}

/// Next to `perfil.json`: the driver it already warned about (once per driver).
const DRIVER_NOTICE: &str = "aviso-driver.txt";

/// Replaces the `Drivers` of `perfil.json` (the rest stays byte for byte).
fn adopt_drivers(dir: &Path, drivers: &[String]) -> Result<(), String> {
    let file = dir.join("perfil.json");
    let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
    let m = json_text::member(&bytes, "Drivers").ok_or("Drivers")?;
    let mut out = bytes[..m.value_start].to_vec();
    out.extend_from_slice(serde_json::to_string(drivers).map_err(|e| e.to_string())?.as_bytes());
    out.extend_from_slice(&bytes[m.value_end..]);
    let ok = library::parse(out.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&out)).is_some_and(|v| {
        v.get("Drivers").map(|d| as_list(Some(d)).map(|x| ps_str(Some(x))).collect::<Vec<_>>()).as_deref() == Some(drivers)
    });
    if !ok {
        return Err("perfil.json".into());
    }
    std::fs::write(&file, out).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(dir.join(DRIVER_NOTICE));
    Ok(())
}

/// Save-PerfilJuego: saves the settings the game currently has in Adrenalin.
/// Returns `true` if they were saved.
pub fn save(paths: &Paths, sim: &Sim, drivers: &Result<Vec<String>, String>, rep: &mut Report) -> bool {
    rep.step("adr.save.step", &[("sim", sim.name)]);
    let Some(gmdb) = library::read(&paths.cn.join("gmdb.blb")) else {
        rep.fail("adr.save.noLibrary", &[]);
        return false;
    };
    let Some(entry) = library::entries(&gmdb, sim.steam_id).first().map(|e| (*e).clone()) else {
        rep.fail("adr.save.notInLibrary", &[("sim", sim.name)]);
        return false;
    };
    if !library::same_path(str_of(&entry, "exe_path"), &sim.exe_path) {
        rep.fail("adr.save.wrongExe", &[("sim", sim.name), ("exe", str_of(&entry, "exe_path"))]);
        return false;
    }
    let gexdb_bytes = std::fs::read(paths.cn.join("GExDb.blb")).ok();
    let gexdb = gexdb_bytes.as_deref().and_then(library::parse);
    if gexdb.is_none() {
        rep.warn("adr.profile.gexdbDamaged", &[]);
    }
    let guid = str_of(&entry, "guid").to_string();
    let profile = gexdb.as_ref().and_then(|g| g.get(&guid)).filter(|p| p.is_object());
    let first = profile.and_then(|p| as_list(p.get("Profiles")).next()).and_then(Value::as_object);
    if !first.is_some_and(|f| ps_str(f.get("ProfileName")).eq_ignore_ascii_case("Custom")) {
        rep.fail("adr.save.notCustom", &[("sim", sim.name)]);
        return false;
    }
    let first = first.unwrap();
    let Some(raw) = gexdb_bytes
        .as_deref()
        .and_then(|b| json_text::member(b, &guid).map(|m| json_text::minify(&b[m.value_start..m.value_end])))
    else {
        rep.fail("adr.save.notCustom", &[("sim", sim.name)]);
        return false;
    };
    if !paths.user_blb.is_file() {
        rep.fail("adr.save.noBlb", &[("path", &paths.user_blb.display().to_string())]);
        return false;
    }
    let drivers = match drivers {
        Ok(d) => d,
        Err(e) => {
            rep.fail("adr.profile.driversUnknown", &[("e", e)]);
            return false;
        }
    };

    let dir = dir(paths, sim);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        rep.fail("adr.error", &[("e", &e.to_string())]);
        return false;
    }
    // The previous version is saved alongside (nothing is lost).
    let _ = std::fs::copy(dir.join("perfil.json"), dir.join("perfil-anterior.json"));
    let _ = std::fs::copy(dir.join("User.blb"), dir.join("User-anterior.blb"));
    let blb_copy = dir.join("User.blb");
    if !super::stats::copy_with_retries(&paths.user_blb, &blb_copy) {
        rep.fail("adr.save.blbBusy", &[("path", &paths.user_blb.display().to_string())]);
        return false;
    }
    let sig = std::fs::read(&blb_copy).map(|b| signature(&b)).unwrap_or_default();

    let lib_fields: Vec<String> = FIELDS
        .iter()
        .filter_map(|c| entry.get(*c).map(|v| format!("{}:{}", serde_json::to_string(c).unwrap(), v)))
        .collect();
    let js = |s: &str| serde_json::to_string(s).unwrap();
    let mut out = String::from("{");
    out.push_str("\"Version\":1,");
    out.push_str(&format!("\"Fecha\":{},", js(&chrono::Local::now().format("%Y-%m-%d %H:%M").to_string())));
    out.push_str(&format!("\"Juego\":{},", js(sim.name)));
    out.push_str(&format!("\"SteamId\":{},", sim.steam_id));
    out.push_str(&format!("\"Drivers\":{},", serde_json::to_string(drivers).unwrap()));
    out.push_str(&format!("\"Biblioteca\":{{{}}},", lib_fields.join(",")));
    out.push_str("\"GExDb\":");
    out.push_str(&String::from_utf8_lossy(&raw));
    out.push_str(&format!(",\"FirmaUserBlb\":{}}}", js(&sig)));
    if library::parse(out.as_bytes()).is_none() {
        rep.fail("adr.error", &[("e", "perfil.json")]);
        return false;
    }
    if let Err(e) = std::fs::write(dir.join("perfil.json"), out.as_bytes()) {
        rep.fail("adr.error", &[("e", &e.to_string())]);
        return false;
    }

    // Confirmed IDs: 58 = AFMF, 36/37 = Chill min/max FPS (on the dedicated GPU).
    let gpu = as_list(first.get("GPUS"))
        .filter_map(Value::as_object)
        .max_by_key(|g| as_list(g.get("GraphicsFeatures")).count());
    let feature = |id: i64| {
        gpu.and_then(|g| {
            as_list(g.get("GraphicsFeatures"))
                .filter_map(Value::as_object)
                .find(|f| ps_int(f.get("FeatureID")) == id)
                .map(|f| ps_str(f.get("FeatureValue")))
        })
        .unwrap_or_default()
    };
    let on_off = |on: bool| if on { crate::tr!("adr.on") } else { crate::tr!("adr.off") };
    rep.done("adr.save.done", &[("sim", sim.name), ("dir", &dir.display().to_string())]);
    rep.info(
        "adr.save.summary",
        &[
            ("afmf", &on_off(ps_str(entry.get("framegen_enabled")) == "1")),
            ("rsr", &on_off(ps_str(entry.get("upscaling_enabled")).eq_ignore_ascii_case("TRUE"))),
            ("min", &feature(36)),
            ("max", &feature(37)),
            ("n", &gpu.map_or(0, |g| as_list(g.get("GraphicsFeatures")).count()).to_string()),
        ],
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adrenalin::library::tests::{gmdb, sim};
    use crate::adrenalin::report::Kind;
    use crate::adrenalin::Mode;

    fn gexdb(chill_max: &str, name: &str) -> String {
        format!(
            "{{\n    \"\": {{\n        \"Profiles\": [\n        ]\n    }},\n    \"ReleaseVersion\": \"26.10.41.01\",\n    \"{{dea5}}\": {{\n        \"Profiles\": [\n            {{\n                \"GPUS\": [\n                    {{\n                        \"GPUBDF\": 768,\n                        \"GraphicsFeatures\": [\n                            {{\n                                \"FeatureID\": 37,\n                                \"FeatureValue\": \"{chill_max}\"\n                            }},\n                            {{\n                                \"FeatureID\": 36,\n                                \"FeatureValue\": \"30\"\n                            }}\n                        ]\n                    }}\n                ],\n                \"ProfileID\": 4,\n                \"ProfileName\": \"{name}\"\n            }}\n        ]\n    }}\n}}\n"
        )
    }

    /// UTF-16 with driver values, like `User.blb` (each setting in its
    /// own string, separated by a null).
    fn blb(values: &[&str]) -> Vec<u8> {
        let mut text = String::from("\u{0}cabecera ");
        for v in values {
            text.push_str(v);
            text.push_str(";;\u{0}");
        }
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn setup(dir: &Path) -> Paths {
        let p = Paths {
            cn: dir.join("CN"),
            user_blb: dir.join("APL").join("User.blb"),
            fix_dir: dir.join("Arreglo-Adrenalin"),
            radeon_exe: dir.join("RadeonSoftware.exe"),
            mode: Mode::Sandbox,
        };
        std::fs::create_dir_all(&p.cn).unwrap();
        std::fs::create_dir_all(p.user_blb.parent().unwrap()).unwrap();
        let exe = sim().exe_path.replace('\\', "\\\\");
        std::fs::write(p.cn.join("gmdb.blb"), gmdb(&exe, "FALSE")).unwrap();
        std::fs::write(p.cn.join("GExDb.blb"), gexdb("60", "Custom")).unwrap();
        std::fs::write(&p.user_blb, blb(&["0x0300::55", "0x1300::60"])).unwrap();
        p
    }

    fn drivers() -> Result<Vec<String>, String> {
        Ok(vec!["AMD  Radeon RX 7800 XT|32.0.32015.7029".into()])
    }

    #[test]
    fn signature_ignores_order_and_offset() {
        let a = signature(&blb(&["0x0300::55", "0x1300::60"]));
        let b = signature(&blb(&["0x1300::60", "0x0300::55"]));
        let mut shifted = vec![0u8];
        shifted.extend(blb(&["0x0300::55", "0x1300::60"]));
        assert_eq!(a, b);
        assert_eq!(a.len(), 64);
        assert_eq!(signature(&shifted), a);
        assert_ne!(signature(&blb(&["0x0300::55", "0x1300::61"])), a);
    }

    #[test]
    fn canonical_sorts_gpus_and_features() {
        let v: Value = serde_json::from_str(&gexdb("60", "Custom")).unwrap();
        assert_eq!(
            canonical(v.get("{dea5}")),
            "perfil 4 Custom\ngpu 768 id 36 = 30\ngpu 768 id 37 = 60"
        );
        assert_eq!(canonical(None), "");
    }

    #[test]
    fn save_then_restore_everything() {
        let dir = tempfile::tempdir().unwrap();
        let p = setup(dir.path());
        let mut rep = Report::default();
        assert!(save(&p, &sim(), &drivers(), &mut rep), "{:?}", rep.lines);
        let saved_dir = super::dir(&p, &sim());
        let Load::Ok(s) = load(&saved_dir) else { panic!("perfil.json") };
        assert_eq!(s.library.get("framegen_enabled"), Some(&Value::from(1)));
        assert_eq!(s.library.get("upscaling_enabled"), Some(&Value::from("TRUE")));
        assert_eq!(s.drivers, drivers().unwrap());
        assert_eq!(s.signature, signature(&blb(&["0x0300::55", "0x1300::60"])));

        // Nothing different.
        let mut rep = Report::default();
        review(&p, &sim(), &drivers(), false, &mut rep);
        assert_eq!(rep.keys(Kind::Ok), ["adr.profile.same"], "{:?}", rep.lines);

        // Adrenalin loses everything: options, profile (goes back to Default) and the driver.
        let lib = std::fs::read_to_string(p.cn.join("gmdb.blb")).unwrap();
        std::fs::write(p.cn.join("gmdb.blb"), lib.replace("\"framegen_enabled\": 1", "\"framegen_enabled\": 0")).unwrap();
        std::fs::write(p.cn.join("GExDb.blb"), gexdb("144", "Default")).unwrap();
        std::fs::write(&p.user_blb, blb(&["0x0300::55", "0x1300::144"])).unwrap();

        let mut rep = Report::default();
        review(&p, &sim(), &drivers(), false, &mut rep);
        assert!(rep.pending);
        assert_eq!(
            rep.keys(Kind::Info),
            ["adr.profile.fieldsChanged", "adr.profile.profileDiffers", "adr.profile.driverDiffers"]
        );

        let mut rep = Report::default();
        review(&p, &sim(), &drivers(), true, &mut rep);
        assert_eq!(
            rep.keys(Kind::Done),
            ["adr.profile.fieldsDone", "adr.profile.profileDone", "adr.profile.driverDone"],
            "{:?}",
            rep.lines
        );
        // Restored with the same Qt format.
        assert_eq!(std::fs::read_to_string(p.cn.join("GExDb.blb")).unwrap(), gexdb("60", "Custom"));
        assert_eq!(std::fs::read_to_string(p.cn.join("gmdb.blb")).unwrap(), lib);
        assert_eq!(std::fs::read(&p.user_blb).unwrap(), blb(&["0x0300::55", "0x1300::60"]));

        let mut rep = Report::default();
        review(&p, &sim(), &drivers(), false, &mut rep);
        assert_eq!(rep.keys(Kind::Ok), ["adr.profile.same"]);

        // Saving again leaves the previous version alongside.
        let mut rep = Report::default();
        assert!(save(&p, &sim(), &drivers(), &mut rep));
        assert!(saved_dir.join("perfil-anterior.json").is_file());
        assert!(saved_dir.join("User-anterior.blb").is_file());
    }

    #[test]
    fn other_driver_is_not_restored() {
        let dir = tempfile::tempdir().unwrap();
        let p = setup(dir.path());
        let mut rep = Report::default();
        assert!(save(&p, &sim(), &drivers(), &mut rep));
        std::fs::write(&p.user_blb, blb(&["0x0300::1"])).unwrap();
        let mut rep = Report::default();
        review(&p, &sim(), &Ok(vec!["AMD Radeon RX 9070|33.0".into()]), true, &mut rep);
        assert_eq!(rep.keys(Kind::Warn), ["adr.profile.driverChanged", "adr.profile.saveAgain"]);
        assert_eq!(std::fs::read(&p.user_blb).unwrap(), blb(&["0x0300::1"]));
        // (28/11) Said once per driver: the next checks only note it.
        let mut rep = Report::default();
        review(&p, &sim(), &Ok(vec!["AMD Radeon RX 9070|33.0".into()]), true, &mut rep);
        assert!(rep.keys(Kind::Warn).is_empty());
        assert_eq!(rep.keys(Kind::Info), ["adr.profile.driverChangedAgain"]);
        assert!(!rep.pending && !rep.failed);
    }

    /// (28/11) A driver update that kept the settings is adopted, not warned about.
    #[test]
    fn updated_driver_that_kept_everything_is_adopted() {
        let tmp = tempfile::tempdir().unwrap();
        let p = setup(tmp.path());
        let mut rep = Report::default();
        assert!(save(&p, &sim(), &drivers(), &mut rep));
        let new = vec!["AMD  Radeon RX 7800 XT|32.0.32029.2010".to_string()];
        let Load::Ok(before) = load(&dir(&p, &sim())) else { panic!("perfil.json") };
        let mut rep = Report::default();
        review(&p, &sim(), &Ok(new.clone()), false, &mut rep);
        assert_eq!(rep.keys(Kind::Ok), ["adr.profile.same", "adr.profile.driverAdopted"]);
        assert!(rep.keys(Kind::Warn).is_empty() && !rep.pending);
        let Load::Ok(s) = load(&dir(&p, &sim())) else { panic!("perfil.json") };
        assert_eq!(s.drivers, new);
        // The rest of the file did not change.
        assert_eq!((s.library, s.gexdb_raw, s.signature), (before.library, before.gexdb_raw, before.signature));
        let mut rep = Report::default();
        review(&p, &sim(), &Ok(new), false, &mut rep);
        assert_eq!(rep.keys(Kind::Ok), ["adr.profile.same"]);
    }

    #[test]
    fn no_amd_card_now_is_not_a_driver_change() {
        let dir = tempfile::tempdir().unwrap();
        let p = setup(dir.path());
        let mut rep = Report::default();
        assert!(save(&p, &sim(), &drivers(), &mut rep));
        let mut rep = Report::default();
        review(&p, &sim(), &Ok(vec![]), true, &mut rep);
        assert_eq!(rep.keys(Kind::Info), ["adr.profile.noDriverNow"]);
        assert!(rep.keys(Kind::Warn).is_empty());
    }

    #[test]
    fn missing_profile_in_gexdb_is_added() {
        let dir = tempfile::tempdir().unwrap();
        let p = setup(dir.path());
        let mut rep = Report::default();
        assert!(save(&p, &sim(), &drivers(), &mut rep));
        let without = "{\n    \"\": {\n        \"Profiles\": [\n        ]\n    },\n    \"ReleaseVersion\": \"26.10.41.01\"\n}\n";
        std::fs::write(p.cn.join("GExDb.blb"), without).unwrap();
        let mut rep = Report::default();
        review(&p, &sim(), &drivers(), true, &mut rep);
        assert_eq!(rep.keys(Kind::Done), ["adr.profile.profileDone"], "{:?}", rep.lines);
        let v: Value = serde_json::from_slice(&std::fs::read(p.cn.join("GExDb.blb")).unwrap()).unwrap();
        assert_eq!(v.as_object().unwrap().len(), 3);
        assert_eq!(canonical(v.get("{dea5}")), "perfil 4 Custom\ngpu 768 id 36 = 30\ngpu 768 id 37 = 60");
    }

    #[test]
    fn not_customized_is_not_saved() {
        let dir = tempfile::tempdir().unwrap();
        let p = setup(dir.path());
        std::fs::write(p.cn.join("GExDb.blb"), gexdb("60", "Default")).unwrap();
        let mut rep = Report::default();
        assert!(!save(&p, &sim(), &drivers(), &mut rep));
        assert_eq!(rep.keys(Kind::Fail), ["adr.save.notCustom"]);
        assert!(!super::dir(&p, &sim()).join("perfil.json").exists());
    }

    /// `ADR_COPIAS=<folder with gmdb.blb, GExDb.blb, User.blb and perfil-2537590>`:
    /// the fingerprint and profile saved by the script are read the same way.
    #[test]
    #[ignore]
    fn real_saved_profile_matches() {
        let dir = PathBuf::from(std::env::var("ADR_COPIAS").unwrap());
        let Load::Ok(s) = load(&dir.join("perfil-2537590")) else { panic!("perfil") };
        let blb = std::fs::read(dir.join("perfil-2537590").join("User.blb")).unwrap();
        assert_eq!(signature(&blb), s.signature, "same fingerprint as the script");
        let gex = std::fs::read(dir.join("GExDb.blb")).unwrap();
        let v = library::parse(&gex).unwrap();
        let now = canonical(v.get("{dea5884c-8124-4879-9554-d0e5aba436b6}"));
        eprintln!("profile equal to the saved one: {}", now == canonical(s.gexdb.as_ref()));
        eprintln!("driver equal to the saved one: {}", signature(&std::fs::read(dir.join("User.blb")).unwrap()) == s.signature);
        // The saved profile, with Qt's indentation, becomes valid text again.
        let body = json_text::indent_qt(&s.gexdb_raw, 1);
        assert!(serde_json::from_slice::<Value>(&body).is_ok());
    }
}
