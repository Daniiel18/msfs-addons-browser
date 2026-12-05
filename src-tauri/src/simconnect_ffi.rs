//! Minimal FFI to `SimConnect.dll` (MSFS 2020/2024).
//!
//! We write the signatures by hand to avoid the `bindgen`/libclang
//! dependency that the `simconnect` and `simconnect-sdk` crates drag in.
//! All we need is:
//!
//!   · `SimConnect_Open` / `SimConnect_Close` — handshake.
//!   · `SimConnect_AddToDataDefinition` — register simvars.
//!   · `SimConnect_RequestDataOnSimObject` — subscribe to the user
//!     aircraft with period `SECOND`.
//!   · `SimConnect_GetNextDispatch` — pull-based polling.
//!
//! The layout of the `SIMCONNECT_RECV_SIMOBJECT_DATA` struct is
//! taken straight from the `SimConnect.h` header of Microsoft's public
//! SDK. It is not complex — header DWORDs (DWORD = u32) + data
//! values after.
//!
//! ## Platform
//!
//! Windows only (`#[cfg(target_os = "windows")]`). On the rest
//! we expose stubs that return errors — the watcher falls back to
//! process detection + SimBrief.

#![allow(non_snake_case, non_camel_case_types, dead_code)]

use std::ffi::{c_char, c_void, CString};

pub type HRESULT = i32;
pub type DWORD = u32;
pub type HWND = *mut c_void;
pub type HANDLE = *mut c_void;

// ----- SimConnect constants -------------------------------------------------

pub const SIMCONNECT_DATATYPE_FLOAT64: DWORD = 4;
// (v3.4.2 hotfix) WATCH OUT! The IDs of the SimConnectDataType enum in
// SimConnect.h of the official SDK are:
//   FLOAT64 = 4, STRING8 = 5, STRING32 = 6, STRING64 = 7,
//   STRING128 = 8, STRING256 = 9, STRING260 = 10, STRINGV = 11.
// The first version of this file had STRING256 = 11 (= STRINGV,
// variable-length, incompatible layout) — that made the sim
// reject our AddToDataDefinition with DEFINITION_ERROR
// (code=28) as soon as it processed the first string simvar after
// the FLOAT64s. The bug showed up as "the watcher starts
// but the gates never appear" because the EXCEPTIONS
// left the define corrupted and the following RECV_FACILITY_DATA were
// silenced. Correct value: 9.
pub const SIMCONNECT_DATATYPE_STRING256: DWORD = 9;

pub const SIMCONNECT_PERIOD_NEVER: DWORD = 0;
pub const SIMCONNECT_PERIOD_ONCE: DWORD = 1;
pub const SIMCONNECT_PERIOD_VISUAL_FRAME: DWORD = 2;
pub const SIMCONNECT_PERIOD_SIM_FRAME: DWORD = 3;
pub const SIMCONNECT_PERIOD_SECOND: DWORD = 4;

pub const SIMCONNECT_OBJECT_ID_USER: DWORD = 0;

pub const SIMCONNECT_RECV_ID_NULL: DWORD = 0;
pub const SIMCONNECT_RECV_ID_EXCEPTION: DWORD = 1;
pub const SIMCONNECT_RECV_ID_OPEN: DWORD = 2;
pub const SIMCONNECT_RECV_ID_QUIT: DWORD = 3;
pub const SIMCONNECT_RECV_ID_EVENT: DWORD = 4;
pub const SIMCONNECT_RECV_ID_SIMOBJECT_DATA: DWORD = 8;
pub const SIMCONNECT_RECV_ID_SIMOBJECT_DATA_BYTYPE: DWORD = 9;
/// (v3.4.4 hotfix) The RECV IDs are in the
/// `SIMCONNECT_RECV_ID` enum of the official SDK. The original version of this
/// file had wrong values for CLIENT_DATA (=20), FACILITY_DATA
/// (=33) and FACILITY_DATA_END (=34) — those are the slots of
/// JETWAY_DATA, CONTROLLERS_LIST and ACTION_CALLBACK respectively.
/// SimConnect emits the events with the real IDs (29/30), our
/// match does not catch them and they fall into the `_ => ignore` branch. Result:
/// the Facility Data requests are sent correctly but the
/// response is silently discarded.
///
/// Correct values of the SimConnectRecvId enum (MSFS 2020/2024 SDK):
///   NULL=0, EXCEPTION=1, OPEN=2, QUIT=3, EVENT=4,
///   EVENT_OBJECT_ADDREMOVE=5, EVENT_FILENAME=6, EVENT_FRAME=7,
///   SIMOBJECT_DATA=8, SIMOBJECT_DATA_BYTYPE=9,
///   WEATHER_OBSERVATION=10, CLOUD_STATE=11, ASSIGNED_OBJECT_ID=12,
///   RESERVED_KEY=13, CUSTOM_ACTION=14, SYSTEM_STATE=15,
///   CLIENT_DATA=16, EVENT_WEATHER_MODE=17, AIRPORT_LIST=18,
///   VOR_LIST=19, NDB_LIST=20, WAYPOINT_LIST=21,
///   EVENT_MULTIPLAYER_*=22..24, EVENT_RACE_*=25..26,
///   OBSERVER_DATA=27, EVENT_EX1=28, FACILITY_DATA=29,
///   FACILITY_DATA_END=30, FACILITY_MINIMAL_LIST=31,
///   JETWAY_DATA=32, CONTROLLERS_LIST=33, ACTION_CALLBACK=34.
pub const SIMCONNECT_RECV_ID_CLIENT_DATA: DWORD = 16;
/// Emitted for each node of the AIRPORT hierarchy (opening, each
/// child such as TAXI_PARKING, closing).
pub const SIMCONNECT_RECV_ID_FACILITY_DATA: DWORD = 29;
/// Emitted when the full hierarchy of a request has finished
/// transmitting. The watcher uses this signal to process the list
/// of collected parkings and pick the one closest to the player.
pub const SIMCONNECT_RECV_ID_FACILITY_DATA_END: DWORD = 30;

pub const SIMCONNECT_DATA_REQUEST_FLAG_DEFAULT: DWORD = 0;
pub const SIMCONNECT_DATA_REQUEST_FLAG_CHANGED: DWORD = 1;

// ----- Client Data constants (used by the PMDG CDU and GSX client data areas) -----
//
// `SimConnect_AddToClientDataDefinition` accepts as `dwSizeOrType` either
// a size in bytes (positive) or one of the `SIMCONNECT_CLIENTDATATYPE_*`
// enums (negative). FLOAT32 = -5; we pass it as a DWORD in two's
// complement (0xFFFFFFFB).
pub const SIMCONNECT_CLIENTDATATYPE_FLOAT32: DWORD = (-5i32) as DWORD;
/// Client Data stream period (enum SIMCONNECT_CLIENT_DATA_PERIOD).
/// SECOND = 4. Brake temps change slowly, 1 Hz is plenty.
pub const SIMCONNECT_CLIENT_DATA_PERIOD_SECOND: DWORD = 4;
/// ON_SET = 3 — delivers the data when ANOTHER client WRITES the area (via
/// SetClientData): the right period for data another module produces;
/// `SECOND` does not fire for another client's writes.
pub const SIMCONNECT_CLIENT_DATA_PERIOD_ON_SET: DWORD = 3;
/// Default flag for RequestClientData.
pub const SIMCONNECT_CLIENT_DATA_REQUEST_FLAG_DEFAULT: DWORD = 0;
/// Default flag for SetClientData.
pub const SIMCONNECT_CLIENT_DATA_SET_FLAG_DEFAULT: DWORD = 0;

// SimConnect_Open `ConfigIndex` parameter — a value of 0 means
// "default local config", which is what we need.
pub const SIMCONNECT_OPEN_CONFIGINDEX_LOCAL: DWORD = 0;

// ----- Structures ------------------------------------------------------------

#[repr(C, packed(4))]
pub struct SIMCONNECT_RECV {
    pub dwSize: DWORD,
    pub dwVersion: DWORD,
    pub dwID: DWORD,
}

#[repr(C, packed(4))]
pub struct SIMCONNECT_RECV_SIMOBJECT_DATA {
    pub dwSize: DWORD,
    pub dwVersion: DWORD,
    pub dwID: DWORD,
    pub dwRequestID: DWORD,
    pub dwObjectID: DWORD,
    pub dwDefineID: DWORD,
    pub dwFlags: DWORD,
    pub dwentrynumber: DWORD,
    pub dwoutof: DWORD,
    pub dwDefineCount: DWORD,
    /// Marker — the real data comes immediately after.
    /// We compute its offset with `size_of::<SIMCONNECT_RECV_SIMOBJECT_DATA>()`.
    pub dwData: [DWORD; 1],
}

#[repr(C, packed(4))]
pub struct SIMCONNECT_RECV_EXCEPTION {
    pub dwSize: DWORD,
    pub dwVersion: DWORD,
    pub dwID: DWORD,
    pub dwException: DWORD,
    pub dwSendID: DWORD,
    pub dwIndex: DWORD,
}

/// `SIMCONNECT_RECV_EVENT` — a system event (v0.1.25, used
/// to detect pause). The `dwData` field is 0/1 (or the event's specific
/// numeric value). For "Pause", `dwData == 1` means
/// "simulator paused", `dwData == 0` means "resumed".
#[repr(C, packed(4))]
pub struct SIMCONNECT_RECV_EVENT {
    pub dwSize: DWORD,
    pub dwVersion: DWORD,
    pub dwID: DWORD,
    pub uGroupID: DWORD,
    pub uEventID: DWORD,
    pub dwData: DWORD,
}

/// `SIMCONNECT_RECV_FACILITY_DATA` (v0.1.26) — a node of the
/// AIRPORT hierarchy requested via `RequestFacilityData_EX1`.
///
/// `Type` indicates the node type (airport opening, taxi parking,
/// runway, closing, etc). The bytes after `Data[0]` are the
/// fields you asked for via `AddToFacilityDefinition`, in order.
#[repr(C, packed(4))]
pub struct SIMCONNECT_RECV_FACILITY_DATA {
    pub dwSize: DWORD,
    pub dwVersion: DWORD,
    pub dwID: DWORD,
    pub UserRequestId: DWORD,
    pub UniqueRequestId: DWORD,
    pub ParentUniqueRequestId: DWORD,
    pub Type: DWORD,
    pub IsListItem: DWORD,
    pub ItemIndex: DWORD,
    pub ListSize: DWORD,
    /// Marker — the real data starts at this offset.
    pub Data: [DWORD; 1],
}

/// `SIMCONNECT_RECV_FACILITY_DATA_END` — fired when the
/// whole hierarchy of the request has finished being sent.
#[repr(C, packed(4))]
pub struct SIMCONNECT_RECV_FACILITY_DATA_END {
    pub dwSize: DWORD,
    pub dwVersion: DWORD,
    pub dwID: DWORD,
    pub RequestId: DWORD,
}

/// `SIMCONNECT_RECV_CLIENT_DATA` (v0.1.26) — payload of a Client
/// Data Area. Used to read the data that GSX's WASM module
/// exposes (boarding state, pax count, etc.).
#[repr(C, packed(4))]
pub struct SIMCONNECT_RECV_CLIENT_DATA {
    pub dwSize: DWORD,
    pub dwVersion: DWORD,
    pub dwID: DWORD,
    pub dwRequestID: DWORD,
    pub dwObjectID: DWORD,
    pub dwDefineID: DWORD,
    pub dwFlags: DWORD,
    pub dwentrynumber: DWORD,
    pub dwoutof: DWORD,
    pub dwDefineCount: DWORD,
    pub dwData: [DWORD; 1],
}

// Facility data types — values of the `SIMCONNECT_FACILITY_DATA_TYPE` enum
// per SimConnect.h. **WATCH OUT** (bug fix v1.1.2): in previous versions
// we had `TAXI_PARKING = 4`, which is `HELIPAD` — that is why the real
// gates were never detected and we stayed on the ugly fallback
// "Stand · X° Ym from ICAO".
pub const SIMCONNECT_FACILITY_DATA_AIRPORT: DWORD = 0;
pub const SIMCONNECT_FACILITY_DATA_RUNWAY: DWORD = 1;
pub const SIMCONNECT_FACILITY_DATA_START: DWORD = 2;
pub const SIMCONNECT_FACILITY_DATA_FREQUENCY: DWORD = 3;
pub const SIMCONNECT_FACILITY_DATA_HELIPAD: DWORD = 4;
pub const SIMCONNECT_FACILITY_DATA_TAXI_POINT: DWORD = 14;
pub const SIMCONNECT_FACILITY_DATA_TAXI_PARKING: DWORD = 15;
pub const SIMCONNECT_FACILITY_DATA_TAXI_PATH: DWORD = 16;

// ----- Function pointer types -----------------------------------------------

pub type FnOpen = unsafe extern "system" fn(
    phSimConnect: *mut HANDLE,
    szName: *const c_char,
    hWnd: HWND,
    UserEventWin32: DWORD,
    hEventHandle: HANDLE,
    ConfigIndex: DWORD,
) -> HRESULT;

pub type FnClose = unsafe extern "system" fn(hSimConnect: HANDLE) -> HRESULT;

pub type FnAddToDataDefinition = unsafe extern "system" fn(
    hSimConnect: HANDLE,
    DefineID: DWORD,
    DatumName: *const c_char,
    UnitsName: *const c_char,
    DatumType: DWORD,
    fEpsilon: f32,
    DatumID: DWORD,
) -> HRESULT;

pub type FnRequestDataOnSimObject = unsafe extern "system" fn(
    hSimConnect: HANDLE,
    RequestID: DWORD,
    DefineID: DWORD,
    ObjectID: DWORD,
    Period: DWORD,
    Flags: DWORD,
    origin: DWORD,
    interval: DWORD,
    limit: DWORD,
) -> HRESULT;

pub type FnGetNextDispatch = unsafe extern "system" fn(
    hSimConnect: HANDLE,
    ppData: *mut *mut SIMCONNECT_RECV,
    pcbData: *mut DWORD,
) -> HRESULT;

/// `SimConnect_SubscribeToSystemEvent` — registers an EventID so that
/// it arrives when the sim emits the indicated system event
/// (`SystemEventName`). Names used:
///   · "Pause"   — fires with dwData = 1 on pause, 0 on unpause.
///   · "Paused"  — fires ONLY when paused (one-shot).
///   · "Unpaused"— fires ONLY when unpaused (one-shot).
///   · "Sim"     — fires with dwData = 1 when a flight starts
///                 ("running" state), 0 on "stopping".
pub type FnSubscribeToSystemEvent = unsafe extern "system" fn(
    hSimConnect: HANDLE,
    EventID: DWORD,
    SystemEventName: *const c_char,
) -> HRESULT;

// ───── Facility Data API (v0.1.26 — gates reales) ─────

/// `SimConnect_AddToFacilityDefinition` — defines which fields you want to
/// receive from the AIRPORT hierarchy. Each call adds one field
/// (the names include OPEN/CLOSE markers — see simconnect_watcher).
pub type FnAddToFacilityDefinition = unsafe extern "system" fn(
    hSimConnect: HANDLE,
    DefineID: DWORD,
    FieldName: *const c_char,
) -> HRESULT;

/// `SimConnect_RequestFacilityData` — triggers the transmission of the
/// data of airport `ICAO` (`Region` can be ""). MSFS responds
/// with several `SIMCONNECT_RECV_FACILITY_DATA` + a single
/// `SIMCONNECT_RECV_FACILITY_DATA_END`.
pub type FnRequestFacilityData = unsafe extern "system" fn(
    hSimConnect: HANDLE,
    DefineID: DWORD,
    RequestID: DWORD,
    ICAO: *const c_char,
    Region: *const c_char,
) -> HRESULT;

// ───── Client Data API (v0.1.26 — GSX WASM bridge) ─────

/// `SimConnect_MapClientDataNameToID` — associates the Client
/// Data Area name (string) with a local ID that we use in subsequent calls.
/// GSX's WASM module defines its own area with a fixed name,
/// we map it to a local ID.
pub type FnMapClientDataNameToID = unsafe extern "system" fn(
    hSimConnect: HANDLE,
    szClientDataName: *const c_char,
    ClientDataID: DWORD,
) -> HRESULT;

/// `SimConnect_CreateClientData` — creates (or references) the Client Data Area
/// with the already mapped id. Raw clients (through the DLL, like this one)
/// call it before defining or subscribing to an area.
pub type FnCreateClientData = unsafe extern "system" fn(
    hSimConnect: HANDLE,
    ClientDataID: DWORD,
    dwSize: DWORD,
    Flags: DWORD,
) -> HRESULT;

/// `SimConnect_AddToClientDataDefinition` — defines the layout
/// (offsets + sizes) of a struct inside a Client Data Area.
pub type FnAddToClientDataDefinition = unsafe extern "system" fn(
    hSimConnect: HANDLE,
    DefineID: DWORD,
    dwOffset: DWORD,
    dwSizeOrType: DWORD,
    fEpsilon: f32,
    DatumID: DWORD,
) -> HRESULT;

/// `SimConnect_RequestClientData` — subscribe to the stream of updates
/// of the Client Data Area. `Period` is the same as SimObject Data (SECOND,
/// SIM_FRAME, etc).
pub type FnRequestClientData = unsafe extern "system" fn(
    hSimConnect: HANDLE,
    ClientDataID: DWORD,
    RequestID: DWORD,
    DefineID: DWORD,
    Period: DWORD,
    Flags: DWORD,
    origin: DWORD,
    interval: DWORD,
    limit: DWORD,
) -> HRESULT;

/// `SimConnect_SetClientData` — writes bytes into a Client Data Area.
/// `pDataSet` points to a buffer of `cbUnitSize` bytes.
pub type FnSetClientData = unsafe extern "system" fn(
    hSimConnect: HANDLE,
    ClientDataID: DWORD,
    DefineID: DWORD,
    Flags: DWORD,
    dwReserved: DWORD,
    cbUnitSize: DWORD,
    pDataSet: *const c_void,
) -> HRESULT;

/// (v6.2.24) `SimConnect_GetLastSentPacketID` — returns the `dwSendID` of the
/// last packet sent. Lets us build a sendID→call map and thus
/// resolve the sim's `EXCEPTION ... sendID=N` to the EXACT request that
/// failed (before, the DATA_ERROR was anonymous).
/// (02/11) Stage 5b — client events (own Cockpit): associates an id
/// of ours with a simulator event ("NAV_LIGHTS_SET") and sends it.
pub type FnMapClientEventToSimEvent =
    unsafe extern "system" fn(hSimConnect: HANDLE, EventID: DWORD, EventName: *const c_char) -> HRESULT;

pub type FnTransmitClientEvent = unsafe extern "system" fn(
    hSimConnect: HANDLE,
    ObjectID: DWORD,
    EventID: DWORD,
    dwData: DWORD,
    GroupID: DWORD,
    Flags: DWORD,
) -> HRESULT;

/// Highest-priority group and its flag (the event goes straight to the aircraft).
pub const SIMCONNECT_GROUP_PRIORITY_HIGHEST: DWORD = 1;
pub const SIMCONNECT_EVENT_FLAG_GROUPID_IS_PRIORITY: DWORD = 0x10;

/// (#22) `SimConnect_FlightSave`: writes the current flight to a `.FLT`
/// (plus the aircraft's own panel state files). `Flags` is reserved.
pub type FnFlightSave = unsafe extern "system" fn(
    hSimConnect: HANDLE,
    szFileName: *const c_char,
    szTitle: *const c_char,
    szDescription: *const c_char,
    Flags: DWORD,
) -> HRESULT;

/// (#22) `SimConnect_FlightLoad`: loads a `.FLT` into the running sim.
pub type FnFlightLoad = unsafe extern "system" fn(hSimConnect: HANDLE, szFileName: *const c_char) -> HRESULT;

pub type FnGetLastSentPacketID =
    unsafe extern "system" fn(hSimConnect: HANDLE, pdwSendID: *mut DWORD) -> HRESULT;

// ----- Wrapper de carga ------------------------------------------------------

#[cfg(target_os = "windows")]
pub struct SimConnectLib {
    _lib: libloading::Library,
    pub Open: FnOpen,
    pub Close: FnClose,
    pub AddToDataDefinition: FnAddToDataDefinition,
    pub RequestDataOnSimObject: FnRequestDataOnSimObject,
    pub GetNextDispatch: FnGetNextDispatch,
    pub SubscribeToSystemEvent: FnSubscribeToSystemEvent,
    // v0.1.26 — Facility Data + Client Data. Each one is an Option
    // because some older SDKs / DLLs may not export the
    // symbol, and we want to degrade without failing on load.
    pub AddToFacilityDefinition: Option<FnAddToFacilityDefinition>,
    pub RequestFacilityData: Option<FnRequestFacilityData>,
    pub MapClientDataNameToID: Option<FnMapClientDataNameToID>,
    pub CreateClientData: Option<FnCreateClientData>,
    pub AddToClientDataDefinition: Option<FnAddToClientDataDefinition>,
    pub RequestClientData: Option<FnRequestClientData>,
    pub SetClientData: Option<FnSetClientData>,
    /// (v6.2.24) To map sendID→call in the EXCEPTIONs.
    pub GetLastSentPacketID: Option<FnGetLastSentPacketID>,
    /// (02/11) Stage 5b — move switches (own Cockpit).
    pub MapClientEventToSimEvent: Option<FnMapClientEventToSimEvent>,
    pub TransmitClientEvent: Option<FnTransmitClientEvent>,
    /// (#22) Own flight autosave and resume.
    pub FlightSave: Option<FnFlightSave>,
    pub FlightLoad: Option<FnFlightLoad>,
}

#[cfg(target_os = "windows")]
impl SimConnectLib {
    /// Loads `SimConnect.dll` trying a long list of paths.
    ///
    /// Strategy (in order of preference):
    ///
    ///   1. **Next to the executable** — the app **bundles** a copy of
    ///      `SimConnect.dll` as a Tauri resource. In production
    ///      it lives in `<install-dir>/SimConnect.dll`; in dev in
    ///      `target/debug/SimConnect.dll`. It is the first candidate
    ///      so the app works "out of the box" even if the
    ///      user has neither the SDK nor a detectable MSFS install.
    ///   2. System **PATH** — catches installed SDKs that
    ///      add the dir to PATH (rare outside devs).
    ///   3. **Typical SDKs** — C:\MSFS SDK\, C:\MSFS 2024 SDK\.
    ///   4. **MSFS installs** — MS Store (Program Files), Steam
    ///      (Program Files (x86)\Steam\steamapps), MSFS 2024 likewise.
    ///   5. **`%LOCALAPPDATA%\Packages\Microsoft.FlightSimulator*`** —
    ///      where MSFS keeps shared resources in the MS Store.
    ///
    /// If everything fails we return an error with the last message — the
    /// caller (watcher) logs it as info (not error, it is not fatal)
    /// and falls back to process+SimBrief.
    pub unsafe fn load() -> anyhow::Result<Self> {
        let mut candidates: Vec<std::path::PathBuf> = Vec::new();

        // 1) Next to the executable (bundled resource).
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("SimConnect.dll"));
                // Some bundles put the dll in a resources/ subdir.
                candidates.push(dir.join("resources").join("SimConnect.dll"));
            }
        }

        // 2) By bare name — Windows looks it up in PATH + exe dir.
        candidates.push(std::path::PathBuf::from("SimConnect.dll"));

        // 3) SDKs.
        for p in &[
            r"C:\MSFS SDK\SimConnect SDK\lib\SimConnect.dll",
            r"C:\MSFS 2024 SDK\SimConnect SDK\lib\SimConnect.dll",
        ] {
            candidates.push(std::path::PathBuf::from(p));
        }

        // 4) MSFS installations. Both Program Files are tried.
        for env_var in &["ProgramFiles", "ProgramFiles(x86)"] {
            let Some(base) = std::env::var_os(env_var) else { continue };
            for sub in &[
                r"Microsoft Flight Simulator\SimConnect.dll",
                r"Microsoft Flight Simulator\SimConnect SDK\lib\SimConnect.dll",
                r"Microsoft Flight Simulator 2024\SimConnect.dll",
                r"Microsoft Flight Simulator 2024\SimConnect SDK\lib\SimConnect.dll",
                r"Steam\steamapps\common\Microsoft Flight Simulator\SimConnect.dll",
                r"Steam\steamapps\common\Microsoft Flight Simulator 2024\SimConnect.dll",
            ] {
                candidates.push(std::path::Path::new(&base).join(sub));
            }
        }

        // 5) MS Store local cache. The exact path varies by UWP package
        // version, but the parent `Microsoft.FlightSimulator_*`
        // is stable.
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local_path = std::path::PathBuf::from(local);
            for pkg in &[
                "Microsoft.FlightSimulator_8wekyb3d8bbwe",
                "Microsoft.Limitless_8wekyb3d8bbwe", // MSFS 2024 MS Store
            ] {
                candidates.push(
                    local_path
                        .join("Packages")
                        .join(pkg)
                        .join("LocalCache")
                        .join("SimConnect.dll"),
                );
            }
        }

        // Try each candidate. We log only the ones that exist so as not to
        // flood the log with paths that will never exist.
        let mut tried: Vec<String> = Vec::new();
        for path in &candidates {
            let path_str = path.to_string_lossy().into_owned();
            let exists = path.is_file()
                // By bare name we CANNOT know whether it exists without
                // attempting the load — we always attempt it.
                || path.components().count() == 1;
            if !exists {
                continue;
            }
            tracing::debug!(target: "simconnect", "trying SimConnect.dll: {}", path_str);
            match unsafe { libloading::Library::new(path) } {
                Ok(lib) => {
                    tracing::info!(
                        target: "simconnect",
                        "SimConnect.dll loaded from: {}",
                        path_str
                    );
                    return Self::from_library(lib);
                }
                Err(e) => {
                    tried.push(format!("{}: {}", path_str, e));
                }
            }
        }

        Err(anyhow::anyhow!(
            "SimConnect.dll could not be loaded. Paths tried:\n{}",
            if tried.is_empty() {
                "(no candidate existed on disk)".to_string()
            } else {
                tried.join("\n")
            }
        ))
    }

    /// Resolves the symbols against an already-loaded `Library`. Keeping this
    /// separate from `load()` keeps the multi-path search manageable.
    unsafe fn from_library(lib: libloading::Library) -> anyhow::Result<Self> {
        let open: libloading::Symbol<FnOpen> = lib.get(b"SimConnect_Open\0")?;
        let close: libloading::Symbol<FnClose> = lib.get(b"SimConnect_Close\0")?;
        let add_def: libloading::Symbol<FnAddToDataDefinition> =
            lib.get(b"SimConnect_AddToDataDefinition\0")?;
        let req: libloading::Symbol<FnRequestDataOnSimObject> =
            lib.get(b"SimConnect_RequestDataOnSimObject\0")?;
        let get_next: libloading::Symbol<FnGetNextDispatch> =
            lib.get(b"SimConnect_GetNextDispatch\0")?;
        let subscribe: libloading::Symbol<FnSubscribeToSystemEvent> =
            lib.get(b"SimConnect_SubscribeToSystemEvent\0")?;

        let open_fn = *open;
        let close_fn = *close;
        let add_def_fn = *add_def;
        let req_fn = *req;
        let get_next_fn = *get_next;
        let subscribe_fn = *subscribe;

        // Optional v0.1.26 symbols — degrade to None if the DLL does not
        // expose them (older versions, MSFS 2020 before some
        // SU). The watcher checks the Option before calling.
        let add_fac_def: Option<FnAddToFacilityDefinition> = lib
            .get::<FnAddToFacilityDefinition>(b"SimConnect_AddToFacilityDefinition\0")
            .ok()
            .map(|s| *s);
        let req_fac_data: Option<FnRequestFacilityData> = lib
            .get::<FnRequestFacilityData>(b"SimConnect_RequestFacilityData\0")
            .ok()
            .map(|s| *s);
        let map_client: Option<FnMapClientDataNameToID> = lib
            .get::<FnMapClientDataNameToID>(b"SimConnect_MapClientDataNameToID\0")
            .ok()
            .map(|s| *s);
        let create_client: Option<FnCreateClientData> = lib
            .get::<FnCreateClientData>(b"SimConnect_CreateClientData\0")
            .ok()
            .map(|s| *s);
        let add_client_def: Option<FnAddToClientDataDefinition> = lib
            .get::<FnAddToClientDataDefinition>(b"SimConnect_AddToClientDataDefinition\0")
            .ok()
            .map(|s| *s);
        let req_client: Option<FnRequestClientData> = lib
            .get::<FnRequestClientData>(b"SimConnect_RequestClientData\0")
            .ok()
            .map(|s| *s);
        let set_client: Option<FnSetClientData> = lib
            .get::<FnSetClientData>(b"SimConnect_SetClientData\0")
            .ok()
            .map(|s| *s);
        let get_last_sent: Option<FnGetLastSentPacketID> = lib
            .get::<FnGetLastSentPacketID>(b"SimConnect_GetLastSentPacketID\0")
            .ok()
            .map(|s| *s);
        let map_event: Option<FnMapClientEventToSimEvent> = lib
            .get::<FnMapClientEventToSimEvent>(b"SimConnect_MapClientEventToSimEvent\0")
            .ok()
            .map(|s| *s);
        let transmit: Option<FnTransmitClientEvent> = lib
            .get::<FnTransmitClientEvent>(b"SimConnect_TransmitClientEvent\0")
            .ok()
            .map(|s| *s);
        let flight_save: Option<FnFlightSave> =
            lib.get::<FnFlightSave>(b"SimConnect_FlightSave ").ok().map(|s| *s);
        let flight_load: Option<FnFlightLoad> =
            lib.get::<FnFlightLoad>(b"SimConnect_FlightLoad ").ok().map(|s| *s);

        Ok(Self {
            _lib: lib,
            Open: open_fn,
            Close: close_fn,
            AddToDataDefinition: add_def_fn,
            RequestDataOnSimObject: req_fn,
            GetNextDispatch: get_next_fn,
            SubscribeToSystemEvent: subscribe_fn,
            AddToFacilityDefinition: add_fac_def,
            RequestFacilityData: req_fac_data,
            MapClientDataNameToID: map_client,
            CreateClientData: create_client,
            AddToClientDataDefinition: add_client_def,
            RequestClientData: req_client,
            SetClientData: set_client,
            GetLastSentPacketID: get_last_sent,
            MapClientEventToSimEvent: map_event,
            TransmitClientEvent: transmit,
            FlightSave: flight_save,
            FlightLoad: flight_load,
        })
    }
}

// ----- Helpers ---------------------------------------------------------------

/// Converts a Rust `&str` into a `CString` to pass to the C API.
/// Always use `as_ptr()` right before the call and keep the
/// `CString` alive for the duration of the call (pointers
/// are invalidated on drop).
pub fn cstr(s: &str) -> CString {
    CString::new(s).unwrap_or_else(|_| CString::new("").unwrap())
}

/// True if the HRESULT represents success (S_OK = 0). SimConnect uses
/// standard Windows HRESULTs.
pub fn succeeded(hr: HRESULT) -> bool {
    hr >= 0
}

// Re-exports of the constants so the watcher only imports
// this module and not `simconnect_ffi::*`.
pub mod consts {
    pub use super::{
        SIMCONNECT_DATATYPE_FLOAT64, SIMCONNECT_DATA_REQUEST_FLAG_DEFAULT,
        SIMCONNECT_FACILITY_DATA_AIRPORT, SIMCONNECT_FACILITY_DATA_RUNWAY,
        SIMCONNECT_FACILITY_DATA_TAXI_PARKING, SIMCONNECT_OBJECT_ID_USER,
        SIMCONNECT_OPEN_CONFIGINDEX_LOCAL, SIMCONNECT_PERIOD_SECOND,
        SIMCONNECT_PERIOD_SIM_FRAME, SIMCONNECT_RECV_ID_CLIENT_DATA,
        SIMCONNECT_RECV_ID_EVENT, SIMCONNECT_RECV_ID_EXCEPTION,
        SIMCONNECT_RECV_ID_FACILITY_DATA, SIMCONNECT_RECV_ID_FACILITY_DATA_END,
        SIMCONNECT_RECV_ID_OPEN, SIMCONNECT_RECV_ID_QUIT,
        SIMCONNECT_RECV_ID_SIMOBJECT_DATA,
    };
}
