//! Lo que toca Windows: procesos de Adrenalin, la gráfica y su driver (WMI),
//! los micrófonos (Core Audio), Steam, la carpeta Documentos, las copias de
//! seguridad y la tarea programada del script.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context};

use super::{Mode, Paths, Sim};

pub const ADRENALIN_PROCS: [&str; 4] = ["RadeonSoftware.exe", "AMDRSSrcExt.exe", "AMDRSServ.exe", "amdow.exe"];
const SERVICE: &str = "AMDRSServ.exe";
pub const MSFS_PROCS: [&str; 2] = ["FlightSimulator2024.exe", "FlightSimulator.exe"];
/// Tarea programada que instalaba el script (la sustituye SimFleet).
pub const OLD_TASK: &str = "Arreglo Adrenalin MSFS";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// ---------------------------------------------------------------- Procesos

struct Proc {
    name: String,
    start: u64,
    exe: Option<PathBuf>,
}

fn processes(with_exe: bool) -> Vec<Proc> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut sys = System::new();
    let kind = if with_exe { ProcessRefreshKind::new().with_exe(UpdateKind::OnlyIfNotSet) } else { ProcessRefreshKind::new() };
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    sys.processes()
        .iter()
        .map(|(_, p)| Proc {
            name: p.name().to_string_lossy().to_lowercase(),
            start: p.start_time(),
            exe: p.exe().map(Path::to_path_buf),
        })
        .collect()
}

fn named<'a>(list: &'a [Proc], names: &[&str]) -> impl Iterator<Item = &'a Proc> + 'a {
    let names: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    list.iter().filter(move |p| names.contains(&p.name))
}

pub fn any_running(names: &[&str]) -> bool {
    named(&processes(false), names).next().is_some()
}

/// Ruta del ejecutable de un proceso abierto con ese nombre.
pub fn running_exe(name: &str) -> Option<PathBuf> {
    named(&processes(true), &[name]).find_map(|p| p.exe.clone())
}

/// Tarea de SimFleet que SOLO cierra los procesos de Adrenalin. AMD protege su
/// servicio (AMDRSServ) y solo deja cerrarlo con permisos de administrador; la
/// tarea se crea una vez (Windows pide permiso) y luego SimFleet la lanza sin
/// avisos. No tiene disparadores: solo corre cuando SimFleet la pide.
pub const CLOSE_TASK: &str = r"\SimFleet\Cerrar AMD Adrenalin";

pub fn close_task_exists() -> bool {
    run_hidden("schtasks.exe", &["/Query", "/TN", CLOSE_TASK]) == Some(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Closed,
    /// Falta la tarea con permiso: no se cerró nada.
    NoPermission,
    Failed,
}

/// Stop-Adrenalin: cierra sus procesos con la tarea de SimFleet (se vuelven a
/// abrir solos a veces: hasta 6 intentos).
pub fn stop_adrenalin() -> Stop {
    if !any_running(&ADRENALIN_PROCS) {
        return Stop::Closed;
    }
    if !close_task_exists() {
        return Stop::NoPermission;
    }
    for _ in 0..6 {
        let _ = run_hidden("schtasks.exe", &["/Run", "/TN", CLOSE_TASK]);
        std::thread::sleep(Duration::from_secs(2));
        if !any_running(&ADRENALIN_PROCS) {
            return Stop::Closed;
        }
    }
    Stop::Failed
}

fn run_hidden(exe: &str, args: &[&str]) -> Option<i32> {
    Command::new(exe).args(args).creation_flags(CREATE_NO_WINDOW).status().ok().and_then(|s| s.code())
}

fn explorer_open(exe: &Path) {
    let _ = Command::new("explorer.exe").arg(exe).spawn();
}

/// Start-Adrenalin: como al iniciar Windows. La tarea StartCN de AMD ejecuta
/// `cncmd.exe startwithdelay` como usuario normal; un usuario no puede lanzar
/// esa tarea, pero sí el mismo comando. Si falta, la tarea y, como último
/// recurso, el programa con el Explorador.
pub fn start_adrenalin(radeon_exe: &Path) -> bool {
    let cncmd = radeon_exe.with_file_name("cncmd.exe");
    let how = if cncmd.is_file()
        && Command::new(&cncmd).arg("startwithdelay").creation_flags(CREATE_NO_WINDOW).spawn().is_ok()
    {
        "cncmd"
    } else if run_hidden("schtasks.exe", &["/Run", "/TN", "StartCN"]) == Some(0) {
        "tarea StartCN"
    } else {
        explorer_open(radeon_exe);
        "Explorador"
    };
    tracing::info!(target: "adrenalin", "abriendo Adrenalin ({how})");
    for i in 0..60 {
        std::thread::sleep(Duration::from_secs(2));
        if any_running(&[SERVICE]) {
            return true;
        }
        if i == 30 {
            explorer_open(radeon_exe);
        }
    }
    false
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Wait-AdrenalinCargado (hasta su primer ciclo): al arrancar, Adrenalin guarda
/// su biblioteca casi enseguida y luego escribe sus estadísticas cada 60 s; el
/// único cambio tardío visto llegó tras la primera de esas escrituras. Espera
/// a ese ciclo y a 3 s sin cambios (como mucho 2 minutos).
pub fn wait_loaded(paths: &Paths, launched: SystemTime) -> Duration {
    let gmdb = paths.cn.join("gmdb.blb");
    let rgstats = paths.cn.join("RGStats.db");
    let watched = [gmdb.clone(), paths.cn.join("GExDb.blb"), paths.user_blb.clone()];
    let service = named(&processes(false), &[SERVICE])
        .map(|p| UNIX_EPOCH + Duration::from_secs(p.start))
        .next()
        .unwrap_or_else(SystemTime::now);
    let start = Instant::now();
    let mut last: Vec<Option<SystemTime>> = watched.iter().map(|p| modified(p)).collect();
    let mut last_change = Instant::now();
    while start.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_millis(500));
        for (i, p) in watched.iter().enumerate() {
            let m = modified(p);
            if m != last[i] {
                last[i] = m;
                last_change = Instant::now();
            }
        }
        let loaded = modified(&gmdb).is_some_and(|t| t >= launched);
        let quiet = last_change.elapsed() >= Duration::from_secs(3);
        let cycle = modified(&rgstats).is_some_and(|t| {
            t >= service + Duration::from_secs(50)
                && SystemTime::now().duration_since(t).unwrap_or_default() >= Duration::from_secs(3)
        });
        if loaded && quiet && cycle {
            break;
        }
    }
    start.elapsed()
}

// ---------------------------------------------------------------- COM

/// Ejecuta `f` en un hilo propio con COM (MTA) iniciado.
fn with_com<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> anyhow::Result<T> {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    std::thread::spawn(move || {
        // SAFETY: hilo nuevo; se empareja con CoUninitialize.
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let r = f();
        if com {
            unsafe { CoUninitialize() };
        }
        r
    })
    .join()
    .map_err(|_| anyhow!("el hilo de COM falló"))?
}

fn take_pwstr(p: windows::core::PWSTR) -> String {
    use windows::Win32::System::Com::CoTaskMemFree;
    if p.is_null() {
        return String::new();
    }
    // SAFETY: cadena reservada por COM; se libera aquí.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// Gráficas AMD y versión de su driver ("Nombre|versión", ordenadas), como
/// `Win32_VideoController`: solo las presentes (la integrada apagada no sale).
pub fn amd_drivers() -> Result<Vec<String>, String> {
    with_com(|| unsafe { wmi_drivers() }).map_err(|e| format!("{e:#}"))
}

unsafe fn wmi_drivers() -> anyhow::Result<Vec<String>> {
    use windows::core::{BSTR, PCWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoSetProxyBlanket, CLSCTX_INPROC_SERVER, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
    };
    use windows::Win32::System::Variant::{VariantClear, VariantToStringAlloc, VARIANT};
    use windows::Win32::System::Wmi::{
        IWbemClassObject, IWbemLocator, WbemLocator, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE,
    };

    let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).context("WbemLocator")?;
    let server = locator
        .ConnectServer(&BSTR::from(r"ROOT\CIMV2"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)
        .context("WMI ROOT\\CIMV2")?;
    // RPC_C_AUTHN_WINNT = 10, RPC_C_AUTHZ_NONE = 0.
    let _ = CoSetProxyBlanket(&server, 10, 0, PCWSTR::null(), RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE);
    let rows = server
        .ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from("SELECT Name, DriverVersion FROM Win32_VideoController"),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )
        .context("Win32_VideoController")?;
    let prop = |obj: &IWbemClassObject, name: &str| -> String {
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let mut v = VARIANT::default();
        if obj.Get(PCWSTR(wide.as_ptr()), 0, &mut v, None, None).is_err() {
            return String::new();
        }
        let s = VariantToStringAlloc(&v).map(take_pwstr).unwrap_or_default();
        let _ = VariantClear(&mut v);
        s
    };
    let re = regex::Regex::new("(?i)AMD|Radeon").unwrap();
    let mut out = Vec::new();
    loop {
        let mut row = [None];
        let mut n = 0u32;
        rows.Next(WBEM_INFINITE, &mut row, &mut n).ok().context("WMI Next")?;
        let Some(obj) = row[0].take() else { break };
        let name = prop(&obj, "Name");
        if re.is_match(&name) {
            out.push(format!("{}|{}", name.trim(), prop(&obj, "DriverVersion")));
        }
    }
    out.sort_by_key(|s| s.to_lowercase());
    Ok(out)
}

pub struct Mic {
    pub name: String,
    pub default: bool,
}

/// Micrófonos activos en Windows, con el nombre que muestra Windows (el que
/// usa Adrenalin en su lista).
pub fn capture_devices() -> anyhow::Result<Vec<Mic>> {
    with_com(|| unsafe { core_audio_mics() })
}

unsafe fn core_audio_mics() -> anyhow::Result<Vec<Mic>> {
    use windows::core::GUID;
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{eCapture, eConsole, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE};
    use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL, STGM_READ};

    const FRIENDLY_NAME: PROPERTYKEY =
        PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
    let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).context("MMDeviceEnumerator")?;
    let default_id = e.GetDefaultAudioEndpoint(eCapture, eConsole).ok().and_then(|d| d.GetId().ok()).map(take_pwstr);
    let col = e.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE).context("EnumAudioEndpoints")?;
    let mut out = Vec::new();
    for i in 0..col.GetCount()? {
        let Ok(d) = col.Item(i) else { continue };
        let Ok(id) = d.GetId().map(take_pwstr) else { continue };
        let Ok(store) = d.OpenPropertyStore(STGM_READ) else { continue };
        let Ok(mut pv) = store.GetValue(&FRIENDLY_NAME) else { continue };
        let name = PropVariantToStringAlloc(&pv).map(take_pwstr).unwrap_or_default();
        let _ = PropVariantClear(&mut pv);
        if !name.is_empty() {
            out.push(Mic { default: default_id.as_deref() == Some(id.as_str()), name });
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- Carpetas

/// Documentos del usuario (aunque esté redirigida a OneDrive).
pub fn documents() -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    // SAFETY: la cadena la reserva el Shell y la libera `take_pwstr`.
    let p = unsafe { SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None) }.ok()?;
    let s = take_pwstr(p);
    (!s.is_empty()).then(|| PathBuf::from(s))
}

// ---------------------------------------------------------------- Steam

fn steam_libraries() -> Vec<PathBuf> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;
    let root: Option<String> = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam")
        .and_then(|k| k.get_value("SteamPath"))
        .ok()
        .filter(|s: &String| !s.is_empty())
        .or_else(|| {
            RegKey::predef(HKEY_LOCAL_MACHINE)
                .open_subkey(r"SOFTWARE\WOW6432Node\Valve\Steam")
                .and_then(|k| k.get_value("InstallPath"))
                .ok()
                .filter(|s: &String| !s.is_empty())
        });
    let Some(root) = root.map(|r| r.replace('/', "\\")) else { return Vec::new() };
    let mut libs = vec![PathBuf::from(&root)];
    if let Ok(vdf) = std::fs::read_to_string(Path::new(&root).join(r"steamapps\libraryfolders.vdf")) {
        let re = regex::Regex::new(r#""path"\s+"([^"]+)""#).unwrap();
        for c in re.captures_iter(&vdf) {
            let p = PathBuf::from(c[1].replace("\\\\", "\\"));
            if !libs.contains(&p) {
                libs.push(p);
            }
        }
    }
    libs
}

/// Steam guarda sus rutas en minúsculas; Adrenalin y el driver usan las
/// mayúsculas reales del disco.
pub fn real_case(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::Prefix(p) => out.push(p.as_os_str().to_string_lossy().to_uppercase()),
            Component::RootDir => out.push("\\"),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(name) => {
                let wanted = name.to_string_lossy().to_lowercase();
                let found = std::fs::read_dir(&out).ok().and_then(|rd| {
                    rd.flatten().map(|e| e.file_name()).find(|n| n.to_string_lossy().to_lowercase() == wanted)
                });
                out.push(found.as_deref().unwrap_or(name));
            }
        }
    }
    out
}

/// Simuladores de Steam soportados: el fallo aparece porque los addons que
/// MSFS lanza heredan su SteamAppId.
pub fn find_sims() -> Vec<Sim> {
    let libs = steam_libraries();
    let re = regex::Regex::new(r#""installdir"\s+"([^"]+)""#).unwrap();
    super::KNOWN_SIMS
        .iter()
        .filter_map(|&(name, steam_id, exe)| {
            let from_steam = libs.iter().find_map(|lib| {
                let acf = std::fs::read_to_string(lib.join("steamapps").join(format!("appmanifest_{steam_id}.acf"))).ok()?;
                let dir = re.captures(&acf)?[1].to_string();
                let candidate = lib.join("steamapps").join("common").join(dir).join(exe);
                candidate.is_file().then_some(candidate)
            });
            // Respaldo: el simulador abierto ahora mismo, si está en una biblioteca de Steam.
            let path = from_steam.or_else(|| {
                running_exe(exe).filter(|p| p.to_string_lossy().to_lowercase().contains(r"\steamapps\common\"))
            })?;
            Some(Sim { name, steam_id, exe_path: real_case(&path).to_string_lossy().into_owned() })
        })
        .collect()
}

// ---------------------------------------------------------------- Copias

/// Copia de seguridad antes de corregir (fuera de `%LOCALAPPDATA%\AMD`: una
/// instalación limpia de Adrenalin vacía esa carpeta). Se guardan las 10 últimas.
pub fn backup(paths: &Paths) -> anyhow::Result<PathBuf> {
    let copies = paths.fix_dir.join("copias");
    let dest = copies.join(format!("backup-{}", chrono::Local::now().format("%Y%m%d-%H%M%S")));
    std::fs::create_dir_all(&dest).with_context(|| format!("no se pudo crear {}", dest.display()))?;
    for f in ["gmdb.blb", "GExDb.blb", "RGStats.db"] {
        let p = paths.cn.join(f);
        if p.is_file() {
            std::fs::copy(&p, dest.join(f)).with_context(|| format!("no se pudo copiar {}", p.display()))?;
        }
    }
    if paths.user_blb.is_file() {
        std::fs::copy(&paths.user_blb, dest.join("User.blb")).context("no se pudo copiar User.blb")?;
    }
    if paths.mode == Mode::Real && super::mic::dvr_key_exists() {
        let reg = dest.join("HKCU_AMD_DVR.reg");
        let _ = run_hidden("reg.exe", &["export", r"HKCU\Software\AMD\DVR", &reg.to_string_lossy(), "/y"]);
    }
    let mut old: Vec<PathBuf> = std::fs::read_dir(&copies)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && e.file_name().to_string_lossy().starts_with("backup-"))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    old.sort();
    old.reverse();
    for p in old.into_iter().skip(10) {
        let _ = std::fs::remove_dir_all(p);
    }
    Ok(dest)
}

// ---------------------------------------------------------------- Tarea del script

/// La tarea programada del script sigue instalada.
pub fn old_task_exists() -> bool {
    run_hidden("schtasks.exe", &["/Query", "/TN", OLD_TASK]) == Some(0)
}

/// Quita la tarea del script. Se instaló con permisos de administrador, así
/// que Windows pide permiso. `Ok(false)` = sigue (el usuario dijo que no).
pub fn remove_old_task() -> anyhow::Result<bool> {
    elevated_schtasks(format!("/Delete /TN \"{OLD_TASK}\" /F"))?;
    Ok(!old_task_exists())
}

/// SID del usuario actual ("S-1-5-21-…").
fn user_sid() -> anyhow::Result<String> {
    let out = Command::new("whoami.exe").args(["/user", "/fo", "csv", "/nh"]).creation_flags(CREATE_NO_WINDOW).output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.split(',')
        .map(|s| s.trim().trim_matches('"'))
        .find(|s| s.starts_with("S-1-"))
        .map(str::to_string)
        .ok_or_else(|| anyhow!("no se pudo leer el usuario de Windows"))
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// La tarea que solo cierra Adrenalin: como el usuario, con sus permisos más
/// altos, sin disparadores, y el usuario puede lanzarla (lectura y ejecución).
fn close_task_xml(sid: &str) -> String {
    let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
    let taskkill = system.join(r"System32\taskkill.exe");
    let args: String = ADRENALIN_PROCS.iter().map(|p| format!(" /IM {p}")).collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>SimFleet</Author>
    <Description>SimFleet: solo cierra los procesos de AMD Adrenalin cuando su arreglo para MSFS tiene que corregir algo (AMD solo deja cerrar su servicio con permisos de administrador). No tiene disparadores: la lanza SimFleet.</Description>
    <SecurityDescriptor>D:(A;;FA;;;BA)(A;;FA;;;SY)(A;;GRGX;;;{sid})</SecurityDescriptor>
  </RegistrationInfo>
  <Triggers />
  <Principals>
    <Principal id="Author">
      <UserId>{sid}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <ExecutionTimeLimit>PT1M</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{cmd}</Command>
      <Arguments>/F{args}</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        sid = xml_escape(sid),
        cmd = xml_escape(&taskkill.to_string_lossy()),
    )
}

/// Crea la tarea que solo cierra Adrenalin (Windows pide permiso una vez).
/// `Ok(false)` = no se creó (el usuario dijo que no).
pub fn grant_close_task() -> anyhow::Result<bool> {
    let xml = close_task_xml(&user_sid()?);
    let file = std::env::temp_dir().join(format!("simfleet-tarea-{}.xml", uuid::Uuid::new_v4()));
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
    std::fs::write(&file, bytes)?;
    let r = elevated_schtasks(format!("/Create /TN \"{CLOSE_TASK}\" /XML \"{}\" /F", file.display()));
    let _ = std::fs::remove_file(&file);
    r?;
    Ok(close_task_exists())
}

/// Quita la tarea que cierra Adrenalin (Windows pide permiso). `Ok(true)` = ya no está.
pub fn revoke_close_task() -> anyhow::Result<bool> {
    elevated_schtasks(format!("/Delete /TN \"{CLOSE_TASK}\" /F"))?;
    Ok(!close_task_exists())
}

/// `schtasks` como administrador (Windows pide permiso). Si el usuario dice
/// que no, no es un error: quien llama comprueba el resultado.
fn elevated_schtasks(params: String) -> anyhow::Result<()> {
    std::thread::spawn(move || unsafe { elevated_schtasks_inner(&params) }).join().map_err(|_| anyhow!("hilo"))?
}

unsafe fn elevated_schtasks_inner(params: &str) -> anyhow::Result<()> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
    use windows::Win32::System::Threading::WaitForSingleObject;
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok();
    let verb = HSTRING::from("runas");
    let file = HSTRING::from("schtasks.exe");
    let params = HSTRING::from(params);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    let r = ShellExecuteExW(&mut info);
    if r.is_ok() && !info.hProcess.is_invalid() {
        WaitForSingleObject(info.hProcess, 60_000);
        let _ = CloseHandle(info.hProcess);
    }
    if com {
        CoUninitialize();
    }
    match r {
        // 1223 = el usuario dijo que no al permiso de Windows.
        Err(e) if e.code().0 as u32 & 0xFFFF == 1223 => Ok(()),
        Err(e) => Err(anyhow!("{}", e.message())),
        Ok(()) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_case_fixes_letters_and_keeps_missing_parts() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Program Files (x86)").join("Steam")).unwrap();
        let lower = PathBuf::from(dir.path().to_string_lossy().to_lowercase()).join(r"program files (x86)\steam\no-existe.exe");
        let got = real_case(&lower);
        let s = got.to_string_lossy();
        assert!(s.ends_with(r"\Program Files (x86)\Steam\no-existe.exe"), "{s}");
    }

    #[test]
    fn close_task_only_closes_adrenalin() {
        let xml = close_task_xml("S-1-5-21-1-2-3-1001");
        assert!(xml.contains("<UserId>S-1-5-21-1-2-3-1001</UserId>"));
        assert!(xml.contains("(A;;GRGX;;;S-1-5-21-1-2-3-1001)"), "el usuario puede lanzarla");
        assert!(xml.contains(r"\System32\taskkill.exe</Command>"));
        assert!(xml.contains("<Arguments>/F /IM RadeonSoftware.exe /IM AMDRSSrcExt.exe /IM AMDRSServ.exe /IM amdow.exe</Arguments>"));
        assert!(xml.contains("<Triggers />"), "sin disparadores");
        assert_eq!(xml.matches("<Exec>").count(), 1, "una sola acción");
    }

    /// En este PC: `cargo test --lib adrenalin::system -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn this_pc() {
        eprintln!("drivers: {:?}", amd_drivers());
        for m in capture_devices().unwrap() {
            eprintln!("micro: {} (predeterminado: {})", m.name, m.default);
        }
        for s in find_sims() {
            eprintln!("sim: {} {} {}", s.name, s.steam_id, s.exe_path);
        }
        eprintln!("documentos: {:?}", documents());
        eprintln!("tarea vieja: {}", old_task_exists());
        eprintln!("MSFS abierto: {}", any_running(&MSFS_PROCS));
        eprintln!("Adrenalin abierto: {}", any_running(&ADRENALIN_PROCS));
    }
}
