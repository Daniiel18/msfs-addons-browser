//! JSON como texto: Adrenalin (Qt) escribe sus archivos con sangría de 4
//! espacios y las claves en orden; aquí se leen y se reescriben trozos sin
//! pasar por un mapa (que perdería el orden y el formato exacto de los números).

/// Primer byte que no es espacio a partir de `i`.
pub fn skip_ws(s: &[u8], mut i: usize) -> usize {
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | b'\r') {
        i += 1;
    }
    i
}

/// Fin (exclusivo) de la cadena que empieza en `i` (en sus comillas).
fn string_end(s: &[u8], i: usize) -> Option<usize> {
    if s.get(i) != Some(&b'"') {
        return None;
    }
    let mut j = i + 1;
    while j < s.len() {
        match s[j] {
            b'\\' => j += 2,
            b'"' => return Some(j + 1),
            _ => j += 1,
        }
    }
    None
}

/// Fin (exclusivo) del valor JSON que empieza en `i`.
pub fn value_end(s: &[u8], i: usize) -> Option<usize> {
    match *s.get(i)? {
        b'"' => string_end(s, i),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut j = i;
            while j < s.len() {
                match s[j] {
                    b'"' => {
                        j = string_end(s, j)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(j + 1);
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            None
        }
        _ => {
            let mut j = i;
            while j < s.len() && !matches!(s[j], b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r') {
                j += 1;
            }
            (j > i).then_some(j)
        }
    }
}

/// Un miembro del objeto de primer nivel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    /// Donde empieza su clave (las comillas).
    pub key_start: usize,
    /// Donde empieza su valor.
    pub value_start: usize,
    /// Fin (exclusivo) de su valor.
    pub value_end: usize,
}

/// Miembros del objeto de primer nivel de `s`, con su clave ya leída.
pub fn members(s: &[u8]) -> Option<Vec<(String, Member)>> {
    let mut i = skip_ws(s, 0);
    if s.get(i) != Some(&b'{') {
        return None;
    }
    i = skip_ws(s, i + 1);
    let mut out = Vec::new();
    if s.get(i) == Some(&b'}') {
        return Some(out);
    }
    loop {
        let key_start = i;
        let key_end = string_end(s, i)?;
        let key: String = serde_json::from_slice(&s[key_start..key_end]).ok()?;
        i = skip_ws(s, key_end);
        if s.get(i) != Some(&b':') {
            return None;
        }
        let value_start = skip_ws(s, i + 1);
        let value_end = value_end(s, value_start)?;
        out.push((key, Member { key_start, value_start, value_end }));
        i = skip_ws(s, value_end);
        match s.get(i)? {
            b',' => i = skip_ws(s, i + 1),
            b'}' => return Some(out),
            _ => return None,
        }
    }
}

/// El miembro `key` del objeto de primer nivel.
pub fn member(s: &[u8], key: &str) -> Option<Member> {
    members(s)?.into_iter().find(|(k, _)| k == key).map(|(_, m)| m)
}

/// Fin (exclusivo) del objeto de primer nivel.
pub fn root_end(s: &[u8]) -> Option<usize> {
    value_end(s, skip_ws(s, 0))
}

/// El mismo JSON sin espacios fuera de las cadenas.
pub fn minify(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        match raw[i] {
            b'"' => {
                let end = string_end(raw, i).unwrap_or(raw.len());
                out.extend_from_slice(&raw[i..end]);
                i = end;
            }
            b' ' | b'\t' | b'\n' | b'\r' => i += 1,
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// El JSON (sin espacios) con la sangría de Qt: 4 espacios por nivel y los
/// vacíos como `[` + salto + `]`. `level` es el nivel de la línea donde va la
/// apertura (que no lleva sangría: sigue a `"clave": `).
pub fn indent_qt(min: &[u8], level: usize) -> Vec<u8> {
    fn pad(out: &mut Vec<u8>, level: usize) {
        out.push(b'\n');
        out.extend(std::iter::repeat(b' ').take(level * 4));
    }
    let mut out = Vec::with_capacity(min.len() * 2);
    let mut level = level;
    let mut i = 0;
    while i < min.len() {
        match min[i] {
            b'"' => {
                let end = string_end(min, i).unwrap_or(min.len());
                out.extend_from_slice(&min[i..end]);
                i = end;
                continue;
            }
            c @ (b'{' | b'[') => {
                out.push(c);
                let close = if c == b'{' { b'}' } else { b']' };
                if min.get(i + 1) == Some(&close) {
                    pad(&mut out, level);
                    out.push(close);
                    i += 2;
                    continue;
                }
                level += 1;
                pad(&mut out, level);
            }
            c @ (b'}' | b']') => {
                level = level.saturating_sub(1);
                pad(&mut out, level);
                out.push(c);
            }
            b',' => {
                out.push(b',');
                pad(&mut out, level);
            }
            b':' => out.extend_from_slice(b": "),
            c => out.push(c),
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const QT: &str = "{\n    \"\": {\n        \"Profiles\": [\n            {\n                \"GPUS\": [\n                    {\n                        \"AutoGraphicsFeatures\": [\n                        ],\n                        \"GPUBDF\": 768\n                    }\n                ],\n                \"ProfileID\": 3,\n                \"ProfileName\": \"Default\"\n            }\n        ]\n    },\n    \"ReleaseVersion\": \"26.10.41.01\",\n    \"{g}\": {\n        \"Profiles\": [\n            {\n                \"Name\": \"a \\\"b\\\" {c}, [d]: e\",\n                \"X\": -1.5\n            }\n        ]\n    }\n}\n";

    #[test]
    fn finds_top_level_members_in_order() {
        let m = members(QT.as_bytes()).unwrap();
        let keys: Vec<_> = m.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["", "ReleaseVersion", "{g}"]);
        let rv = member(QT.as_bytes(), "ReleaseVersion").unwrap();
        assert_eq!(&QT[rv.value_start..rv.value_end], "\"26.10.41.01\"");
        assert_eq!(root_end(QT.as_bytes()), Some(QT.len() - 1));
        assert!(member(QT.as_bytes(), "nada").is_none());
    }

    #[test]
    fn minify_and_indent_give_back_the_same_text() {
        for key in ["", "{g}"] {
            let m = member(QT.as_bytes(), key).unwrap();
            let raw = &QT.as_bytes()[m.value_start..m.value_end];
            let min = minify(raw);
            assert!(!min.contains(&b'\n'));
            // Los espacios de dentro de las cadenas se quedan.
            if key == "{g}" {
                assert!(String::from_utf8_lossy(&min).contains("a \\\"b\\\" {c}, [d]: e"));
            }
            assert_eq!(String::from_utf8(indent_qt(&min, 1)).unwrap(), String::from_utf8_lossy(raw));
        }
    }

    #[test]
    fn broken_json_is_not_read() {
        assert!(members(b"{\"a\": 1").is_none());
        assert!(members(b"\0\0\0\0").is_none());
        assert!(members(b"[1]").is_none());
        assert_eq!(members(b"{ }").unwrap().len(), 0);
    }
}
