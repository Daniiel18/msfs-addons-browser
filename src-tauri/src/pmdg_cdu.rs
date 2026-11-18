//! (15/11) CDU de los PMDG 737 y 777 por su SDK oficial (viene con el avión,
//! en `Documentation/SDK`): cada CDU publica su pantalla en un área de datos de
//! cliente de SimConnect y sus teclas se pulsan con eventos `#<id>`.
//!
//! El avión sólo publica la pantalla con `EnableCDUBroadcast.<n>=1` en la
//! sección `[SDK]` de su `737_Options.ini` / `777_Options.ini`.
//!
//! Conexión propia y corta: se abre para una tarea y se cierra. No toca la del
//! watcher.

#![cfg(target_os = "windows")]

use std::collections::HashSet;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};

use crate::mx::pmdg::{CduPort, Screen, SCREEN_BYTES};
use crate::simconnect_ffi as sc;
use crate::simconnect_ffi::SimConnectLib;

const REQUEST_SCREEN: sc::DWORD = 0x5044_0001;
const EVENT_BASE: sc::DWORD = 0x5044_1000;
const THIRD_PARTY_EVENT_ID_MIN: sc::DWORD = 0x0001_1000;
const MOUSE_FLAG_LEFTSINGLE: sc::DWORD = 0x2000_0000;
const MOUSE_FLAG_LEFTRELEASE: sc::DWORD = 0x0002_0000;
/// `SIMCONNECT_CLIENT_DATA_PERIOD_VISUAL_FRAME` + `…_REQUEST_FLAG_CHANGED`, como el ejemplo de PMDG.
const PERIOD_VISUAL_FRAME: sc::DWORD = 2;
const FLAG_CHANGED: sc::DWORD = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    /// 737-600/700/800/900 (`PMDG_NG3_SDK.h`).
    Ng3,
    /// 777-200ER/LR/F/300ER (`PMDG_777X_SDK.h`).
    B777,
}

impl Model {
    /// Por el título del avión cargado ("PMDG 737-800 …", "PMDG 777F …").
    pub fn of_title(title: &str) -> Option<Model> {
        let t = title.to_lowercase();
        if !t.contains("pmdg") {
            return None;
        }
        if t.contains("777") {
            Some(Model::B777)
        } else if t.contains("737") {
            Some(Model::Ng3)
        } else {
            None
        }
    }

    /// Nombre, id e id de definición del área de pantalla de la CDU `cdu`.
    fn area(self, cdu: u8) -> Option<(&'static str, sc::DWORD, sc::DWORD)> {
        Some(match (self, cdu) {
            (Model::Ng3, 0) => ("PMDG_NG3_CDU_0", 0x4E47_3335, 0x4E47_3338),
            (Model::Ng3, 1) => ("PMDG_NG3_CDU_1", 0x4E47_3336, 0x4E47_3339),
            (Model::B777, 0) => ("PMDG_777X_CDU_0", 0x4E47_7835, 0x4E47_7838),
            (Model::B777, 1) => ("PMDG_777X_CDU_1", 0x4E47_7836, 0x4E47_7839),
            (Model::B777, 2) => ("PMDG_777X_CDU_2", 0x4E47_7837, 0x4E47_783A),
            _ => return None,
        })
    }

    /// Evento de la tecla L1 de la CDU `cdu`; las demás teclas van a continuación.
    fn l1(self, cdu: u8) -> sc::DWORD {
        THIRD_PARTY_EVENT_ID_MIN
            + match (self, cdu) {
                (Model::Ng3, 0) => 534,
                (Model::Ng3, _) => 606,
                (Model::B777, 0) => 328,
                (Model::B777, 1) => 401,
                (Model::B777, _) => 653,
            }
    }

    /// Posición de una tecla respecto a L1: "L1"…"L6", "R1"…"R6", "MENU",
    /// "EXEC", "PREV", "NEXT", "INIT_REF", "CLR", "DEL", una letra, una cifra,
    /// ".", "/", " " o "+-".
    fn key_offset(self, key: &str) -> Option<sc::DWORD> {
        struct Layout {
            menu: u32,
            exec: u32,
            prev: u32,
            digit1: u32,
            letter_a: u32,
        }
        // Tras NEXT van 1…9, ".", "0", "+/-", A…Z, espacio, DEL, "/" y CLR.
        let l = match self {
            Model::Ng3 => Layout { menu: 17, exec: 22, prev: 25, digit1: 27, letter_a: 39 },
            Model::B777 => Layout { menu: 22, exec: 21, prev: 24, digit1: 26, letter_a: 38 },
        };
        let k = key.to_ascii_uppercase();
        // Function keys used to give the CDU back to the pilot's page, as listed
        // in each SDK header (EVT_CDU_L_* minus EVT_CDU_L_L1): PMDG_NG3_SDK.h and
        // PMDG_777X_SDK.h.
        let function = match (self, k.as_str()) {
            (_, "RTE") => Some(13),
            (_, "LEGS") => Some(18),
            (Model::Ng3, "CLB") => Some(14),
            (Model::Ng3, "CRZ") => Some(15),
            (Model::Ng3, "DES") => Some(16),
            (Model::Ng3, "DEP_ARR") => Some(19),
            (Model::Ng3, "HOLD") => Some(20),
            (Model::Ng3, "PROG") => Some(21),
            (Model::Ng3, "N1_LIMIT") => Some(23),
            (Model::Ng3, "FIX") => Some(24),
            (Model::B777, "DEP_ARR") => Some(14),
            (Model::B777, "ALTN") => Some(15),
            (Model::B777, "VNAV") => Some(16),
            (Model::B777, "FIX") => Some(17),
            (Model::B777, "HOLD") => Some(19),
            (Model::B777, "PROG") => Some(20),
            (Model::B777, "NAV_RAD") => Some(23),
            _ => None,
        };
        if function.is_some() {
            return function;
        }
        Some(match k.as_str() {
            "INIT_REF" => 12,
            "MENU" => l.menu,
            "EXEC" => l.exec,
            "PREV" => l.prev,
            "NEXT" => l.prev + 1,
            "." => l.digit1 + 9,
            "0" => l.digit1 + 10,
            "+-" => l.digit1 + 11,
            " " => l.letter_a + 26,
            "DEL" => l.letter_a + 27,
            "/" => l.letter_a + 28,
            "CLR" => l.letter_a + 29,
            _ => {
                let b = k.as_bytes();
                match b {
                    [b'L', n @ b'1'..=b'6'] => (n - b'1') as u32,
                    [b'R', n @ b'1'..=b'6'] => 6 + (n - b'1') as u32,
                    [n @ b'1'..=b'9'] => l.digit1 + (n - b'1') as u32,
                    [c @ b'A'..=b'Z'] => l.letter_a + (c - b'A') as u32,
                    _ => return None,
                }
            }
        })
    }
}

/// Una CDU abierta: se lee su pantalla y se pulsan sus teclas.
pub struct Cdu {
    lib: SimConnectLib,
    handle: sc::HANDLE,
    model: Model,
    cdu: u8,
    screen: Option<Screen>,
    mapped: HashSet<sc::DWORD>,
}

impl Cdu {
    pub fn open(model: Model, cdu: u8) -> Result<Cdu> {
        let (name, area, definition) = model.area(cdu).ok_or_else(|| anyhow!("ese avión no tiene la CDU {cdu}"))?;
        let lib = unsafe { SimConnectLib::load()? };
        let (Some(map), Some(define), Some(request)) =
            (lib.MapClientDataNameToID, lib.AddToClientDataDefinition, lib.RequestClientData)
        else {
            bail!("SimConnect.dll sin datos de cliente");
        };
        let mut handle: sc::HANDLE = std::ptr::null_mut();
        let app = sc::cstr("SimFleet PMDG");
        let hr = unsafe { (lib.Open)(&mut handle, app.as_ptr(), std::ptr::null_mut(), 0, std::ptr::null_mut(), sc::SIMCONNECT_OPEN_CONFIGINDEX_LOCAL) };
        if !sc::succeeded(hr) || handle.is_null() {
            bail!("el simulador no está abierto");
        }
        let area_name = sc::cstr(name);
        unsafe {
            map(handle, area_name.as_ptr(), area);
            define(handle, definition, 0, SCREEN_BYTES as sc::DWORD, 0.0, 0);
            request(handle, area, REQUEST_SCREEN, definition, PERIOD_VISUAL_FRAME, FLAG_CHANGED, 0, 0, 0);
        }
        Ok(Cdu { lib, handle, model, cdu, screen: None, mapped: HashSet::new() })
    }

    /// Atiende lo que haya llegado del simulador. `true` si trajo pantalla nueva.
    fn pump(&mut self) -> bool {
        let mut fresh = false;
        loop {
            let mut data: *mut sc::SIMCONNECT_RECV = std::ptr::null_mut();
            let mut size: sc::DWORD = 0;
            let hr = unsafe { (self.lib.GetNextDispatch)(self.handle, &mut data, &mut size) };
            if !sc::succeeded(hr) || data.is_null() {
                return fresh;
            }
            let id = unsafe { std::ptr::addr_of!((*data).dwID).read_unaligned() };
            if id == sc::SIMCONNECT_RECV_ID_EXCEPTION {
                let e = data as *const sc::SIMCONNECT_RECV_EXCEPTION;
                let code = unsafe { std::ptr::addr_of!((*e).dwException).read_unaligned() };
                // Lo normal mientras el avión carga: su área de la CDU aún no existe.
                tracing::debug!(target: "pmdg", "SimConnect rechazó una petición de la CDU (excepción {code})");
            }
            if id != sc::SIMCONNECT_RECV_ID_CLIENT_DATA {
                continue;
            }
            let recv = data as *const sc::SIMCONNECT_RECV_CLIENT_DATA;
            let header = std::mem::size_of::<sc::SIMCONNECT_RECV_CLIENT_DATA>() - 4;
            let request = unsafe { std::ptr::addr_of!((*recv).dwRequestID).read_unaligned() };
            if request != REQUEST_SCREEN || (size as usize) < header + SCREEN_BYTES {
                continue;
            }
            let bytes = unsafe { std::slice::from_raw_parts((recv as *const u8).add(header), SCREEN_BYTES) };
            let screen = Screen::from_bytes(bytes);
            if self.screen.as_ref() != Some(&screen) {
                self.screen = Some(screen);
                fresh = true;
            }
        }
    }

    /// Espera a que la pantalla cambie (o llegue la primera) y a que se asiente.
    /// Si algo de la pantalla no para de cambiar (un parpadeo), se da por
    /// asentada al cabo de `SETTLE_MAX`: sin ese tope la espera no acababa.
    pub fn wait_change(&mut self, timeout: Duration) -> bool {
        const SETTLE_MAX: Duration = Duration::from_millis(1500);
        let start = Instant::now();
        let mut first: Option<Instant> = None;
        let mut changed_at: Option<Instant> = None;
        loop {
            if self.pump() {
                let now = Instant::now();
                first.get_or_insert(now);
                changed_at = Some(now);
            }
            match (first, changed_at) {
                (Some(f), Some(at)) if at.elapsed() >= Duration::from_millis(250) || f.elapsed() >= SETTLE_MAX => return true,
                (None, _) if start.elapsed() >= timeout => return false,
                _ => std::thread::sleep(Duration::from_millis(15)),
            }
        }
    }

        fn send_key(&mut self, key: &str) -> Result<()> {
        let offset = self.model.key_offset(key).ok_or_else(|| anyhow!("tecla de CDU desconocida: {key}"))?;
        let (Some(map_event), Some(transmit)) = (self.lib.MapClientEventToSimEvent, self.lib.TransmitClientEvent) else {
            bail!("SimConnect.dll sin eventos de cliente");
        };
        let local = EVENT_BASE + offset;
        if self.mapped.insert(offset) {
            let name = sc::cstr(&format!("#{}", self.model.l1(self.cdu) + offset));
            unsafe { map_event(self.handle, local, name.as_ptr()) };
        }
        // Pulsar y soltar, como el ejemplo de PMDG.
        for flag in [MOUSE_FLAG_LEFTSINGLE, MOUSE_FLAG_LEFTRELEASE] {
            let hr = unsafe {
                transmit(
                    self.handle,
                    sc::SIMCONNECT_OBJECT_ID_USER,
                    local,
                    flag,
                    sc::SIMCONNECT_GROUP_PRIORITY_HIGHEST,
                    sc::SIMCONNECT_EVENT_FLAG_GROUPID_IS_PRIORITY,
                )
            };
            if !sc::succeeded(hr) {
                bail!("no se pudo pulsar {key} (0x{hr:08x})");
            }
            std::thread::sleep(Duration::from_millis(60));
        }
        Ok(())
    }
}

impl CduPort for Cdu {
    fn screen(&mut self) -> Result<Screen> {
        if self.screen.is_none() && !self.wait_change(Duration::from_secs(4)) {
            bail!(
                "la CDU {0} no publica su pantalla: falta EnableCDUBroadcast.{0}=1 en las opciones del avión, o no hay un PMDG cargado",
                self.cdu
            );
        }
        self.pump();
        self.screen.clone().ok_or_else(|| anyhow!("CDU sin pantalla"))
    }

    fn press(&mut self, key: &str) -> Result<Screen> {
        self.screen()?;
        self.send_key(key)?;
        self.wait_change(Duration::from_millis(1500));
        self.screen()
    }
}

impl Drop for Cdu {
    fn drop(&mut self) {
        unsafe { (self.lib.Close)(self.handle) };
    }
}

/// Pulsa `keys` una a una y devuelve la pantalla inicial y la que deja cada tecla.
pub fn probe(model: Model, cdu: u8, keys: &[String]) -> Result<Vec<Screen>> {
    let mut c = Cdu::open(model, cdu)?;
    let mut out = vec![c.screen()?];
    for key in keys {
        out.push(c.press(key)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mx::pmdg::{COLUMNS, ROWS};

    #[test]
    fn keys_follow_the_sdk_headers() {
        let key = |m: Model, cdu: u8, k: &str| m.l1(cdu) + m.key_offset(k).unwrap() - THIRD_PARTY_EVENT_ID_MIN;
        // PMDG_NG3_SDK.h
        assert_eq!(key(Model::Ng3, 0, "L1"), 534);
        assert_eq!(key(Model::Ng3, 0, "R6"), 545);
        assert_eq!(key(Model::Ng3, 0, "INIT_REF"), 546);
        assert_eq!(key(Model::Ng3, 0, "MENU"), 551);
        assert_eq!(key(Model::Ng3, 0, "EXEC"), 556);
        assert_eq!(key(Model::Ng3, 0, "PREV"), 559);
        assert_eq!(key(Model::Ng3, 0, "NEXT"), 560);
        assert_eq!(key(Model::Ng3, 0, "1"), 561);
        assert_eq!(key(Model::Ng3, 0, "9"), 569);
        assert_eq!(key(Model::Ng3, 0, "."), 570);
        assert_eq!(key(Model::Ng3, 0, "0"), 571);
        assert_eq!(key(Model::Ng3, 0, "+-"), 572);
        assert_eq!(key(Model::Ng3, 0, "a"), 573);
        assert_eq!(key(Model::Ng3, 0, "Z"), 598);
        assert_eq!(key(Model::Ng3, 0, " "), 599);
        assert_eq!(key(Model::Ng3, 0, "DEL"), 600);
        assert_eq!(key(Model::Ng3, 0, "/"), 601);
        assert_eq!(key(Model::Ng3, 0, "CLR"), 602);
        assert_eq!(key(Model::Ng3, 1, "L1"), 606);
        assert_eq!(key(Model::Ng3, 1, "MENU"), 623);
        assert_eq!(key(Model::Ng3, 1, "CLR"), 674);
        // PMDG_777X_SDK.h
        assert_eq!(key(Model::B777, 0, "L1"), 328);
        assert_eq!(key(Model::B777, 0, "R6"), 339);
        assert_eq!(key(Model::B777, 0, "EXEC"), 349);
        assert_eq!(key(Model::B777, 0, "MENU"), 350);
        assert_eq!(key(Model::B777, 0, "PREV"), 352);
        assert_eq!(key(Model::B777, 0, "NEXT"), 353);
        assert_eq!(key(Model::B777, 0, "1"), 354);
        assert_eq!(key(Model::B777, 0, "."), 363);
        assert_eq!(key(Model::B777, 0, "0"), 364);
        assert_eq!(key(Model::B777, 0, "A"), 366);
        assert_eq!(key(Model::B777, 0, "Z"), 391);
        assert_eq!(key(Model::B777, 0, "CLR"), 395);
        assert_eq!(key(Model::B777, 1, "L1"), 401);
        assert_eq!(key(Model::B777, 2, "L1"), 653);
        assert_eq!(key(Model::B777, 2, "MENU"), 653 + 22);
        assert!(Model::Ng3.key_offset("L7").is_none());
        assert!(Model::Ng3.area(2).is_none());
        // Function keys (right CDU), values from the SDK headers.
        assert_eq!(key(Model::Ng3, 1, "INIT_REF"), 618);
        assert_eq!(key(Model::Ng3, 1, "RTE"), 619);
        assert_eq!(key(Model::Ng3, 1, "CLB"), 620);
        assert_eq!(key(Model::Ng3, 1, "DES"), 622);
        assert_eq!(key(Model::Ng3, 1, "LEGS"), 624);
        assert_eq!(key(Model::Ng3, 1, "DEP_ARR"), 625);
        assert_eq!(key(Model::Ng3, 1, "HOLD"), 626);
        assert_eq!(key(Model::Ng3, 1, "PROG"), 627);
        assert_eq!(key(Model::Ng3, 1, "N1_LIMIT"), 629);
        assert_eq!(key(Model::Ng3, 1, "FIX"), 630);
        assert_eq!(key(Model::B777, 0, "RTE"), 341);
        assert_eq!(key(Model::B777, 0, "DEP_ARR"), 342);
        assert_eq!(key(Model::B777, 0, "ALTN"), 343);
        assert_eq!(key(Model::B777, 0, "VNAV"), 344);
        assert_eq!(key(Model::B777, 0, "FIX"), 345);
        assert_eq!(key(Model::B777, 0, "LEGS"), 346);
        assert_eq!(key(Model::B777, 0, "HOLD"), 347);
        assert_eq!(key(Model::B777, 0, "PROG"), 348);
        assert_eq!(key(Model::B777, 0, "NAV_RAD"), 351);
        // Keys a model does not have are refused (the next candidate is tried).
        assert!(Model::Ng3.key_offset("VNAV").is_none());
        assert!(Model::B777.key_offset("N1_LIMIT").is_none());
    }

    #[test]
    fn a_screen_is_read_by_columns() {
        let mut b = vec![0u8; SCREEN_BYTES];
        let mut put = |col: usize, row: usize, s: u8, color: u8, flags: u8| {
            let i = (col * ROWS + row) * 3;
            b[i] = s;
            b[i + 1] = color;
            b[i + 2] = flags;
        };
        for (i, ch) in "MENU".bytes().enumerate() {
            put(10 + i, 0, ch, 0, 0);
        }
        put(0, 2, 0xA1, 1, 1);
        put(1, 2, b'F', 4, 2);
        b[COLUMNS * ROWS * 3] = 1;
        let s = Screen::from_bytes(&b);
        assert_eq!(s.lines.len(), ROWS);
        assert_eq!(s.lines[0].trim(), "MENU");
        assert_eq!(s.lines[0].chars().count(), COLUMNS);
        assert!(s.lines[2].starts_with("←F"));
        assert!(s.colors[2].starts_with("14"));
        assert!(s.flags[2].starts_with("12"));
        assert!(s.powered);
    }

    #[test]
    fn models_by_title() {
        assert_eq!(Model::of_title("PMDG 737-800 Transavia (PH-HXB)"), Some(Model::Ng3));
        assert_eq!(Model::of_title("PMDG 777F DHL UK G-DHLV"), Some(Model::B777));
        assert_eq!(Model::of_title("PMDG 777-200ER Air France (F-GSPL) CO"), Some(Model::B777));
        assert_eq!(Model::of_title("iFly 737-MAX8 Arajet HI1027 (166Seats)"), None);
    }
}
