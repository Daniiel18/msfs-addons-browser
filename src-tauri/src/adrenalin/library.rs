//! Biblioteca de juegos de Adrenalin (`gmdb.blb`): la entrada de MSFS tiene
//! que apuntar a su ejecutable real y no estar oculta. Se edita el texto en
//! bruto (byte a byte) para no reescribir el resto del archivo.

use std::path::Path;

use regex::bytes::{NoExpand, Regex};
use serde_json::{Map, Value};

use super::report::Report;
use super::Sim;

/// JSON de Adrenalin o del perfil guardado. `None` si está dañado (tras un
/// apagado brusco Adrenalin puede dejar sus archivos llenos de ceros).
pub fn parse(bytes: &[u8]) -> Option<Value> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    serde_json::from_slice::<Value>(bytes).ok().filter(Value::is_object)
}

/// Lee y parsea; `None` si falta o está dañado.
pub fn read(path: &Path) -> Option<Value> {
    parse(&std::fs::read(path).ok()?)
}

fn steam_id_of(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// Entradas de la biblioteca con ese Steam ID.
pub fn entries(data: &Value, steam_id: i64) -> Vec<&Map<String, Value>> {
    data.get("games")
        .and_then(Value::as_array)
        .map(|games| {
            games
                .iter()
                .filter_map(Value::as_object)
                .filter(|g| steam_id_of(g.get("steam_id")) == Some(steam_id))
                .collect()
        })
        .unwrap_or_default()
}

fn games_count(data: &Value) -> usize {
    data.get("games").and_then(Value::as_array).map_or(0, Vec::len)
}

pub fn str_of<'a>(m: &'a Map<String, Value>, key: &str) -> &'a str {
    m.get(key).and_then(Value::as_str).unwrap_or("")
}

pub fn same_path(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn is_hidden(m: &Map<String, Value>) -> bool {
    str_of(m, "hidden").eq_ignore_ascii_case("TRUE")
}

/// Trozos de texto de cada entrada de juego (objetos con sangría de 8 espacios).
fn entry_spans(text: &[u8]) -> Vec<(usize, usize)> {
    static START: once_cell::sync::Lazy<Regex> = once_cell::sync::Lazy::new(|| Regex::new(r"(?m)^ {8}\{\r?$").unwrap());
    static END: once_cell::sync::Lazy<Regex> = once_cell::sync::Lazy::new(|| Regex::new(r"(?m)^ {8}\},?\r?$").unwrap());
    START
        .find_iter(text)
        .filter_map(|s| END.find(&text[s.start()..]).map(|e| (s.start(), s.start() + e.end())))
        .collect()
}

fn steam_re(steam_id: i64) -> Regex {
    Regex::new(&format!(r#""steam_id": {steam_id}(?-u:\b)"#)).unwrap()
}

/// Trozo de la (primera) entrada del juego.
pub fn entry_span(text: &[u8], steam_id: i64) -> Option<(usize, usize)> {
    let re = steam_re(steam_id);
    entry_spans(text).into_iter().find(|&(a, b)| re.is_match(&text[a..b]))
}

/// Literal JSON de una cadena, como lo escribe el script.
pub fn json_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// El texto con todas las entradas del juego apuntando a `exe` y visibles.
fn fixed_text(text: &[u8], sim: &Sim) -> Vec<u8> {
    static EXE: once_cell::sync::Lazy<Regex> =
        once_cell::sync::Lazy::new(|| Regex::new(r#""exe_path": "(?:[^"\\]|\\.)*""#).unwrap());
    let re = steam_re(sim.steam_id);
    let exe = format!("\"exe_path\": {}", json_str(&sim.exe_path));
    let mut out = text.to_vec();
    for (a, b) in entry_spans(text).into_iter().rev() {
        let obj = &text[a..b];
        if !re.is_match(obj) {
            continue;
        }
        let obj = EXE.replacen(obj, 1, NoExpand(exe.as_bytes())).into_owned();
        let obj = replace_all(&obj, br#""hidden": "TRUE""#, br#""hidden": "FALSE""#);
        out.splice(a..b, obj);
    }
    out
}

fn replace_all(hay: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(hay.len());
    let mut i = 0;
    while i < hay.len() {
        if hay[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(hay[i]);
            i += 1;
        }
    }
    out
}

/// Repair-Biblioteca: revisa (y con `apply`, corrige) la entrada del juego.
pub fn review(path: &Path, sim: &Sim, apply: bool, rep: &mut Report) {
    let Ok(bytes) = std::fs::read(path) else {
        rep.info("adr.lib.none", &[]);
        return;
    };
    let Some(data) = parse(&bytes) else {
        rep.warn("adr.lib.damaged", &[]);
        return;
    };
    let found = entries(&data, sim.steam_id);
    if found.is_empty() {
        rep.ok("adr.lib.noEntry", &[]);
        return;
    }
    let mut pending = false;
    for e in &found {
        let title = str_of(e, "title");
        if !same_path(str_of(e, "exe_path"), &sim.exe_path) {
            rep.info("adr.lib.pointsTo", &[("title", title), ("exe", str_of(e, "exe_path"))]);
            pending = true;
        }
        if is_hidden(e) {
            rep.info("adr.lib.hidden", &[("title", title)]);
            pending = true;
        }
    }
    if !pending {
        rep.ok("adr.lib.ok", &[("exe", &sim.exe_path)]);
        return;
    }
    let new = fixed_text(&bytes, sim);
    let good = parse(&new).is_some_and(|check| {
        games_count(&check) == games_count(&data)
            && entries(&check, sim.steam_id)
                .iter()
                .all(|e| same_path(str_of(e, "exe_path"), &sim.exe_path) && !is_hidden(e))
    });
    if !good {
        rep.fail("adr.lib.unknownFormat", &[]);
        return;
    }
    if !apply {
        rep.would("adr.lib.would", &[("exe", &sim.exe_path)]);
        return;
    }
    match std::fs::write(path, &new) {
        Ok(()) => rep.done("adr.lib.done", &[("exe", &sim.exe_path)]),
        Err(e) => rep.fail("adr.lib.writeFailed", &[("e", &e.to_string())]),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::adrenalin::report::Kind;

    pub(crate) fn gmdb(exe: &str, hidden: &str) -> String {
        format!(
            "{{\n    \"engines\": [\n    ],\n    \"games\": [\n        {{\n            \"exe_path\": \"C:\\\\Juegos\\\\otro.exe\",\n            \"hidden\": \"TRUE\",\n            \"steam_id\": 25375900,\n            \"title\": \"Otro\"\n        }},\n        {{\n            \"amdId\": 1982,\n            \"exe_path\": \"{exe}\",\n            \"framegen_enabled\": 1,\n            \"guid\": \"{{dea5}}\",\n            \"hidden\": \"{hidden}\",\n            \"steam_id\": 2537590,\n            \"title\": \"Microsoft Flight Simulator 2024\",\n            \"upscaling_enabled\": \"TRUE\"\n        }}\n    ]\n}}\n"
        )
    }

    pub(crate) fn sim() -> Sim {
        Sim {
            name: "Microsoft Flight Simulator 2024",
            steam_id: 2537590,
            exe_path: r"B:\Program Files (x86)\Steam\steamapps\common\MSFS2024\FlightSimulator2024.exe".into(),
        }
    }

    #[test]
    fn already_right_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("gmdb.blb");
        let exe = sim().exe_path.to_lowercase().replace('\\', "\\\\");
        std::fs::write(&p, gmdb(&exe, "FALSE")).unwrap();
        let before = std::fs::read(&p).unwrap();
        let mut rep = Report::default();
        review(&p, &sim(), true, &mut rep);
        assert_eq!(rep.keys(Kind::Ok), ["adr.lib.ok"]);
        assert!(!rep.pending && !rep.changed);
        assert_eq!(std::fs::read(&p).unwrap(), before);
    }

    #[test]
    fn wrong_path_and_hidden_get_fixed_and_nothing_else_moves() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("gmdb.blb");
        let old = gmdb(r"C:\\XboxGames\\MSFS\\Content\\FlightSimulator2024.exe", "TRUE");
        std::fs::write(&p, &old).unwrap();

        let mut rep = Report::default();
        review(&p, &sim(), false, &mut rep);
        assert!(rep.pending && !rep.changed);
        assert_eq!(rep.keys(Kind::Info), ["adr.lib.pointsTo", "adr.lib.hidden"]);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), old, "la revisión no escribe");

        let mut rep = Report::default();
        review(&p, &sim(), true, &mut rep);
        assert!(rep.changed);
        let new = std::fs::read_to_string(&p).unwrap();
        let expected = gmdb(&sim().exe_path.replace('\\', "\\\\"), "FALSE");
        assert_eq!(new, expected);
        // La otra entrada (otro Steam ID que empieza igual) sigue oculta.
        assert!(new.contains("\"hidden\": \"TRUE\""));

        let mut rep = Report::default();
        review(&p, &sim(), false, &mut rep);
        assert_eq!(rep.keys(Kind::Ok), ["adr.lib.ok"]);
    }

    #[test]
    fn damaged_or_missing_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("gmdb.blb");
        let mut rep = Report::default();
        review(&p, &sim(), true, &mut rep);
        assert_eq!(rep.keys(Kind::Info), ["adr.lib.none"]);
        std::fs::write(&p, [0u8; 64]).unwrap();
        let mut rep = Report::default();
        review(&p, &sim(), true, &mut rep);
        assert_eq!(rep.keys(Kind::Warn), ["adr.lib.damaged"]);
        assert_eq!(std::fs::read(&p).unwrap(), [0u8; 64]);
    }

    #[test]
    fn unknown_layout_is_not_written() {
        // Compacto (sin la sangría de Qt): no se reconocen las entradas.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("gmdb.blb");
        let compact = r#"{"games":[{"exe_path":"C:\\x.exe","hidden":"FALSE","steam_id":2537590,"title":"MSFS"}]}"#;
        std::fs::write(&p, compact).unwrap();
        let mut rep = Report::default();
        review(&p, &sim(), true, &mut rep);
        assert_eq!(rep.keys(Kind::Fail), ["adr.lib.unknownFormat"]);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), compact);
    }

    /// Con la copia real: `ADR_COPIAS=<carpeta> cargo test --lib adrenalin -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_copy_is_read() {
        let dir = std::path::PathBuf::from(std::env::var("ADR_COPIAS").unwrap());
        let bytes = std::fs::read(dir.join("gmdb.blb")).unwrap();
        let data = parse(&bytes).unwrap();
        let e = entries(&data, 2537590);
        assert_eq!(e.len(), 1);
        let (a, b) = entry_span(&bytes, 2537590).unwrap();
        let text = String::from_utf8_lossy(&bytes[a..b]);
        assert!(text.contains("\"steam_id\": 2537590"));
        eprintln!("entrada: {} bytes, exe {}", b - a, str_of(e[0], "exe_path"));
    }
}
