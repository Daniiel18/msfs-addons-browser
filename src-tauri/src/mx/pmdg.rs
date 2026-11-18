//! (16/11) Fallos del PMDG por las páginas FAILURES de su CDU.
//!
//! El PMDG sólo deja poner fallos desde la CDU: MENU → PMDG SETUP → AIRCRAFT →
//! FAILURES → grupo → PROGRAMMED → fallo → ACTIVE YES/NO → **EXEC** (sin EXEC
//! el cambio se pierde; mientras está pendiente, L6 es `<ERASE`). Los activos
//! salen en FAILURES → `<ACTIVE: n` → FAILED ITEMS, cada uno bajo su grupo.
//! El ID de un fallo es `GRUPO|NOMBRE`, tal como lo escriben esas páginas.
//!
//! Aquí va la navegación, que sólo necesita leer la pantalla y pulsar teclas
//! (`CduPort`); la conexión real con el avión está en `pmdg_cdu`.

use anyhow::{anyhow, bail, Result};
use serde::Serialize;

pub const COLUMNS: usize = 24;
pub const ROWS: usize = 14;
/// `PMDG_*_CDU_Screen`: 24×14 celdas de 3 bytes (símbolo, color, banderas) y `Powered`.
pub const SCREEN_BYTES: usize = COLUMNS * ROWS * 3 + 1;

/// Fila de cada tecla de línea (L1…L6 / R1…R6).
const KEY_ROWS: [usize; 6] = [2, 4, 6, 8, 10, 12];
/// Bandera de celda: letra pequeña.
const SMALL: u32 = 1;

/// Pantalla de una CDU: texto, color y banderas de cada celda.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Screen {
    /// 14 líneas de 24 caracteres.
    pub lines: Vec<String>,
    /// Color de cada celda: 0 blanco, 1 cian, 2 verde, 3 magenta, 4 ámbar, 5 rojo.
    pub colors: Vec<String>,
    /// Banderas de cada celda: 1 letra pequeña, 2 vídeo inverso, 4 atenuada.
    pub flags: Vec<String>,
    pub powered: bool,
}

impl Screen {
    /// El SDK guarda las celdas por columnas: `Cells[columna][fila]`.
    pub fn from_bytes(b: &[u8]) -> Screen {
        let cell = |col: usize, row: usize, i: usize| b[(col * ROWS + row) * 3 + i];
        let symbol = |s: u8| match s {
            0xA1 => '←',
            0xA2 => '→',
            0xA3 => '↑',
            0xA4 => '↓',
            0x20..=0x7E => s as char,
            0 => ' ',
            _ => char::from_u32(s as u32).unwrap_or('?'),
        };
        let mut lines = Vec::with_capacity(ROWS);
        let mut colors = Vec::with_capacity(ROWS);
        let mut flags = Vec::with_capacity(ROWS);
        for row in 0..ROWS {
            lines.push((0..COLUMNS).map(|col| symbol(cell(col, row, 0))).collect());
            colors.push((0..COLUMNS).map(|col| char::from_digit(cell(col, row, 1).min(9) as u32, 10).unwrap_or('?')).collect());
            flags.push((0..COLUMNS).map(|col| char::from_digit((cell(col, row, 2) & 7) as u32, 10).unwrap_or('?')).collect());
        }
        Screen { lines, colors, flags, powered: b[COLUMNS * ROWS * 3] != 0 }
    }

    /// «2/4» al final del título: (texto delante, página, páginas). En el 777
    /// va pegado al nombre si no cabe con espacio («AIR CONDITIONING1/5»).
    fn page_mark(&self) -> Option<(&str, usize, usize)> {
        let t = self.lines[0].trim();
        let (head, n) = t.rsplit_once('/')?;
        let total = n.parse().ok().filter(|_| n.chars().all(|c| c.is_ascii_digit()))?;
        let digits = head.chars().rev().take_while(|c| c.is_ascii_digit()).count();
        let page = head[head.len() - digits..].parse().ok()?;
        Some((&head[..head.len() - digits], page, total))
    }

    /// Título de la página, sin su «2/4».
    fn title(&self) -> String {
        match self.page_mark() {
            Some((head, _, _)) => head.trim().to_string(),
            None => self.lines[0].trim().to_string(),
        }
    }

    /// Página en la que está (1 si no tiene «n/m»).
    fn page(&self) -> usize {
        self.page_mark().map_or(1, |(_, p, _)| p)
    }

    /// Cuántas páginas tiene («2/4» → 4).
    fn pages(&self) -> usize {
        self.page_mark().map_or(1, |(_, _, n)| n)
    }

    /// Texto junto a una tecla izquierda (`<TEXTO`).
    fn left(&self, row: usize) -> Option<String> {
        let rest = self.lines[row].strip_prefix('<')?;
        Some(rest.split("  ").next().unwrap_or(rest).trim().to_string())
    }

    /// Texto junto a una tecla derecha (`TEXTO>`).
    fn right(&self, row: usize) -> Option<String> {
        let rest = self.lines[row].trim_end().strip_suffix('>')?;
        Some(rest.rsplit("  ").next().unwrap_or(rest).trim().to_string())
    }

    /// Tecla izquierda cuyo texto cumple `is`.
    fn left_key(&self, is: impl Fn(&str) -> bool) -> Option<String> {
        KEY_ROWS
            .iter()
            .position(|r| self.left(*r).is_some_and(|t| is(&t)))
            .map(|i| format!("L{}", i + 1))
    }

    fn right_key(&self, is: impl Fn(&str) -> bool) -> Option<String> {
        KEY_ROWS
            .iter()
            .position(|r| self.right(*r).is_some_and(|t| is(&t)))
            .map(|i| format!("R{}", i + 1))
    }

    /// En la página de un fallo, ¿está ACTIVE en YES? La opción elegida va en
    /// letra grande y la otra en pequeña.
    fn active(&self) -> Result<bool> {
        let row = (1..ROWS)
            .find(|r| self.lines[*r - 1].trim() == "ACTIVE" && self.lines[*r].contains("YES"))
            .ok_or_else(|| anyhow!("la página «{}» no tiene ACTIVE", self.title()))?;
        let text: Vec<char> = self.lines[row].chars().collect();
        let flags: Vec<char> = self.flags[row].chars().collect();
        let find = |word: &str| {
            let w: Vec<char> = word.chars().collect();
            (0..text.len().saturating_sub(w.len() - 1)).find(|i| text[*i..*i + w.len()] == w[..])
        };
        let small = |at: Option<usize>| at.and_then(|i| flags.get(i)).and_then(|f| f.to_digit(10)).map(|f| f & SMALL != 0);
        let yes = find("YES");
        let no = yes.and_then(|y| find("NO").filter(|n| *n > y));
        match (small(yes), small(no)) {
            (Some(false), Some(true)) => Ok(true),
            (Some(true), Some(false)) => Ok(false),
            _ => bail!("no se entiende ACTIVE en «{}»", self.title()),
        }
    }
}

/// Lo que la navegación necesita de una CDU.
pub trait CduPort {
    /// Pantalla actual.
    fn screen(&mut self) -> Result<Screen>;
    /// Pulsa una tecla y devuelve la pantalla que deja.
    fn press(&mut self, key: &str) -> Result<Screen>;
}

fn expect(s: &Screen, ok: impl Fn(&str) -> bool, what: &str) -> Result<()> {
    if ok(&s.title()) {
        Ok(())
    } else {
        bail!("la CDU no abrió {what}: está en «{}»", s.title())
    }
}

/// Row of the scratchpad (the bottom line of the CDU).
const SCRATCHPAD: usize = ROWS - 1;

/// The CDU can be borrowed only when nobody is using it: it must be powered,
/// with an empty scratchpad (the pilot may be typing, and a line key would
/// enter that text) and no pending route modification (EXEC would execute it).
/// Messages are user-facing (Settings shows why failures are not applied yet).
fn check_free(s: &Screen) -> Result<()> {
    if !s.powered {
        bail!("la CDU no tiene energía");
    }
    let pad = s.lines[SCRATCHPAD].trim();
    if !pad.is_empty() {
        bail!("la CDU tiene texto o un mensaje en el bloc de notas («{pad}»); se espera a que quede libre");
    }
    let title = s.title();
    if title.starts_with("MOD ") {
        bail!("la CDU tiene una modificación pendiente («{title}»); se espera a que se ejecute o se borre");
    }
    // A failure change the pilot left without EXEC: MENU would throw it away.
    if s.left(KEY_ROWS[5]).as_deref() == Some("ERASE") {
        bail!("la CDU tiene un cambio sin confirmar («{title}»); se espera a que se confirme o se borre");
    }
    Ok(())
}

/// The screen the pilot has, if the CDU can be borrowed now.
fn borrow(port: &mut dyn CduPort) -> Result<Screen> {
    let start = port.screen()?;
    check_free(&start)?;
    Ok(start)
}

/// Function keys that bring the CDU back to a page with this title, the first
/// one the model has. Unknown pages (and MENU) go back to MENU.
fn back_keys(title: &str) -> &'static [&'static str] {
    let t = title.to_uppercase();
    if t.contains("LEGS") {
        &["LEGS"]
    } else if t.contains("HOLD") {
        &["HOLD"]
    } else if t.contains("PROGRESS") {
        &["PROG"]
    } else if t.contains("RTE") {
        &["RTE"]
    } else if t.contains("DEPARTURES") || t.contains("ARRIVALS") || t.contains("DEP/ARR") {
        &["DEP_ARR"]
    } else if t.contains("FIX INFO") {
        &["FIX"]
    } else if t.ends_with(" CLB") {
        &["CLB", "VNAV"]
    } else if t.ends_with(" CRZ") {
        &["CRZ", "VNAV"]
    } else if t.ends_with(" DES") {
        &["DES", "VNAV"]
    } else if t.contains("N1 LIMIT") {
        &["N1_LIMIT"]
    } else if t.contains("NAV RADIO") {
        &["NAV_RAD"]
    } else if t.contains("ALTN") || t.contains("ALTERNATE") {
        &["ALTN"]
    } else if ["IDENT", "POS INIT", "PERF INIT", "TAKEOFF REF", "APPROACH REF", "INIT/REF INDEX", "THRUST LIM"]
        .iter()
        .any(|p| t.contains(p))
    {
        &["INIT_REF"]
    } else {
        &[]
    }
}

/// Leaves the CDU where the pilot had it (first page of that function), or on MENU.
fn give_back(port: &mut dyn CduPort, start: &Screen) -> Result<()> {
    for key in back_keys(&start.title()) {
        if port.press(key).is_ok() {
            return Ok(());
        }
    }
    port.press("MENU").map(|_| ())
}

/// Takes the CDU to the first FAILURES page (after `borrow`).
fn open_failures(port: &mut dyn CduPort) -> Result<Screen> {
    let s = port.press("MENU")?;
    expect(&s, |t| t == "MENU", "MENU")?;
    // 737: «PMDG» encima y «SETUP>» debajo; 777: «PMDG SETUP>» en una línea.
    let key = s.right_key(|t| t.ends_with("SETUP")).ok_or_else(|| anyhow!("MENU sin PMDG SETUP"))?;
    let s = port.press(&key)?;
    expect(&s, |t| t == "PMDG SETUP", "PMDG SETUP")?;
    let key = s.left_key(|t| t == "AIRCRAFT").ok_or_else(|| anyhow!("PMDG SETUP sin AIRCRAFT"))?;
    let s = port.press(&key)?;
    expect(&s, |t| t.ends_with("AIRCRAFT"), "AIRCRAFT")?;
    let key = s.left_key(|t| t == "FAILURES").ok_or_else(|| anyhow!("AIRCRAFT sin FAILURES"))?;
    let mut s = port.press(&key)?;
    expect(&s, |t| t == "FAILURES", "FAILURES")?;
    for _ in 0..s.pages() {
        if s.page() == 1 {
            break;
        }
        s = port.press("PREV")?;
    }
    Ok(s)
}

/// Busca en una lista de varias páginas la tecla de `name`. Deja la CDU en su página.
fn find_in_pages(port: &mut dyn CduPort, mut s: Screen, name: &str) -> Result<Option<String>> {
    let pages = s.pages();
    for page in 0..pages {
        if let Some(key) = s.left_key(|t| t == name) {
            return Ok(Some(key));
        }
        if page + 1 < pages {
            s = port.press("NEXT")?;
        }
    }
    Ok(None)
}

/// Fallos activos en el avión (`GRUPO|NOMBRE`). The CDU is given back to the
/// page the pilot had, also when reading fails half-way.
pub fn active(port: &mut dyn CduPort) -> Result<Vec<String>> {
    let start = borrow(port)?;
    let result = match open_failures(port) {
        Ok(s) => read_failed(port, s),
        Err(e) => Err(e),
    };
    let back = give_back(port, &start);
    let ids = result?;
    back?;
    Ok(ids)
}

fn read_failed(port: &mut dyn CduPort, s: Screen) -> Result<Vec<String>> {
    let row = s.left(KEY_ROWS[0]).unwrap_or_default();
    if !row.starts_with("ACTIVE") {
        bail!("FAILURES sin su línea ACTIVE");
    }
    let mut out = Vec::new();
    if !row.contains("NONE") {
        let mut s = port.press("L1")?;
        expect(&s, |t| t == "FAILED ITEMS", "FAILED ITEMS")?;
        let pages = s.pages();
        let mut group = String::new();
        for page in 0..pages {
            for row in &KEY_ROWS[..5] {
                let Some(item) = s.left(*row) else { continue };
                // El grupo va en letra pequeña sobre el fallo.
                let label = s.lines[*row - 1].trim();
                if !label.is_empty() {
                    group = label.to_string();
                }
                out.push(format!("{group}|{item}"));
            }
            if page + 1 < pages {
                s = port.press("NEXT")?;
            }
        }
    }
    Ok(out)
}

/// Pone (`on`) o quita el fallo `id`. `None` si el avión no tiene ese fallo.
/// The CDU is given back to the page the pilot had, also on errors.
pub fn set(port: &mut dyn CduPort, id: &str, on: bool) -> Result<Option<bool>> {
    let (group, item) = id.split_once('|').ok_or_else(|| anyhow!("fallo de PMDG sin grupo: {id}"))?;
    let start = borrow(port)?;
    let result = match open_failures(port) {
        Ok(s) => toggle(port, s, group, item, on),
        Err(e) => Err(e),
    };
    let back = give_back(port, &start);
    let done = result?;
    back?;
    Ok(done)
}

fn toggle(port: &mut dyn CduPort, s: Screen, group: &str, item: &str, on: bool) -> Result<Option<bool>> {
    let Some(key) = find_in_pages(port, s, group)? else {
        return Ok(None);
    };
    let s = port.press(&key)?;
    expect(&s, |t| t == group, group)?;
    let key = s.left_key(|t| t == "PROGRAMMED").ok_or_else(|| anyhow!("{group} sin PROGRAMMED"))?;
    let s = port.press(&key)?;
    expect(&s, |t| t == group, group)?;
    let Some(key) = find_in_pages(port, s, item)? else {
        return Ok(None);
    };
    let mut s = port.press(&key)?;
    // Un nombre largo puede salir recortado en el título o en la lista.
    expect(&s, |t| t == item || t.starts_with(item) || item.starts_with(t), item)?;
    if s.active()? != on {
        s = port.press("L1")?;
        if s.active()? != on {
            bail!("la CDU no cambió ACTIVE en «{item}»");
        }
        s = port.press("EXEC")?;
        // Confirmado: L6 vuelve a ser RETURN (pendiente sería ERASE).
        if s.left(KEY_ROWS[5]).as_deref() != Some("RETURN") || s.active()? != on {
            bail!("EXEC no confirmó «{item}»");
        }
    }
    Ok(Some(on))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// CDU de mentira con las páginas FAILURES de un PMDG 737, tal como las
    /// pinta el avión real (textos, letra pequeña y EXEC para confirmar).
    pub(crate) struct FakeCdu {
        pub groups: BTreeMap<String, Vec<String>>,
        pub active: Vec<String>,
        pub powered: bool,
        pub keys: Vec<String>,
        /// Title of the pilot's own page (where the CDU starts and where the
        /// function keys take it back).
        pub home: String,
        /// Text in the scratchpad (bottom line).
        pub scratchpad: String,
        /// L6 of the pilot's page (e.g. `<ERASE` for a change left without EXEC).
        pub home_l6: Option<String>,
        /// AIRCRAFT without its FAILURES line: navigation fails half-way.
        pub broken: bool,
        page: Page,
        /// Cambio de ACTIVE sin confirmar con EXEC.
        pending: Option<bool>,
    }

    #[derive(Clone, PartialEq)]
    enum Page {
        Fmc,
        Menu,
        Setup,
        Aircraft,
        Failures(usize),
        Group(String),
        List(String, usize),
        Item(String, String),
        Failed(usize),
    }

    impl FakeCdu {
        pub fn new() -> Self {
            let g = |name: &str, items: &[&str]| (name.to_string(), items.iter().map(|s| s.to_string()).collect::<Vec<_>>());
            FakeCdu {
                groups: BTreeMap::from([
                    g("APU", &["APU FAULT", "APU OVERSPEED"]),
                    g("AUTOMATIC FLIGHT", &["A/P A", "A/P B"]),
                    g("DOORS", &["FWD ENTRY", "AFT ENTRY"]),
                    g("ELECTRICAL", &["GEN 1", "GEN 2"]),
                    g("ENGINE", &["ENG 1 FLAMEOUT"]),
                    g("FUEL", &["FUEL LEAK L"]),
                    g("MISCELLANEOUS", &["XPNDR 1 FAIL", "XPNDR 2 FAIL", "TCAS FAIL", "TERRAIN FAIL", "WX RADAR SYS FAIL", "GPWS FAIL"]),
                    g("PNEUMATIC", &["ENG1 BLEED OVER TEMP", "ENG2 BLEED OVER TEMP", "ENG1 BLEED OVER PRESS", "ENG2 BLEED OVER PRESS", "APU BLEED VALVE", "PACK L", "PACK R"]),
                ]),
                active: Vec::new(),
                powered: true,
                keys: Vec::new(),
                home: "IDENT".into(),
                scratchpad: String::new(),
                home_l6: None,
                broken: false,
                page: Page::Fmc,
                pending: None,
            }
        }

        fn names(&self) -> Vec<String> {
            self.groups.keys().cloned().collect()
        }

        fn is_active(&self, group: &str, item: &str) -> bool {
            self.active.contains(&format!("{group}|{item}"))
        }

        fn render(&self) -> Screen {
            /// Lienzo de la pantalla: texto y banderas.
            struct Canvas(Vec<Vec<char>>, Vec<Vec<char>>);
            impl Canvas {
                fn put(&mut self, row: usize, col: usize, text: &str, small: bool) {
                    for (i, c) in text.chars().enumerate() {
                        self.0[row][col + i] = c;
                        self.1[row][col + i] = if small { '1' } else { '0' };
                    }
                }
                fn left(&mut self, row: usize, text: &str) {
                    self.put(row, 0, text, false);
                }
                fn right(&mut self, row: usize, text: &str) {
                    self.put(row, COLUMNS - text.chars().count(), text, false);
                }
                fn title(&mut self, t: &str, page: Option<(usize, usize)>) {
                    let t = match page {
                        Some((p, n)) => format!("{t} {p}/{n}"),
                        None => t.to_string(),
                    };
                    self.put(0, (COLUMNS - t.chars().count()) / 2, &t, false);
                }
            }
            let mut c = Canvas(vec![vec![' '; COLUMNS]; ROWS], vec![vec!['0'; COLUMNS]; ROWS]);
            match &self.page {
                Page::Fmc => {
                    c.title(&self.home, None);
                    if let Some(l6) = &self.home_l6 {
                        c.left(12, l6);
                    }
                }
                Page::Menu => {
                    c.title("MENU", None);
                    c.left(2, "<FMC");
                    c.put(7, COLUMNS - 5, "PMDG ", true);
                    c.right(8, "SETUP>");
                    c.right(10, "FS ACTIONS>");
                }
                Page::Setup => {
                    c.title("PMDG SETUP", None);
                    c.left(2, "<AIRCRAFT");
                    c.right(2, "STATE SAVE>");
                    c.left(4, "<OPTIONS");
                    c.left(12, "<MENU");
                }
                Page::Aircraft => {
                    c.title("C-GWBU AIRCRAFT", None);
                    c.left(2, "<EQUIPMENT");
                    c.left(4, "<DISPLAYS");
                    c.right(4, "ORIGINAL>");
                    if !self.broken {
                        c.left(6, "<FAILURES");
                    }
                    c.right(6, "ANOTHER>");
                    c.left(12, "<SETUP");
                }
                Page::Failures(p) => {
                    let mut all = vec![
                        if self.active.is_empty() { "ACTIVE: (NONE)".to_string() } else { format!("ACTIVE: {}", self.active.len()) },
                        "ALL SYSTEMS".to_string(),
                    ];
                    all.extend(self.names());
                    c.title("FAILURES", Some((p + 1, all.len().div_ceil(5))));
                    for (i, t) in all.iter().skip(p * 5).take(5).enumerate() {
                        c.left(KEY_ROWS[i], &format!("<{t}"));
                    }
                    c.left(12, "<RETURN");
                }
                Page::Group(g) => {
                    c.title(g, None);
                    c.left(2, "<PROGRAMMED");
                    c.left(4, "<RANDOM");
                    c.put(5, 0, " SERVICE BASED FAILURES", true);
                    c.left(6, "<YES←→NO");
                    c.left(8, "<MAINTENANCE");
                    c.left(12, "<RETURN");
                }
                Page::List(g, p) => {
                    let items = &self.groups[g];
                    c.title(g, Some((p + 1, items.len().div_ceil(5))));
                    c.put(1, 8, "FAILURES", true);
                    for (i, t) in items.iter().skip(p * 5).take(5).enumerate() {
                        c.left(KEY_ROWS[i], &format!("<{t}"));
                    }
                    c.left(12, "<RETURN");
                }
                Page::Item(g, it) => {
                    let yes = self.pending.unwrap_or_else(|| self.is_active(g, it));
                    c.title(it, None);
                    c.put(1, 0, " ACTIVE", true);
                    // La opción elegida va grande; la otra y las flechas, pequeñas.
                    c.put(2, 0, "<", false);
                    c.put(2, 1, "YES", !yes);
                    c.put(2, 4, "←→", true);
                    c.put(2, 6, "NO", yes);
                    c.put(3, 0, " ARMED", true);
                    c.put(4, 0, "<", false);
                    c.put(4, 1, "YES←→", true);
                    c.put(4, 6, "NO", false);
                    c.left(12, if self.pending.is_some() { "<ERASE" } else { "<RETURN" });
                }
                Page::Failed(p) => {
                    c.title("FAILED ITEMS", Some((p + 1, self.active.len().div_ceil(5).max(1))));
                    for (i, id) in self.active.iter().skip(p * 5).take(5).enumerate() {
                        let (g, it) = id.split_once('|').unwrap();
                        c.put(KEY_ROWS[i] - 1, 0, &format!(" {g}"), true);
                        c.left(KEY_ROWS[i], &format!("<{it}"));
                    }
                    c.left(12, "<RETURN");
                    c.right(12, "CLEAR ALL>");
                }
            }
            let text = |rows: &[Vec<char>]| rows.iter().map(|r| r.iter().collect::<String>()).collect::<Vec<_>>();
            let blank = vec![" ".repeat(COLUMNS); ROWS];
            let zeros = vec!["0".repeat(COLUMNS); ROWS];
            if !self.powered {
                return Screen { lines: blank, colors: zeros.clone(), flags: zeros, powered: false };
            }
            c.left(ROWS - 1, &self.scratchpad);
            Screen { lines: text(&c.0), colors: zeros, flags: text(&c.1), powered: true }
        }

        fn key(&mut self, key: &str) {
            let lsk = |k: &str| k.strip_prefix('L').and_then(|n| n.parse::<usize>().ok()).map(|n| n - 1);
            let leaving = |me: &mut FakeCdu| me.pending = None;
            if key == "MENU" {
                leaving(self);
                self.page = Page::Menu;
                return;
            }
            // Any function key takes the fake back to the pilot's page.
            if ["INIT_REF", "RTE", "LEGS", "DEP_ARR", "HOLD", "PROG", "FIX", "CLB", "CRZ", "DES", "N1_LIMIT"].contains(&key) {
                leaving(self);
                self.page = Page::Fmc;
                return;
            }
            self.page = match (self.page.clone(), key) {
                (Page::Menu, "R4") => Page::Setup,
                (Page::Setup, "L1") => Page::Aircraft,
                (Page::Aircraft, "L3") => Page::Failures(0),
                (Page::Failures(p), "NEXT") => Page::Failures((p + 1) % (self.groups.len() + 2).div_ceil(5)),
                (Page::Failures(p), "PREV") => {
                    let n = (self.groups.len() + 2).div_ceil(5);
                    Page::Failures((p + n - 1) % n)
                }
                (Page::Failures(p), k) if lsk(k).is_some_and(|i| i < 5) => {
                    let i = p * 5 + lsk(k).unwrap();
                    match i {
                        0 if self.active.is_empty() => Page::Failures(p),
                        0 => Page::Failed(0),
                        1 => Page::Failures(p),
                        _ => match self.names().get(i - 2) {
                            Some(g) => Page::Group(g.clone()),
                            None => Page::Failures(p),
                        },
                    }
                }
                (Page::Group(g), "L1") => Page::List(g, 0),
                (Page::List(g, p), "NEXT") => {
                    let n = self.groups[&g].len().div_ceil(5);
                    Page::List(g, (p + 1) % n)
                }
                (Page::List(g, p), k) if lsk(k).is_some_and(|i| i < 5) => match self.groups[&g].get(p * 5 + lsk(k).unwrap()) {
                    Some(it) => Page::Item(g.clone(), it.clone()),
                    None => Page::List(g, p),
                },
                (Page::Item(g, it), "L1") => {
                    let now = self.pending.unwrap_or_else(|| self.is_active(&g, &it));
                    self.pending = Some(!now);
                    Page::Item(g, it)
                }
                (Page::Item(g, it), "EXEC") => {
                    if let Some(on) = self.pending.take() {
                        let id = format!("{g}|{it}");
                        self.active.retain(|a| *a != id);
                        if on {
                            self.active.push(id);
                        }
                    }
                    Page::Item(g, it)
                }
                // Con un cambio pendiente, L6 es ERASE: lo descarta y se queda.
                (Page::Item(g, it), "L6") if self.pending.is_some() => {
                    self.pending = None;
                    Page::Item(g, it)
                }
                (Page::Item(g, _), "L6") => Page::List(g, 0),
                (Page::Failed(p), "NEXT") => Page::Failed((p + 1) % self.active.len().div_ceil(5).max(1)),
                (page, _) => page,
            };
        }
    }

    impl CduPort for FakeCdu {
        fn screen(&mut self) -> Result<Screen> {
            Ok(self.render())
        }
        fn press(&mut self, key: &str) -> Result<Screen> {
            self.keys.push(key.to_string());
            if self.powered {
                self.key(key);
            }
            Ok(self.render())
        }
    }

    #[test]
    fn a_failure_is_set_with_exec_and_shows_up_as_active() {
        let mut cdu = FakeCdu::new();
        assert!(active(&mut cdu).unwrap().is_empty());

        // Grupo en la 2ª página de FAILURES y fallo en la 2ª de su lista.
        assert_eq!(set(&mut cdu, "PNEUMATIC|PACK R", true).unwrap(), Some(true));
        assert_eq!(cdu.active, vec!["PNEUMATIC|PACK R".to_string()]);
        assert!(cdu.keys.contains(&"EXEC".to_string()));
        assert_eq!(cdu.keys.last().map(String::as_str), Some("INIT_REF"), "gives the CDU back to IDENT");
        assert_eq!(cdu.screen().unwrap().title(), "IDENT");

        assert_eq!(set(&mut cdu, "MISCELLANEOUS|WX RADAR SYS FAIL", true).unwrap(), Some(true));
        let mut now = active(&mut cdu).unwrap();
        now.sort();
        assert_eq!(now, vec!["MISCELLANEOUS|WX RADAR SYS FAIL".to_string(), "PNEUMATIC|PACK R".to_string()]);

        // Ya activo: no se toca ACTIVE ni se pulsa EXEC.
        cdu.keys.clear();
        assert_eq!(set(&mut cdu, "PNEUMATIC|PACK R", true).unwrap(), Some(true));
        assert!(!cdu.keys.contains(&"EXEC".to_string()));

        assert_eq!(set(&mut cdu, "PNEUMATIC|PACK R", false).unwrap(), Some(false));
        assert_eq!(active(&mut cdu).unwrap(), vec!["MISCELLANEOUS|WX RADAR SYS FAIL".to_string()]);
    }

    #[test]
    fn a_failure_the_aircraft_does_not_have_is_reported_not_guessed() {
        let mut cdu = FakeCdu::new();
        assert_eq!(set(&mut cdu, "PNEUMATIC|NO SUCH VALVE", true).unwrap(), None);
        assert_eq!(set(&mut cdu, "NO SUCH GROUP|X", true).unwrap(), None);
        assert!(cdu.active.is_empty());
        assert!(set(&mut cdu, "SIN GRUPO", true).is_err());
    }

    #[test]
    fn a_cdu_without_power_is_left_alone() {
        let mut cdu = FakeCdu::new();
        cdu.powered = false;
        assert!(active(&mut cdu).is_err());
        assert!(set(&mut cdu, "PNEUMATIC|PACK R", true).is_err());
        assert!(cdu.keys.is_empty(), "no se pulsa nada en una CDU apagada");
    }

    #[test]
    fn a_cdu_in_use_is_not_borrowed() {
        // The pilot is typing: nothing is pressed (a line key would enter the text).
        let mut cdu = FakeCdu::new();
        cdu.scratchpad = "KJFK".into();
        let err = set(&mut cdu, "PNEUMATIC|PACK R", true).unwrap_err().to_string();
        assert!(err.contains("KJFK"), "{err}");
        assert!(active(&mut cdu).is_err());
        assert!(cdu.keys.is_empty() && cdu.active.is_empty());

        // A route modification is pending: EXEC would execute it.
        let mut cdu = FakeCdu::new();
        cdu.home = "MOD RTE 1 LEGS".into();
        assert!(set(&mut cdu, "PNEUMATIC|PACK R", true).is_err());
        assert!(cdu.keys.is_empty());

        // A failure change the pilot left without EXEC: MENU would throw it away.
        let mut cdu = FakeCdu::new();
        cdu.home = "PACK R".into();
        cdu.home_l6 = Some("<ERASE".into());
        assert!(set(&mut cdu, "PNEUMATIC|PACK L", true).is_err());
        assert!(cdu.keys.is_empty());
    }

    #[test]
    fn the_cdu_is_given_back_when_navigation_fails_half_way() {
        let mut cdu = FakeCdu::new();
        cdu.broken = true;
        assert!(set(&mut cdu, "PNEUMATIC|PACK R", true).is_err());
        assert_eq!(cdu.screen().unwrap().title(), "IDENT");
        assert!(active(&mut cdu).is_err());
        assert_eq!(cdu.screen().unwrap().title(), "IDENT");
        assert!(cdu.active.is_empty());
    }

    #[test]
    fn the_cdu_is_given_back_to_the_pilots_page() {
        let mut cdu = FakeCdu::new();
        cdu.home = "ACT RTE 1 LEGS".into();
        assert_eq!(set(&mut cdu, "PNEUMATIC|PACK R", true).unwrap(), Some(true));
        assert_eq!(cdu.keys.last().map(String::as_str), Some("LEGS"));
        assert_eq!(cdu.screen().unwrap().title(), "ACT RTE 1 LEGS");
        // Also when the failure does not exist (early return) and after reading.
        cdu.keys.clear();
        assert_eq!(set(&mut cdu, "NO SUCH GROUP|X", true).unwrap(), None);
        assert_eq!(cdu.keys.last().map(String::as_str), Some("LEGS"));
        active(&mut cdu).unwrap();
        assert_eq!(cdu.screen().unwrap().title(), "ACT RTE 1 LEGS");
        // Unknown pages go back to MENU.
        assert_eq!(back_keys("PMDG SETUP"), &[] as &[&str]);
        assert_eq!(back_keys("ACT ECON CLB"), &["CLB", "VNAV"]);
        assert_eq!(back_keys("ACT RTE 1 HOLD"), &["HOLD"]);
    }

    #[test]
    fn page_texts_are_read_as_the_aircraft_writes_them() {
        let mut cdu = FakeCdu::new();
        let s = cdu.press("MENU").unwrap();
        assert_eq!(s.title(), "MENU");
        assert_eq!(s.right_key(|t| t == "SETUP").as_deref(), Some("R4"));
        cdu.press("R4").unwrap();
        cdu.press("L1").unwrap();
        let s = cdu.press("L3").unwrap();
        assert_eq!((s.title().as_str(), s.pages()), ("FAILURES", 2));
        assert_eq!(s.left(2).as_deref(), Some("ACTIVE: (NONE)"));
        assert_eq!(s.left_key(|t| t == "AUTOMATIC FLIGHT").as_deref(), Some("L4"));
    }

    /// En el 777 el «1/5» va pegado al nombre del grupo si no cabe con espacio.
    #[test]
    fn a_page_number_glued_to_the_title_is_still_read() {
        let screen = |first: &str| {
            let mut lines = vec![" ".repeat(COLUMNS); ROWS];
            lines[0] = format!("{first:<24}");
            Screen { lines, colors: vec!["0".repeat(COLUMNS); ROWS], flags: vec!["0".repeat(COLUMNS); ROWS], powered: true }
        };
        let s = screen("    AIR CONDITIONING1/5");
        assert_eq!((s.title().as_str(), s.page(), s.pages()), ("AIR CONDITIONING", 1, 5));
        let s = screen("      FAILURES      2/5");
        assert_eq!((s.title().as_str(), s.page(), s.pages()), ("FAILURES", 2, 5));
        let s = screen("     C-FIVM AIRCRAFT");
        assert_eq!((s.title().as_str(), s.page(), s.pages()), ("C-FIVM AIRCRAFT", 1, 1));
        let s = screen("          A/P A");
        assert_eq!((s.title().as_str(), s.pages()), ("A/P A", 1));
    }
}
