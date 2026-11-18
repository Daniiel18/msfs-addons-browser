import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { openPath, openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
// `open` (file picker) viene del plugin-dialog. Lo importamos
// dinámicamente cuando lo necesitamos para no romper el modo demo
// (donde el bundle del plugin no está disponible al ejecutarse en un
// navegador puro).
import type {
  FstoAccountStatus,
  Addon,
  AddonLink,
  AddonNodePosition,
  PerfConfig,
  PerfToggleResult,
  AddonOnMap,
  AirportBrief,
  AirportCardData,
  AirportRunway,
  RouteFix,
  AppSettings,
  AvailableUpdate,
  BackupResult,
  BrowsePage,
  Changelog,
  CommunityInfo,
  CommunityPackage,
  PackLivery,
  DashboardStats,
  AddonHealth,
  DownloadJob,
  ExportFormat,
  ExportResult,
  FlightLogEntry,
  FlightStatus,
  FlightTrackPoint,
  FlightTrackFullPoint,
  DamageReport,
  DownloadMethod,
  CloudConfig,
  CloudOauthCompletedEvent,
  CloudOauthStart,
  CloudProgress,
  CloudSyncReport,
  CloudUploadReport,
  CloudDownloadReport,
  CloudTestReport,
  CloudPurgeReport,
  MsfsLogbookImportReport,
  VasFlightCandidate,
  VasImportReport,
  DeleteBySourceReport,
  DropCommitReport,
  DropInspection,
  SavedExternal,
  FolderSyncConfig,
  FolderSyncLoadReport,
  FolderSyncSaveReport,
  GsxInstallReport,
  GsxProfile,
  TechLogAircraft,
  TechLogPart,
  ContentChange,
  ContentReport,
  LaunchScriptPermission,
  TechLogAppStatus,
  TechLogActionRequest,
  TechLogActionResult,
  MxFailuresStatus,
  AdrenalinStatus,
  AdrenalinRun,
  AdrenalinLine,
  PmdgEula,
  TechLogCabin,
  TechLogCabinLights,
  TechLogReadings,
  TechLogFlight,
  TechLogCabinPage,
  TechLogCockpitPage,
  TechLogCockpitRequest,
  TechLogFlightDetail,
  TechLogFlightsPage,
  TechLogSeatInfo,
  TechLogPendingOrder,
  TechLogSource,
  GsxAirportParkings,
  GsxParking,
  GsxProfileUpdate,
  FlightsimUpdate,
  FlightsimMeta,
  CommunityTargets,
  AchievementProgress,
  InstallResult,
  InstalledAddon,
  CrossLinkOffer,
  CrossLinkPkg,
  CrossLinkResult,
  HangarAnalytics,
  HangarInsight,
  HangarInsightFilter,
  PilotProfile,
  RecordingConfig,
  EngineStatus,
  LandingClip,
  PmdgLivery,
  RefreshSummary,
  AddonUserType,
  AirportMetar,
  CleanedCache,
  OptimizerReport,
  GsxLocalProfile,
  LinkConditions,
  ScanReport,
  SceneryChoice,
  SimAirport,
  SimBriefBriefing,
  SimBriefFlight,
  LinkOutcome,
  SimBriefRefreshResult,
  SourceDescriptor,
  ToggleReport,
  UninstallReport,
  UpdateDiagnostic,
  UpdateFlightInput,
  UpdateInfo,
  GsxUpdateInfo,
  AiracUpdateInfo,
  AirlineTag,
  AirlineKpis,
  AirlineLedger,
  BalancePoint,
  AirlinePolicy,
  AircraftMaint,
  MaintRecord,
  ScoreReport,
  AircraftLocation,
  Ferry,
  FerryQuote,
  OpenSkyStatus,
  OpenSkySyncReport,
  AirlineFleet,
  Reservation,
  LaunchDetectedApp,
  LaunchRun,
  LaunchSequence,
  LaunchSimInfo,
  ContentSet,
  DispatchApplyReport,
  DispatchChanges,
  DispatchMode,
  DispatchState,
  LiveryEntry,
  AddonDoc,
  AddonDocPreview,
  DispatchTrip,
  LaunchStep,
} from "./types";

/** True when we're running inside the Tauri webview (vs. a plain browser). */
export const isTauri =
  typeof window !== "undefined" &&
  Object.prototype.hasOwnProperty.call(window, "__TAURI_INTERNALS__");

interface StartDownloadInput {
  addonId: string;
  addonTitle: string;
  source: string;
  method: DownloadMethod;
  /** (v6 #1 fix) Etiqueta de compatibilidad de simulador del addon
   *  ("MSFS 2020/2024" | "MSFS 2020" | "MSFS 2024"). El backend la usa
   *  para ofrecer el cross-link tras instalar — el título limpio no
   *  menciona los años. Opcional por retro-compatibilidad. */
  addonSimulator?: string;
  /** (04/11) Carpeta de Community que esta descarga sustituye. Sigue
   *  instalada hasta que lo nuevo termine de instalarse. */
  replaces?: string | null;
}

/** (v6.2.15) Diagnóstico de memoria — un proceso del árbol de SimFleet. */
export interface DiagProcInfo {
  pid: number;
  parentPid: number | null;
  name: string;
  memoryBytes: number;
  isMain: boolean;
}

export interface DiagProcReport {
  totalBytes: number;
  count: number;
  processes: DiagProcInfo[];
}

/** (v6.2.19) Avión próximo a mantenimiento (campanita). */
export interface MaintAlert {
  registration: string;
  model: string | null;
  airlineKey: string | null;
  airlineName: string | null;
  component: string;
  wearPct: number;
  severity: "due" | "soon";
  dueCount: number;
  /** (19/10) Texto listo de los avisos del Tech Log (`component` = "techlog"). */
  label?: string | null;
}

/** (v6.2.16) Actividad de los subsistemas internos (backend). */
export interface DiagAppMetrics {
  simconnectConnected: boolean;
  simconnectEmits: number;
  simconnectLastEmitMs: number;
  trackRowsWritten: number;
  cloudBusy: boolean;
  cloudUploads: number;
  cloudLastBytes: number;
  cloudLastMs: number;
  recorderArmed: boolean;
  nowMs: number;
}

interface Api {
  listSources: () => Promise<SourceDescriptor[]>;
  /** (v6.2.38) Skybound (catálogo MSFS2024, requiere login). */
  skyboundSetCredentials: (username: string, password: string) => Promise<void>;
  skyboundStatus: () => Promise<{ hasCredentials: boolean; loggedIn: boolean }>;
  /** (v6.2.38) Estado remoto de GSX (descubrimiento por sondeo en la LAN,
   *  puerto 8744). `connected=false` si no se encontró. */
  gsxRemoteStatus: () => Promise<{
    connected: boolean;
    host: string | null;
    status: string | null;
    percent: number | null;
    raw: string | null;
  }>;
  /** `kind`: (26/10) filtro por tipo de aerohub (`plane`, `helicopter`,
   *  `scenery`, `utility`); las demás fuentes lo ignoran. */
  search: (query: string, sourceId: string, kind?: string | null) => Promise<Addon[]>;
  /** Lista paginada del catálogo (sin query). Page 1-based. */
  browseSource: (sourceId: string, page: number, kind?: string | null) => Promise<BrowsePage>;
  /** (25/10) Un addon concreto del catálogo (modal de updates/campanita):
   *  sólo ese, con sus enlaces; si su fuente ya no lo lista, lo encontrado. */
  catalogAddon: (addonId: string) => Promise<Addon[]>;
  openExternal: (url: string) => Promise<void>;
  /** Abre un path local con la app por defecto del SO (Explorer en
   *  Windows, Finder en macOS). Lo usamos para «Abrir carpeta» desde
   *  la pestaña «Instalados». */
  openLocalPath: (path: string) => Promise<void>;

  // Downloads
  listDownloads: () => Promise<DownloadJob[]>;
  startDownload: (input: StartDownloadInput) => Promise<DownloadJob>;
  cancelDownload: (id: string) => Promise<void>;
  pauseDownload: (id: string) => Promise<void>;
  resumeDownload: (id: string) => Promise<void>;
  clearDownload: (id: string) => Promise<void>;
  onDownloadUpdate: (cb: (job: DownloadJob) => void) => Promise<UnlistenFn>;

  // Install / environment
  communityFolder: () => Promise<CommunityInfo | null>;
  /** Abre el selector nativo y, si el usuario elige un .zip/.rar/.7z,
   *  lanza la instalación. Devuelve `null` si el usuario canceló el
   *  picker — la UI distingue ese caso del error real. */
  installFromFile: () => Promise<InstallResult | null>;
  /** Lista persistente de paquetes instalados (torrent + manuales). */
  listInstalled: () => Promise<InstalledAddon[]>;
  /** Quita una fila del historial. No toca el disco. */
  forgetInstall: (id: string) => Promise<void>;

  // GSX
  /** Devuelve los perfiles GSX Pro publicados para `icao` (puede estar
   *  vacío). El backend cachea ~24h en SQLite, así que llamarlo por
   *  cada resultado de búsqueda es barato después del primer barrido. */
  gsxLookup: (icao: string) => Promise<GsxProfile[]>;
  /** (v1.1.4) Lista los ICAOs que tienen al menos un perfil GSX
   *  instalado en `%APPDATA%\Virtuali\GSX\MSFS`. La frontend usa esto
   *  para mostrar un check en cada card de escenario. */
  gsxListInstalledIcaos: () => Promise<string[]>;
  /** (05/11) Perfiles del disco, con su autor y el escenario que nombran. */
  gsxLocalProfiles: () => Promise<GsxLocalProfile[]>;
  /** (05/11) Aeropuertos que trae el propio simulador. */
  simAirports: () => Promise<SimAirport[]>;
  /** (19/10) Etapa 2 — sincronía con Fenix/PMDG TechLog. */
  techlogStatus: () => Promise<TechLogAppStatus[]>;
  techlogAircraft: (registration: string) => Promise<TechLogAircraft | null>;
  techlogManagedRegistrations: () => Promise<string[]>;
  /** (19/10) Etapa 3 — Tech Log propio de SimFleet (aviones sin TechLog). */
  mxAircraft: (registration: string, title?: string | null) => Promise<TechLogAircraft | null>;
  mxAction: (request: TechLogActionRequest) => Promise<TechLogActionResult>;
  mxFlight: (flightId: number) => Promise<TechLogFlight | null>;
  mxGetWearRates: () => Promise<[number, number]>;
  mxSetWearRates: (life: number, cabin: number) => Promise<void>;
  /** (14/11) Fallos que el Tech Log de SimFleet pone en el avión (Fenix sin TechLog). */
  mxFailuresStatus: () => Promise<MxFailuresStatus>;
  mxFailuresSetEnabled: (enabled: boolean) => Promise<void>;
  /** (16/11) Arreglo de AMD Adrenalin para MSFS (antes un script con su tarea programada). */
  adrenalinStatus: () => Promise<AdrenalinStatus>;
  adrenalinRuns: (limit?: number) => Promise<AdrenalinRun[]>;
  adrenalinSetEnabled: (enabled: boolean) => Promise<void>;
  adrenalinRunNow: () => Promise<AdrenalinRun>;
  /** Guarda los ajustes gráficos de MSFS que tiene ahora Adrenalin: [ok, líneas]. */
  adrenalinSaveProfile: () => Promise<[boolean, AdrenalinLine[]]>;
  /** Quita la tarea programada del script (Windows pide permiso). `true` si ya no está. */
  adrenalinRemoveOldTask: () => Promise<boolean>;
  /** Permiso para corregir: la tarea de SimFleet que solo cierra Adrenalin (Windows pide permiso). */
  adrenalinGrantPermission: () => Promise<boolean>;
  adrenalinRevokePermission: () => Promise<boolean>;
  /** (16/11) EULA de PMDG: leída del PMDG instalado, y aceptarla. */
  pmdgEula: () => Promise<PmdgEula | null>;
  pmdgEulaAccept: () => Promise<void>;
  /** (20/10) Abre TechLog si está cerrado; si no deja elegir el avión, la deja en cola. */
  techlogAction: (request: TechLogActionRequest) => Promise<TechLogActionResult>;
  techlogPending: (registration: string) => Promise<TechLogPendingOrder[]>;
  techlogCancelPending: (id: number) => Promise<void>;
  /** Abre la app TechLog minimizada; `false` si ya estaba abierta. */
  techlogLaunch: (source: TechLogSource) => Promise<boolean>;
  /** (23/10) Cabina del Fenix cargado (TechLog 2.1); `null` si no es el avión activo. */
  techlogCabin: (registration: string) => Promise<TechLogCabin | null>;
  /** (23/10) Lecturas en vivo del Fenix (TechLog 2.2); `null` si no es el avión activo. */
  techlogReadings: (registration: string) => Promise<TechLogReadings | null>;
  /** (23/10) Luces de cabina o pre-select de agua (0–100, pasos de 25). */
  techlogCabinSet: (
    registration: string,
    control: "lights" | "preselect",
    value: TechLogCabinLights | number,
  ) => Promise<TechLogActionResult>;
  techlogFlight: (
    registration: string,
    startedAt: string,
    endedAt: string | null,
  ) => Promise<TechLogFlight | null>;
  /** (01/11) Etapa 5a: cockpit (perfiles) en vivo si es el avión activo. */
  techlogCockpit: (registration: string) => Promise<TechLogCockpitPage>;
  techlogCockpitAction: (request: TechLogCockpitRequest) => Promise<TechLogActionResult>;
  /** (01/11) Plano de cabina; el último visto si no es el avión activo. */
  techlogCabinPlan: (registration: string) => Promise<TechLogCabinPage>;
  /** (01/11) Plazas y asientos bloqueados (aviso del pre-vuelo). */
  techlogSeatInfo: (registration: string) => Promise<TechLogSeatInfo | null>;
  /** (01/11) Vuelos del avión en su TechLog (también con TechLog cerrado). */
  techlogFlights: (registration: string, limit?: number) => Promise<TechLogFlightsPage | null>;
  techlogFlightDetail: (registration: string, flightId: number) => Promise<TechLogFlightDetail | null>;
  /** (01/11) Guarda el registro de texto o el JSON de un vuelo en `path`. */
  techlogFlightSave: (registration: string, flightId: number, kind: "log" | "json", path: string) => Promise<void>;
  /** (01/11) Borra un vuelo en TechLog (irreversible). */
  techlogFlightDelete: (registration: string, flightId: number) => Promise<TechLogActionResult>;
  /** (02/11) Etapa 6 — secuencias de arranque. */
  launchSequences: () => Promise<LaunchSequence[]>;
  launchSequenceSave: (sequence: LaunchSequence) => Promise<LaunchSequence[]>;
  launchSequenceDelete: (id: number) => Promise<LaunchSequence[]>;
  launchDetectedApps: () => Promise<LaunchDetectedApp[]>;
  launchSimInfo: () => Promise<LaunchSimInfo>;
  launchRun: (sequenceId: number, testAll: boolean, changes?: DispatchChanges) => Promise<LaunchRun>;
  dispatchState: () => Promise<DispatchState>;
  dispatchSetMode: (mode: DispatchMode, setId: number | null) => Promise<void>;
  dispatchSetKeep: (folder: string, keep: boolean) => Promise<string[]>;
  dispatchLiveries: () => Promise<LiveryEntry[]>;
  dispatchSetAlternate: (on: boolean) => Promise<void>;
  /** (05/11) Sin carpeta y sin ignorar, olvida el aeropuerto. */
  dispatchSetScenery: (icao: string, folder: string | null, ignored: boolean) => Promise<SceneryChoice[]>;
  dispatchSetTrip: (trip: DispatchTrip | null) => Promise<DispatchTrip | null>;
  addonDocs: () => Promise<AddonDoc[]>;
  addonDocPreview: (path: string) => Promise<AddonDocPreview>;
  addonSetRating: (folder: string, stars: number | null) => Promise<void>;
  dispatchApply: (changes: DispatchChanges) => Promise<DispatchApplyReport>;
  contentSetSave: (name: string) => Promise<DispatchState>;
  contentSetUpdate: (id: number) => Promise<DispatchState>;
  contentSetRename: (id: number, name: string) => Promise<DispatchState>;
  contentSetDelete: (id: number) => Promise<DispatchState>;
  launchStatus: () => Promise<LaunchRun | null>;
  launchCancel: () => Promise<void>;
  /** «Seguir ya»: deja de esperar en el paso actual. */
  launchSkipWait: () => Promise<void>;
  /** «Probar»: abre sólo ese paso. */
  launchTestStep: (step: LaunchStep) => Promise<"opened" | "already">;
  launchScriptsPending: (steps: LaunchStep[]) => Promise<LaunchScriptPermission[]>;
  launchScriptsApprove: (hashes: string[]) => Promise<void>;
  /** (19/10) Gates y parkings del perfil GSX instalado de un aeropuerto
   *  (Scenery map). `null` si no hay perfil para ese ICAO. */
  gsxAirportParkings: (icao: string) => Promise<GsxAirportParkings | null>;
  /** (v6.2.44) Revisa updates de los perfiles GSX instalados. (v6.2.58)
   *  Detección por línea base: sólo marca cuando el catálogo avanza más allá
   *  de lo que se vio la primera vez (sin falsos positivos). */
  gsxCheckProfileUpdates: () => Promise<GsxProfileUpdate[]>;
  /** (v6.2.58) Marca un update GSX como manejado: avanza el baseline para que
   *  el badge no reaparezca (se llama al pulsar el badge). */
  gsxAckUpdate: (icao: string) => Promise<void>;
  /** (v6.2.60) Revisa updates de addons descargados de flightsim.to por el
   *  embebido (compara el updatedAt actual vs el baseline al instalar). */
  flightsimCheckUpdates: () => Promise<FlightsimUpdate[]>;
  /** (v6.2.60) Marca un addon de flightsim.to como manejado: avanza su
   *  baseline para que el badge no reaparezca (se llama al pulsar el badge). */
  flightsimAckUpdate: (folderName: string) => Promise<void>;
  /** (v7) Progreso de todos los logros, calculado del historial de vuelos. */
  listAchievements: () => Promise<AchievementProgress[]>;
  /** (v6.2.74) Compatibilidad 2020/2024 de una descarga del embebido (por su
   *  path temporal). null si ese path no vino de una descarga de flightsim.to. */
  flightsimDownloadMeta: (path: string) => Promise<FlightsimMeta | null>;
  /** (v6.2.74) Destinos Community por versión de MSFS + la versión activa. */
  communityTargets: () => Promise<CommunityTargets>;
  /** (v6.2.52) Vigila la carpeta de Descargas: cuando bajes una livery de
   *  flightsim.to (en tu navegador real, con tu cuenta), la detecta y la
   *  instala automáticamente. Se llama al abrir flightsim.to. */
  startLiveryDownloadWatch: () => Promise<void>;
  /** (v6.2.55) Abre el navegador EMBEBIDO de flightsim.to (ya arreglado el
   *  render con disable_drag_drop_handler). Inicias sesión ahí con tu cuenta,
   *  descargas y la descarga se intercepta e instala sola. */
  openLiveryBrowser: (url?: string) => Promise<void>;
  /** (19/10) flightsim.to DENTRO de Explore (webview hijo de la ventana). */
  fstoEmbedShow: (
    bounds: { x: number; y: number; width: number; height: number },
    url?: string,
  ) => Promise<void>;
  fstoEmbedBounds: (bounds: { x: number; y: number; width: number; height: number }) => Promise<void>;
  fstoEmbedHide: () => Promise<void>;
  /** (26/10) Lectura de la cuenta de flightsim.to (sin red). */
  fstoAccountStatus: () => Promise<FstoAccountStatus>;
  /** (26/10) Vuelve a leer la cuenta de flightsim.to ahora. */
  fstoAccountRefresh: () => Promise<FstoAccountStatus>;
  /** (25/10) Foto (data URL) de flightsim.to tal como se ve, para enseñarla
   *  mientras un panel o modal tapa el hueco. `null` si no se pudo. */
  fstoEmbedSnapshot: () => Promise<string | null>;
  fstoEmbedNav: (action: string) => Promise<void>;
  /** (v6.2.56) Copia una app/instalador descargado a la carpeta elegida
   *  (nunca a Community). Devuelve la ruta final. */
  saveInstallerTo: (src: string, destFolder: string) => Promise<string>;
  /** (v2.0.0) Instala perfil(es) GSX desde un archivo. Acepta
   *  `.ini`/`.py` sueltos o `.zip`/`.rar` con varios perfiles dentro.
   *  Devuelve el reporte con cuántos archivos se instalaron y cuáles
   *  se ignoraron por extensión. */
  gsxInstallProfile: (sourcePath: string) => Promise<GsxInstallReport>;
  /** (v1.1.4) Lee un archivo de texto local. Cap interno 10MB. */
  readTextFile: (path: string) => Promise<string>;
  /** (v6.2.3) URL de la foto del avión (planespotters, por matrícula). Se hace
   *  desde Rust porque la API exige un User-Agent con contacto que el webview
   *  no puede fijar. Devuelve `null` si no hay foto. */
  aircraftPhoto: (registration: string) => Promise<string | null>;
  /** (v6.2.4) Comprueba si hay update de GSX (FSDreamTeam couatl). */
  gsxCheckUpdate: () => Promise<GsxUpdateInfo>;
  /** (v6.2.4) Marca una versión de GSX como instalada (tras actualizar). */
  gsxSetInstalledVersion: (version: string) => Promise<void>;
  /** (v6.2.8) Comprueba el ciclo AIRAC vigente vs el instalado. */
  airacCheckUpdate: () => Promise<AiracUpdateInfo>;
  /** (v6.2.8) Marca un ciclo AIRAC como instalado (tras actualizar). */
  airacSetInstalledCycle: (cycle: string) => Promise<void>;
  /** (v6.2.8) Ruta del actualizador (Navigraph Hub) o null si no se halla. */
  airacUpdaterPath: () => Promise<string | null>;

  // (v2.0.0) Sincronización con Google Drive
  /** Estado actual de la integración con Google. */
  cloudGetConfig: () => Promise<CloudConfig>;
  /** Guarda el Client ID y Client Secret del OAuth client del usuario.
   *  Sin esto, Conectar fallará. */
  cloudSetCredentials: (
    clientId: string,
    clientSecret: string,
  ) => Promise<void>;
  /** Inicia el flow OAuth: abre listener loopback, devuelve la URL
   *  para que la UI la abra en el navegador. Al completarse el flow,
   *  el backend emite `cloud://oauth-completed`. */
  cloudStartOauth: () => Promise<CloudOauthStart>;
  /** Borra refresh_token + email guardados (conserva las credentials
   *  para reconectar sin re-pegarlas). */
  cloudDisconnect: () => Promise<void>;
  /** Ejecuta un sync bidireccional ahora — pull → merge → push. */
  cloudSyncNow: () => Promise<CloudSyncReport>;
  /** (v3.5.0 F3) Sube TODO el contenido local a la nube — sobreescribe
   *  el snapshot remoto con el estado actual. */
  cloudUploadAll: () => Promise<CloudUploadReport>;
  /** (v3.5.0 F3) Baja SOLO los vuelos que no existan localmente. Los
   *  existentes NO se sobreescriben. Auto-cierra ended_at=null. */
  cloudDownloadMissing: () => Promise<CloudDownloadReport>;
  /** (v2.0.2) Diagnóstico paso a paso. Prueba credenciales locales,
   *  refresh token, identidad, Drive API alcanzable, scope correcta. */
  cloudTestConnection: () => Promise<CloudTestReport>;
  /** (v3.5.0) Purga el snapshot del cloud. Borra el archivo de Drive
   *  y resetea `last_sync_at`. Los vuelos locales NO se tocan. */
  cloudPurge: () => Promise<CloudPurgeReport>;
  /** (v3.5.0) Importa el LOGBOOK.BIN de MSFS (2020 o 2024 auto-detect).
   *  Inserta vuelos en `flight_log` con `source='msfs-logbook'` y
   *  dedup por (origin, dest, source). Si no hay logbook, devuelve un
   *  reporte vacío con `sourcePath = null` para que el UI muestre
   *  "logbook no encontrado". */
  msfsLogbookImport: () => Promise<MsfsLogbookImportReport>;
  /** (F2) Importa el logbook de VAS-ACARS (Virtual Airlines System).
   *  Recorre `%LOCALAPPDATA%\VASystem\VAS-ACARS\flights\*.bin` y agrega
   *  cada vuelo nuevo (dedup por UUID = filename) al `flight_log`.
   *  V1 incluye origen + aircraft + fechas; destino queda NULL. */
  vasAcarsImport: () => Promise<VasImportReport>;
  /** (F2) Lista los `.bin` detectados sin importar — útil para
   *  mostrar "X vuelos encontrados" en UI sin invocar el import. */
  vasAcarsDetect: () => Promise<VasFlightCandidate[]>;
  /** (F2) Borra todos los vuelos de una fuente específica
   *  (ej. "vas-acars", "msfs-logbook"). NO toca SimConnect captures
   *  a menos que se le pase explícitamente. */
  deleteFlightsBySource: (source: string) => Promise<DeleteBySourceReport>;
  /** Subscribe al evento de fin de OAuth. */
  onCloudOauthCompleted: (
    cb: (event: CloudOauthCompletedEvent) => void,
  ) => Promise<() => void>;
  /** (v4.14.0 #2) Subscribe al progreso de subida/bajada cloud. El backend
   *  emite `cloud://progress` mientras transfiere el snapshot. */
  onCloudProgress: (
    cb: (event: CloudProgress) => void,
  ) => Promise<() => void>;

  // (v2.0.1) Folder sync — alternativa simple sin OAuth
  /** Estado del folder sync (path elegido, last save, archivo
   *  existe). */
  folderSyncGetConfig: () => Promise<FolderSyncConfig>;
  /** Escribe la snapshot completa a `<folder>/msfs-addons-data.json`.
   *  El folder se crea si no existe. */
  folderSyncSave: (folderPath: string) => Promise<FolderSyncSaveReport>;
  /** Lee `<folder>/msfs-addons-data.json` y mergea con la DB local. */
  folderSyncLoad: (folderPath: string) => Promise<FolderSyncLoadReport>;
  /** Olvida la carpeta configurada (sin tocar la copia en disco). */
  folderSyncClear: () => Promise<void>;

  // (v2.1.0) Drag-and-drop universal
  /** Inspecciona un archivo dropeado y devuelve la lista de items
   *  detectados (perfiles GSX, paquetes Community, etc). Crea una
   *  sesión que mantiene el tempdir hasta el commit/cancel. */
  dropInspect: (
    archivePath: string,
    password?: string | null,
  ) => Promise<DropInspection>;
  /** Instala los items seleccionados (por `sourcePath`) de la sesión. */
  dropCommit: (
    sessionId: string,
    selectedPaths: string[],
    communityPath: string | null,
  ) => Promise<DropCommitReport>;
  /** Libera la sesión sin instalar nada. */
  dropCancel: (sessionId: string) => Promise<void>;
  /** (v8.3) Guarda un item `external_content` / `external_rest` en la carpeta
   *  elegida (nunca en Community). `name` = nombre de la carpeta a crear. */
  dropSaveExternal: (
    sessionId: string,
    sourcePath: string,
    destFolder: string,
    name: string | null,
  ) => Promise<SavedExternal>;
  /** (v8.3) Abre en el Explorador: la carpeta, o la carpeta con el archivo
   *  seleccionado si `isFile`. */
  revealPath: (path: string, isFile: boolean) => Promise<void>;
  /** (v8.3) Estado del procesado de una descarga ya bajada en su job del panel
   *  de Descargas. `key`: ventana de hoster (`hoster-dl-<job>`) o id del job. */
  downloadJobStatus: (
    key: string,
    status: "processing" | "ready" | "installed" | "saved" | "failed" | "cancelled",
    message?: string | null,
    /** (02/11) Con «installed»: carpetas que quedaron en Community. */
    packages?: string[],
  ) => Promise<void>;
  /** (v4.7.0) Borra el archivo comprimido original arrastrado, tras una
   *  instalación exitosa y con confirmación del usuario. */
  deleteDroppedArchive: (archivePath: string) => Promise<void>;

  // Actualizaciones
  /** Verifica contra GitHub Releases si hay una versión mayor que la
   *  instalada. Devuelve `null` cuando estamos al día o cuando la
   *  consulta falló (offline, GitHub caído, etc.). */
  checkForUpdate: () => Promise<UpdateInfo | null>;
  /** Baja el instalador del asset indicado a `%TEMP%`, lo lanza en
   *  modo silent (`/S` NSIS · `/quiet` MSI), y cierra la app actual
   *  para que el installer pueda reemplazar los archivos en disco.
   *  Si todo va bien la app no retorna — el `exit(0)` la mata. Si
   *  falla la descarga o el spawn devuelve un error. */
  installUpdate: (assetUrl: string, autoRestart?: boolean) => Promise<void>;
  checkRollback: () => Promise<{ available: boolean; version: string; releaseUrl: string }>;
  rollbackToPrevious: () => Promise<void>;
  /** Listener del progreso de descarga del installer. Se suscribe
   *  durante `installUpdate` y se llama cada chunk con bytes
   *  descargados + total (puede ser `null` si el servidor no envió
   *  Content-Length). Devuelve unsubscribe. */
  onUpdateProgress: (
    cb: (p: { downloadedBytes: number; totalBytes: number | null }) => void,
  ) => Promise<() => void>;

  // Mapa
  /** Devuelve los addons del catálogo local con coords resolvibles.
   *  Vacío si la tabla de aeropuertos aún no se ha sincronizado o
   *  ningún addon del catálogo tiene ICAO conocido. */
  listAddonsOnMap: () => Promise<AddonOnMap[]>;
  /** Fuerza un refresco del dataset de aeropuertos. Devuelve cuántas
   *  filas quedaron en la tabla tras el fetch. */
  refreshAirportsDataset: () => Promise<number>;
  /** (v4.11.0) Resuelve nombre/ciudad/país de uno o varios ICAO. */
  lookupAirports: (icaos: string[]) => Promise<AirportBrief[]>;
  /** (06/11) Tarjeta, ajustes de MSFS, cachés y consejos de Windows. */
  contentReport: (user: string | null) => Promise<ContentReport>;
  contentApply: (user: string, stamp: string, changes: ContentChange[]) => Promise<number>;
  contentRestore: (user: string, file: string) => Promise<void>;
  optimizerReport: () => Promise<OptimizerReport>;
  /** (06/11) Vacía las cachés marcadas, por id. */
  optimizerClean: (ids: string[]) => Promise<CleanedCache[]>;
  /** (06/11) METAR del pin señalado; `null` si ese aeropuerto no publica. */
  airportMetar: (icao: string) => Promise<AirportMetar | null>;
  /** (06/11) Tipo de unos addons; `null` vuelve al detectado. */
  setAddonsUserType: (folders: string[], userType: AddonUserType | null) => Promise<void>;
  /** (06/11) Pone y quita etiquetas en unos addons. */
  editAddonsTags: (folders: string[], add: string[], remove: string[]) => Promise<void>;
  /** (24/10) Tarjeta de aeropuerto del FlightBook. */
  /** (26/10) `flightIds`: sólo esos vuelos (filtro de aerolínea). */
  airportCard: (icao: string, flightIds?: number[] | null) => Promise<AirportCardData>;
  /** (24/10) Foto del aeropuerto (ruta local en caché) o null. */
  airportPhoto: (icao: string, name: string | null) => Promise<string | null>;
  /** (26/10) Pistas y helipuertos del aeropuerto (OurAirports). */
  airportRunways: (icao: string) => Promise<AirportRunway[]>;
  /** (v4.12.0) Ruta planificada (navlog SimBrief) pegada a un vuelo. */
  flightRouteFixes: (flightId: number) => Promise<RouteFix[]>;

  // Community
  /** Escanea el folder Community + sincroniza con DB. */
  scanCommunity: () => Promise<ScanReport>;
  /** (v5.3.4) Versiones de MSFS instaladas — el splash pregunta si hay ambas. */
  getInstalledSims: () => Promise<{ has2020: boolean; has2024: boolean }>;
  /** (v6) `true` si corre en MODO SEGURO (2ª instancia sin SimConnect/cloud). */
  isSafeMode: () => Promise<boolean>;
  /** (v6) `true` si el watcher de SimConnect está activo (forzado en safe). */
  isWatcherActive: () => Promise<boolean>;
  /** (v7.4.2) Dir de datos del entorno de pruebas (`null` en la principal). */
  testEnvDataDir: () => Promise<string | null>;
  /** (v6.2.15) Árbol de procesos de SimFleet + RAM por proceso (diagnóstico). */
  diagnosticsProcessTree: () => Promise<DiagProcReport>;
  /** (v6.2.16) Actividad de los subsistemas internos (SimConnect, tracking…). */
  diagnosticsAppMetrics: () => Promise<DiagAppMetrics>;
  /** (v6.2.19) Aviones próximos a mantenimiento (>=75% en algún componente). */
  maintenanceAlerts: () => Promise<MaintAlert[]>;
  /** (v6 #1) Crea junctions NTFS de `packages` en la Community de la otra
   *  versión de MSFS (cross-link 2020 ↔ 2024). */
  crossLinkCreate: (
    otherCommunity: string,
    packages: CrossLinkPkg[],
  ) => Promise<CrossLinkResult>;
  /** (v6 #1) Oferta de cross-link emitida tras instalar un escenario doble-compat. */
  onCrossLinkOffer: (cb: (offer: CrossLinkOffer) => void) => Promise<UnlistenFn>;
  /** Lista todos los paquetes en Community (ya escaneados). */
  listCommunityPackages: () => Promise<CommunityPackage[]>;
  /** (v6.1) Liveries dentro de un pack (parsea sus aircraft.cfg). */
  packLiveries: (installPath: string) => Promise<PackLivery[]>;
  /** Devuelve las updates conocidas (compara cache vs instalado). */
  listAvailableUpdates: () => Promise<AvailableUpdate[]>;
  /** Hace barrido activo: queries por cada ICAO instalado. */
  refreshUpdatesForInstalled: () => Promise<RefreshSummary>;
  /** Borra el directorio del paquete en TODAS las Community detectadas
   *  (Steam 2020, MS Store 2020, Steam 2024, MS Store 2024) + carpetas
   *  extras (Documents\MSFS Sceneries\…) + filas de DB. Devuelve un
   *  reporte con los paths borrados, los que fallaron y cuántas filas
   *  de DB se limpiaron. */
  /** `deleteTarget`: si es un enlace, borra también su carpeta real. */
  uninstallCommunityPackage: (folderName: string, deleteTarget?: boolean) => Promise<UninstallReport>;
  /** Diagnóstico de update — devuelve el estado completo de la
   *  cadena (paquete, airport match, catalog entries, cache,
   *  bloqueador). Lo invoca el botón "Diagnosticar" del modal. */
  diagnoseUpdateForPackage: (folderName: string) => Promise<UpdateDiagnostic>;

  /** Data URL `data:image/<mime>;base64,...` con el thumbnail del
   *  paquete, o `null` si no encontró ninguno. El backend lee y
   *  encodea el archivo — evita el problema de scope del asset
   *  protocol con paths arbitrarios fuera de la carpeta de la app. */
  packageThumbnail: (folderName: string) => Promise<string | null>;

  /** (v3.0.0) Escanea liveries de PMDG en la carpeta Community.
   *  Parsea cada `aircraft.cfg` dentro de paquetes con prefijo
   *  `pmdg-aircraft-*-liveries` y devuelve título, tail number,
   *  airline y thumbnail (path absoluto). */
  listPmdgLiveries: () => Promise<PmdgLivery[]>;

  /** (v4.25.0) Enciende/apaga un paquete renombrando su layout.json.
   *  Con cascade=true propaga a los addons enlazados en el Link Map
   *  (transitivo y cycle-safe). */
  setPackageEnabled: (
    folderName: string,
    enabled: boolean,
    cascade: boolean,
  ) => Promise<ToggleReport>;
  /** (v4.25.0) Toggle masivo — Enable All / Disable All. La lista de
   *  folders define el scope exacto (el backend no decide). */
  setPackagesEnabled: (
    folderNames: string[],
    enabled: boolean,
  ) => Promise<ToggleReport>;
  /** (v4.25.0) Aristas del Link Map (auto del manifest + manuales). */
  listAddonLinks: () => Promise<AddonLink[]>;
  /** (v4.25.0) Crea una arista manual source → target. */
  addAddonLink: (sourceFolder: string, targetFolder: string) => Promise<void>;
  /** (05/11) Pone o quita la condición de un enlace manual. */
  setAddonLinkConditions: (
    sourceFolder: string,
    targetFolder: string,
    conditions: LinkConditions | null,
  ) => Promise<void>;
  /** (v4.25.0) Elimina una arista (auto o manual). */
  removeAddonLink: (
    sourceFolder: string,
    targetFolder: string,
  ) => Promise<void>;
  /** (v4.25.0) Posiciones persistidas de los nodos del Link Map. */
  listAddonNodePositions: () => Promise<AddonNodePosition[]>;
  /** (v4.25.0) Guarda posiciones tras un drag (upsert masivo). */
  saveAddonNodePositions: (positions: AddonNodePosition[]) => Promise<void>;
  /** (v5.0.0) Lee/genera el manifiesto de rendimiento (FPS) del addon.
   *  `null` si el escenario no tiene objetos opcionales detectables. */
  perfReadConfig: (
    installPath: string,
    folderName: string,
    icao: string | null,
  ) => Promise<PerfConfig | null>;
  /** (v5.0.0) Activa/desactiva una opción de rendimiento (renombra los
   *  `.bgl`↔`.bgl.off` de la opción de forma atómica). */
  perfToggleOption: (
    installPath: string,
    optionId: string,
    enable: boolean,
  ) => Promise<PerfToggleResult>;
  /** (v5.0.0) Enriquece el manifiesto con la nota "Optional Configuration"
   *  del DEV instalado. El backend resuelve la página por creator+folder. */
  perfEnrichFromSource: (
    installPath: string,
    folderName: string,
    icao: string | null,
    creator: string | null,
  ) => Promise<PerfConfig | null>;
  /** (v5.0.0) Devuelve los folderName que SÍ tienen objetos opcionales
   *  (para el badge de optimizable). Escanea el installPath → cubre
   *  escenarios locales. */
  perfListOptimizable: (
    items: { folderName: string; installPath: string }[],
  ) => Promise<string[]>;
  /** (v5.0.0) Escáner masivo: por cada aeropuerto instalado busca su
   *  página en SceneryAddons, baja la nota "Optional Configuration" y
   *  escribe la config si la tiene. Devuelve los folderName que quedaron
   *  optimizables (para sus badges). */
  perfScanAllFromSource: (
    items: {
      folderName: string;
      installPath: string;
      icao: string | null;
      creator: string | null;
    }[],
  ) => Promise<string[]>;
  /** (v4.26.0) El backend bajó imágenes nuevas de Wikipedia para
   *  aeropuertos sin thumbnail — el frontend debe invalidar su cache. */
  onThumbsUpdated: (cb: (count: number) => void) => Promise<UnlistenFn>;

  /** Scrape el changelog desde la página de detalle del addon. */
  fetchChangelog: (pageUrl: string) => Promise<Changelog>;

  // SimBrief
  getSimbriefPilotId: () => Promise<string | null>;
  setSimbriefPilotId: (pilotId: string) => Promise<void>;
  refreshSimbrief: () => Promise<SimBriefRefreshResult>;
  /** (v3.32.0 #4/#6) Briefing on-demand del OFP más reciente: METAR/TAF
   *  reales + NOTAMs. La UI lo muestra si matchea origen+destino del vuelo. */
  simbriefBriefing: () => Promise<SimBriefBriefing>;
  listSimbriefFlights: () => Promise<SimBriefFlight[]>;
  deleteSimbriefFlight: (ofpId: string) => Promise<void>;
  /** (19/10) Marca un OFP como "No es mío" (cuenta SimBrief compartida). */
  simbriefExcludeOfp: (ofpId: string) => Promise<void>;
  /** (19/10) Bloqueo de inicio con la cuenta de Windows. */
  lockInfo: () => Promise<{ helloAvailable: boolean; username: string }>;
  lockVerifyHello: (
    message: string,
  ) => Promise<"verified" | "canceled" | "unavailable" | "retriesExhausted" | "failed">;
  lockVerifyPassword: (password: string) => Promise<boolean>;
  /** (19/10) Todos los OFP de la cuenta (sólo para el rival de Crew VS). */
  listSimbriefFlightsAll: () => Promise<SimBriefFlight[]>;
  /** (v4.17.0) Link manual de OFP con doble validación de matrícula.
   *  `force=true` salta la alerta de mismatch (última confirmación). */
  linkSimbriefOfp: (
    flightId: number,
    ofpId: string,
    force?: boolean,
  ) => Promise<LinkOutcome>;

  // Dismiss de updates
  /** (v6.2.22) `latestVersion` acota el descarte a ESA versión — si sale
   *  una más nueva el aviso reaparece. */
  dismissUpdate: (folderName: string, latestVersion?: string) => Promise<void>;
  dismissAllUpdates: () => Promise<void>;
  clearDismissedUpdates: () => Promise<void>;

  // Dashboard
  getDashboardStats: () => Promise<DashboardStats>;
  getAddonHealth: () => Promise<AddonHealth>;
  healthMoveToSim: (installPath: string, targetSim: string) => Promise<string>;
  healthPruneTracked: (folderName: string) => Promise<void>;

  // Settings
  getAppSettings: () => Promise<AppSettings>;
  setAppSetting: (key: string, value: string) => Promise<void>;
  /** (v7.1) Empuja el locale ("es"/"en") al backend para sus mensajes. */
  setBackendLocale: (locale: string) => Promise<void>;
  setAutostart: (enabled: boolean) => Promise<boolean>;
  clearCaches: () => Promise<number>;
  resetSettings: () => Promise<number>;
  /** Comprime la carpeta Community en un .zip. `destPath` puede ser
   *  un directorio (la app pone el nombre con timestamp) o un .zip
   *  concreto. */
  backupCommunity: (destPath: string) => Promise<BackupResult>;
  /** Exporta el inventario a CSV / TXT / JSON. */
  exportAddons: (destPath: string, format: ExportFormat) => Promise<ExportResult>;
  /** Diálogo nativo «save as» — devuelve la ruta elegida o null si
   *  el usuario canceló. */
  pickSavePath: (defaultName: string, filters?: { name: string; extensions: string[] }[]) => Promise<string | null>;
  /** (v6.2.30 / R7) Escribe un data-URL/base64 a disco. Usado por las
   *  tarjetas compartibles y el Wrapped para guardar el PNG rasterizado. */
  saveBinaryFile: (path: string, base64: string) => Promise<void>;
  /** Diálogo nativo «select folder». */
  /** (v8.3) `title`/`defaultPath` opcionales (diálogo de guardar externo). */
  pickFolderPath: (opts?: { title?: string; defaultPath?: string }) => Promise<string | null>;
  /** (v1.1.4) Abre el file picker nativo. Devuelve la ruta o null si
   *  el usuario canceló. Acepta filtros opcionales `[{name, extensions}]`
   *  igual que `pickSavePath`. Multi=false. */
  pickFilePath: (
    filters?: { name: string; extensions: string[] }[],
  ) => Promise<string | null>;
  /** (v1.1.4) Multi-select de archivos. Util para "Importar inventario"
   *  donde el usuario puede seleccionar varios exports a la vez. */
  pickFilePaths: (
    filters?: { name: string; extensions: string[] }[],
  ) => Promise<string[]>;

  // Flight log (SimConnect)
  listFlightLog: () => Promise<FlightLogEntry[]>;
  /** Polyline real (puntos cada ~10s) de un vuelo. Lo pinta la
   *  vista detalle en el mapa de FlightBook. */
  getFlightTrack: (flightId: number) => Promise<FlightTrackPoint[]>;
  /** (v4.0.0 — P5) Track completo con telemetría extendida para el
   *  Performance modal: ALT/GS/IAS/VS, attitude (pitch/bank/g),
   *  flaps/gear/spoilers y 6 métricas × 4 engine slots. */
  getFlightTrackFull: (flightId: number) => Promise<FlightTrackFullPoint[]>;
  /** (v4.19.0) Persiste el METAR real de salida/llegada del vuelo si
   *  todavía no lo tiene (COALESCE — nunca pisa lo ya capturado). */
  saveFlightMetar: (
    flightId: number,
    metarOrigin: string | null,
    metarDest: string | null,
  ) => Promise<void>;
  /** (v4.23.0) Vuelos interrumpidos (apagón/cierre abrupto) pendientes
   *  de revisión — el modal pregunta mantener o eliminar. */
  listIncompleteFlights: () => Promise<FlightLogEntry[]>;
  /** (v4.23.0) Mantener un vuelo incompleto: pasa a completed. */
  keepPartialFlight: (id: number) => Promise<void>;
  /** (v3.26.0 P7.10) Veredicto de daños/forzado del vuelo. */
  analyzeFlightDamage: (flightId: number) => Promise<DamageReport>;
  /** Edita campos manualmente — `null` deja sin tocar la columna.
   *  Usado por el modal "Editar" del panel de detalle. */
  updateFlightLogEntry: (id: number, input: UpdateFlightInput) => Promise<void>;
  deleteFlightLogEntry: (id: number) => Promise<void>;
  /** Inserta un vuelo de prueba EBBR→LEMD para validar la UI sin
   *  necesidad de tener MSFS corriendo. No usar en producción. */
  debugSeedFlightLog: () => Promise<number>;
  /** Suscribe un callback a cambios en el flight_log (emit del
   *  watcher cuando empieza o termina un vuelo). */
  onFlightLogChange: (cb: () => void) => Promise<UnlistenFn>;
  /** Estado actual del watcher de vuelo (MSFS proceso + OFP). */
  getFlightStatus: () => Promise<FlightStatus>;
  /** Suscribe un callback a cambios en el estado de vuelo —
   *  el watcher emite `flight://current` cuando cambia. */
  onFlightStatus: (cb: (status: FlightStatus) => void) => Promise<UnlistenFn>;

  // (v3.6.0 Phase H) Scoring + Airlines
  /** Recomputa y persiste el score completo de un vuelo. */
  scoreFlight: (flightId: number) => Promise<ScoreReport>;
  /** Devuelve el score persistido (rápido — no recomputa salvo que esté
   *  vacío). Lo usa el ChecklistWidget al abrir. */
  scoreGetReport: (flightId: number) => Promise<ScoreReport>;
  /** Lista de aerolíneas distintas en el historial (chips de filter). */
  listAirlines: () => Promise<AirlineTag[]>;
  /** KPIs agregados para una aerolínea. */
  airlineKpis: (
    airlineIcao: string | null,
    airlineName: string | null,
  ) => Promise<AirlineKpis>;
  /** (v6 #2a) Analítica del Hangar — top aviones, aeropuertos, salud FPM. */
  hangarAnalytics: () => Promise<HangarAnalytics>;
  /** (26/10) Ficha de un tipo de avión, aerolínea o destinos del Hangar. */
  hangarInsight: (filter: HangarInsightFilter) => Promise<HangarInsight>;
  /** (v6.1) Economía por aerolínea — valor base, ingresos vs costes, saldo.
   *  Recalcula consumiendo los vuelos actuales (+ recibos GSX). Sin pantalla
   *  aún; el contrato queda listo para cuando se construya la UI. */
  airlineEconomy: () => Promise<AirlineLedger[]>;
  /** (v6.1) Serie temporal del saldo de una aerolínea (gráfica del detalle). */
  airlineBalanceHistory: (key: string) => Promise<BalancePoint[]>;
  /** (v8.3 · Etapa 6.1) Dónde está un avión (último aterrizaje o traslado). */
  aircraftLocation: (registration: string) => Promise<AircraftLocation>;
  /** (v8.3) Costo y duración de un traslado entre dos aeropuertos. */
  ferryQuote: (fromIcao: string, toIcao: string, model?: string | null) => Promise<FerryQuote>;
  /** (v8.3) Pide un traslado del avión a `toIcao` (se cobra a su aerolínea). */
  ferryRequest: (registration: string, toIcao: string, model?: string | null) => Promise<Ferry>;
  /** (v8.3) Cancela un traslado pedido que aún no llegó (no se cobra). */
  ferryCancel: (id: number) => Promise<void>;
  /** (v8.3 · 6.2d) Reserva el avión: al aterrizar queda para el usuario. */
  aircraftReserve: (registration: string) => Promise<Reservation>;
  /** (v8.3 · 6.2d) Cancela una reserva activa. */
  aircraftReservationCancel: (id: number) => Promise<void>;
  /** (v8.3 · Etapa 6.2a) Estado de los vuelos reales de OpenSky. */
  openskyStatus: () => Promise<OpenSkyStatus>;
  /** (v8.3) Baja ya las ventanas de OpenSky pendientes. */
  openskySyncNow: () => Promise<OpenSkySyncReport>;
  /** (v8.3) Prueba y guarda el código de activación de las claves de OpenSky. */
  openskySetActivation: (code: string) => Promise<OpenSkyStatus>;
  /** (v8.3 · Etapa 6.2b) Flota real de una aerolínea (por ICAO). */
  airlineFleet: (airlineIcao: string) => Promise<AirlineFleet>;
  /** (v6.1) Política de gestión de una aerolínea (mantenimiento + servicios). */
  airlinePolicy: (key: string) => Promise<AirlinePolicy>;
  /** (v6.1) Guarda la política y recalcula el ledger. */
  setAirlinePolicy: (key: string, policy: AirlinePolicy) => Promise<void>;
  /** (v6.1) Mantenimiento de la flota de una aerolínea (desgaste por avión). */
  airlineFleetMaintenance: (key: string) => Promise<AircraftMaint[]>;
  /** (v6.1) Mantenimiento de UNA matrícula (Hangar → silueta, misma data). */
  aircraftMaintenance: (registration: string) => Promise<AircraftMaint | null>;
  /** (v6.1) Historial de mantenimiento real de una matrícula. */
  aircraftMaintenanceHistory: (registration: string) => Promise<MaintRecord[]>;
  /** (v6.1) Hace un servicio a una aeronave (resetea componente + cobra según nivel). */
  serviceAircraft: (registration: string, component: string, airlineKey: string) => Promise<void>;
  /** (v6 #2a) Perfil del piloto + nivel/XP. */
  pilotProfile: () => Promise<PilotProfile>;
  /** (v6 #2b) Config de grabación de Best Landings. */
  recordingConfig: () => Promise<RecordingConfig>;
  /** (v6 #2b) Estado del motor de grabación (integrado, sin descargas). */
  recordingEngineStatus: () => Promise<EngineStatus>;
  /** (v6 #2b) Emite un evento OSD de prueba (sin volar). */
  osdTest: () => Promise<void>;
  /** (v6 #2b) Log desde la ventana OSD (diagnóstico). */
  osdDebug: (msg: string) => Promise<void>;
  /** (v6.2.5) Muestra el OSD y lo fuerza al tope del z-order (sobre el sim). */
  osdShowTopmost: () => Promise<void>;
  /** (v6 #2b) Graba un clip de prueba de `durationS` segundos. */
  recordingTestClip: (durationS: number) => Promise<LandingClip>;
  /** (v6 #2b) Lista los clips de aterrizaje guardados. */
  listLandingClips: () => Promise<LandingClip[]>;
  /** (v6 #2b) Marca/desmarca un clip como favorito. */
  setLandingFavorite: (id: string, favorite: boolean) => Promise<void>;
  /** (v6 #2b) Borra un clip (archivo + manifiesto). */
  deleteLandingClip: (id: string) => Promise<void>;
  /** (16/11) Miniatura del clip (la que da Windows), `data:` URL o null. */
  landingClipThumbnail: (id: string) => Promise<string | null>;
  /** Eventos emitidos por el watcher al auto-puntuar un vuelo. */
  onScoreDone: (cb: (report: ScoreReport) => void) => Promise<UnlistenFn>;
  onScoreUploadSuccess: (cb: (report: unknown) => void) => Promise<UnlistenFn>;
  onScoreUploadError: (
    cb: (err: { flightId: number; error: string }) => void,
  ) => Promise<UnlistenFn>;
}

const realApi: Api = {
  listSources: () => invoke<SourceDescriptor[]>("list_sources"),
  skyboundSetCredentials: (username, password) =>
    invoke<void>("skybound_set_credentials", { username, password }),
  skyboundStatus: () =>
    invoke<{ hasCredentials: boolean; loggedIn: boolean }>("skybound_status"),
  gsxRemoteStatus: () =>
    invoke("gsx_remote_status"),
  search: (query, sourceId, kind) => invoke<Addon[]>("search", { query, sourceId, kind: kind ?? null }),
  browseSource: (sourceId, page, kind) =>
    invoke<BrowsePage>("browse_source", { sourceId, page, kind: kind ?? null }),
  catalogAddon: (addonId) => invoke<Addon[]>("catalog_addon", { addonId }),
  // `tauri-plugin-opener` reemplaza al viejo `plugin-shell` para
  // abrir paths y URLs. Diferencia clave: `openPath` invoca al
  // shell del sistema (Explorer en Windows, Finder en macOS) sin
  // exigir que el path esté declarado en `tauri.conf.json` —
  // `plugin-shell.open` rechazaba paths que no machearan el scope
  // y por eso "Abrir carpeta" fallaba en silencio para los addons
  // instalados.
  openExternal: (url) => openUrl(url),
  openLocalPath: (path) => openPath(path),

  listDownloads: () => invoke<DownloadJob[]>("list_downloads"),
  startDownload: ({ addonId, addonTitle, source, method, addonSimulator, replaces }) =>
    invoke<DownloadJob>("start_download", {
      addonId,
      addonTitle,
      source,
      method,
      addonSimulator: addonSimulator ?? "",
      replaces: replaces ?? null,
    }),
  cancelDownload: (id) => invoke<void>("cancel_download", { id }),
  pauseDownload: (id) => invoke<void>("pause_download", { id }),
  resumeDownload: (id) => invoke<void>("resume_download", { id }),
  clearDownload: (id) => invoke<void>("clear_download", { id }),
  onDownloadUpdate: (cb) =>
    listen<DownloadJob>("download://update", (event) => cb(event.payload)),

  communityFolder: () => invoke<CommunityInfo | null>("community_folder"),
  async installFromFile() {
    // Import dinámico: el plugin no existe en modo demo (browser puro)
    // y no queremos que ese build falle por una dep ausente.
    const { open } = await import("@tauri-apps/plugin-dialog");
    const selected = await open({
      multiple: false,
      directory: false,
      title: "Selecciona un archivo .zip/.rar/.7z",
      filters: [
        { name: "Archivos comprimidos", extensions: ["zip", "rar", "7z"] },
      ],
    });
    if (selected === null) return null;
    // El plugin devuelve `string | string[]` — `multiple:false` ya
    // garantiza el primer caso, pero aplastamos por seguridad.
    const path = Array.isArray(selected) ? selected[0] : selected;
    if (!path) return null;
    return invoke<InstallResult>("install_archive", {
      archivePath: path,
      communityPath: null,
    });
  },
  listInstalled: () => invoke<InstalledAddon[]>("list_installed"),
  forgetInstall: (id) => invoke<void>("forget_install", { id }),

  gsxLookup: (icao) => invoke<GsxProfile[]>("gsx_lookup", { icao }),
  gsxListInstalledIcaos: () => invoke<string[]>("gsx_list_installed_icaos"),
  gsxLocalProfiles: () => invoke<GsxLocalProfile[]>("gsx_local_profiles"),
  simAirports: () => invoke<SimAirport[]>("sim_airports"),
  techlogStatus: () => invoke<TechLogAppStatus[]>("techlog_status"),
  techlogAircraft: (registration) =>
    invoke<TechLogAircraft | null>("techlog_aircraft", { registration }),
  techlogManagedRegistrations: () => invoke<string[]>("techlog_managed_registrations"),
  mxAircraft: (registration, title) =>
    invoke<TechLogAircraft | null>("mx_aircraft", { registration, title: title ?? null }),
  mxAction: (request) => invoke<TechLogActionResult>("mx_action", { request }),
  mxFlight: (flightId) => invoke<TechLogFlight | null>("mx_flight", { flightId }),
  mxGetWearRates: () => invoke<[number, number]>("mx_get_wear_rates"),
  mxSetWearRates: (life, cabin) => invoke<void>("mx_set_wear_rates", { life, cabin }),
  mxFailuresStatus: () => invoke<MxFailuresStatus>("mx_failures_status"),
  mxFailuresSetEnabled: (enabled) => invoke<void>("mx_failures_set_enabled", { enabled }),
  adrenalinStatus: () => invoke<AdrenalinStatus>("adrenalin_status"),
  adrenalinRuns: (limit) => invoke<AdrenalinRun[]>("adrenalin_runs", { limit: limit ?? null }),
  adrenalinSetEnabled: (enabled) => invoke<void>("adrenalin_set_enabled", { enabled }),
  adrenalinRunNow: () => invoke<AdrenalinRun>("adrenalin_run_now"),
  adrenalinSaveProfile: () => invoke<[boolean, AdrenalinLine[]]>("adrenalin_save_profile"),
  adrenalinRemoveOldTask: () => invoke<boolean>("adrenalin_remove_old_task"),
  adrenalinGrantPermission: () => invoke<boolean>("adrenalin_grant_permission"),
  adrenalinRevokePermission: () => invoke<boolean>("adrenalin_revoke_permission"),
  pmdgEula: () => invoke<PmdgEula | null>("pmdg_eula"),
  pmdgEulaAccept: () => invoke<void>("pmdg_eula_accept"),
  techlogAction: (request) => invoke<TechLogActionResult>("techlog_action", { request }),
  techlogPending: (registration) => invoke<TechLogPendingOrder[]>("techlog_pending", { registration }),
  techlogCancelPending: (id) => invoke<void>("techlog_cancel_pending", { id }),
  techlogLaunch: (source) => invoke<boolean>("techlog_launch", { source }),
  techlogCabin: (registration) => invoke<TechLogCabin | null>("techlog_cabin", { registration }),
  techlogReadings: (registration) => invoke<TechLogReadings | null>("techlog_readings", { registration }),
  techlogCabinSet: (registration, control, value) =>
    invoke<TechLogActionResult>("techlog_cabin_set", { registration, control, value }),
  techlogFlight: (registration, startedAt, endedAt) =>
    invoke<TechLogFlight | null>("techlog_flight", { registration, startedAt, endedAt }),
  techlogCockpit: (registration) => invoke<TechLogCockpitPage>("techlog_cockpit", { registration }),
  techlogCockpitAction: (request) => invoke<TechLogActionResult>("techlog_cockpit_action", { request }),
  techlogCabinPlan: (registration) => invoke<TechLogCabinPage>("techlog_cabin_plan", { registration }),
  techlogSeatInfo: (registration) => invoke<TechLogSeatInfo | null>("techlog_seat_info", { registration }),
  techlogFlights: (registration, limit) =>
    invoke<TechLogFlightsPage | null>("techlog_flights", { registration, limit: limit ?? null }),
  techlogFlightDetail: (registration, flightId) =>
    invoke<TechLogFlightDetail | null>("techlog_flight_detail", { registration, flightId }),
  techlogFlightSave: (registration, flightId, kind, path) =>
    invoke<void>("techlog_flight_save", { registration, flightId, kind, path }),
  techlogFlightDelete: (registration, flightId) =>
    invoke<TechLogActionResult>("techlog_flight_delete", { registration, flightId }),
  launchSequences: () => invoke<LaunchSequence[]>("launch_sequences"),
  launchSequenceSave: (sequence) => invoke<LaunchSequence[]>("launch_sequence_save", { sequence }),
  launchSequenceDelete: (id) => invoke<LaunchSequence[]>("launch_sequence_delete", { id }),
  launchDetectedApps: () => invoke<LaunchDetectedApp[]>("launch_detected_apps"),
  launchSimInfo: () => invoke<LaunchSimInfo>("launch_sim_info"),
  launchRun: (sequenceId, testAll, changes) =>
    invoke<LaunchRun>("launch_run", { sequenceId, testAll, changes: changes ?? null }),
  dispatchState: () => invoke<DispatchState>("dispatch_state"),
  dispatchSetMode: (mode, setId) => invoke<void>("dispatch_set_mode", { mode, setId }),
  dispatchSetKeep: (folder, keep) => invoke<string[]>("dispatch_set_keep", { folder, keep }),
  dispatchLiveries: () => invoke<LiveryEntry[]>("dispatch_liveries"),
  dispatchSetAlternate: (on) => invoke<void>("dispatch_set_alternate", { on }),
  dispatchSetScenery: (icao, folder, ignored) =>
    invoke<SceneryChoice[]>("dispatch_set_scenery", { icao, folder, ignored }),
  dispatchSetTrip: (trip) => invoke<DispatchTrip | null>("dispatch_set_trip", { trip }),
  addonDocs: () => invoke<AddonDoc[]>("addon_docs"),
  addonDocPreview: (path) => invoke<AddonDocPreview>("addon_doc_preview", { path }),
  addonSetRating: (folder, stars) => invoke<void>("addon_set_rating", { folder, stars }),
  dispatchApply: (changes) => invoke<DispatchApplyReport>("dispatch_apply", { changes }),
  contentSetSave: (name) => invoke<DispatchState>("content_set_save", { name }),
  contentSetUpdate: (id) => invoke<DispatchState>("content_set_update", { id }),
  contentSetRename: (id, name) => invoke<DispatchState>("content_set_rename", { id, name }),
  contentSetDelete: (id) => invoke<DispatchState>("content_set_delete", { id }),
  launchStatus: () => invoke<LaunchRun | null>("launch_status"),
  launchCancel: () => invoke<void>("launch_cancel"),
  launchSkipWait: () => invoke<void>("launch_skip_wait"),
  launchTestStep: (step) => invoke<"opened" | "already">("launch_test_step", { step }),
  launchScriptsPending: (steps) => invoke<LaunchScriptPermission[]>("launch_scripts_pending", { steps }),
  launchScriptsApprove: (hashes) => invoke<void>("launch_scripts_approve", { hashes }),
  gsxAirportParkings: (icao) =>
    invoke<GsxAirportParkings | null>("gsx_airport_parkings", { icao }),
  gsxCheckProfileUpdates: () =>
    invoke<GsxProfileUpdate[]>("gsx_check_profile_updates"),
  gsxAckUpdate: (icao) => invoke<void>("gsx_ack_update", { icao }),
  flightsimCheckUpdates: () =>
    invoke<FlightsimUpdate[]>("flightsim_check_updates"),
  flightsimAckUpdate: (folderName) =>
    invoke<void>("flightsim_ack_update", { folderName }),
  listAchievements: () => invoke<AchievementProgress[]>("list_achievements"),
  flightsimDownloadMeta: (path) =>
    invoke<FlightsimMeta | null>("flightsim_download_meta", { path }),
  communityTargets: () => invoke<CommunityTargets>("community_targets"),
  startLiveryDownloadWatch: () => invoke<void>("start_livery_download_watch"),
  openLiveryBrowser: (url) => invoke<void>("open_livery_browser", { url: url ?? null }),
  fstoEmbedShow: (bounds, url) =>
    invoke<void>("fsto_embed_show", { bounds, url: url ?? null }),
  fstoEmbedBounds: (bounds) => invoke<void>("fsto_embed_bounds", { bounds }),
  fstoEmbedHide: () => invoke<void>("fsto_embed_hide"),
  fstoAccountStatus: () => invoke<FstoAccountStatus>("fsto_account_status"),
  fstoAccountRefresh: () => invoke<FstoAccountStatus>("fsto_account_refresh"),
  fstoEmbedSnapshot: () => invoke<string | null>("fsto_embed_snapshot"),
  fstoEmbedNav: (action) => invoke<void>("fsto_embed_nav", { action }),
  saveInstallerTo: (src, destFolder) =>
    invoke<string>("save_installer_to", { src, destFolder }),
  gsxInstallProfile: (sourcePath) =>
    invoke<GsxInstallReport>("gsx_install_profile", { sourcePath }),
  readTextFile: (path) => invoke<string>("read_text_file", { path }),
  aircraftPhoto: (registration) =>
    invoke<string | null>("aircraft_photo", { registration }),
  gsxCheckUpdate: () => invoke<GsxUpdateInfo>("gsx_check_update"),
  gsxSetInstalledVersion: (version) =>
    invoke<void>("gsx_set_installed_version", { version }),
  airacCheckUpdate: () => invoke<AiracUpdateInfo>("airac_check_update"),
  airacSetInstalledCycle: (cycle) =>
    invoke<void>("airac_set_installed_cycle", { cycle }),
  airacUpdaterPath: () => invoke<string | null>("airac_updater_path"),
  cloudGetConfig: () => invoke<CloudConfig>("cloud_get_config"),
  cloudSetCredentials: (clientId, clientSecret) =>
    invoke<void>("cloud_set_credentials", { clientId, clientSecret }),
  cloudStartOauth: () => invoke<CloudOauthStart>("cloud_start_oauth"),
  cloudDisconnect: () => invoke<void>("cloud_disconnect"),
  cloudSyncNow: () => invoke<CloudSyncReport>("cloud_sync_now"),
  cloudUploadAll: () => invoke<CloudUploadReport>("cloud_upload_all"),
  cloudDownloadMissing: () =>
    invoke<CloudDownloadReport>("cloud_download_missing"),
  cloudTestConnection: () =>
    invoke<CloudTestReport>("cloud_test_connection"),
  cloudPurge: () => invoke<CloudPurgeReport>("cloud_purge"),
  msfsLogbookImport: () =>
    invoke<MsfsLogbookImportReport>("msfs_logbook_import"),
  vasAcarsImport: () => invoke<VasImportReport>("vas_acars_import"),
  vasAcarsDetect: () => invoke<VasFlightCandidate[]>("vas_acars_detect"),
  deleteFlightsBySource: (source) =>
    invoke<DeleteBySourceReport>("delete_flights_by_source", { source }),
  async onCloudOauthCompleted(cb) {
    const { listen } = await import("@tauri-apps/api/event");
    return await listen<CloudOauthCompletedEvent>(
      "cloud://oauth-completed",
      (e) => cb(e.payload),
    );
  },
  async onCloudProgress(cb) {
    const { listen } = await import("@tauri-apps/api/event");
    return await listen<CloudProgress>("cloud://progress", (e) =>
      cb(e.payload),
    );
  },
  folderSyncGetConfig: () =>
    invoke<FolderSyncConfig>("folder_sync_get_config"),
  folderSyncSave: (folderPath) =>
    invoke<FolderSyncSaveReport>("folder_sync_save", { folderPath }),
  folderSyncLoad: (folderPath) =>
    invoke<FolderSyncLoadReport>("folder_sync_load", { folderPath }),
  folderSyncClear: () => invoke<void>("folder_sync_clear"),
  dropInspect: (archivePath, password) =>
    invoke<DropInspection>("drop_inspect", {
      archivePath,
      password: password ?? null,
    }),
  dropCommit: (sessionId, selectedPaths, communityPath) =>
    invoke<DropCommitReport>("drop_commit", {
      sessionId,
      selectedPaths,
      communityPath,
    }),
  dropCancel: (sessionId) => invoke<void>("drop_cancel", { sessionId }),
  dropSaveExternal: (sessionId, sourcePath, destFolder, name) =>
    invoke<SavedExternal>("drop_save_external", { sessionId, sourcePath, destFolder, name }),
  revealPath: (path, isFile) => (isFile ? revealItemInDir(path) : openPath(path)),
  downloadJobStatus: (key, status, message, packages) =>
    invoke<void>("download_job_status", { key, status, message: message ?? null, packages: packages ?? null }),
  deleteDroppedArchive: (archivePath) =>
    invoke<void>("delete_dropped_archive", { archivePath }),

  // (v7.4.2) Cuatro componentes consultan esto (splash, banner, badge de la
  // titlebar y campanita) y dos lo repiten cada 15 min + en cada `focus` →
  // en los logs cada chequeo salía DOBLE y alternar sim↔app gastaba el cupo
  // de la API de GitHub (60 req/h sin auth). Compartimos la misma promesa
  // durante 60 s: una sola petición real por ráfaga.
  checkForUpdate: (() => {
    let last: { at: number; p: Promise<UpdateInfo | null> } | null = null;
    return () => {
      const now = Date.now();
      if (last && now - last.at < 60_000) return last.p;
      const p = invoke<UpdateInfo | null>("check_for_update");
      last = { at: now, p };
      // Un fallo no se cachea: el siguiente intento vuelve a consultar.
      p.catch(() => {
        if (last?.p === p) last = null;
      });
      return p;
    };
  })(),
  installUpdate: (assetUrl, autoRestart) =>
    invoke<void>("install_update", { assetUrl, autoRestart: autoRestart ?? true }),
  checkRollback: () =>
    invoke<{ available: boolean; version: string; releaseUrl: string }>("check_rollback"),
  rollbackToPrevious: () => invoke<void>("rollback_to_previous"),
  onUpdateProgress: async (cb) => {
    // Lazy-import del evento — los entornos non-Tauri (vitest, demo
    // mode) no traen `@tauri-apps/api/event` con un canal real.
    const { listen } = await import("@tauri-apps/api/event");
    const unlisten = await listen<{
      downloadedBytes: number;
      totalBytes: number | null;
    }>("updater://progress", (e) => cb(e.payload));
    return () => unlisten();
  },

  listAddonsOnMap: () => invoke<AddonOnMap[]>("list_addons_on_map"),
  refreshAirportsDataset: () => invoke<number>("refresh_airports_dataset"),
  contentReport: (user) => invoke<ContentReport>("content_report", { user }),
  contentApply: (user, stamp, changes) => invoke<number>("content_apply", { user, stamp, changes }),
  contentRestore: (user, file) => invoke<void>("content_restore", { user, file }),
  optimizerReport: () => invoke<OptimizerReport>("optimizer_report"),
  optimizerClean: (ids) => invoke<CleanedCache[]>("optimizer_clean", { ids }),
  airportMetar: (icao) => invoke<AirportMetar | null>("airport_metar", { icao }),
  setAddonsUserType: (folders, userType) => invoke<void>("set_addons_user_type", { folders, userType }),
  editAddonsTags: (folders, add, remove) => invoke<void>("edit_addons_tags", { folders, add, remove }),
  lookupAirports: (icaos: string[]) =>
    invoke<AirportBrief[]>("lookup_airports", { icaos }),
  airportCard: (icao: string, flightIds?: number[] | null) =>
    invoke<AirportCardData>("airport_card", { icao, flightIds: flightIds ?? null }),
  airportPhoto: (icao: string, name: string | null) =>
    invoke<string | null>("airport_photo", { icao, name }),
  airportRunways: (icao: string) => invoke<AirportRunway[]>("airport_runways", { icao }),
  flightRouteFixes: (flightId: number) =>
    invoke<RouteFix[]>("flight_route_fixes", { flightId }),

  scanCommunity: () => invoke<ScanReport>("scan_community", { communityPath: null }),
  getInstalledSims: () =>
    invoke<{ has2020: boolean; has2024: boolean }>("get_installed_sims"),
  isSafeMode: () => invoke<boolean>("is_safe_mode"),
  isWatcherActive: () => invoke<boolean>("is_watcher_active"),
  testEnvDataDir: () => invoke<string | null>("test_env_data_dir"),
  diagnosticsProcessTree: () =>
    invoke<DiagProcReport>("diagnostics_process_tree"),
  diagnosticsAppMetrics: () =>
    invoke<DiagAppMetrics>("diagnostics_app_metrics"),
  maintenanceAlerts: () => invoke<MaintAlert[]>("maintenance_alerts"),
  crossLinkCreate: (otherCommunity, packages) =>
    invoke<CrossLinkResult>("cross_link_create", { otherCommunity, packages }),
  onCrossLinkOffer: (cb) =>
    listen<CrossLinkOffer>("cross-link://offer", (e) => cb(e.payload)),
  listCommunityPackages: () =>
    invoke<CommunityPackage[]>("list_community_packages"),
  packLiveries: (installPath) =>
    invoke<PackLivery[]>("pack_liveries", { installPath }),
  listAvailableUpdates: () => invoke<AvailableUpdate[]>("list_available_updates"),
  refreshUpdatesForInstalled: () =>
    invoke<RefreshSummary>("refresh_updates_for_installed"),
  uninstallCommunityPackage: (folderName, deleteTarget) =>
    invoke<UninstallReport>("uninstall_community_package", { folderName, deleteTarget: deleteTarget ?? false }),
  diagnoseUpdateForPackage: (folderName) =>
    invoke<UpdateDiagnostic>("diagnose_update_for_package", { folderName }),
  packageThumbnail: (folderName) =>
    invoke<string | null>("package_thumbnail", { folderName }),
  listPmdgLiveries: () =>
    invoke<PmdgLivery[]>("list_pmdg_liveries", { communityPath: null }),
  setPackageEnabled: (folderName, enabled, cascade) =>
    invoke<ToggleReport>("set_package_enabled", {
      folderName,
      enabled,
      cascade,
    }),
  setPackagesEnabled: (folderNames, enabled) =>
    invoke<ToggleReport>("set_packages_enabled", { folderNames, enabled }),
  listAddonLinks: () => invoke<AddonLink[]>("list_addon_links"),
  addAddonLink: (sourceFolder, targetFolder) =>
    invoke<void>("add_addon_link", { sourceFolder, targetFolder }),
  setAddonLinkConditions: (sourceFolder, targetFolder, conditions) =>
    invoke<void>("set_addon_link_conditions", { sourceFolder, targetFolder, conditions }),
  removeAddonLink: (sourceFolder, targetFolder) =>
    invoke<void>("remove_addon_link", { sourceFolder, targetFolder }),
  listAddonNodePositions: () =>
    invoke<AddonNodePosition[]>("list_addon_node_positions"),
  saveAddonNodePositions: (positions) =>
    invoke<void>("save_addon_node_positions", { positions }),
  perfReadConfig: (installPath, folderName, icao) =>
    invoke<PerfConfig | null>("perf_read_config", {
      installPath,
      folderName,
      icao: icao ?? null,
    }),
  perfToggleOption: (installPath, optionId, enable) =>
    invoke<PerfToggleResult>("perf_toggle_option", {
      installPath,
      optionId,
      enable,
    }),
  perfEnrichFromSource: (installPath, folderName, icao, creator) =>
    invoke<PerfConfig | null>("perf_enrich_from_source", {
      installPath,
      folderName,
      icao: icao ?? null,
      creator: creator ?? null,
    }),
  perfListOptimizable: (items) =>
    invoke<string[]>("perf_list_optimizable", { items }),
  perfScanAllFromSource: (items) =>
    invoke<string[]>("perf_scan_all_from_source", { items }),
  onThumbsUpdated: (cb) =>
    listen<number>("thumbs://updated", (e) => cb(e.payload)),
  fetchChangelog: (pageUrl) =>
    invoke<Changelog>("fetch_changelog", { pageUrl }),

  getSimbriefPilotId: () => invoke<string | null>("get_simbrief_pilot_id"),
  setSimbriefPilotId: (pilotId) =>
    invoke<void>("set_simbrief_pilot_id", { pilotId }),
  refreshSimbrief: () => invoke<SimBriefRefreshResult>("refresh_simbrief"),
  simbriefBriefing: () => invoke<SimBriefBriefing>("simbrief_briefing"),
  listSimbriefFlights: () => invoke<SimBriefFlight[]>("list_simbrief_flights"),
  deleteSimbriefFlight: (ofpId) =>
    invoke<void>("delete_simbrief_flight", { ofpId }),
  simbriefExcludeOfp: (ofpId) =>
    invoke<void>("simbrief_exclude_ofp", { ofpId }),
  lockInfo: () =>
    invoke<{ helloAvailable: boolean; username: string }>("lock_info"),
  lockVerifyHello: (message) =>
    invoke<"verified" | "canceled" | "unavailable" | "retriesExhausted" | "failed">(
      "lock_verify_hello",
      { message },
    ),
  lockVerifyPassword: (password) =>
    invoke<boolean>("lock_verify_password", { password }),
  listSimbriefFlightsAll: () =>
    invoke<SimBriefFlight[]>("list_simbrief_flights_all"),
  linkSimbriefOfp: (flightId, ofpId, force) =>
    invoke<LinkOutcome>("link_simbrief_ofp", {
      flightId,
      ofpId,
      force: force ?? false,
    }),

  dismissUpdate: (folderName, latestVersion) =>
    invoke<void>("dismiss_update", { folderName, latestVersion }),
  dismissAllUpdates: () => invoke<void>("dismiss_all_updates"),
  clearDismissedUpdates: () => invoke<void>("clear_dismissed_updates"),

  getDashboardStats: () => invoke<DashboardStats>("get_dashboard_stats"),
  getAddonHealth: () => invoke<AddonHealth>("get_addon_health"),
  healthMoveToSim: (installPath, targetSim) =>
    invoke<string>("health_move_to_sim", { installPath, targetSim }),
  healthPruneTracked: (folderName) =>
    invoke<void>("health_prune_tracked", { folderName }),

  listFlightLog: () => invoke<FlightLogEntry[]>("list_flight_log"),
  getFlightTrack: (flightId) =>
    invoke<FlightTrackPoint[]>("get_flight_track", { flightId }),
  getFlightTrackFull: (flightId) =>
    invoke<FlightTrackFullPoint[]>("get_flight_track_full", { flightId }),
  saveFlightMetar: (flightId, metarOrigin, metarDest) =>
    invoke<void>("save_flight_metar", { flightId, metarOrigin, metarDest }),
  listIncompleteFlights: () =>
    invoke<FlightLogEntry[]>("list_incomplete_flights"),
  keepPartialFlight: (id) => invoke<void>("keep_partial_flight", { id }),
  analyzeFlightDamage: (flightId) =>
    invoke<DamageReport>("analyze_flight_damage", { flightId }),
  updateFlightLogEntry: (id, input) =>
    invoke<void>("update_flight_log_entry", { id, input }),
  deleteFlightLogEntry: (id) => invoke<void>("delete_flight_log_entry", { id }),
  debugSeedFlightLog: () => invoke<number>("debug_seed_flight_log"),
  onFlightLogChange: (cb) => listen<unknown>("flightlog://changed", () => cb()),
  getFlightStatus: () => invoke<FlightStatus>("get_flight_status"),
  onFlightStatus: (cb) =>
    listen<FlightStatus>("flight://current", (event) => cb(event.payload)),

  // (v3.6.0 Phase H) Scoring + Airlines
  scoreFlight: (flightId) =>
    invoke<ScoreReport>("score_flight", { flightId }),
  scoreGetReport: (flightId) =>
    invoke<ScoreReport>("score_get_report", { flightId }),
  listAirlines: () => invoke<AirlineTag[]>("list_airlines"),
  airlineKpis: (airlineIcao, airlineName) =>
    invoke<AirlineKpis>("airline_kpis", { airlineIcao, airlineName }),
  hangarAnalytics: () => invoke<HangarAnalytics>("hangar_analytics"),
  hangarInsight: (filter) => invoke<HangarInsight>("hangar_insight", { filter }),
  airlineEconomy: () => invoke<AirlineLedger[]>("airline_economy"),
  airlineBalanceHistory: (key) =>
    invoke<BalancePoint[]>("airline_balance_history", { key }),
  aircraftLocation: (registration) =>
    invoke<AircraftLocation>("aircraft_location", { registration }),
  ferryQuote: (fromIcao, toIcao, model) =>
    invoke<FerryQuote>("ferry_quote", { fromIcao, toIcao, model: model ?? null }),
  ferryRequest: (registration, toIcao, model) =>
    invoke<Ferry>("ferry_request", { registration, toIcao, model: model ?? null }),
  ferryCancel: (id) => invoke<void>("ferry_cancel", { id }),
  aircraftReserve: (registration) => invoke<Reservation>("aircraft_reserve", { registration }),
  aircraftReservationCancel: (id) => invoke<void>("aircraft_reservation_cancel", { id }),
  openskyStatus: () => invoke<OpenSkyStatus>("opensky_status"),
  openskySyncNow: () => invoke<OpenSkySyncReport>("opensky_sync_now"),
  openskySetActivation: (code) => invoke<OpenSkyStatus>("opensky_set_activation", { code }),
  airlineFleet: (airlineIcao) => invoke<AirlineFleet>("airline_fleet", { airlineIcao }),
  airlinePolicy: (key) => invoke<AirlinePolicy>("airline_policy", { key }),
  setAirlinePolicy: (key, policy) =>
    invoke<void>("set_airline_policy", { key, policy }),
  airlineFleetMaintenance: (key) =>
    invoke<AircraftMaint[]>("airline_fleet_maintenance", { key }),
  aircraftMaintenance: (registration) =>
    invoke<AircraftMaint | null>("aircraft_maintenance", { registration }),
  aircraftMaintenanceHistory: (registration) =>
    invoke<MaintRecord[]>("aircraft_maintenance_history", { registration }),
  serviceAircraft: (registration, component, airlineKey) =>
    invoke<void>("service_aircraft", { registration, component, airlineKey }),
  pilotProfile: () => invoke<PilotProfile>("pilot_profile"),
  recordingConfig: () => invoke<RecordingConfig>("recording_config"),
  recordingEngineStatus: () =>
    invoke<EngineStatus>("recording_engine_status"),
  osdTest: () => invoke<void>("osd_test"),
  osdDebug: (msg) => invoke<void>("osd_debug", { msg }),
  osdShowTopmost: () => invoke<void>("osd_show_topmost"),
  recordingTestClip: (durationS) =>
    invoke<LandingClip>("recording_test_clip", { durationS }),
  listLandingClips: () => invoke<LandingClip[]>("list_landing_clips"),
  setLandingFavorite: (id, favorite) =>
    invoke<void>("set_landing_favorite", { id, favorite }),
  deleteLandingClip: (id) => invoke<void>("delete_landing_clip", { id }),
  landingClipThumbnail: (id) => invoke<string | null>("landing_clip_thumbnail", { id }),
  onScoreDone: (cb) =>
    listen<ScoreReport>("score:done", (event) => cb(event.payload)),
  onScoreUploadSuccess: (cb) =>
    listen<unknown>("score:upload:success", (event) => cb(event.payload)),
  onScoreUploadError: (cb) =>
    listen<{ flightId: number; error: string }>(
      "score:upload:error",
      (event) => cb(event.payload),
    ),

  getAppSettings: () => invoke<AppSettings>("get_app_settings"),
  setAppSetting: (key, value) => invoke<void>("set_app_setting", { key, value }),
  setBackendLocale: (locale) => invoke<void>("set_backend_locale", { locale }),
  setAutostart: (enabled) => invoke<boolean>("set_autostart", { enabled }),
  clearCaches: () => invoke<number>("clear_caches"),
  resetSettings: () => invoke<number>("reset_settings"),

  backupCommunity: (destPath) =>
    invoke<BackupResult>("backup_community", { destPath }),
  exportAddons: (destPath, format) =>
    invoke<ExportResult>("export_addons", { destPath, format }),
  async pickSavePath(defaultName, filters) {
    const { save } = await import("@tauri-apps/plugin-dialog");
    const path = await save({ defaultPath: defaultName, filters });
    return typeof path === "string" ? path : null;
  },
  saveBinaryFile: (path, base64) =>
    invoke<void>("save_binary_file", { path, base64 }),
  async pickFolderPath(opts) {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const result = await open({
      multiple: false,
      directory: true,
      title: opts?.title,
      defaultPath: opts?.defaultPath,
    });
    if (result === null) return null;
    return typeof result === "string" ? result : null;
  },
  async pickFilePath(filters) {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const result = await open({ multiple: false, directory: false, filters });
    if (result === null) return null;
    return typeof result === "string" ? result : null;
  },
  async pickFilePaths(filters) {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const result = await open({ multiple: true, directory: false, filters });
    if (result === null) return [];
    return Array.isArray(result) ? result : [result];
  },
};

// ---------------------------------------------------------------------------
// Demo mode — used only when the app runs in a plain browser (no Tauri bridge).
// Lets us iterate on the UI without compiling the Rust backend.
// ---------------------------------------------------------------------------

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

// (02/11) Demo de la secuencia de arranque.
const demoLaunchApps: LaunchDetectedApp[] = [
  { key: "activesky", name: "Active Sky FS", target: "B:\\Program Files\\HiFi\\AS_FS\\AS_FS.exe", args: "", process: [], open: "normal", wait: "seconds", waitSeconds: 2, close: "exit" },
  { key: "navigraph-simlink", name: "Navigraph Simlink", target: "B:\\Program Files\\Navigraph\\Simlink\\NavigraphSimlink.exe", args: "", process: [], open: "minimized", wait: "seconds", waitSeconds: 2, close: "stay" },
  { key: "sayintentions", name: "SayIntentions.AI", target: "C:\\Program Files\\SayIntentions.AI\\SayIntentionsUpdater3.exe", args: "", process: ["SayIntentionsAI.exe"], open: "normal", wait: "loaded", waitSeconds: 0, close: "exit" },
  { key: "vpilot", name: "vPilot", target: "C:\\vPilot\\vPilot.exe", args: "", process: [], open: "normal", wait: "loaded", waitSeconds: 0, close: "exit" },
];
const demoStep = (a: LaunchDetectedApp, id: string): LaunchStep => ({ id, kind: "app", name: a.name, target: a.target, args: a.args, process: a.process, open: a.open, wait: a.wait, waitSeconds: a.waitSeconds, close: a.close });
let demoDispatch: DispatchState = {
  mode: "just",
  setId: null,
  keep: [],
  sets: [],
  pendingRestore: null,
  useAlternate: true,
  trip: null,
  sceneryChoices: [],
  activeSet: null,
};

let demoLaunchSequences: LaunchSequence[] = [
  {
    id: 1,
    name: "Fenix A320",
    aircraft: ["A319", "A320", "A20N", "A321", "A21N"],
    isDefault: false,
    steps: [
      demoStep(demoLaunchApps[0], "d1"),
      demoStep(demoLaunchApps[1], "d2"),
      { id: "d3", kind: "sim", name: "MSFS", target: "", args: "", process: [], open: "normal", wait: "seconds", waitSeconds: 3, close: "stay" },
      demoStep(demoLaunchApps[2], "d4"),
      { id: "d5", kind: "web", name: "simbrief.com", target: "https://www.simbrief.com/home/", args: "", process: [], open: "normal", wait: "seconds", waitSeconds: 0, close: "stay" },
    ],
  },
  {
    id: 2,
    name: "Por defecto",
    aircraft: [],
    isDefault: true,
    steps: [
      demoStep(demoLaunchApps[0], "e1"),
      { id: "e2", kind: "sim", name: "MSFS", target: "", args: "", process: [], open: "normal", wait: "seconds", waitSeconds: 3, close: "stay" },
    ],
  },
];


const demoAddons: Addon[] = [
  {
    id: "demo-ltfj",
    source: "sceneryaddons",
    title: "SceneryTR Design – LTFJ Sabiha Gokcen International Airport v1.0.4",
    developer: "SceneryTR Design",
    name: "LTFJ Sabiha Gokcen International Airport",
    version: "1.0.4",
    icao: "LTFJ",
    simulator: "MSFS 2020",
    pageUrl: "https://sceneryaddons.org/",
    downloadMethods: [
      { kind: "torrent", name: "Torrent Download", url: "#" },
      { kind: "mirror",  name: "Mirror #1",        url: "#" },
    ],
    imageUrl: null,
    releasedAt: null,
  },
  {
    id: "demo-rksi",
    source: "sceneryaddons",
    title: "SiamFlight – RKSI Incheon International Airport v0.9.7",
    developer: "SiamFlight",
    name: "RKSI Incheon International Airport",
    version: "0.9.7",
    icao: "RKSI",
    simulator: "MSFS 2020/2024",
    pageUrl: "https://sceneryaddons.org/",
    downloadMethods: [
      { kind: "torrent", name: "Torrent Download", url: "#" },
      { kind: "mirror",  name: "Mirror #1",        url: "#" },
      { kind: "mirror",  name: "Mirror #2",        url: "#" },
    ],
    imageUrl: null,
    releasedAt: null,
  },
  {
    id: "demo-vtsy",
    source: "sceneryaddons",
    title: "Simman – VTSY Betong International Airport v1.1.0",
    developer: "Simman",
    name: "VTSY Betong International Airport",
    version: "1.1.0",
    icao: "VTSY",
    simulator: "MSFS 2020",
    pageUrl: "https://sceneryaddons.org/",
    downloadMethods: [
      { kind: "torrent", name: "Torrent Download", url: "#" },
    ],
    imageUrl: null,
    releasedAt: null,
  },
  {
    id: "demo-kjfk",
    source: "sceneryaddons",
    title: "FlyTampa – KJFK New York John F. Kennedy International Airport v1.2.0",
    developer: "FlyTampa",
    name: "KJFK New York John F. Kennedy International Airport",
    version: "1.2.0",
    icao: "KJFK",
    simulator: "MSFS 2020/2024",
    pageUrl: "https://sceneryaddons.org/",
    downloadMethods: [
      { kind: "torrent", name: "Torrent Download", url: "#" },
      { kind: "mirror",  name: "Mirror #1",        url: "#" },
    ],
    imageUrl: null,
    releasedAt: null,
  },
  {
    id: "demo-simplaza-leib",
    source: "simplaza",
    title: "Iniscene – LEIB Ibiza Airport v2.0.1",
    developer: "Iniscene",
    name: "LEIB Ibiza Airport",
    version: "2.0.1",
    icao: "LEIB",
    simulator: "MSFS 2020",
    pageUrl: "https://simplaza.org/",
    downloadMethods: [
      { kind: "direct", name: "Direct Download", url: "#" },
    ],
    imageUrl: null,
    releasedAt: null,
  },
  {
    id: "demo-aerohub-utility",
    source: "aerohub",
    title: "Sample Utility",
    developer: "Demo",
    name: "Sample Utility",
    version: "1.0.0",
    icao: null,
    simulator: "MSFS 2020/2024",
    pageUrl: "https://aerohub.st/",
    downloadMethods: [
      { kind: "mirror", name: "Download for 2024 · VaultDrop", url: "#" },
      { kind: "mirror", name: "Download for 2020 · VaultDrop", url: "#" },
    ],
    imageUrl: null,
    releasedAt: null,
    notes: "Installation:\n1. Extract to your location of choice.\n2. Run Setup.exe\n3. Enjoy!",
  },
];

type DemoListener = (job: DownloadJob) => void;
const demoJobs = new Map<string, DownloadJob>();
const demoListeners = new Set<DemoListener>();
/** (v6.1) Políticas de aerolínea en memoria para el modo demo (navegador). */
const demoPolicies = new Map<string, AirlinePolicy>();

function demoEmit(job: DownloadJob) {
  demoJobs.set(job.id, job);
  demoListeners.forEach((cb) => cb(job));
}

const demoApi: Api = {
  async listSources() {
    await sleep(100);
    return [
      { id: "sceneryaddons", name: "SceneryAddons", homeUrl: "https://sceneryaddons.org" },
      { id: "simplaza",      name: "Simplaza",      homeUrl: "https://simplaza.org" },
      { id: "aerohub",       name: "AeroHub",       homeUrl: "https://aerohub.st" },
    ];
  },
  async skyboundSetCredentials() {},
  async skyboundStatus() {
    return { hasCredentials: false, loggedIn: false };
  },
  async gsxRemoteStatus() {
    return { connected: false, host: null, status: null, percent: null, raw: null };
  },
  async browseSource(sourceId, page) {
    await sleep(250);
    return {
      addons: demoAddons.filter((a) => a.source === sourceId).slice(0, 6),
      page,
      hasMore: page < 3,
    };
  },
  async search(query, sourceId) {
    await sleep(350);
    const q = query.trim().toLowerCase();
    return demoAddons
      .filter((a) => a.source === sourceId)
      .filter(
        (a) =>
          !q ||
          a.name.toLowerCase().includes(q) ||
          (a.icao?.toLowerCase().includes(q) ?? false) ||
          (a.developer?.toLowerCase().includes(q) ?? false),
      );
  },
  async catalogAddon(addonId) {
    await sleep(300);
    const hit = demoAddons.find((a) => a.id === addonId);
    return hit ? [hit] : demoAddons.slice(0, 1);
  },
  async openExternal(url) {
    window.open(url, "_blank", "noopener,noreferrer");
  },
  async openLocalPath(path) {
    // En modo demo no hay sistema de archivos al que abrir; lo
    // logueamos para que sea obvio durante el desarrollo de UI.
    console.info("[demo] openLocalPath:", path);
  },

  async listDownloads() {
    return [...demoJobs.values()].sort((a, b) => b.createdAt.localeCompare(a.createdAt));
  },
  async startDownload({ addonId, addonTitle, source, method }) {
    const id = crypto.randomUUID();
    const base: DownloadJob = {
      id,
      addonId,
      addonTitle,
      source,
      methodKind: method.kind,
      methodName: method.name,
      url: method.url,
      phase: "queued",
      bytesTotal: 0,
      bytesDone: 0,
      speedBps: 0,
      etaSeconds: null,
      message: null,
      error: null,
      installPath: null,
      createdAt: new Date().toISOString(),
      imageUrl: null,
      pausable: method.kind === "torrent",
      resumable: method.kind === "torrent",
    };
    demoEmit(base);
    await sleep(100);
    if (method.kind === "torrent") {
      demoEmit({
        ...base,
        phase: "error",
        error: "Torrent downloads are coming in the next update.",
      });
    } else {
      demoEmit({
        ...base,
        phase: "completed",
        message: "Opened in your browser (demo).",
      });
    }
    return demoJobs.get(id)!;
  },
  async cancelDownload(id) {
    const j = demoJobs.get(id);
    if (j && j.phase !== "completed") demoEmit({ ...j, phase: "cancelled", message: "Cancelled" });
  },
  async pauseDownload(id) {
    const j = demoJobs.get(id);
    if (j && j.phase === "downloading") {
      demoEmit({ ...j, phase: "paused", message: "Paused", speedBps: 0, etaSeconds: null });
    }
  },
  async resumeDownload(id) {
    const j = demoJobs.get(id);
    if (j && j.phase === "paused") {
      demoEmit({ ...j, phase: "downloading", message: null });
    }
  },
  async clearDownload(id) {
    demoJobs.delete(id);
    // Surface a synthetic "__removed__" update so the store can reconcile.
    demoListeners.forEach((cb) =>
      cb({
        id,
        addonId: "",
        addonTitle: "",
        source: "",
        methodKind: "mirror",
        methodName: "",
        url: "",
        phase: "cancelled",
        bytesTotal: 0,
        bytesDone: 0,
        speedBps: 0,
        etaSeconds: null,
        message: "__removed__",
        error: null,
        installPath: null,
        createdAt: "",
        imageUrl: null,
        pausable: false,
        resumable: false,
      }),
    );
  },
  async onDownloadUpdate(cb) {
    demoListeners.add(cb);
    return async () => {
      demoListeners.delete(cb);
    };
  },

  async communityFolder() {
    return null;
  },
  async installFromFile() {
    // Sin diálogo nativo — devolvemos un resultado simulado para que
    // la UI pueda probar el camino feliz.
    await sleep(400);
    return {
      packages: [
        {
          name: "demo-package",
          installPath: "C:/Demo/Community/demo-package",
          sizeBytes: 12_345_678,
        },
      ],
      totalBytes: 12_345_678,
      installerPayload: null,
      ptpPayload: null,
    };
  },
  async listInstalled() {
    return [];
  },
  async forgetInstall() {
    // no-op en demo
  },

  async gsxLookup(icao) {
    // En modo demo simulamos que sólo LFPG y KJFK tienen perfil GSX
    // — alcanza para validar las dos ramas (badge sí / badge no) en
    // el navegador sin tocar la red.
    await sleep(150);
    const upper = icao.trim().toUpperCase();
    if (upper === "LFPG") {
      return [
        {
          id: 1,
          title: "GSX Profile - Asobo LFPG Paris-Charles de Gaulle",
          link: "https://flightsim.to/file/1/",
          thumbnail: null,
          authorName: "DemoAuthor",
          simulator: "MSFS2024",
        },
      ];
    }
    if (upper === "KJFK") {
      return [
        {
          id: 2,
          title: "GSX Profile - FlyTampa KJFK",
          link: "https://flightsim.to/file/2/",
          thumbnail: null,
          authorName: "DemoAuthor",
          simulator: "MSFS2020",
        },
      ];
    }
    return [];
  },
  async gsxLocalProfiles() {
    return [];
  },
  async simAirports() {
    return [];
  },
  async gsxListInstalledIcaos() {
    return [];
  },
  // (19/10) Demo: un avión de ejemplo con TechLog (N321US) para ver el panel.
  async techlogStatus() {
    return [
      { source: "fenix", appName: "Fenix TechLog", installed: true, running: true, tabletUrl: "http://localhost:7733/", airframes: 1 },
      { source: "pmdg", appName: "PMDG TechLog", installed: false, running: false, tabletUrl: "http://localhost:7755/", airframes: 0 },
    ] as TechLogAppStatus[];
  },
  async techlogAircraft(registration) {
    if (registration.replace(/[^A-Za-z0-9]/g, "").toUpperCase() !== "N321US") return null;
    return demoTechLogAircraft();
  },
  async techlogManagedRegistrations() {
    return ["N321US"];
  },
  // (19/10) Demo: el resto de aviones usa el Tech Log de SimFleet.
  async mxAircraft(registration) {
    const a = demoTechLogAircraft();
    return {
      ...a,
      source: "simfleet",
      appName: "SimFleet Tech Log",
      tabletUrl: "",
      registration: registration.replace(/[^A-Za-z0-9]/g, "").toUpperCase(),
      variant: "777-300ER",
      engine: "GE90",
      dispatch: { status: "GO_MEL", reasons: ["1 item(s) deferred under the MEL"] },
      defects: a.defects.filter((d) => d.status === "Deferred"),
    };
  },
  async mxAction() {
    return { ok: true, message: "Demo: en la app real esto lo registra SimFleet." };
  },
  async mxFlight(flightId: number) {
    // (26/10) Demo: registro del Tech Log de SimFleet de un vuelo.
    return {
      source: "simfleet", appName: "SimFleet Tech Log", flightId, status: "Completed", score: 88, scoreNotes: [],
      summary: "Normal flight. Usual wear.",
      events: [{ phase: "Landing", kind: "landing", severity: "Caution", text: "Firm landing: -412 fpm" }],
      wear: [{ item: "Brakes", amount: 1.2, unit: "%" }, { item: "Tyres", amount: 0.8, unit: "%" }],
      dispatchViolation: false,
    } as TechLogFlight;
  },
  async mxGetWearRates() {
    return [3, 2] as [number, number];
  },
  async mxSetWearRates() {},
  async mxFailuresStatus() {
    return { enabled: true, state: "idle", registration: null, applied: [], detail: null, pmdgEula: null } as MxFailuresStatus;
  },
  async mxFailuresSetEnabled() {},
  async adrenalinStatus() {
    return {
      installed: false,
      enabled: true,
      running: false,
      mode: "real",
      oldTask: false,
      canFix: false,
      skippedAt: null,
      skipped: null,
      quietDays: null,
      idleDays: 7,
      fixDir: null,
      profiles: [],
    } as AdrenalinStatus;
  },
  async adrenalinRuns() {
    return [] as AdrenalinRun[];
  },
  async adrenalinSetEnabled() {},
  async adrenalinRunNow(): Promise<AdrenalinRun> {
    throw new Error("Solo en la app de escritorio");
  },
  async adrenalinSaveProfile(): Promise<[boolean, AdrenalinLine[]]> {
    return [false, []];
  },
  async adrenalinRemoveOldTask() {
    return false;
  },
  async adrenalinGrantPermission() {
    return false;
  },
  async adrenalinRevokePermission() {
    return false;
  },
  async pmdgEula() {
    return null;
  },
  async pmdgEulaAccept() {},
  // (20/10) Demo: sin TechLog de verdad, las órdenes quedan en cola.
  async techlogAction(request) {
    const reg = request.registration.replace(/[^A-Za-z0-9]/g, "").toUpperCase();
    demoTlQueue.push({
      id: demoTlQueue.length + 1,
      source: "fenix",
      registration: reg,
      action: request.action,
      label: request.label ?? null,
      createdAt: new Date().toISOString(),
    });
    return { ok: true, queued: true, message: "sim_closed" };
  },
  async techlogPending(registration) {
    const reg = registration.replace(/[^A-Za-z0-9]/g, "").toUpperCase();
    return demoTlQueue.filter((o) => o.registration === reg);
  },
  async techlogCancelPending(id) {
    const i = demoTlQueue.findIndex((o) => o.id === id);
    if (i >= 0) demoTlQueue.splice(i, 1);
  },
  async techlogLaunch() {
    return false;
  },
  // (23/10) Demo: cabina de ejemplo para ver el panel sin el sim.
  async techlogCabin() {
    return { ...demoCabin, values: { ...demoCabin.values } };
  },
  async techlogReadings() {
    const g = (name: string, items: [string, number | null, string, number][]) => ({
      name,
      items: items.map(([label, value, unit, digits]) => ({ label, value, unit, digits })),
    });
    return {
      live: true,
      groups: [
        g("Aceite de motor", [["Cantidad 1", 17.2, "qt", 1], ["Cantidad 2", 16.8, "qt", 1], ["Presión 1", 42, "psi", 0], ["Presión 2", 41, "psi", 0], ["Temperatura 1", 88, "°C", 0], ["Temperatura 2", 90, "°C", 0]]),
        g("Motores", [["Vibración 1", 0.6, "", 1], ["Vibración 2", 0.7, "", 1], ["Límite N1 ascenso", 89.1, "%", 1], ["Límite N1 TOGA", 95.4, "%", 1], ["Límite N1 FLEX", 91.0, "%", 1]]),
        g("Hidráulica", [["Presión verde", 3008, "psi", 0], ["Presión azul", 2995, "psi", 0], ["Presión amarilla", 3011, "psi", 0], ["Cantidad verde", 14.1, "L", 1], ["Cantidad azul", 6.4, "L", 1], ["Cantidad amarilla", 12.3, "L", 1]]),
        g("Eléctrico y aire", [["Batería 1", 25.9, "V", 1], ["Batería 2", 26.1, "V", 1], ["Presión de cabina", 14.69, "psi", 2], ["Diferencial de cabina", 0, "psi", 2], ["Aire de cabina de mando", 22, "°C", 0]]),
      ],
    };
  },
  async techlogCabinSet(_registration, control, value) {
    if (control === "lights") demoCabin.lights = value as TechLogCabinLights;
    else demoCabin.values.cabWaterPreselect = Number(value);
    return { ok: true, message: "Demo." };
  },
  async techlogFlight() {
    return null;
  },
  // (01/11) Demo: sin TechLog, las pantallas nuevas dicen que está cerrado.
  async techlogCockpit() {
    return { state: "closed", source: "fenix", activeRegistration: null, cockpit: null } as TechLogCockpitPage;
  },
  async techlogCockpitAction() {
    return { ok: false, message: "Demo." };
  },
  async techlogCabinPlan() {
    return { state: "closed", source: "fenix", activeRegistration: null, savedAt: null, plan: null } as TechLogCabinPage;
  },
  async techlogSeatInfo() {
    return null;
  },
  async techlogFlights() {
    return null;
  },
  async techlogFlightDetail() {
    return null;
  },
  async techlogFlightSave() {},
  async techlogFlightDelete() {
    return { ok: false, message: "Demo." };
  },
  // (02/11) Demo: secuencias en memoria; «Lanzar» no abre nada.
  async launchSequences() {
    return demoLaunchSequences;
  },
  async launchSequenceSave(sequence) {
    const id = sequence.id || Math.max(0, ...demoLaunchSequences.map((s) => s.id)) + 1;
    const saved = { ...sequence, id };
    demoLaunchSequences = [
      ...demoLaunchSequences
        .filter((s) => s.id !== id)
        .map((s) => ({
          ...s,
          isDefault: saved.isDefault ? false : s.isDefault,
          aircraft: s.aircraft.filter((a) => !saved.aircraft.includes(a)),
        })),
      saved,
    ].sort((a, b) => a.id - b.id);
    return demoLaunchSequences;
  },
  async launchSequenceDelete(id) {
    demoLaunchSequences = demoLaunchSequences.filter((s) => s.id !== id);
    return demoLaunchSequences;
  },
  async launchDetectedApps() {
    return demoLaunchApps;
  },
  async launchSimInfo() {
    return { available: true, label: "MSFS 2024 (Steam)", running: false, testEnv: false };
  },
  async launchRun(sequenceId, testAll) {
    const seq = demoLaunchSequences.find((s) => s.id === sequenceId);
    if (!seq) throw new Error("not_found");
    return {
      runId: 1,
      sequenceId,
      name: seq.name,
      testAll,
      state: "done",
      current: null,
      steps: seq.steps.map((s) => ({
        id: s.id,
        name: s.name,
        kind: s.kind,
        status: testAll && s.kind === "sim" ? "skipped" : "opened",
        wait: s.wait,
        waitUntilMs: null,
        error: null,
      })),
      closing: [],
    };
  },
  // (03/11) Demo: modos y conjuntos en memoria; no se toca ningún addon.
  async dispatchState() {
    return demoDispatch;
  },
  async dispatchSetMode(mode, setId) {
    demoDispatch = { ...demoDispatch, mode, setId };
  },
  async dispatchSetKeep(folder, keep) {
    const rest = demoDispatch.keep.filter((f) => f !== folder);
    demoDispatch = { ...demoDispatch, keep: keep ? [...rest, folder] : rest };
    return demoDispatch.keep;
  },
  async dispatchLiveries() {
    return [];
  },
  async dispatchSetScenery(icao, folder, ignored) {
    const rest = demoDispatch.sceneryChoices.filter((c) => c.icao !== icao);
    const sceneryChoices = folder || ignored ? [...rest, { icao, folder, ignored }] : rest;
    demoDispatch = { ...demoDispatch, sceneryChoices };
    return sceneryChoices;
  },
  async dispatchSetAlternate(on) {
    demoDispatch = { ...demoDispatch, useAlternate: on };
  },
  async dispatchSetTrip(trip) {
    demoDispatch = { ...demoDispatch, trip };
    return trip;
  },
  async addonDocPreview() {
    return { kind: "external" as const, text: null };
  },
  async addonDocs() {
    return [];
  },
  async addonSetRating() {},
  async dispatchApply(changes) {
    return { enabled: changes.on, disabled: changes.off, failed: [], pendingRestore: null };
  },
  async contentSetSave(name) {
    const packages = await demoApi.listCommunityPackages();
    const now = new Date().toISOString().slice(0, 19).replace("T", " ");
    const item: ContentSet = {
      id: Math.max(0, ...demoDispatch.sets.map((s) => s.id)) + 1,
      name: name.trim(),
      kind: "user",
      enabled: packages.filter((p) => p.enabled !== false).map((p) => p.folderName),
      known: packages.map((p) => p.folderName),
      createdAt: now,
      updatedAt: now,
    };
    demoDispatch = { ...demoDispatch, sets: [item, ...demoDispatch.sets] };
    return demoDispatch;
  },
  async contentSetUpdate() {
    return demoDispatch;
  },
  async contentSetRename(id, name) {
    demoDispatch = {
      ...demoDispatch,
      sets: demoDispatch.sets.map((s) => (s.id === id ? { ...s, name: name.trim() } : s)),
    };
    return demoDispatch;
  },
  async contentSetDelete(id) {
    demoDispatch = { ...demoDispatch, sets: demoDispatch.sets.filter((s) => s.id !== id) };
    return demoDispatch;
  },
  async launchStatus() {
    return null;
  },
  async launchCancel() {},
  async launchSkipWait() {},
  async launchScriptsPending() {
    return [];
  },
  async launchScriptsApprove() {},
  async launchTestStep() {
    return "opened";
  },
  async gsxAirportParkings(icao: string) {
    // (26/10) Demo: unos gates con `airlinecodes` (ICAO, IATA y handling).
    const at = (i: number): [number, number] => [51.1315 + i * 0.0006, -114.0106 + i * 0.0004];
    const gate = (name: string, i: number, airlines: string[], kind: GsxParking["kind"] = "gate") => {
      const [lat, lon] = at(i);
      return { name, lat, lon, kind, airlines };
    };
    return {
      icao,
      fileName: "cyyc-demo.ini",
      parkings: [
        gate("A1", 0, ["ACA", "MENZ", "SWISSPORT"]),
        gate("A2", 1, ["ACA", "SWISSPORT"]),
        gate("A3", 2, ["WS"]),
        gate("B1", 3, []),
        gate("B2", 4, []),
        gate("Gate 40", 5, []),
        gate("Cargo 1", 6, ["FDX", "UPS"], "cargo"),
      ],
    } as GsxAirportParkings;
  },
  async gsxCheckProfileUpdates() {
    return [];
  },
  async gsxAckUpdate() {},
  async flightsimCheckUpdates() {
    return [];
  },
  async flightsimAckUpdate() {},
  async listAchievements() {
    return [];
  },
  async flightsimDownloadMeta() {
    return null;
  },
  async communityTargets() {
    return {
      currentIs2024: false,
      has2020: false,
      has2024: false,
      folder2020: null,
      folder2024: null,
    };
  },
  async startLiveryDownloadWatch() {
    return;
  },
  async fstoEmbedShow() {},
  async fstoEmbedBounds() {},
  async fstoEmbedHide() {},
  async fstoAccountStatus() {
    return { loggedIn: null, checkedAt: null, updates: 0 };
  },
  async fstoAccountRefresh() {
    return { loggedIn: null, checkedAt: null, updates: 0 };
  },
  async fstoEmbedSnapshot() {
    return null;
  },
  async fstoEmbedNav() {},
  async openLiveryBrowser(_url) {
    return;
  },
  async saveInstallerTo(_src, _destFolder) {
    return "";
  },
  async gsxInstallProfile(_sourcePath) {
    return {
      archiveKind: "single",
      installedFiles: [],
      skippedFiles: [],
    };
  },
  async readTextFile(_path) {
    throw new Error("readTextFile no disponible en modo demo");
  },
  async cloudGetConfig() {
    return {
      connected: false,
      hasCredentials: false,
      sessionExpired: false,
      userEmail: null,
      lastSyncAt: null,
    };
  },
  async cloudSetCredentials() {
    /* no-op demo */
  },
  async cloudStartOauth() {
    return {
      authUrl: "https://accounts.google.com/o/oauth2/v2/auth",
      redirectUri: "http://127.0.0.1:0/",
      port: 0,
    };
  },
  async cloudDisconnect() {
    /* no-op demo */
  },
  async cloudSyncNow() {
    return {
      uploadedFlights: 0,
      uploadedTracks: 0,
      uploadedSettings: 0,
      downloadedFlights: 0,
      downloadedTracks: 0,
      downloadedSettings: 0,
    };
  },
  async cloudUploadAll() {
    return { uploadedFlights: 0, uploadedTracks: 0, uploadedSettings: 0 };
  },
  async cloudDownloadMissing() {
    return {
      cloudFlights: 0,
      newFlights: 0,
      skippedExisting: 0,
      newTracks: 0,
      newSettings: 0,
      deletedFlights: 0,
      ledgerChanges: 0,
    };
  },
  async cloudTestConnection() {
    return {
      overallOk: false,
      steps: [
        {
          name: "Modo demo",
          ok: false,
          detail: "No disponible fuera de Tauri.",
        },
      ],
      hint: null,
    };
  },
  async cloudPurge() {
    return {
      deletedFlights: 0,
      deletedTracks: 0,
      deletedSettings: 0,
      fileDeleted: false,
    };
  },
  async msfsLogbookImport() {
    return {
      sourcePath: null,
      sim: null,
      candidatesFound: 0,
      importedCount: 0,
      skippedDuplicates: 0,
    };
  },
  async vasAcarsImport() {
    return {
      sourceDir: null,
      candidatesFound: 0,
      importedCount: 0,
      updatedCount: 0,
      skippedDuplicates: 0,
      skippedInvalid: 0,
    };
  },
  async vasAcarsDetect() {
    return [];
  },
  async deleteFlightsBySource() {
    return { flightsDeleted: 0, tracksDeleted: 0 };
  },
  async onCloudOauthCompleted() {
    return () => {
      /* no-op */
    };
  },
  async onCloudProgress() {
    return () => {
      /* no-op */
    };
  },
  async folderSyncGetConfig() {
    return {
      folderPath: null,
      lastSyncAt: null,
      folderExists: false,
      dataFileExists: false,
    };
  },
  async folderSyncSave(folderPath) {
    return {
      outputPath: `${folderPath}/msfs-addons-data.json`,
      bytesWritten: 0,
      flights: 0,
      tracks: 0,
      settings: 0,
    };
  },
  async folderSyncLoad(folderPath) {
    return {
      sourcePath: `${folderPath}/msfs-addons-data.json`,
      bytesRead: 0,
      restoredFlights: 0,
      restoredTracks: 0,
      restoredSettings: 0,
    };
  },
  async folderSyncClear() {
    /* no-op demo */
  },
  async dropInspect(archivePath) {
    return {
      sessionId: "demo",
      archivePath,
      items: [],
      isSingle: false,
    };
  },
  async dropCommit() {
    return { installedGsx: [], installedPackages: [], installedConfigs: [], errors: [] };
  },
  async dropCancel() {
    /* no-op demo */
  },
  async dropSaveExternal(_sessionId, _sourcePath, destFolder, name) {
    return { path: `${destFolder}/${name ?? "SimFleet"}`, isFile: false };
  },
  async revealPath(path) {
    console.info("[demo] revealPath:", path);
  },
  async downloadJobStatus() {
    /* no-op demo */
  },
  async deleteDroppedArchive() {
    /* no-op demo */
  },

  async checkForUpdate() {
    // En modo demo simulamos siempre que hay una versión nueva — así
    // se puede iterar sobre el banner sin levantar la app real.
    await sleep(120);
    return {
      currentVersion: "0.1.0",
      latestVersion: "0.2.0",
      releaseUrl: "https://github.com/Daniiel18/msfs-addons-browser/releases/latest",
      assetUrl: null,
      notesMarkdown:
        "## What's new\n\n- **GSX integration**: badge en cada resultado con perfil disponible.\n- **World map**: vista de mundo con clustering verde.\n- Fix de varios crashes al cancelar torrents.\n",
      publishedAt: new Date().toISOString(),
    };
  },
  async installUpdate() {
    console.info("[demo] installUpdate llamado (no-op)");
  },
  async checkRollback() {
    return { available: true, version: "v8.4.1", releaseUrl: "" };
  },
  async rollbackToPrevious() {
    console.info("[demo] rollbackToPrevious llamado (no-op)");
  },
  async onUpdateProgress() {
    // En demo no llega ningún evento, sólo devolvemos un unsubscribe
    // vacío para que el caller pueda hacer cleanup sin chequeos extra.
    return async () => {};
  },

  async listAddonsOnMap() {
    await sleep(150);
    // Coordenadas reales para validar la vista de mapa en el navegador
    // sin tocar el backend. Cuatro aeropuertos repartidos por el mundo.
    return [
      {
        addonId: "demo-ltfj",
        source: "sceneryaddons",
        title: "LTFJ Sabiha Gokcen",
        icao: "LTFJ",
        airportName: "Sabiha Gökçen International Airport",
        latitude: 40.898602,
        longitude: 29.30920029,
      },
      {
        addonId: "demo-rksi",
        source: "sceneryaddons",
        title: "RKSI Incheon",
        icao: "RKSI",
        airportName: "Incheon International Airport",
        latitude: 37.46907,
        longitude: 126.45049,
      },
      {
        addonId: "demo-kjfk",
        source: "sceneryaddons",
        title: "KJFK New York JFK",
        icao: "KJFK",
        airportName: "John F Kennedy International Airport",
        latitude: 40.63980103,
        longitude: -73.77890015,
      },
      {
        addonId: "demo-leib",
        source: "simplaza",
        title: "LEIB Ibiza",
        icao: "LEIB",
        airportName: "Ibiza Airport",
        latitude: 38.872898,
        longitude: 1.37312,
      },
    ];
  },
  async refreshAirportsDataset() {
    await sleep(300);
    return 4;
  },
  async contentReport() {
    return {
      users: [],
      user: null,
      stamp: null,
      simRunning: false,
      unknownFormat: false,
      packages: [],
      community: 0,
      drift: [],
      backups: [],
    };
  },
  async contentApply() {
    return 0;
  },
  async contentRestore() {},
  async optimizerReport() {
    return { gpus: [], sim: null, caches: [], windows: [], simRunning: false };
  },
  async optimizerClean() {
    return [];
  },
  async airportMetar() {
    return null;
  },
  async setAddonsUserType() {},
  async editAddonsTags() {},
  async lookupAirports(icaos: string[]) {
    await sleep(50);
    const demo: Record<string, AirportBrief> = {
      RJTT: { icao: "RJTT", name: "Tokyo Haneda International Airport", municipality: "Tokyo", isoCountry: "JP" },
      RKSI: { icao: "RKSI", name: "Incheon International Airport", municipality: "Seoul", isoCountry: "KR" },
    };
    return icaos.map((i) => demo[i]).filter(Boolean) as AirportBrief[];
  },
  async airportCard(icao: string) {
    await sleep(80);
    return {
      icao,
      name: "Calgary International Airport",
      municipality: "Calgary",
      isoCountry: "CA",
      latitude: 51.1315,
      longitude: -114.0106,
      departures: 18,
      arrivals: 17,
      paxBoarded: 1702,
      paxDisembarked: 1512,
      money: [
        { group: "catering", usd: 1245 },
        { group: "boarding", usd: 6410 },
        { group: "ground", usd: 2520 },
        { group: "fuel", usd: 312 },
        { group: "landing", usd: 2100 },
      ],
      moneyTotal: 12587,
      bestFpm: -87,
      avgFpm: -212,
      landingsMeasured: 12,
      bestLandingAt: "2026-10-23T18:00:00Z",
      parked: ["C-GORP"],
      topGate: "17",
      topGateCount: 6,
      topRoute: "CYYC→CYYZ",
      topRouteCount: 5,
      lastVisitAt: "2026-10-23T18:00:00Z",
      lastVisitLabel: "WJA168",
    };
  },
  async airportPhoto() {
    return null;
  },
  async airportRunways() {
    return [
      { ident: "17L/35R", lengthFt: 14000, lengthM: 4267, widthM: 61, surface: "CON", lighted: true, helipad: false, le: [51.1521, -113.9993], he: [51.1137, -113.9993] },
      { ident: "08/26", lengthFt: 6200, lengthM: 1890, widthM: 61, surface: "ASP", lighted: true, helipad: false, le: [51.1101, -114.0372], he: [51.1137, -114.0110] },
    ] as AirportRunway[];
  },
  async flightRouteFixes() {
    await sleep(20);
    return [];
  },

  async scanCommunity() {
    await sleep(250);
    return {
      packages: demoCommunity,
      skippedNoManifest: 0,
      skippedInvalidManifest: 0,
      communityPath: "D:/MSFS/Community (demo)",
    };
  },
  async getInstalledSims() {
    return { has2020: false, has2024: false };
  },
  async isSafeMode() {
    return false;
  },
  async isWatcherActive() {
    return true;
  },
  async testEnvDataDir() {
    return null;
  },
  async diagnosticsProcessTree() {
    return { totalBytes: 0, count: 0, processes: [] };
  },
  async maintenanceAlerts() {
    return [];
  },
  async diagnosticsAppMetrics() {
    return {
      simconnectConnected: false,
      simconnectEmits: 0,
      simconnectLastEmitMs: 0,
      trackRowsWritten: 0,
      cloudBusy: false,
      cloudUploads: 0,
      cloudLastBytes: 0,
      cloudLastMs: 0,
      recorderArmed: false,
      nowMs: Date.now(),
    };
  },
  async crossLinkCreate(_otherCommunity: string, packages: CrossLinkPkg[]) {
    await sleep(200);
    return { linked: packages.map((p) => p.name), skipped: [], failed: [] };
  },
  async onCrossLinkOffer() {
    return () => {};
  },
  async listCommunityPackages() {
    await sleep(120);
    return demoCommunity;
  },
  async packLiveries() {
    await sleep(80);
    return [
      { title: "PMDG 737-800 Delta N399DA", registration: "N399DA", airline: "DELTA", texture: "DAL", container: "PMDG 737-800" },
      { title: "PMDG 737-800 United N17245", registration: "N17245", airline: "UNITED", texture: "UAL", container: "PMDG 737-800" },
      { title: "PMDG 737-800 Ryanair EI-DWR", registration: "EI-DWR", airline: "RYANAIR", texture: "RYR", container: "PMDG 737-800" },
    ] as PackLivery[];
  },
  async listAvailableUpdates() {
    await sleep(150);
    // En demo simulamos que MDSD tiene update disponible.
    return [
      {
        folderName: "bravoairspace-airport-mdsd-las-americas",
        title: "MDSD Las Americas International Airport",
        icao: "MDSD",
        installedVersion: "1.5.5",
        latestVersion: "1.6.5",
        source: "sceneryaddons",
        addonId: "demo-mdsd",
        pageUrl: "https://sceneryaddons.org/",
        imageUrl: null,
        developer: "Bravo Airspace",
      },
    ];
  },
  async refreshUpdatesForInstalled() {
    await sleep(400);
    return {
      icaosChecked: 4,
      queriesRun: 4,
      queriesSkippedCached: 4,
      queriesFailed: 0,
      addonsSeen: 4,
      elapsedMs: 380,
    };
  },
  async uninstallCommunityPackage(folderName) {
    await sleep(120);
    return {
      folderName,
      removedPaths: [`C:/Demo/Community/${folderName}`],
      failedPaths: [],
      dbRowsCleared: 1,
    };
  },
  async packageThumbnail() {
    return null;
  },
  async listPmdgLiveries() {
    return [];
  },
  async setPackageEnabled(folderName, enabled) {
    await sleep(80);
    return { enabled, changed: [folderName], failed: [] };
  },
  async setPackagesEnabled(folderNames, enabled) {
    await sleep(150);
    return { enabled, changed: [...folderNames], failed: [] };
  },
  async listAddonLinks() {
    return [];
  },
  async addAddonLink() {},
  async setAddonLinkConditions() {},
  async removeAddonLink() {},
  async listAddonNodePositions() {
    return [];
  },
  async saveAddonNodePositions() {},
  async perfReadConfig() {
    return null;
  },
  async perfToggleOption(_installPath, optionId, enable) {
    return {
      option: {
        id: optionId,
        label: optionId,
        description: "",
        fpsHint: "",
        category: optionId,
        fromNote: false,
        ops: [],
        applied: enable,
      },
      renamed: 0,
    };
  },
  async perfEnrichFromSource() {
    return null;
  },
  async perfListOptimizable() {
    return [];
  },
  async perfScanAllFromSource() {
    return [];
  },
  async onThumbsUpdated() {
    return () => {};
  },
  async getSimbriefPilotId() {
    return null;
  },
  async setSimbriefPilotId() {},
  async refreshSimbrief() {
    return { added: 0, alreadyKnown: true, flight: null };
  },
  async simbriefBriefing() {
    return {
      originIcao: null,
      destinationIcao: null,
      alternateIcao: null,
      origMetar: null,
      origTaf: null,
      destMetar: null,
      destTaf: null,
      altnMetar: null,
      altnTaf: null,
      notams: [],
      generatedAt: null,
    };
  },
  async listSimbriefFlights() {
    return [];
  },
  async deleteSimbriefFlight() {},
  async simbriefExcludeOfp() {},
  async lockInfo() {
    return { helloAvailable: false, username: "demo" };
  },
  async lockVerifyHello() {
    return "verified" as const;
  },
  async lockVerifyPassword() {
    return true;
  },
  async listSimbriefFlightsAll() {
    return [];
  },
  async linkSimbriefOfp() {
    return { status: "linked", simbriefReg: null, simReg: null };
  },
  async fetchChangelog(pageUrl) {
    return {
      sourceUrl: pageUrl,
      lines: [
        "v2.4.0 — Demo changelog: nuevas texturas y fix de glide path.",
        "v2.3.5 — Demo: corregido cabe en MSFS 2024.",
      ],
    };
  },
  async dismissUpdate() {
    /* no-op demo */
  },
  async dismissAllUpdates() {
    /* no-op demo */
  },
  async clearDismissedUpdates() {
    /* no-op demo */
  },
  async getAppSettings() {
    return {
      showSimconnectLines: true,
      checkUpdatesOnStart: true,
      minimizeToTray: false,
      onboardingCompleted: true, // demo: skip tour
      defaultView: "dashboard",
      theme: "dark",
      language: "auto",
      unitWeight: "lb",
      unitAltitude: "ft",
      unitSpeed: "kt",
      unitVs: "fpm",
      unitDistance: "nm",
      unitPressure: "inHg",
      tempUnit: "C",
      autostartEnabled: false,
      simbriefPilotId: null,
      communityPath: "C:/Demo/Community",
      logsPath: null,
      appDataPath: null,
      simVersion: "msfs2020", // demo: skip el modal de elección
      vsSupabaseUrl: "",
      vsSupabaseKey: "",
      discordRpcEnabled: true,
      discordAppId: "",
    };
  },
  async setAppSetting() {
    /* no-op demo */
  },
  async setBackendLocale() {
    /* no-op demo */
  },
  async setAutostart(enabled) {
    return enabled;
  },
  async clearCaches() {
    return 0;
  },
  async resetSettings() {
    return 0;
  },
  async backupCommunity() {
    return {
      outputPath: "C:/Demo/community-backup-demo.zip",
      packageCount: 5,
      totalBytes: 0,
      elapsedMs: 0,
    };
  },
  async exportAddons() {
    return { outputPath: "C:/Demo/export.csv", rowCount: 5 };
  },
  async pickSavePath() {
    return null;
  },
  async saveBinaryFile() {},
  async pickFolderPath() {
    return null;
  },
  async pickFilePath() {
    return null;
  },
  async pickFilePaths() {
    return [];
  },
  async listFlightLog() {
    return [];
  },
  async getFlightTrack() {
    return [];
  },
  async getFlightTrackFull() {
    return [];
  },
  async saveFlightMetar() {},
  async listIncompleteFlights() {
    return [];
  },
  async keepPartialFlight() {},
  async analyzeFlightDamage() {
    return {
      verdict: "no_data" as const,
      hasData: false,
      overspeedSamples: 0,
      stallSamples: 0,
      oilPressSamples: 0,
      maxG: null,
      minG: null,
      reasons: [],
    };
  },
  async deleteFlightLogEntry() {
    /* no-op demo */
  },
  async debugSeedFlightLog() {
    return 0;
  },
  async onFlightLogChange() {
    return async () => {};
  },
  async getFlightStatus() {
    return {
      simRunning: false,
      simconnectConnected: false,
      originIcao: null,
      originName: null,
      destinationIcao: null,
      destinationName: null,
      aircraftIcao: null,
      distanceNm: null,
      currentLat: null,
      currentLon: null,
      currentAltFt: null,
      currentGroundSpeedKt: null,
      currentHeadingDeg: null,
      onGround: null,
      phaseLabel: null,
      currentGate: null,
      currentAirportIcao: null,
      lastCheckedAt: new Date().toISOString(),
    };
  },
  async updateFlightLogEntry() {
    /* no-op demo */
  },
  async onFlightStatus() {
    return async () => {};
  },
  async scoreFlight() {
    return {
      flightId: 0,
      total: 0,
      max: 0,
      percentage: 0,
      grade: "F",
      items: [],
    };
  },
  async scoreGetReport() {
    return {
      flightId: 0,
      total: 0,
      max: 0,
      percentage: 0,
      grade: "F",
      items: [],
    };
  },
  async listAirlines() {
    return [];
  },
  async airlineKpis() {
    return {
      airlineIcao: null,
      airlineName: null,
      flightCount: 0,
      totalPassengers: 0,
      totalCargoKg: 0,
      totalFuelKg: 0,
      totalDistanceNm: 0,
      totalBlockSeconds: 0,
      avgLandingFpm: null,
    };
  },
  async hangarInsight(_filter: HangarInsightFilter) {
    // (26/10) Demo: una ficha de ejemplo.
    await sleep(60);
    return {
      flights: 12, totalNm: 8420, totalTimeS: 86400 + 3600 * 7, passengers: 1820, avgFpm: -214, bestFpm: -86,
      bestFlightId: 1, firstAt: "2026-07-02T10:00:00Z", lastAt: "2026-10-22T23:42:00Z",
      airlines: [{ label: "Delta Air Lines", code: "DAL", count: 9, key: "DAL" }, { label: "American Airlines", code: "AAL", count: 3, key: "AAL" }],
      types: [{ label: "Airbus A320-200", code: null, count: 9, key: "A320" }, { label: "Boeing 777-300ER", code: null, count: 3, key: "B77W" }],
      destinations: [{ label: "John F. Kennedy International Airport", code: "KJFK", count: 5, key: "KJFK" }, { label: "Seattle-Tacoma International Airport", code: "KSEA", count: 4, key: "KSEA" }],
      origins: [{ label: "Hartsfield-Jackson Atlanta International Airport", code: "KATL", count: 7, key: "KATL" }],
      aircraft: [{ key: "reg:N321US", registration: "N321US", model: "Airbus A320-200", flights: 9 }],
      recent: [
        { id: 1, startedAt: "2026-10-22T23:42:00Z", origin: "KATL", destination: "KJFK", label: "DAL2201", registration: "N321US", model: "Airbus A320-200", fpm: -86, distanceNm: 662 },
        { id: 2, startedAt: "2026-10-20T10:12:00Z", origin: "KJFK", destination: "KSEA", label: "DAL939", registration: "N321US", model: "Airbus A320-200", fpm: -241, distanceNm: 2093 },
      ],
    } as HangarInsight;
  },
  async hangarAnalytics() {
    const mkLanding = (
      fpm: number,
      icao: string,
      airportName: string,
      model: string,
    ) => ({
      fpm,
      icao,
      airportName,
      date: new Date().toISOString(),
      model,
      registration: "N321US",
      flightTimeS: 2520,
      grade: fpm > -150 ? "butter" : fpm >= -300 ? "acceptable" : "hard",
    });
    return {
      totalFlights: 45,
      totalNm: 124500,
      totalTimeS: 1_010_000,
      totalLandings: 45,
      globalAvgFpm: -185,
      aircraft: [
        {
          key: "reg:N321US",
          registration: "N321US",
          model: "Airbus A320-200",
          airlineIcao: "DAL",
          airlineName: "Delta Airlines",
          flights: 45,
          totalNm: 12400,
          totalTimeS: 324000,
          avgLandingFpm: -185,
          worstLandingFpm: -300,
          hardLandings: 2,
          healthPct: 80,
          health: "good",
          lastFlightAt: new Date().toISOString(),
          lastIcao: "KSEA",
          lastAirportName: "Seattle Tacoma Intl",
          recentLandings: [
            mkLanding(-95, "KBOS", "Boston Logan Intl", "A320-200"),
            mkLanding(-120, "KJFK", "John F. Kennedy Intl", "A320-200"),
            mkLanding(-210, "KORD", "Chicago O'Hare", "A320-200"),
            mkLanding(-160, "KDEN", "Denver Intl", "A320-200"),
            mkLanding(-300, "KLAX", "Los Angeles Intl", "A320-200"),
            mkLanding(-180, "KSFO", "San Francisco Intl", "A320-200"),
            mkLanding(-220, "KSEA", "Seattle Tacoma Intl", "A320-200"),
            mkLanding(-250, "KPHX", "Phoenix Sky Harbor", "A320-200"),
            mkLanding(-110, "KMIA", "Miami Intl", "A320-200"),
            mkLanding(-75, "KATL", "Atlanta Hartsfield", "A320-200"),
          ],
          ferryToIcao: null,
          ferryArrivesAt: null,
        },
        {
          key: "reg:N718AN",
          registration: "N718AN",
          model: "Boeing 777-300ER",
          airlineIcao: "AAL",
          airlineName: "American Airlines",
          flights: 12,
          totalNm: 45200,
          totalTimeS: 360000,
          avgLandingFpm: -160,
          worstLandingFpm: -240,
          hardLandings: 0,
          healthPct: 94,
          health: "good",
          lastFlightAt: new Date().toISOString(),
          lastIcao: "KJFK",
          lastAirportName: "John F. Kennedy Intl",
          recentLandings: [
            mkLanding(-130, "KJFK", "John F. Kennedy Intl", "B777-300ER"),
            mkLanding(-210, "EGLL", "London Heathrow", "B777-300ER"),
          ],
          ferryToIcao: null,
          ferryArrivesAt: null,
        },
      ],
      airports: [
        { icao: "KJFK", name: "John F. Kennedy Intl", visits: 14 },
        { icao: "KLAX", name: "Los Angeles Intl", visits: 11 },
        { icao: "KSEA", name: "Seattle Tacoma Intl", visits: 9 },
        { icao: "KBOS", name: "Boston Logan Intl", visits: 6 },
      ],
      topDestinations: [
        { icao: "KJFK", name: "John F. Kennedy Intl", visits: 8 },
        { icao: "KLAX", name: "Los Angeles Intl", visits: 6 },
        { icao: "KSEA", name: "Seattle Tacoma Intl", visits: 5 },
      ],
      topAirlines: [
        { label: "Delta Airlines", code: "DAL", count: 45 },
        { label: "American Airlines", code: "AAL", count: 12 },
      ],
      topAircraftTypes: [
        { label: "Airbus A320-200", code: null, count: 45 },
        { label: "Boeing 777-300ER", code: null, count: 12 },
      ],
      bestLandings: [
        mkLanding(-75, "KATL", "Atlanta Hartsfield", "A320-200"),
        mkLanding(-95, "KBOS", "Boston Logan Intl", "A320-200"),
        mkLanding(-105, "KSEA", "Seattle Tacoma Intl", "737 MAX 8"),
        mkLanding(-110, "KMIA", "Miami Intl", "A320-200"),
      ],
    };
  },
  async airlineEconomy() {
    const mk = (
      key: string,
      icao: string,
      name: string,
      lowcost: boolean,
      valuation: number,
      revenue: number,
      costs: number,
      flights: number,
      passengers: number,
      avgFpm: number,
      cargo = false,
    ): AirlineLedger => {
      const tickets = revenue * (lowcost ? 0.62 : 0.9);
      const ancillary = revenue - tickets;
      const satisfaction = Math.max(
        25,
        Math.min(100, 100 - Math.max(0, Math.abs(avgFpm) - 150) * 0.09),
      );
      const fleetSize = cargo ? 4 : 8;
      const fleetValue = fleetSize * (lowcost ? 55e6 : 120e6);
      return {
        key,
        icao,
        name,
        lowcost,
        cargo,
        valuation,
        revenue,
        costs,
        net: revenue - costs,
        balance: valuation + (revenue - costs) - fleetValue,
        flights,
        passengers,
        revenueTickets: tickets,
        revenueAncillary: ancillary,
        costFuel: costs * 0.45,
        costCatering: costs * 0.08,
        costHandling: costs * 0.07,
        costMaintenance: costs * 0.22,
        costFees: costs * 0.18,
        avgLandingFpm: avgFpm,
        satisfaction,
        gsxFlights: Math.round(flights * 0.6),
        fleetSize,
        fleetValue,
        costFerry: 0,
        ferries: 0,
        autoDays: 0,
        autoFlights: 0,
        autoRevenue: 0,
        autoCosts: 0,
        costFixed: 0,
        autoFleet: 0,
        cargoKg: cargo ? flights * 60_000 : 0,
        autoPax: 0,
        autoCargoKg: 0,
      };
    };
    return [
      mk("DAL", "DAL", "Delta Air Lines", false, 32e9, 7_420_000, 4_180_000, 45, 9800, -185),
      mk("AAL", "AAL", "American Airlines", false, 9e9, 2_310_000, 1_640_000, 12, 3100, -240),
      mk("RYR", "RYR", "Ryanair", true, 25e9, 980_000, 720_000, 8, 1450, -310),
      mk("FDX", "FDX", "FedEx Express", false, 60e9, 1_840_000, 1_520_000, 6, 0, -210, true),
    ];
  },
  // (v8.3) Demo: el avión está donde terminó su último vuelo de ejemplo.
  async aircraftLocation(registration) {
    return {
      registration: registration.replace(/[^A-Za-z0-9]/g, "").toUpperCase(),
      icao: "KSEA",
      airportName: "Seattle Tacoma Intl",
      since: new Date().toISOString(),
      inFlight: false,
      ferry: null,
      model: "A320-200",
      real: false,
      icao24: null,
      reservation: null,
      live: null,
    };
  },
  async ferryQuote(fromIcao, toIcao) {
    return {
      fromIcao,
      toIcao,
      distanceNm: 850,
      blockMinutes: 146,
      arriveMinutes: 5,
      costFuel: 5100,
      costCrew: 4400,
      costMaintenance: 1950,
      costFees: 1670,
      costTotal: 13120,
    };
  },
  async ferryRequest(registration, toIcao) {
    const now = Date.now();
    return {
      id: 1,
      registration: registration.replace(/[^A-Za-z0-9]/g, "").toUpperCase(),
      fromIcao: "KSEA",
      toIcao,
      distanceNm: 850,
      requestedAt: new Date(now).toISOString(),
      arrivesAt: new Date(now + 146 * 60_000).toISOString(),
      costTotal: 13120,
      source: "requested",
      flightId: null,
    };
  },
  async ferryCancel() {},
  async aircraftReserve() {
    const now = Date.now();
    return {
      id: 1,
      reservedAt: new Date(now).toISOString(),
      expiresAt: new Date(now + 7 * 86_400_000).toISOString(),
      airborne: false,
      landedIcao: null,
      landedAt: null,
    };
  },
  async aircraftReservationCancel() {},
  // (v8.3) Demo: sin claves de OpenSky.
  async openskyStatus() {
    return {
      configured: false,
      needsCode: false,
      running: false,
      lastFetchAt: null,
      lastError: null,
      windowsDone: 0,
      windowsPending: 0,
      flightsLastDay: 0,
      lastDay: null,
      flightsTotal: 0,
      creditsToday: 0,
      dailyBudget: 1200,
      remaining: null,
      airlines: [],
      aircraftDbRows: 0,
      aircraftDbVersion: null,
      adsbdbToday: 0,
    };
  },
  async openskySyncNow() {
    return { windows: 0, kept: 0, credits: 0, stopped: "not_configured" };
  },
  async openskySetActivation() {
    throw new Error("demo");
  },
  async airlineFleet(airlineIcao) {
    return {
      airlineIcao,
      aircraft: [],
      seen: 0,
      mine: 0,
      registeredNotSeen: 0,
      unknown: 0,
      dbReady: false,
    };
  },
  async airlineBalanceHistory(key) {
    const all = await this.airlineEconomy();
    const led = all.find((a) => a.key === key) ?? all[0];
    if (!led) return [];
    const n = Math.max(led.flights, 1);
    const purchase = led.lowcost ? 55e6 : 120e6;
    // PRNG determinista por key → la curva es estable entre recargas.
    let seed = 0;
    for (const c of key) seed = (seed * 31 + c.charCodeAt(0)) >>> 0;
    const rnd = () => {
      seed = (seed * 1103515245 + 12345) & 0x7fffffff;
      return seed / 0x7fffffff;
    };
    const avgNet = led.net / n;
    const dayMs = 86_400_000;
    const now = Date.now();
    const routes = [
      ["KSEA", "KLAX"],
      ["KJFK", "EGLL"],
      ["KATL", "KMIA"],
      ["EHAM", "LEMD"],
      ["KORD", "KDFW"],
    ];
    const pts: BalancePoint[] = [];
    let bal = led.valuation;
    let op = led.valuation;
    pts.push({
      t: new Date(now - (n + 1) * 3 * dayMs).toISOString(),
      balance: bal,
      operating: op,
      delta: 0,
      label: "Inicio",
      kind: "start",
    });
    for (let i = 0; i < n; i++) {
      const t = new Date(now - (n - i) * 3 * dayMs).toISOString();
      if (i < led.fleetSize) {
        bal -= purchase;
        pts.push({ t, balance: bal, operating: op, delta: -purchase, label: "Compra de avión", kind: "purchase" });
      }
      const delta = avgNet * (0.6 + rnd() * 0.8);
      bal += delta;
      op += delta;
      const [o, d] = routes[i % routes.length];
      pts.push({ t, balance: bal, operating: op, delta, label: `${o} → ${d}`, kind: "flight" });
    }
    // Aterriza exacto en el balance de la tarjeta (absorbe el jitter).
    const last = pts[pts.length - 1];
    const adj = led.balance - last.balance;
    last.balance += adj;
    last.operating += adj;
    last.delta += adj;
    return pts;
  },
  async airlinePolicy(key) {
    return (
      demoPolicies.get(key) ?? {
        maintenanceLevel: 1,
        snacks: false,
        meals: false,
        wifi: false,
        seatUpgrades: false,
        priorityBoarding: false,
        extraBaggage: false,
      }
    );
  },
  async setAirlinePolicy(key, policy) {
    demoPolicies.set(key, policy);
  },
  async airlineFleetMaintenance() {
    const COSTS: Record<string, number> = {
      tires: 8000, brakes: 12000, engine_oil: 1500, hydraulics: 2500,
      fire_bottles: 4000, oxygen: 1200, egt: 3000, idg: 2000,
    };
    const ZONE: Record<string, string> = {
      tires: "gears", brakes: "gears", engine_oil: "engines",
      hydraulics: "fuselage", fire_bottles: "engines", oxygen: "fuselage",
      egt: "engines", idg: "engines",
    };
    const mk = (
      registration: string,
      model: string,
      flights: number,
      wears: Record<string, number>,
      telemetry: AircraftMaint["telemetry"],
    ): AircraftMaint => {
      const components = Object.keys(COSTS).map((id) => {
        const wearPct = wears[id] ?? 20;
        return {
          id,
          zone: ZONE[id],
          wearPct,
          status: wearPct >= 80 ? "due" : wearPct >= 50 ? "watch" : "ok",
          actionCost: COSTS[id],
        };
      });
      return {
        registration,
        model,
        flights,
        overallWear: Math.max(...components.map((c) => c.wearPct)),
        components,
        telemetry,
      };
    };
    return [
      mk("N827DN", "Boeing 737-900ER", 22,
        { tires: 88, brakes: 72, egt: 60, engine_oil: 40, hydraulics: 30, idg: 35, fire_bottles: 12, oxygen: 18 },
        { flightsWithData: 22, cycles: 22, hours: 78.4, peakEgtC: 912, peakOilTempC: 138, peakBrakeTempC: 486, peakTireWearPct: 64, worstLandingFpm: -742 }),
      mk("N374DA", "Airbus A320-200", 14,
        { tires: 54, brakes: 45, egt: 38, engine_oil: 25, hydraulics: 20, idg: 22, fire_bottles: 8, oxygen: 11 },
        { flightsWithData: 14, cycles: 14, hours: 41.2, peakEgtC: 824, peakOilTempC: 121, peakBrakeTempC: 312, peakTireWearPct: 38, worstLandingFpm: -398 }),
    ];
  },
  async aircraftMaintenance(registration) {
    const fleet = await this.airlineFleetMaintenance("");
    return fleet.find((a) => a.registration === registration) ?? fleet[0] ?? null;
  },
  async aircraftMaintenanceHistory() {
    return [
      { component: "tires", cost: 8000, servicedAt: new Date().toISOString() },
    ];
  },
  async serviceAircraft() {
    /* demo: no-op */
  },
  async aircraftPhoto() {
    return null; // sin red en modo demo
  },
  async gsxCheckUpdate() {
    return {
      installedVersion: "4.0.4",
      latestVersion: "4.0.5",
      latestDate: "June 20th, 2026",
      hasUpdate: true,
      notesUrl: "https://www.fsdreamteam.com/couatl_liveupdate_notes.html",
    };
  },
  async gsxSetInstalledVersion() {
    /* demo: no-op */
  },
  async airacCheckUpdate() {
    return {
      installedCycle: "2609",
      latestCycle: "2610",
      effectiveDate: "2026-10-01",
      hasUpdate: true,
      installedSource: "manual" as const,
      nextCycle: "2611",
      nextEffectiveDate: "2026-10-29",
    };
  },
  async airacSetInstalledCycle() {
    /* demo: no-op */
  },
  async airacUpdaterPath() {
    return null;
  },
  async pilotProfile() {
    return {
      identity: "daniel",
      name: "Capitán Daniel",
      email: "pilot@simfleet.app",
      totalXp: 4820,
      level: 12,
      xpInLevel: 180,
      xpForNext: 860,
      flightsScored: 45,
      totalPoints: 1607,
    };
  },
  async recordingConfig() {
    return {
      enabled: false,
      osdPosition: 0,
      outputPath: "C:/Users/demo/Videos/SimFleet Landings",
      captureMicrophone: false,
      maxClips: 20,
      osdEnabled: true,
      fps: 30,
    };
  },
  async recordingEngineStatus() {
    return { available: false, engine: "windows-record" };
  },
  async osdTest() {},
  async osdDebug() {},
  async osdShowTopmost() {},
  async recordingTestClip() {
    throw new Error("La grabación solo funciona en la app de escritorio.");
  },
  async listLandingClips() {
    return [];
  },
  async setLandingFavorite() {},
  async deleteLandingClip() {},
  async landingClipThumbnail() {
    return null;
  },
  async onScoreDone() {
    return async () => {};
  },
  async onScoreUploadSuccess() {
    return async () => {};
  },
  async onScoreUploadError() {
    return async () => {};
  },
  async getAddonHealth() {
    return {
      totalPackages: demoCommunity.length,
      issueCount: 0,
      reclaimableBytes: 0,
      orphanedLiveries: [],
      simCompatMismatches: [],
      artifacts: [],
    };
  },
  async healthMoveToSim() {
    return "";
  },
  async healthPruneTracked() {
    return;
  },
  async getDashboardStats() {
    await sleep(120);
    const totalSize = demoCommunity.reduce((acc, p) => acc + (p.sizeBytes ?? 0), 0);
    const byType: { label: string; count: number; sizeBytes: number }[] = [];
    const bumpType = (label: string, bytes: number) => {
      const found = byType.find((b) => b.label === label);
      if (found) {
        found.count++;
        found.sizeBytes += bytes;
      } else {
        byType.push({ label, count: 1, sizeBytes: bytes });
      }
    };
    let airports = 0;
    let liveries = 0;
    let aircraft = 0;
    for (const p of demoCommunity) {
      const ct = (p.contentType ?? "").toUpperCase();
      const bytes = p.sizeBytes ?? 0;
      if (ct === "SCENERY") {
        if (p.icao) airports++;
        bumpType("Aeropuertos", bytes);
      } else if (ct === "AIRCRAFT") {
        if (p.dependenciesCount > 0) {
          liveries++;
          bumpType("Liveries", bytes);
        } else {
          aircraft++;
          bumpType("Aviones", bytes);
        }
      } else if (ct === "MISC") {
        bumpType("Sonido / Misc", bytes);
      } else {
        bumpType("Otros", bytes);
      }
    }
    const creatorCounts = new Map<string, { count: number; bytes: number }>();
    for (const p of demoCommunity) {
      if (!p.creator) continue;
      const acc = creatorCounts.get(p.creator) ?? { count: 0, bytes: 0 };
      acc.count++;
      acc.bytes += p.sizeBytes ?? 0;
      creatorCounts.set(p.creator, acc);
    }
    const topCreators = [...creatorCounts.entries()]
      .map(([creator, v]) => ({ creator, count: v.count, sizeBytes: v.bytes }))
      .sort((a, b) => b.count - a.count || b.sizeBytes - a.sizeBytes);
    const largest = [...demoCommunity]
      .filter((p) => p.sizeBytes != null)
      .sort((a, b) => (b.sizeBytes ?? 0) - (a.sizeBytes ?? 0))
      .slice(0, 10)
      .map((p) => ({
        folderName: p.folderName,
        title: p.title,
        creator: p.creator,
        sizeBytes: p.sizeBytes,
        contentType: p.contentType,
      }));
    return {
      totalPackages: demoCommunity.length,
      totalSizeBytes: totalSize,
      updatesAvailable: 1,
      byType,
      topCreators,
      largestPackages: largest,
      recentlyAdded: largest.slice(0, 5),
      airportsCount: airports,
      liveriesCount: liveries,
      aircraftCount: aircraft,
    };
  },
  async diagnoseUpdateForPackage(folderName) {
    await sleep(80);
    return {
      folderName,
      package: {
        icao: "MDSD",
        packageVersion: "0.1.0",
        contentType: "SCENERY",
        title: "MDSD demo",
      },
      airportMatch: { icao: "MDSD", name: "Las Americas International Airport" },
      catalogEntries: [
        {
          source: "sceneryaddons",
          addonId: "demo-mdsd-1",
          title: "MDSD Las Americas v1.6.5",
          version: "1.6.5",
          lastSeenAt: new Date().toISOString(),
        },
      ],
      cacheEntries: [
        {
          source: "sceneryaddons",
          lastKnownVersion: "1.6.5",
          checkedAt: new Date().toISOString(),
        },
      ],
      blocker: null,
      wouldEmit: {
        installedVersion: "0.1.0",
        latestVersion: "1.6.5",
        source: "sceneryaddons",
      },
    };
  },
};

// Datos que pinta la sidebar del mapa en modo demo. Mezclamos
// paquetes con coords (aeropuertos) y sin coords (sound pack) para
// poder validar ambos render paths en el navegador.
const demoCommunity: CommunityPackage[] = [
  {
    folderName: "bravoairspace-airport-mdsd-las-americas",
    installPath: "D:/MSFS/Community/bravoairspace-airport-mdsd-las-americas",
    title: "MDSD Las Americas International Airport",
    creator: "BravoAirspace",
    contentType: "SCENERY",
    packageVersion: "1.5.5",
    minimumGameVersion: "1.39.9",
    icao: "MDSD",
    sizeBytes: 1_204_567_890,
    folderModifiedAt: "2026-04-22 10:15:00",
    dependenciesCount: 0,
    scannedAt: "2026-04-25 12:00:00",
    airportName: "Las Americas International Airport",
    latitude: 18.4297,
    longitude: -69.6689,
  },
  {
    folderName: "demo-kjfk",
    installPath: "D:/MSFS/Community/demo-kjfk",
    title: "KJFK New York JFK",
    creator: "FlyTampa",
    contentType: "SCENERY",
    packageVersion: "1.2.0",
    minimumGameVersion: "1.30.0",
    icao: "KJFK",
    sizeBytes: 980_000_000,
    folderModifiedAt: "2026-03-10 09:00:00",
    dependenciesCount: 0,
    scannedAt: "2026-04-25 12:00:00",
    airportName: "John F Kennedy International Airport",
    latitude: 40.63980103,
    longitude: -73.77890015,
  },
  {
    folderName: "fbw-a32nx-soundpack",
    installPath: "D:/MSFS/Community/fbw-a32nx-soundpack",
    title: "FlyByWire A32NX Sound Pack",
    creator: "FlyByWire",
    contentType: "MISC",
    packageVersion: "0.9.1",
    minimumGameVersion: "1.30.0",
    icao: null,
    sizeBytes: 250_000_000,
    folderModifiedAt: "2026-02-01 18:30:00",
    dependenciesCount: 0,
    scannedAt: "2026-04-25 12:00:00",
    airportName: null,
    latitude: null,
    longitude: null,
  },
  {
    folderName: "asobo-livery-a320neo-iberia",
    installPath: "D:/MSFS/Community/asobo-livery-a320neo-iberia",
    title: "A320neo Iberia Livery",
    creator: "Asobo",
    contentType: "AIRCRAFT",
    packageVersion: "1.0.0",
    minimumGameVersion: "1.30.0",
    icao: null,
    sizeBytes: 80_000_000,
    folderModifiedAt: "2026-01-12 18:30:00",
    dependenciesCount: 1,
    scannedAt: "2026-04-25 12:00:00",
    airportName: null,
    latitude: null,
    longitude: null,
  },
  {
    folderName: "asobo-aircraft-a320neo",
    installPath: "D:/MSFS/Community/asobo-aircraft-a320neo",
    title: "A320neo Base Aircraft",
    creator: "Asobo",
    contentType: "AIRCRAFT",
    packageVersion: "1.4.0",
    minimumGameVersion: "1.30.0",
    icao: null,
    sizeBytes: 1_200_000_000,
    folderModifiedAt: "2026-01-10 12:00:00",
    dependenciesCount: 0,
    scannedAt: "2026-04-25 12:00:00",
    airportName: null,
    latitude: null,
    longitude: null,
  },
];

export const api: Api = isTauri ? realApi : demoApi;

// (19/10) Avión de ejemplo del modo demo para el panel TechLog del Hangar.
/** (20/10) Demo: cola de órdenes de TechLog (en memoria). */
const demoTlQueue: TechLogPendingOrder[] = [];

/** (23/10) Demo: cabina del Fenix (valores típicos en el gate). */
const demoCabin: TechLogCabin = {
  live: true,
  utc: null,
  lights: "Bright",
  canSetLights: true,
  canSetPreselect: true,
  values: {
    cabWaterPct: 68, cabWaterKg: 136, cabWaterPreselect: 75, cabWastePct: 12, cabWasteKg: 21,
    cabWasteFull: 0, cabWaterPanel: 0, cabWastePanel: 0, cabVacuumPowered: 1, cabVacuumGen: 1,
    cabTempFwdAir: 22.4, cabTempFwdSel: 22, cabTempFwdSeat: 21.8, cabTempAftAir: 23.1, cabTempAftSel: 22,
    cabPressure: 1013, cabDiffPressure: 0, cabSeatbelts: 1, cabNoSmoking: 1, cabReady: 0, cabCalled: 0,
    cabCids: 1, cabFap: 1,
    cabDoorD1L: 1, cabSlideD1L: 0, cabDoorD1R: 0, cabSlideD1R: 1, cabDoorD4L: 0, cabSlideD4L: 1,
    cabDoorD4R: 0, cabSlideD4R: 1, cabSlideOWL: 1, cabSlideOWR: 1,
    cabLavAOccupied: 0, cabLavALocked: 0, cabLavAFlush: 1, cabLavDOccupied: 1, cabLavDLocked: 1,
    cabLavDFlush: 1, cabLavEOccupied: 0, cabLavELocked: 0, cabLavEFlush: 1,
  },
};

/** (26/10) Demo: todas las piezas del avión de ejemplo (vista de estado). */
function demoAllParts(): TechLogPart[] {
  let id = 200;
  const part = (key: string, name: string, ata: number, system: string, pct: number, position: string | null = null, status = "Ok", kind = "life"): TechLogPart => ({
    id: id++, key, name, position, ata, system, kind, remainingPct: pct, status, repairs: 0, worn: pct < 25,
  });
  const out: TechLogPart[] = [
    { id: 101, key: "BRAKE", name: "Brake 3", position: "3", ata: 32, system: "Brakes", kind: "wear", remainingPct: 8.4, status: "Ok", repairs: 0, worn: true },
    { id: 102, key: "ELAC", name: "ELAC 2", position: "2", ata: 27, system: "Flight controls", kind: "life", remainingPct: 12.1, status: "Degraded", repairs: 1, worn: true },
    { id: 103, key: "PACK_REG", name: "Pack 1 flow control", position: "1", ata: 21, system: "Air conditioning", kind: "life", remainingPct: 21.7, status: "Ok", repairs: 0, worn: true },
  ];
  for (const e of [1, 2]) {
    const w = e === 1 ? 0 : 6;
    out.push(
      part("ENG_FAN", `Engine ${e} fan blades`, 72, "Engine", 81 - w, String(e)),
      part("ENG_HPC", `Engine ${e} compressor (HPC)`, 72, "Engine", 66 - w, String(e)),
      part("ENG_COMBUSTOR", `Engine ${e} combustor`, 72, "Engine", 58 - w, String(e)),
      part("ENG_NGV", `Engine ${e} nozzle guide vanes`, 72, "Engine", e === 2 ? 19 : 47, String(e)),
      part("ENG_HPT", `Engine ${e} HP turbine blades`, 72, "Engine", 44 - w, String(e)),
      part("ENG_LPT", `Engine ${e} LP turbine`, 72, "Engine", 73 - w, String(e)),
      part("STARTER", `Engine ${e} air starter`, 80, "Engine", 62, String(e)),
      part("OIL_COOLER", `Engine ${e} fuel/oil heat exchanger`, 79, "Engine", 88, String(e)),
    );
  }
  for (const [p, v] of [["1", 52], ["2", 61], ["3", 39], ["4", 58]] as const) {
    out.push(part("TYRE_MAIN", `Main tyre ${p}`, 32, "Wheels", v, p, "Ok", "wear"));
    if (p !== "3") out.push(part("BRAKE", `Brake ${p}`, 32, "Brakes", v + 20, p, "Ok", "wear"));
  }
  out.push(part("TYRE_NOSE", "Nose tyre 1", 32, "Wheels", 70, "1", "Ok", "wear"), part("TYRE_NOSE", "Nose tyre 2", 32, "Wheels", 66, "2", "Ok", "wear"));
  const sys: [number, string, string[]][] = [
    [21, "Air conditioning", ["Pack 2 flow control", "Cabin pressure controller 1", "Cabin pressure controller 2", "Trim air valve"]],
    [22, "Auto flight", ["FMGC 1", "FMGC 2", "FCU"]],
    [24, "Electrical", ["IDG 1", "IDG 2", "Battery 1", "Battery 2", "TR 1", "TR 2"]],
    [27, "Flight controls", ["ELAC 1", "SEC 1", "SEC 2", "Flap actuator", "Slat actuator"]],
    [28, "Fuel", ["Fuel pump L1", "Fuel pump L2", "Fuel pump R1", "Fuel pump R2"]],
    [29, "Hydraulics", ["Green EDP", "Yellow EDP", "Blue electric pump", "PTU"]],
    [34, "Navigation", ["ADIRU 1", "ADIRU 2", "ADIRU 3", "Weather radar"]],
    [36, "Bleed air", ["Bleed valve 1", "Bleed valve 2", "Precooler 1", "Precooler 2"]],
    [49, "APU", ["APU generator", "APU starter"]],
    [52, "Doors", ["Door 1L", "Door 1R", "Door 4L", "Door 4R", "Cargo door FWD"]],
  ];
  for (const [ata, system, names] of sys) {
    names.forEach((n, i) => out.push(part(`D${ata}_${i}`, n, ata, system, 40 + ((ata * 7 + i * 13) % 55))));
  }
  return out;
}

function demoTechLogAircraft(): TechLogAircraft {
  return {
    source: "fenix", appName: "Fenix TechLog", tabletUrl: "http://localhost:7733/",
    running: true, active: true, airframeId: 1, registration: "N321US", variant: "A321", engine: "CFM",
    maintenance: "standard", flightHours: 1243.6, cycles: 702, egtMarginC: [41, 37],
    dispatch: { status: "NO_GO", reasons: ["NO-GO: Hard landing inspection", "Open, fix or defer: Seat 14C recline inoperative"] },
    defects: [
      { id: 11, ata: 5, title: "Hard landing inspection", detail: "Hard landing: -652 fpm, 1.92 g. Phase 1 inspection.", category: "NoGo", status: "Open", melId: "05-51-01", position: null, raisedUtc: "2026-10-18T21:40:00Z", deferredUntil: null, latestDeferral: null, canDefer: false, failure: null, placard: null, restrictions: null },
      { id: 12, ata: 25, title: "Seat 14C recline inoperative", detail: "Reported by the cabin crew.", category: "C", status: "Open", melId: "25-21-01", position: "14C", raisedUtc: "2026-10-18T21:52:00Z", deferredUntil: null, latestDeferral: "2026-10-29", canDefer: true, failure: null, placard: "INOP", restrictions: null },
      { id: 9, ata: 30, title: "Wing anti-ice valve 2 sluggish", detail: null, category: "B", status: "Deferred", melId: "30-11-01", position: "2", raisedUtc: "2026-10-16T10:12:00Z", deferredUntil: "2026-10-21", latestDeferral: null, canDefer: false, failure: "F_ICE_WING_VALVE_2", placard: "WING A.ICE 2", restrictions: "No flight into known icing" },
    ],
    parts: [
      { id: 101, key: "BRAKE", name: "Brake 3", position: "3", ata: 32, system: "Brakes", kind: "wear", remainingPct: 8.4, status: "Ok", repairs: 0, worn: true },
      { id: 102, key: "ELAC", name: "ELAC 2", position: "2", ata: 27, system: "Flight controls", kind: "life", remainingPct: 12.1, status: "Degraded", repairs: 1, worn: true },
      { id: 103, key: "PACK_REG", name: "Pack 1 flow control", position: "1", ata: 21, system: "Air conditioning", kind: "life", remainingPct: 21.7, status: "Ok", repairs: 0, worn: true },
    ],
    allParts: demoAllParts(),
    stats: {
      blockHours: 1389.2, landings: 702, apuHours: 811.4, apuStarts: 965,
      engHours: [1243.6, 1188.1], engCycles: [702, 671], engStarts: [731, 699],
    },
    condition: { good: 302, low: 7, failed: 0, avgRemainingPct: 71.4 },
    consumables: [
      { key: "ENG_OIL", position: "1", name: "Engine 1 oil", unit: "qt", level: 13.2, capacity: 20, minDispatch: 12, low: 7, fills: false, status: "ok", serviceKind: "ENG_OIL:1", serviceLabel: "Fill", followsSim: true },
      { key: "ENG_OIL", position: "2", name: "Engine 2 oil", unit: "qt", level: 11.6, capacity: 20, minDispatch: 12, low: 7, fills: false, status: "below_min", serviceKind: "ENG_OIL:2", serviceLabel: "Fill", followsSim: true },
      { key: "CREW_O2", position: null, name: "Crew oxygen", unit: "psi", level: 1610, capacity: 1850, minDispatch: 1000, low: 1200, fills: false, status: "ok", serviceKind: "CREW_O2", serviceLabel: "Fill" },
      { key: "WASTE", position: null, name: "Waste tank", unit: "L", level: 140, capacity: 170, minDispatch: 0, low: 0, fills: true, status: "low", serviceKind: "WASTE", serviceLabel: "Empty" },
    ],
    checks: [
      { key: "DAILY", name: "Daily check", lastDoneUtc: "2026-10-17T06:00:00Z", dueUtc: "2026-10-19T06:00:00Z", overdue: true, hoursLeft: -2.5 },
      { key: "WEEKLY", name: "Weekly check", lastDoneUtc: "2026-10-14T06:00:00Z", dueUtc: "2026-10-22T06:00:00Z", overdue: false, hoursLeft: 69.5 },
      { key: "A", name: "A-check", lastDoneUtc: "2026-08-01T06:00:00Z", dueUtc: "2026-11-29T06:00:00Z", overdue: false, hoursLeft: 412 },
      { key: "C", name: "C-check", lastDoneUtc: "2025-03-01T06:00:00Z", dueUtc: "2027-03-01T06:00:00Z", overdue: false, hoursLeft: 6256 },
    ],
    lastSeenUtc: "2026-10-18T22:10:00Z",
  };
}
