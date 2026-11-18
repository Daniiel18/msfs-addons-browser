//! Micrófono de las grabaciones de Adrenalin (`HKCU\Software\AMD\DVR`): solo
//! lo abre si `AudioInputDeviceName` coincide con el nombre que da Windows.

use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE};
use winreg::RegKey;

use super::report::Report;
use super::system::Mic;

const DVR: &str = r"Software\AMD\DVR";
const DISCORD_HOTKEY: &str = "Ctrl+Shift,M";
const NEW_HOTKEY: &str = "Ctrl+Alt,M";

pub fn dvr_key_exists() -> bool {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(DVR).is_ok()
}

fn text(k: &RegKey, name: &str) -> Option<String> {
    k.get_value::<String, _>(name).ok().or_else(|| k.get_value::<u32, _>(name).ok().map(|n| n.to_string()))
}

fn num(k: &RegKey, name: &str) -> Option<i64> {
    k.get_value::<u32, _>(name)
        .ok()
        .map(i64::from)
        .or_else(|| k.get_value::<String, _>(name).ok().and_then(|s| s.trim().parse().ok()))
}

/// Lo que tiene ahora Adrenalin.
#[derive(Default, Debug, Clone)]
pub struct Dvr {
    pub exists: bool,
    pub device: Option<String>,
    pub capture: Option<i64>,
    pub passthrough: Option<i64>,
    pub hotkey: Option<String>,
    pub push_to_talk: Option<i64>,
    pub push_to_talk_hotkey: Option<String>,
    pub volume: Option<i64>,
    /// Atajo por defecto (`HKLM\SOFTWARE\AMD\DVR`).
    pub default_hotkey: Option<String>,
}

pub fn read() -> Dvr {
    let default_hotkey = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE\AMD\DVR", KEY_READ)
        .ok()
        .and_then(|k| text(&k, "ToggleMicrophoneHotkey"));
    let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(DVR) else {
        return Dvr { default_hotkey, ..Default::default() };
    };
    Dvr {
        exists: true,
        device: text(&k, "AudioInputDeviceName"),
        capture: num(&k, "AudioInputCaptureEnabled"),
        passthrough: num(&k, "MicPassthroughEnabled"),
        hotkey: text(&k, "ToggleMicrophoneHotkey").filter(|s| !s.is_empty()),
        push_to_talk: num(&k, "MicPushToTalkEnabled"),
        push_to_talk_hotkey: text(&k, "MicPushToTalkHotkey"),
        volume: num(&k, "MicVolumeLevel"),
        default_hotkey,
    }
}

/// El micrófono que tiene Adrenalin si sigue conectado; si no, el
/// predeterminado de Windows; si no, el primero.
pub fn choose(mics: &[Mic], current: Option<&str>) -> Option<String> {
    current
        .and_then(|c| mics.iter().find(|m| m.name == c))
        .or_else(|| mics.iter().find(|m| m.default))
        .or_else(|| mics.iter().min_by_key(|m| m.name.to_lowercase()))
        .map(|m| m.name.clone())
}

enum Value {
    Text(&'static str, String),
    Dword(&'static str, u32),
}

/// Cambios que hacen falta: (valor, línea que lo explica).
fn changes(d: &Dvr, mic: &str) -> Vec<(Value, &'static str, Vec<(&'static str, String)>)> {
    let mut out = Vec::new();
    if !d.exists || d.device.as_deref() != Some(mic) {
        out.push((Value::Text("AudioInputDeviceName", mic.to_string()), "adr.mic.device", vec![("mic", mic.to_string())]));
    }
    if d.capture != Some(1) {
        out.push((Value::Dword("AudioInputCaptureEnabled", 1), "adr.mic.capture", vec![]));
    }
    if d.exists && d.passthrough == Some(1) {
        out.push((Value::Dword("MicPassthroughEnabled", 0), "adr.mic.passthrough", vec![]));
    }
    let hotkey = d.hotkey.as_deref().or(d.default_hotkey.as_deref()).unwrap_or("");
    if hotkey.eq_ignore_ascii_case(DISCORD_HOTKEY) {
        out.push((Value::Text("ToggleMicrophoneHotkey", NEW_HOTKEY.into()), "adr.mic.hotkey", vec![]));
    }
    out
}

/// Set-ConfigMicrofono: revisa (y con `apply`, corrige) el micrófono.
pub fn review(mic: &str, apply: bool, rep: &mut Report) {
    review_with(&read(), mic, apply, rep, write);
}

fn review_with(d: &Dvr, mic: &str, apply: bool, rep: &mut Report, writer: impl Fn(&[Value]) -> std::io::Result<()>) {
    if d.push_to_talk == Some(1) {
        rep.warn("adr.mic.pushToTalk", &[("key", d.push_to_talk_hotkey.as_deref().unwrap_or(""))]);
    }
    if let Some(v) = d.volume.filter(|v| *v <= 5) {
        rep.warn("adr.mic.lowVolume", &[("v", &v.to_string())]);
    }
    let list = changes(d, mic);
    if list.is_empty() {
        let hotkey = d.hotkey.as_deref().or(d.default_hotkey.as_deref()).unwrap_or("");
        rep.ok("adr.mic.ok", &[("mic", mic), ("key", hotkey)]);
        return;
    }
    if !apply {
        for (_, key, a) in &list {
            let a: Vec<(&str, &str)> = a.iter().map(|(n, v)| (*n, v.as_str())).collect();
            rep.would(key, &a);
        }
        return;
    }
    let values: Vec<Value> = list.iter().map(|(v, _, _)| match v {
        Value::Text(n, s) => Value::Text(n, s.clone()),
        Value::Dword(n, x) => Value::Dword(n, *x),
    }).collect();
    match writer(&values) {
        Ok(()) => {
            for (_, key, a) in &list {
                let a: Vec<(&str, &str)> = a.iter().map(|(n, v)| (*n, v.as_str())).collect();
                rep.done(key, &a);
            }
        }
        Err(e) => rep.fail("adr.mic.writeFailed", &[("e", &e.to_string())]),
    }
}

fn write(values: &[Value]) -> std::io::Result<()> {
    let (k, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey_with_flags(DVR, KEY_READ | KEY_WRITE)?;
    for v in values {
        match v {
            Value::Text(n, s) => k.set_value(n, s)?,
            Value::Dword(n, x) => k.set_value(n, x)?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adrenalin::report::Kind;

    fn mics() -> Vec<Mic> {
        vec![
            Mic { name: "Micrófono (Arctis Nova)".into(), default: false },
            Mic { name: "Micrófono (USB)".into(), default: true },
        ]
    }

    #[test]
    fn keeps_the_one_adrenalin_has_if_it_is_still_there() {
        assert_eq!(choose(&mics(), Some("Micrófono (Arctis Nova)")).as_deref(), Some("Micrófono (Arctis Nova)"));
        // Distinto en mayúsculas = otro (Adrenalin compara exacto).
        assert_eq!(choose(&mics(), Some("micrófono (arctis nova)")).as_deref(), Some("Micrófono (USB)"));
        assert_eq!(choose(&mics(), None).as_deref(), Some("Micrófono (USB)"));
        let no_default = vec![Mic { name: "Zeta".into(), default: false }, Mic { name: "alfa".into(), default: false }];
        assert_eq!(choose(&no_default, None).as_deref(), Some("alfa"));
        assert_eq!(choose(&[], Some("x")), None);
    }

    #[test]
    fn fixes_device_capture_track_and_discord_hotkey() {
        let d = Dvr {
            exists: true,
            device: Some("Viejo".into()),
            capture: Some(0),
            passthrough: Some(1),
            hotkey: None,
            default_hotkey: Some("Ctrl+Shift,M".into()),
            volume: Some(3),
            push_to_talk: Some(1),
            push_to_talk_hotkey: Some("Alt,T".into()),
        };
        let mut rep = Report::default();
        review_with(&d, "Micrófono (USB)", false, &mut rep, |_| panic!("la revisión no escribe"));
        assert_eq!(rep.keys(Kind::Warn), ["adr.mic.pushToTalk", "adr.mic.lowVolume"]);
        assert_eq!(rep.keys(Kind::Would), ["adr.mic.device", "adr.mic.capture", "adr.mic.passthrough", "adr.mic.hotkey"]);

        let written = std::cell::RefCell::new(Vec::new());
        let mut rep = Report::default();
        review_with(&d, "Micrófono (USB)", true, &mut rep, |v| {
            for x in v {
                written.borrow_mut().push(match x {
                    Value::Text(n, s) => format!("{n}={s}"),
                    Value::Dword(n, x) => format!("{n}={x}"),
                });
            }
            Ok(())
        });
        assert!(rep.changed);
        assert_eq!(
            written.into_inner(),
            [
                "AudioInputDeviceName=Micrófono (USB)",
                "AudioInputCaptureEnabled=1",
                "MicPassthroughEnabled=0",
                "ToggleMicrophoneHotkey=Ctrl+Alt,M"
            ]
        );
    }

    #[test]
    fn already_right() {
        let d = Dvr {
            exists: true,
            device: Some("Micrófono (USB)".into()),
            capture: Some(1),
            passthrough: Some(0),
            hotkey: Some("Ctrl+Alt,M".into()),
            ..Default::default()
        };
        let mut rep = Report::default();
        review_with(&d, "Micrófono (USB)", true, &mut rep, |_| panic!("no hay nada que escribir"));
        assert_eq!(rep.keys(Kind::Ok), ["adr.mic.ok"]);
    }
}
