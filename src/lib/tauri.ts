import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { openPath, openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import { t } from "./i18n";
// `open` (file picker) comes from plugin-dialog. We import it
// dynamically when we need it so as not to break demo mode
// (where the plugin's bundle is not available when running in a
// pure browser).
import type {
  LicenseStatus,
  FstoAccountStatus,
  Addon,
  AddonLink,
  AddonNodePosition,
  PerfConfig,
  PerfToggleResult,
  AirportBrief,
  AirportCardData,
  AirportRunway,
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
  DamageReport,
  DownloadMethod,
  CloudConfig,
  CloudOauthCompletedEvent,
  CloudOauthStart,
  CloudProgress,
  CloudUploadReport,
  CloudDownloadReport,
  CloudTestReport,
  CloudPurgeReport,
  VasImportReport,
  DeleteBySourceReport,
  DropCommitReport,
  DropInspection,
  SavedExternal,
  GsxInstallReport,
  GsxProfile,
  GsxServices,
  TechLogAircraft,
  TechLogPart,
  ContentChange,
  ContentReport,
  LaunchScriptPermission,
  TechLogActionRequest,
  TechLogActionResult,
  MxFailuresStatus,
  AdrenalinStatus,
  AdrenalinGpuOffer,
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
  PilotNameState,
  CrewState,
  CrewActivity,
  RecordingConfig,
  AutosaveConfig,
  FlightSave,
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
  SimBriefFlight,
  SimBriefRefreshResult,
  SourceDescriptor,
  ToggleReport,
  UninstallReport,
  UpdateFlightInput,
  UpdateInfo,
  GsxUpdateInfo,
  AiracUpdateInfo,
  AirlineTag,
  AirlineLedger,
  BalancePoint,
  GsxHold,
  ReportCollected,
  ReportInput,
  ReportOutcome,
  AutosaveFolders,
  MyReport,
  ReportReply,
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
  /** (v6 #1 fix) Addon simulator compatibility label
   *  ("MSFS 2020/2024" | "MSFS 2020" | "MSFS 2024"). The backend uses it
   *  to offer the cross-link after installing; the clean title does not
   *  mention the years. Optional for backward compatibility. */
  addonSimulator?: string;
  /** (04/11) Community folder that this download replaces. It stays
   *  installed until the new one finishes installing. */
  replaces?: string | null;
}

/** (v6.2.15) Memory diagnostics: a process of the SimFleet tree. */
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

/** (v6.2.19) Aircraft due for maintenance (bell). */
export interface MaintAlert {
  registration: string;
  model: string | null;
  airlineKey: string | null;
  airlineName: string | null;
  component: string;
  wearPct: number;
  severity: "due" | "soon";
  dueCount: number;
  /** (19/10) Ready-made text of the Tech Log notices (`component` = "techlog"). */
  label?: string | null;
}

/** (v6.2.16) Activity of the internal subsystems (backend). */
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
  /** (v6.2.38) Skybound (MSFS2024 catalog, requires login). */
  skyboundSetCredentials: (username: string, password: string) => Promise<void>;
  skyboundStatus: () => Promise<{ hasCredentials: boolean; loggedIn: boolean }>;
  /** (v6.2.38) Remote GSX state (discovery by probing the LAN,
   *  port 8744). `connected=false` if it was not found. */
  gsxRemoteStatus: () => Promise<{
    connected: boolean;
    host: string | null;
    status: string | null;
    percent: number | null;
    raw: string | null;
  }>;
  /** `kind`: (26/10) aerohub type filter (`plane`, `helicopter`,
   *  `scenery`, `utility`); the other sources ignore it. */
  search: (query: string, sourceId: string, kind?: string | null) => Promise<Addon[]>;
  /** Paginated catalog list (no query). Page 1-based. */
  browseSource: (sourceId: string, page: number, kind?: string | null) => Promise<BrowsePage>;
  /** (25/10) A specific catalog addon (updates modal/bell):
   *  only that one, with its links; if its source no longer lists it, what was found. */
  catalogAddon: (addonId: string) => Promise<Addon[]>;
  openExternal: (url: string) => Promise<void>;
  /** Opens a local path with the OS default app (Explorer on
   *  Windows, Finder on macOS). We use it for «Open folder» from
   *  the «Installed» tab. */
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
  /** Opens the native picker and, if the user chooses a .zip/.rar/.7z,
   *  launches the installation. Returns `null` if the user cancelled the
   *  picker; the UI distinguishes that case from a real error. */
  installFromFile: () => Promise<InstallResult | null>;
  /** Persistent list of installed packages (torrent + manual). */
  listInstalled: () => Promise<InstalledAddon[]>;
  /** Removes a row from the history. It does not touch the disk. */
  forgetInstall: (id: string) => Promise<void>;

  // GSX
  /** Returns the GSX Pro profiles published for `icao` (may be
   *  empty). The backend caches ~24h in SQLite, so calling it for
   *  each search result is cheap after the first sweep. */
  gsxLookup: (icao: string) => Promise<GsxProfile[]>;
  gsxServicesNow: () => Promise<GsxServices | null>;
  /** (v1.1.4) Lists the ICAOs that have at least one GSX profile
   *  installed in `%APPDATA%\Virtuali\GSX\MSFS`. The frontend uses this
   *  to show a check on each scenery card. */
  gsxListInstalledIcaos: () => Promise<string[]>;
  /** (05/11) Profiles on disk, with their author and the scenery they name. */
  gsxLocalProfiles: () => Promise<GsxLocalProfile[]>;
  /** (05/11) Airports that the simulator itself brings. */
  simAirports: () => Promise<SimAirport[]>;
  techlogAircraft: (registration: string) => Promise<TechLogAircraft | null>;
  techlogManagedRegistrations: () => Promise<string[]>;
  /** (19/10) Stage 3: SimFleet's own Tech Log (aircraft without TechLog). */
  mxAircraft: (registration: string, title?: string | null) => Promise<TechLogAircraft | null>;
  mxAction: (request: TechLogActionRequest) => Promise<TechLogActionResult>;
  mxFlight: (flightId: number) => Promise<TechLogFlight | null>;
  mxGetWearRates: () => Promise<[number, number]>;
  mxSetWearRates: (life: number, cabin: number) => Promise<void>;
  /** (14/11) Failures that SimFleet's Tech Log puts on the aircraft (Fenix without TechLog). */
  mxFailuresStatus: () => Promise<MxFailuresStatus>;
  mxFailuresSetEnabled: (enabled: boolean) => Promise<void>;
  /** (16/11) AMD Adrenalin fix for MSFS (before, a script with its scheduled task). */
  adrenalinStatus: () => Promise<AdrenalinStatus>;
  adrenalinRuns: (limit?: number) => Promise<AdrenalinRun[]>;
  adrenalinSetEnabled: (enabled: boolean) => Promise<void>;
  adrenalinRunNow: () => Promise<AdrenalinRun>;
  /** Saves the MSFS graphics settings that Adrenalin has now: [ok, lines]. */
  adrenalinSaveProfile: () => Promise<[boolean, AdrenalinLine[]]>;
  adrenalinGpuOffer: () => Promise<AdrenalinGpuOffer | null>;
  adrenalinGpuOfferApply: (model: string) => Promise<[boolean, AdrenalinLine[]]>;
  adrenalinGpuOfferDecline: (model: string) => Promise<void>;
  /** Removes the script's scheduled task (Windows asks for permission). `true` if it is gone. */
  adrenalinRemoveOldTask: () => Promise<boolean>;
  /** Permission to fix: SimFleet's task that only closes Adrenalin (Windows asks for permission). */
  adrenalinGrantPermission: () => Promise<boolean>;
  adrenalinRevokePermission: () => Promise<boolean>;
  /** (16/11) PMDG's EULA: read from the installed PMDG, and accepting it. */
  pmdgEula: () => Promise<PmdgEula | null>;
  pmdgEulaAccept: () => Promise<void>;
  /** (20/10) Opens TechLog if it is closed; if it doesn't let you choose the aircraft, it queues it. */
  techlogAction: (request: TechLogActionRequest) => Promise<TechLogActionResult>;
  techlogPending: (registration: string) => Promise<TechLogPendingOrder[]>;
  techlogCancelPending: (id: number) => Promise<void>;
  /** Opens the TechLog app minimized; `false` if it was already open. */
  techlogLaunch: (source: TechLogSource) => Promise<boolean>;
  /** (23/10) Cabin of the loaded Fenix (TechLog 2.1); `null` if it is not the active aircraft. */
  techlogCabin: (registration: string) => Promise<TechLogCabin | null>;
  /** (23/10) Live readings of the Fenix (TechLog 2.2); `null` if it is not the active aircraft. */
  techlogReadings: (registration: string) => Promise<TechLogReadings | null>;
  /** (23/10) Cabin lights or water pre-select (0–100, in steps of 25). */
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
  /** (01/11) Stage 5a: live cockpit (profiles) if it is the active aircraft. */
  techlogCockpit: (registration: string) => Promise<TechLogCockpitPage>;
  techlogCockpitAction: (request: TechLogCockpitRequest) => Promise<TechLogActionResult>;
  /** (01/11) Cabin layout; the last one seen if it is not the active aircraft. */
  techlogCabinPlan: (registration: string) => Promise<TechLogCabinPage>;
  /** (01/11) Seats and blocked seats (pre-flight notice). */
  techlogSeatInfo: (registration: string) => Promise<TechLogSeatInfo | null>;
  /** (01/11) The aircraft's flights in its TechLog (also with TechLog closed). */
  techlogFlights: (registration: string, limit?: number) => Promise<TechLogFlightsPage | null>;
  techlogFlightDetail: (registration: string, flightId: number) => Promise<TechLogFlightDetail | null>;
  /** (01/11) Saves a flight's text log or JSON to `path`. */
  techlogFlightSave: (registration: string, flightId: number, kind: "log" | "json", path: string) => Promise<void>;
  /** (01/11) Deletes a flight in TechLog (irreversible). */
  techlogFlightDelete: (registration: string, flightId: number) => Promise<TechLogActionResult>;
  /** (02/11) Stage 6 — launch sequences. */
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
  /** (05/11) With no folder and not ignored, forgets the airport. */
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
  /** «Continue now»: stops waiting at the current step. */
  launchSkipWait: () => Promise<void>;
  /** «Test»: opens only that step. */
  launchTestStep: (step: LaunchStep) => Promise<"opened" | "already">;
  /** (05/12) The sequence that opened the sim for this flight, if any. */
  launchSequenceForFlight: (flightId: number) => Promise<number | null>;
  launchScriptsPending: (steps: LaunchStep[]) => Promise<LaunchScriptPermission[]>;
  launchScriptsApprove: (hashes: string[]) => Promise<void>;
  /** (19/10) Gates and parking spots of an airport's installed GSX profile
   *  (Scenery map). `null` if there is no profile for that ICAO. */
  gsxAirportParkings: (icao: string) => Promise<GsxAirportParkings | null>;
  /** (v6.2.44) Checks for updates of the installed GSX profiles. (v6.2.58)
   *  Baseline detection: it only flags when the catalog moves beyond
   *  what was seen the first time (no false positives). */
  gsxCheckProfileUpdates: () => Promise<GsxProfileUpdate[]>;
  /** (v6.2.58) Marks a GSX update as handled: advances the baseline so
   *  the badge does not reappear (called when the badge is pressed). */
  gsxAckUpdate: (icao: string) => Promise<void>;
  /** (v6.2.60) Checks for updates of addons downloaded from flightsim.to via the
   *  embedded browser (compares the current updatedAt vs the baseline at install). */
  flightsimCheckUpdates: () => Promise<FlightsimUpdate[]>;
  /** (v6.2.60) Marks a flightsim.to addon as handled: advances its
   *  baseline so the badge does not reappear (called when the badge is pressed). */
  flightsimAckUpdate: (folderName: string) => Promise<void>;
  /** (v7) Progress of all achievements, computed from the flight history. */
  listAchievements: () => Promise<AchievementProgress[]>;
  /** (v6.2.74) 2020/2024 compatibility of an embedded download (by its
   *  temp path). null if that path did not come from a flightsim.to download. */
  flightsimDownloadMeta: (path: string) => Promise<FlightsimMeta | null>;
  /** (v6.2.74) Community destinations per MSFS version + the active version. */
  communityTargets: () => Promise<CommunityTargets>;
  /** (v6.2.55) Opens flightsim.to's EMBEDDED browser (rendering already fixed
   *  with disable_drag_drop_handler). You sign in there with your account,
   *  download, and the download is intercepted and installs itself. */
  openLiveryBrowser: (url?: string) => Promise<void>;
  /** (19/10) flightsim.to INSIDE Explore (child webview of the window). */
  fstoEmbedShow: (
    bounds: { x: number; y: number; width: number; height: number },
    url?: string,
  ) => Promise<void>;
  fstoEmbedBounds: (bounds: { x: number; y: number; width: number; height: number }) => Promise<void>;
  fstoEmbedHide: () => Promise<void>;
  /** (26/10) Reading of the flightsim.to account (no network). */
  fstoAccountStatus: () => Promise<FstoAccountStatus>;
  /** (26/10) Reads the flightsim.to account again now. */
  fstoAccountRefresh: () => Promise<FstoAccountStatus>;
  /** (25/10) Photo (data URL) of flightsim.to as it looks, to show it
   *  while a panel or modal covers the gap. `null` if it could not be taken. */
  fstoEmbedSnapshot: () => Promise<string | null>;
  fstoEmbedNav: (action: string) => Promise<void>;
  /** (v2.0.0) Installs GSX profile(s) from a file. Accepts loose
   *  `.ini`/`.py` files or `.zip`/`.rar` with several profiles inside.
   *  Returns the report with how many files were installed and which
   *  were ignored by extension. */
  gsxInstallProfile: (sourcePath: string) => Promise<GsxInstallReport>;
  /** (v1.1.4) Reads a local text file. Internal cap 10MB. */
  readTextFile: (path: string) => Promise<string>;
  /** (v6.2.3) Aircraft photo URL (planespotters, by registration). Done
   *  from Rust because the API requires a User-Agent with contact info that the webview
   *  cannot set. Returns `null` if there is no photo. */
  aircraftPhoto: (registration: string) => Promise<string | null>;
  /** (v6.2.4) Checks whether there is a GSX update (FSDreamTeam couatl). */
  gsxCheckUpdate: () => Promise<GsxUpdateInfo>;
  /** (v6.2.4) Marks a GSX version as installed (after updating). */
  gsxSetInstalledVersion: (version: string) => Promise<void>;
  /** (v6.2.8) Checks the current AIRAC cycle vs the installed one. */
  airacCheckUpdate: () => Promise<AiracUpdateInfo>;
  /** (v6.2.8) Marks an AIRAC cycle as installed (after updating). */
  airacSetInstalledCycle: (cycle: string) => Promise<void>;
  /** (v6.2.8) Path of the updater (Navigraph Hub) or null if not found. */
  airacUpdaterPath: () => Promise<string | null>;

  // (v2.0.0) Google Drive sync
  /** Current state of the Google integration. */
  cloudGetConfig: () => Promise<CloudConfig>;
  /** Starts the OAuth flow: opens a loopback listener, returns the URL
   *  for the UI to open in the browser. When the flow completes,
   *  the backend emits `cloud://oauth-completed`. */
  cloudStartOauth: () => Promise<CloudOauthStart>;
  /** Deletes the saved refresh_token + email (keeps the credentials
   *  to reconnect without pasting them again). */
  cloudDisconnect: () => Promise<void>;
  /** (v3.5.0 F3) Uploads ALL the local content to the cloud: overwrites
   *  the remote snapshot with the current state. */
  cloudUploadAll: () => Promise<CloudUploadReport>;
  /** (v3.5.0 F3) Downloads ONLY the flights that do not exist locally. Existing
   *  ones are NOT overwritten. Auto-closes ended_at=null. */
  cloudDownloadMissing: () => Promise<CloudDownloadReport>;
  /** (v2.0.2) Step-by-step diagnostics. Tests local credentials,
   *  refresh token, identity, Drive API reachable, correct scope. */
  cloudTestConnection: () => Promise<CloudTestReport>;
  /** (v3.5.0) Purges the cloud snapshot. Deletes the Drive file
   *  and resets `last_sync_at`. Local flights are NOT touched. */
  cloudPurge: () => Promise<CloudPurgeReport>;
  /** (F2) Imports the VAS-ACARS logbook (Virtual Airlines System).
   *  Walks `%LOCALAPPDATA%\VASystem\VAS-ACARS\flights\*.bin` and adds
   *  each new flight (dedup by UUID = filename) to the `flight_log`.
   *  V1 includes origin + aircraft + dates; destination stays NULL. */
  vasAcarsImport: () => Promise<VasImportReport>;
  /** (F2) Deletes all the flights from a specific source
   *  (e.g. "vas-acars", "msfs-logbook"). Does NOT touch SimConnect captures
   *  unless explicitly asked. */
  deleteFlightsBySource: (source: string) => Promise<DeleteBySourceReport>;
  /** Subscribes to the OAuth end event. */
  onCloudOauthCompleted: (
    cb: (event: CloudOauthCompletedEvent) => void,
  ) => Promise<() => void>;
  /** (v4.14.0 #2) Subscribes to cloud upload/download progress. The backend
   *  emits `cloud://progress` while it transfers the snapshot. */
  onCloudProgress: (
    cb: (event: CloudProgress) => void,
  ) => Promise<() => void>;


  // (v2.1.0) Drag-and-drop universal
  /** Inspects a dropped file and returns the list of detected
   *  items (GSX profiles, Community packages, etc). Creates a
   *  session that keeps the tempdir until commit/cancel. */
  dropInspect: (
    archivePath: string,
    password?: string | null,
  ) => Promise<DropInspection>;
  /** Installs the selected items (by `sourcePath`) of the session. */
  dropCommit: (
    sessionId: string,
    selectedPaths: string[],
    communityPath: string | null,
  ) => Promise<DropCommitReport>;
  /** Releases the session without installing anything. */
  dropCancel: (sessionId: string) => Promise<void>;
  /** (v8.3) Saves an `external_content` / `external_rest` item in the chosen
   *  folder (never in Community). `name` = name of the folder to create. */
  dropSaveExternal: (
    sessionId: string,
    sourcePath: string,
    destFolder: string,
    name: string | null,
  ) => Promise<SavedExternal>;
  /** (v8.3) Opens in Explorer: the folder, or the folder with the file
   *  selected if `isFile`. */
  revealPath: (path: string, isFile: boolean) => Promise<void>;
  /** (v8.3) State of the processing of an already-downloaded download in its Downloads
   *  panel job. `key`: hoster window (`hoster-dl-<job>`) or the job's id. */
  downloadJobStatus: (
    key: string,
    status: "processing" | "ready" | "installed" | "saved" | "failed" | "cancelled",
    message?: string | null,
    /** (02/11) With «installed»: folders that ended up in Community. */
    packages?: string[],
  ) => Promise<void>;
  /** (v4.7.0) Deletes the original dragged compressed file, after a
   *  successful installation and with the user's confirmation. */
  deleteDroppedArchive: (archivePath: string) => Promise<void>;

  // Updates
  /** Checks against GitHub Releases whether there is a version greater than the
   *  installed one. Returns `null` when we are up to date or when the
   *  query failed (offline, GitHub down, etc.). */
  checkForUpdate: () => Promise<UpdateInfo | null>;
  /** Downloads the installer of the given asset to `%TEMP%`, launches it in
   *  silent mode (`/S` NSIS · `/quiet` MSI), and closes the current app
   *  so the installer can replace the files on disk.
   *  If all goes well the app does not return: `exit(0)` kills it. If
   *  the download or the spawn fails, it returns an error. */
  installUpdate: (assetUrl: string, autoRestart?: boolean) => Promise<void>;
  checkRollback: () => Promise<{ available: boolean; version: string; releaseUrl: string }>;
  rollbackToPrevious: () => Promise<void>;
  /** Listener of the installer's download progress. It subscribes
   *  during `installUpdate` and is called on each chunk with bytes
   *  downloaded + total (may be `null` if the server did not send
   *  Content-Length). Returns unsubscribe. */
  onUpdateProgress: (
    cb: (p: { downloadedBytes: number; totalBytes: number | null }) => void,
  ) => Promise<() => void>;

  /** (v4.11.0) Resolves name/city/country of one or several ICAOs. */
  lookupAirports: (icaos: string[]) => Promise<AirportBrief[]>;
  /** (06/11) Card, MSFS settings, caches and Windows tips. */
  contentReport: (user: string | null) => Promise<ContentReport>;
  contentApply: (user: string, stamp: string, changes: ContentChange[]) => Promise<number>;
  contentRestore: (user: string, file: string) => Promise<void>;
  optimizerReport: () => Promise<OptimizerReport>;
  /** (06/11) Empties the marked caches, by id. */
  optimizerClean: (ids: string[]) => Promise<CleanedCache[]>;
  /** (06/11) METAR of the pointed pin; `null` if that airport does not publish one. */
  airportMetar: (icao: string) => Promise<AirportMetar | null>;
  /** (06/11) Type of some addons; `null` goes back to the detected one. */
  setAddonsUserType: (folders: string[], userType: AddonUserType | null) => Promise<void>;
  /** (06/11) Adds and removes tags on some addons. */
  editAddonsTags: (folders: string[], add: string[], remove: string[]) => Promise<void>;
  /** (24/10) FlightBook airport card. */
  /** (26/10) `flightIds`: only those flights (airline filter). */
  airportCard: (icao: string, flightIds?: number[] | null) => Promise<AirportCardData>;
  /** (24/10) Airport photo (local cached path) or null. */
  airportPhoto: (icao: string, name: string | null) => Promise<string | null>;
  /** (26/10) The airport's runways and helipads (OurAirports). */
  airportRunways: (icao: string) => Promise<AirportRunway[]>;

  // Community
  /** Scans the Community folder + syncs with the DB. */
  scanCommunity: () => Promise<ScanReport>;
  /** (v5.3.4) Installed MSFS versions: the splash asks whether both are present. */
  getInstalledSims: () => Promise<{ has2020: boolean; has2024: boolean }>;
  /** (v6) `true` if it runs in SAFE MODE (2nd instance without SimConnect/cloud). */
  isSafeMode: () => Promise<boolean>;
  /** (v6) `true` if the SimConnect watcher is active (forced in safe mode). */
  isWatcherActive: () => Promise<boolean>;
  /** (v7.4.2) Data dir of the test environment (`null` in the main one). */
  testEnvDataDir: () => Promise<string | null>;
  /** (v6.2.15) SimFleet process tree + RAM per process (diagnostics). */
  diagnosticsProcessTree: () => Promise<DiagProcReport>;
  /** (v6.2.16) Activity of the internal subsystems (SimConnect, tracking…). */
  diagnosticsAppMetrics: () => Promise<DiagAppMetrics>;
  /** (v6.2.19) Aircraft due for maintenance (>=75% on some component). */
  maintenanceAlerts: () => Promise<MaintAlert[]>;
  /** (v6 #1) Creates NTFS junctions of `packages` in the other MSFS
   *  version's Community (2020 ↔ 2024 cross-link). */
  crossLinkCreate: (
    otherCommunity: string,
    packages: CrossLinkPkg[],
  ) => Promise<CrossLinkResult>;
  /** (v6 #1) Cross-link offer emitted after installing a dual-compat scenery. */
  onCrossLinkOffer: (cb: (offer: CrossLinkOffer) => void) => Promise<UnlistenFn>;
  /** Lists all the packages in Community (already scanned). */
  listCommunityPackages: () => Promise<CommunityPackage[]>;
  /** (v6.1) Liveries inside a pack (parses its aircraft.cfg). */
  packLiveries: (installPath: string) => Promise<PackLivery[]>;
  /** Returns the known updates (compares cache vs installed). */
  listAvailableUpdates: () => Promise<AvailableUpdate[]>;
  /** Does an active sweep: queries for each installed ICAO. */
  refreshUpdatesForInstalled: () => Promise<RefreshSummary>;
  /** Deletes the package's directory in ALL the detected Communities
   *  (Steam 2020, MS Store 2020, Steam 2024, MS Store 2024) + extra folders
   *  (Documents\MSFS Sceneries\…) + DB rows. Returns a
   *  report with the paths deleted, the ones that failed and how many DB
   *  rows were cleaned. */
  /** `deleteTarget`: if it is a link, it also deletes its real folder. */
  uninstallCommunityPackage: (folderName: string, deleteTarget?: boolean) => Promise<UninstallReport>;

  /** Data URL `data:image/<mime>;base64,...` with the package's
   *  thumbnail, or `null` if none was found. The backend reads and
   *  encodes the file; this avoids the asset protocol's scope problem
   *  with arbitrary paths outside the app folder. */
  packageThumbnail: (folderName: string) => Promise<string | null>;

  /** (v3.0.0) Scans PMDG liveries in the Community folder.
   *  Parses each `aircraft.cfg` inside packages with the prefix
   *  `pmdg-aircraft-*-liveries` and returns title, tail number,
   *  airline and thumbnail (absolute path). */
  listPmdgLiveries: () => Promise<PmdgLivery[]>;

  /** (v4.25.0) Turns a package on/off by renaming its layout.json.
   *  With cascade=true it propagates to the addons linked in the Link Map
   *  (transitive and cycle-safe). */
  setPackageEnabled: (
    folderName: string,
    enabled: boolean,
    cascade: boolean,
  ) => Promise<ToggleReport>;
  /** (v4.25.0) Bulk toggle: Enable All / Disable All. The list of
   *  folders defines the exact scope (the backend does not decide). */
  setPackagesEnabled: (
    folderNames: string[],
    enabled: boolean,
  ) => Promise<ToggleReport>;
  /** (v4.25.0) Link Map edges (auto from the manifest + manual). */
  listAddonLinks: () => Promise<AddonLink[]>;
  /** (v4.25.0) Creates a manual source → target edge. */
  addAddonLink: (sourceFolder: string, targetFolder: string) => Promise<void>;
  /** (05/11) Sets or removes the condition of a manual link. */
  setAddonLinkConditions: (
    sourceFolder: string,
    targetFolder: string,
    conditions: LinkConditions | null,
  ) => Promise<void>;
  /** (v4.25.0) Deletes an edge (auto or manual). */
  removeAddonLink: (
    sourceFolder: string,
    targetFolder: string,
  ) => Promise<void>;
  /** (v4.25.0) Persisted positions of the Link Map nodes. */
  listAddonNodePositions: () => Promise<AddonNodePosition[]>;
  /** (v4.25.0) Saves positions after a drag (bulk upsert). */
  saveAddonNodePositions: (positions: AddonNodePosition[]) => Promise<void>;
  /** (v5.0.0) Reads/generates the addon's performance (FPS) manifest.
   *  `null` if the scenery has no detectable optional objects. */
  perfReadConfig: (
    installPath: string,
    folderName: string,
    icao: string | null,
  ) => Promise<PerfConfig | null>;
  /** (v5.0.0) Enables/disables a performance option (renames the
   *  option's `.bgl`↔`.bgl.off` files atomically). */
  perfToggleOption: (
    installPath: string,
    optionId: string,
    enable: boolean,
  ) => Promise<PerfToggleResult>;
  /** (v5.0.0) Enriches the manifest with the "Optional Configuration" note
   *  from the installed DEV. The backend resolves the page by creator+folder. */
  perfEnrichFromSource: (
    installPath: string,
    folderName: string,
    icao: string | null,
    creator: string | null,
  ) => Promise<PerfConfig | null>;
  /** (v5.0.0) Returns the folderNames that DO have optional objects
   *  (for the optimizable badge). Scans the installPath → covers
   *  local sceneries. */
  perfListOptimizable: (
    items: { folderName: string; installPath: string }[],
  ) => Promise<string[]>;
  /** (v5.0.0) Bulk scanner: for each installed airport it looks up its
   *  page on SceneryAddons, downloads the "Optional Configuration" note and
   *  writes the config if it has one. Returns the folderNames that ended up
   *  optimizable (for their badges). */
  perfScanAllFromSource: (
    items: {
      folderName: string;
      installPath: string;
      icao: string | null;
      creator: string | null;
    }[],
  ) => Promise<string[]>;
  /** (v4.26.0) The backend downloaded new images from Wikipedia for
   *  airports without a thumbnail; the frontend must invalidate its cache. */
  onThumbsUpdated: (cb: (count: number) => void) => Promise<UnlistenFn>;

  /** Scrape the changelog from the addon's detail page. */
  fetchChangelog: (pageUrl: string) => Promise<Changelog>;

  // SimBrief
  getSimbriefPilotId: () => Promise<string | null>;
  setSimbriefPilotId: (pilotId: string) => Promise<void>;
  refreshSimbrief: () => Promise<SimBriefRefreshResult>;
  listSimbriefFlights: () => Promise<SimBriefFlight[]>;
  deleteSimbriefFlight: (ofpId: string) => Promise<void>;
  /** (19/10) Marks an OFP as "Not mine" (shared SimBrief account). */
  simbriefExcludeOfp: (ofpId: string) => Promise<void>;
  /** (19/10) Startup lock with the Windows account. */
  licenseStatus: () => Promise<LicenseStatus>;
  licenseRefresh: () => Promise<LicenseStatus>;
  licenseSignIn: () => Promise<LicenseStatus>;
  licenseRequest: (note?: string | null) => Promise<boolean>;
  setActiveView: (view: string) => Promise<void>;
  licenseSignOut: () => Promise<LicenseStatus>;
  licenseAccessToken: () => Promise<string>;
  /** (19/10) All the account's OFPs (only for the Crew VS rival). */
  listSimbriefFlightsAll: () => Promise<SimBriefFlight[]>;

  // Dismiss de updates
  /** (v6.2.22) `latestVersion` scopes the dismissal to THAT version: if a newer
   *  one comes out the notice reappears. */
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
  /** (v7.1) Pushes the locale ("es"/"en") to the backend for its messages. */
  setBackendLocale: (locale: string) => Promise<void>;
  setAutostart: (enabled: boolean) => Promise<boolean>;
  clearCaches: () => Promise<number>;
  resetSettings: () => Promise<number>;
  /** Compresses the Community folder into a .zip. `destPath` can be
   *  a directory (the app names it with a timestamp) or a specific
   *  .zip. */
  backupCommunity: (destPath: string) => Promise<BackupResult>;
  /** Exports the inventory to CSV / TXT / JSON. */
  exportAddons: (destPath: string, format: ExportFormat) => Promise<ExportResult>;
  /** Native «save as» dialog: returns the chosen path or null if
   *  the user cancelled. */
  pickSavePath: (defaultName: string, filters?: { name: string; extensions: string[] }[]) => Promise<string | null>;
  /** (v6.2.30 / R7) Writes a data-URL/base64 to disk. Used by the
   *  shareable cards and the Wrapped to save the rasterized PNG. */
  saveBinaryFile: (path: string, base64: string) => Promise<void>;
  /** Native «select folder» dialog. */
  /** (v8.3) Optional `title`/`defaultPath` (external save dialog). */
  pickFolderPath: (opts?: { title?: string; defaultPath?: string }) => Promise<string | null>;
  /** (v1.1.4) Opens the native file picker. Returns the path or null if
   *  the user cancelled. Accepts optional filters `[{name, extensions}]`
   *  like `pickSavePath`. Multi=false. */
  pickFilePath: (
    filters?: { name: string; extensions: string[] }[],
  ) => Promise<string | null>;
  /** (v1.1.4) Multi-select of files. Useful for "Import inventory"
   *  where the user can select several exports at once. */
  pickFilePaths: (
    filters?: { name: string; extensions: string[] }[],
  ) => Promise<string[]>;

  // Flight log (SimConnect)
  listFlightLog: () => Promise<FlightLogEntry[]>;
  /** Real polyline (points every ~10s) of a flight. The detail
   *  view draws it on the FlightBook map. */
  getFlightTrack: (flightId: number) => Promise<FlightTrackPoint[]>;
  /** (v4.23.0) Interrupted flights (blackout/abrupt close) pending
   *  review: the modal asks whether to keep or delete. */
  listIncompleteFlights: () => Promise<FlightLogEntry[]>;
  /** (v4.23.0) Keep an incomplete flight: it becomes completed. */
  keepPartialFlight: (id: number) => Promise<void>;
  /** (v3.26.0 P7.10) Flight damage/stress verdict. */
  analyzeFlightDamage: (flightId: number) => Promise<DamageReport>;
  /** Edits fields manually: `null` leaves the column untouched.
   *  Used by the "Edit" modal of the detail panel. */
  updateFlightLogEntry: (id: number, input: UpdateFlightInput) => Promise<void>;
  deleteFlightLogEntry: (id: number) => Promise<void>;
  /** Subscribes a callback to flight_log changes (emitted by the
   *  watcher when a flight starts or ends). */
  onFlightLogChange: (cb: () => void) => Promise<UnlistenFn>;
  /** Current state of the flight watcher (MSFS process + OFP). */
  getFlightStatus: () => Promise<FlightStatus>;
  /** Subscribes a callback to flight state changes:
   *  the watcher emits `flight://current` when it changes. */
  onFlightStatus: (cb: (status: FlightStatus) => void) => Promise<UnlistenFn>;

  /** Returns the persisted score (fast: it does not recompute unless it is
   *  empty). Used by the ChecklistWidget on open. */
  scoreGetReport: (flightId: number) => Promise<ScoreReport>;
  /** List of distinct airlines in the history (filter chips). */
  listAirlines: () => Promise<AirlineTag[]>;
  /** (v6 #2a) Hangar analytics: top aircraft, airports, FPM health. */
  hangarAnalytics: () => Promise<HangarAnalytics>;
  /** (26/10) Sheet of an aircraft type, airline or Hangar destinations. */
  hangarInsight: (filter: HangarInsightFilter) => Promise<HangarInsight>;
  /** (v6.1) Economy per airline: base value, revenue vs costs, balance.
   *  Recalculates consuming the current flights (+ GSX receipts). No screen
   *  yet; the contract is ready for when the UI gets built. */
  airlineEconomy: () => Promise<AirlineLedger[]>;
  /** (v6.1) Time series of an airline's balance (detail chart). */
  airlineBalanceHistory: (key: string) => Promise<BalancePoint[]>;
  /** (#10) Baggage GSX loaded for a flight (empty without a receipt). */
  flightGsxBaggage: (flightId: number) => Promise<GsxHold[]>;
  /** (#8) The economy of the last recompute, without recomputing (instant). */
  airlineEconomyStored: () => Promise<AirlineLedger[]>;
  /** (#23) What a problem report about `area` would carry. */
  bugReportCollect: (area: string) => Promise<ReportCollected>;
  /** (#23) Sends a problem report (or keeps it to retry later). */
  bugReportSend: (input: ReportInput) => Promise<ReportOutcome>;
  /** (#23) Reports kept to retry. */
  bugReportPending: () => Promise<number>;
  /** (#23) The pilot's reports with the developer's answers. */
  bugReportMine: () => Promise<MyReport[]>;
  bugReportSeen: (replyIds: number[]) => Promise<void>;
  /** (05/12) The pilot writes to the developer in one of his reports. */
  bugReportMessage: (id: number, body: string) => Promise<ReportReply>;
  /** (05/12) The pilot rates a resolved report. */
  bugReportRate: (id: number, satisfied: boolean, comment: string | null) => Promise<void>;
  /** (#23) PNG data URL of SimFleet's window as it looks now. */
  captureMainWindow: () => Promise<string | null>;
  /** (v8.3 · Stage 6.1) Where an aircraft is (last landing or transfer). */
  aircraftLocation: (registration: string) => Promise<AircraftLocation>;
  /** (v8.3) Cost and duration of a transfer between two airports. */
  ferryQuote: (fromIcao: string, toIcao: string, model?: string | null) => Promise<FerryQuote>;
  /** (v8.3) Requests a transfer of the aircraft to `toIcao` (charged to its airline). */
  ferryRequest: (registration: string, toIcao: string, model?: string | null) => Promise<Ferry>;
  /** (v8.3) Cancels a requested transfer that has not arrived yet (not charged). */
  ferryCancel: (id: number) => Promise<void>;
  /** (v8.3 · 6.2d) Reserves the aircraft: on landing it stays for the user. */
  aircraftReserve: (registration: string) => Promise<Reservation>;
  /** (v8.3 · 6.2d) Cancels an active reservation. */
  aircraftReservationCancel: (id: number) => Promise<void>;
  /** (v8.3 · Stage 6.2a) State of the OpenSky real flights. */
  openskyStatus: () => Promise<OpenSkyStatus>;
  /** (v8.3) Downloads the pending OpenSky windows now. */
  openskySyncNow: () => Promise<OpenSkySyncReport>;
  /** (v8.3) Tests and saves the activation code for the OpenSky keys. */
  openskySetActivation: (code: string) => Promise<OpenSkyStatus>;
  openskySetEnabled: (on: boolean) => Promise<OpenSkyStatus>;
  /** (v8.3 · Stage 6.2b) Real fleet of an airline (by ICAO). */
  airlineFleet: (airlineIcao: string) => Promise<AirlineFleet>;
  /** (v6.1) An airline's management policy (maintenance + services). */
  airlinePolicy: (key: string) => Promise<AirlinePolicy>;
  /** (v6.1) Saves the policy and recalculates the ledger. */
  setAirlinePolicy: (key: string, policy: AirlinePolicy) => Promise<void>;
  /** (v6.1) Maintenance of an airline's fleet (wear per aircraft). */
  airlineFleetMaintenance: (key: string) => Promise<AircraftMaint[]>;
  /** (v6.1) Real maintenance history of a registration. */
  aircraftMaintenanceHistory: (registration: string) => Promise<MaintRecord[]>;
  /** (v6 #2a) Pilot profile + level/XP. */
  pilotProfile: () => Promise<PilotProfile>;
  pilotNameState: () => Promise<PilotNameState>;
  pilotNameSet: (name: string) => Promise<PilotProfile>;
  crewGet: () => Promise<CrewState>;
  crewAdd: (code: string) => Promise<CrewState>;
  crewRespond: (identity: string, accept: boolean) => Promise<CrewState>;
  crewRemove: (identity: string) => Promise<CrewState>;
  /** (04/12) Friends' activity: live status and latest flight of each friend. */
  crewActivity: () => Promise<CrewActivity[]>;
  /** (v6 #2b) Best Landings recording config. */
  recordingConfig: () => Promise<RecordingConfig>;
  autosaveConfig: () => Promise<AutosaveConfig>;
  autosaveSetConfig: (config: AutosaveConfig) => Promise<AutosaveConfig>;
  flightSaves: (flightId: number) => Promise<FlightSave[]>;
  autosaveFolders: () => Promise<AutosaveFolders>;
  /** (05/12) Saves folder chosen by the pilot (null: back to the default). */
  autosaveSetDir: (path: string | null) => Promise<AutosaveFolders>;
  /** (05/12) Opens a folder in Windows Explorer. */
  autosaveOpenDir: (path: string) => Promise<void>;
  /** (05/12) «Save now» for the current flight; the result is `autosave://saved`. */
  autosaveSaveNow: () => Promise<void>;
  /** Loads a .FLT in the sim (`flightId`: that SimFleet flight continues). */
  autosaveLoad: (path: string, flightId: number | null) => Promise<void>;
  /** (v6 #2b) State of the recording engine (built-in, no downloads). */
  recordingEngineStatus: () => Promise<EngineStatus>;
  /** (v6 #2b) Emits a test OSD event (without flying). */
  osdTest: () => Promise<void>;
  /** (v6 #2b) Log from the OSD window (diagnostics). */
  osdDebug: (msg: string) => Promise<void>;
  /** (v6.2.5) Shows the OSD and forces it to the top of the z-order (above the sim). */
  osdShowTopmost: () => Promise<void>;
  /** (v6 #2b) Lists the saved landing clips. */
  listLandingClips: () => Promise<LandingClip[]>;
  /** (v6 #2b) Marks/unmarks a clip as a favorite. */
  setLandingFavorite: (id: string, favorite: boolean) => Promise<void>;
  /** (v6 #2b) Deletes a clip (file + manifest). */
  deleteLandingClip: (id: string) => Promise<void>;
  /** (16/11) Clip thumbnail (the one Windows provides), `data:` URL or null. */
  landingClipThumbnail: (id: string) => Promise<string | null>;
  /** Events emitted by the watcher when auto-scoring a flight. */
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
  // `tauri-plugin-opener` replaces the old `plugin-shell` for
  // opening paths and URLs. Key difference: `openPath` invokes the
  // system shell (Explorer on Windows, Finder on macOS) without
  // requiring the path to be declared in `tauri.conf.json`;
  // `plugin-shell.open` rejected paths that didn't match the scope
  // and that is why "Open folder" failed silently for the installed
  // addons.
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
    // Dynamic import: the plugin does not exist in demo mode (pure browser)
    // and we don't want that build to fail because of a missing dep.
    const { open } = await import("@tauri-apps/plugin-dialog");
    const selected = await open({
      multiple: false,
      directory: false,
      title: t("install.file_dialog_title"),
      filters: [
        { name: t("install.file_dialog_filter"), extensions: ["zip", "rar", "7z"] },
      ],
    });
    if (selected === null) return null;
    // The plugin returns `string | string[]`; `multiple:false` already
    // guarantees the first case, but we flatten for safety.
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
  gsxServicesNow: () => invoke<GsxServices | null>("gsx_services_now"),
  gsxListInstalledIcaos: () => invoke<string[]>("gsx_list_installed_icaos"),
  gsxLocalProfiles: () => invoke<GsxLocalProfile[]>("gsx_local_profiles"),
  simAirports: () => invoke<SimAirport[]>("sim_airports"),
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
  adrenalinGpuOffer: () => invoke<AdrenalinGpuOffer | null>("adrenalin_gpu_offer"),
  adrenalinGpuOfferApply: (model) => invoke<[boolean, AdrenalinLine[]]>("adrenalin_gpu_offer_apply", { model }),
  adrenalinGpuOfferDecline: (model) => invoke<void>("adrenalin_gpu_offer_decline", { model }),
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
  launchSequenceForFlight: (flightId) => invoke<number | null>("launch_sequence_for_flight", { flightId }),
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
  openLiveryBrowser: (url) => invoke<void>("open_livery_browser", { url: url ?? null }),
  fstoEmbedShow: (bounds, url) =>
    invoke<void>("fsto_embed_show", { bounds, url: url ?? null }),
  fstoEmbedBounds: (bounds) => invoke<void>("fsto_embed_bounds", { bounds }),
  fstoEmbedHide: () => invoke<void>("fsto_embed_hide"),
  fstoAccountStatus: () => invoke<FstoAccountStatus>("fsto_account_status"),
  fstoAccountRefresh: () => invoke<FstoAccountStatus>("fsto_account_refresh"),
  fstoEmbedSnapshot: () => invoke<string | null>("fsto_embed_snapshot"),
  fstoEmbedNav: (action) => invoke<void>("fsto_embed_nav", { action }),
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
  cloudStartOauth: () => invoke<CloudOauthStart>("cloud_start_oauth"),
  cloudDisconnect: () => invoke<void>("cloud_disconnect"),
  cloudUploadAll: () => invoke<CloudUploadReport>("cloud_upload_all"),
  cloudDownloadMissing: () =>
    invoke<CloudDownloadReport>("cloud_download_missing"),
  cloudTestConnection: () =>
    invoke<CloudTestReport>("cloud_test_connection"),
  cloudPurge: () => invoke<CloudPurgeReport>("cloud_purge"),
  vasAcarsImport: () => invoke<VasImportReport>("vas_acars_import"),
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

  // (v7.4.2) Four components query this (splash, banner, titlebar
  // badge and bell) and two repeat it every 15 min + on every `focus` →
  // in the logs each check came out TWICE and switching sim↔app burned
  // GitHub's API quota (60 req/h unauthenticated). We share the same promise
  // for 60 s: a single real request per burst.
  checkForUpdate: (() => {
    let last: { at: number; p: Promise<UpdateInfo | null> } | null = null;
    return () => {
      const now = Date.now();
      if (last && now - last.at < 60_000) return last.p;
      const p = invoke<UpdateInfo | null>("check_for_update");
      last = { at: now, p };
      // A failure is not cached: the next attempt queries again.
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
    // Lazy-import of the event: non-Tauri environments (vitest, demo
    // mode) do not ship `@tauri-apps/api/event` with a real channel.
    const { listen } = await import("@tauri-apps/api/event");
    const unlisten = await listen<{
      downloadedBytes: number;
      totalBytes: number | null;
    }>("updater://progress", (e) => cb(e.payload));
    return () => unlisten();
  },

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
  listSimbriefFlights: () => invoke<SimBriefFlight[]>("list_simbrief_flights"),
  deleteSimbriefFlight: (ofpId) =>
    invoke<void>("delete_simbrief_flight", { ofpId }),
  simbriefExcludeOfp: (ofpId) =>
    invoke<void>("simbrief_exclude_ofp", { ofpId }),
  licenseStatus: () => invoke<LicenseStatus>("license_status"),
  licenseRefresh: () => invoke<LicenseStatus>("license_refresh"),
  licenseSignIn: () => invoke<LicenseStatus>("license_sign_in"),
  licenseRequest: (note) => invoke<boolean>("license_request", { note: note ?? null }),
  setActiveView: (view) => invoke<void>("set_active_view", { view }),
  licenseSignOut: () => invoke<LicenseStatus>("license_sign_out"),
  licenseAccessToken: () => invoke<string>("license_access_token"),
  listSimbriefFlightsAll: () =>
    invoke<SimBriefFlight[]>("list_simbrief_flights_all"),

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
  listIncompleteFlights: () =>
    invoke<FlightLogEntry[]>("list_incomplete_flights"),
  keepPartialFlight: (id) => invoke<void>("keep_partial_flight", { id }),
  analyzeFlightDamage: (flightId) =>
    invoke<DamageReport>("analyze_flight_damage", { flightId }),
  updateFlightLogEntry: (id, input) =>
    invoke<void>("update_flight_log_entry", { id, input }),
  deleteFlightLogEntry: (id) => invoke<void>("delete_flight_log_entry", { id }),
  onFlightLogChange: (cb) => listen<unknown>("flightlog://changed", () => cb()),
  getFlightStatus: () => invoke<FlightStatus>("get_flight_status"),
  onFlightStatus: (cb) =>
    listen<FlightStatus>("flight://current", (event) => cb(event.payload)),

  scoreGetReport: (flightId) =>
    invoke<ScoreReport>("score_get_report", { flightId }),
  listAirlines: () => invoke<AirlineTag[]>("list_airlines"),
  hangarAnalytics: () => invoke<HangarAnalytics>("hangar_analytics"),
  hangarInsight: (filter) => invoke<HangarInsight>("hangar_insight", { filter }),
  airlineEconomy: () => invoke<AirlineLedger[]>("airline_economy"),
  airlineBalanceHistory: (key) =>
    invoke<BalancePoint[]>("airline_balance_history", { key }),
  flightGsxBaggage: (flightId) => invoke<GsxHold[]>("flight_gsx_baggage", { flightId }),
  airlineEconomyStored: () => invoke<AirlineLedger[]>("airline_economy_stored"),
  bugReportCollect: (area) => invoke<ReportCollected>("bug_report_collect", { area }),
  bugReportSend: (input) => invoke<ReportOutcome>("bug_report_send", { input }),
  bugReportPending: () => invoke<number>("bug_report_pending"),
  bugReportMine: () => invoke<MyReport[]>("bug_report_mine"),
  bugReportSeen: (replyIds) => invoke<void>("bug_report_seen", { replyIds }),
  bugReportMessage: (id, body) => invoke<ReportReply>("bug_report_message", { id, body }),
  bugReportRate: (id, satisfied, comment) => invoke<void>("bug_report_rate", { id, satisfied, comment }),
  captureMainWindow: () => invoke<string | null>("capture_main_window"),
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
  openskySetEnabled: (on) => invoke<OpenSkyStatus>("opensky_set_enabled", { on }),
  airlineFleet: (airlineIcao) => invoke<AirlineFleet>("airline_fleet", { airlineIcao }),
  airlinePolicy: (key) => invoke<AirlinePolicy>("airline_policy", { key }),
  setAirlinePolicy: (key, policy) =>
    invoke<void>("set_airline_policy", { key, policy }),
  airlineFleetMaintenance: (key) =>
    invoke<AircraftMaint[]>("airline_fleet_maintenance", { key }),
  aircraftMaintenanceHistory: (registration) =>
    invoke<MaintRecord[]>("aircraft_maintenance_history", { registration }),
  pilotProfile: () => invoke<PilotProfile>("pilot_profile"),
  pilotNameState: () => invoke<PilotNameState>("pilot_name_state"),
  pilotNameSet: (name: string) => invoke<PilotProfile>("pilot_name_set", { name }),
  crewGet: () => invoke<CrewState>("crew_get"),
  crewAdd: (code: string) => invoke<CrewState>("crew_add", { code }),
  crewRespond: (identity: string, accept: boolean) => invoke<CrewState>("crew_respond", { identity, accept }),
  crewRemove: (identity: string) => invoke<CrewState>("crew_remove", { identity }),
  crewActivity: () => invoke<CrewActivity[]>("crew_activity"),
  recordingConfig: () => invoke<RecordingConfig>("recording_config"),
  autosaveConfig: () => invoke<AutosaveConfig>("autosave_config"),
  autosaveSetConfig: (config) => invoke<AutosaveConfig>("autosave_set_config", { config }),
  flightSaves: (flightId) => invoke<FlightSave[]>("flight_saves", { flightId }),
  autosaveFolders: () => invoke<AutosaveFolders>("autosave_folders"),
  autosaveSetDir: (path) => invoke<AutosaveFolders>("autosave_set_dir", { path }),
  autosaveOpenDir: (path) => invoke<void>("autosave_open_dir", { path }),
  autosaveSaveNow: () => invoke<void>("autosave_save_now"),
  autosaveLoad: (path, flightId) => invoke<void>("autosave_load", { path, flightId }),
  recordingEngineStatus: () =>
    invoke<EngineStatus>("recording_engine_status"),
  osdTest: () => invoke<void>("osd_test"),
  osdDebug: (msg) => invoke<void>("osd_debug", { msg }),
  osdShowTopmost: () => invoke<void>("osd_show_topmost"),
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

// (02/11) Demo of the startup sequence.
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
    name: "Default",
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
/** (v6.1) In-memory airline policies for demo mode (browser). */
const demoPolicies = new Map<string, AirlinePolicy>();

function demoEmit(job: DownloadJob) {
  demoJobs.set(job.id, job);
  demoListeners.forEach((cb) => cb(job));
}

let demoPilotName = "Daniel";
let demoCrew: CrewState = {
  identity: "daniel",
  code: "ABCD2345",
  friends: [
    { identity: "hector", name: "Héctor", status: "accepted", since: "2026-12-04T19:05:38Z" },
    { identity: "demo-1", name: "Ana", status: "incoming", since: "2026-12-04T20:00:00Z" },
  ],
};
let demoAutosave: AutosaveConfig = { enabled: true, intervalMin: 10, minAglFt: 1000 };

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
    // In demo mode there is no file system to open; we
    // log it so it is obvious during UI development.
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
    // No native dialog: we return a simulated result so the
    // UI can test the happy path.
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
    // no-op in the demo
  },

  async gsxServicesNow() {
    return null;
  },
  async gsxLookup(icao) {
    // In demo mode we simulate that only LFPG and KJFK have a GSX profile;
    // that is enough to validate both branches (badge yes / badge no)
    // in the browser without touching the network.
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
  async techlogAircraft(registration) {
    if (registration.replace(/[^A-Za-z0-9]/g, "").toUpperCase() !== "N321US") return null;
    return demoTechLogAircraft();
  },
  async techlogManagedRegistrations() {
    return ["N321US"];
  },
  // (19/10) Demo: the rest of the aircraft use SimFleet's Tech Log.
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
    return { ok: true, message: "Demo: in the real app, SimFleet records this." };
  },
  async mxFlight(flightId: number) {
    // (26/10) Demo: SimFleet Tech Log record of a flight.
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
      gpu: null,
    } as AdrenalinStatus;
  },
  async adrenalinRuns() {
    return [] as AdrenalinRun[];
  },
  async adrenalinSetEnabled() {},
  async adrenalinGpuOffer() {
    return null;
  },
  async adrenalinGpuOfferApply(): Promise<[boolean, AdrenalinLine[]]> {
    return [false, []];
  },
  async adrenalinGpuOfferDecline() {},
  async adrenalinRunNow(): Promise<AdrenalinRun> {
    throw new Error("Only in the desktop app");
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
  // (20/10) Demo: without a real TechLog, the orders stay queued.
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
  // (23/10) Demo: sample cabin to see the panel without the sim.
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
        g("Engine oil", [["Quantity 1", 17.2, "qt", 1], ["Quantity 2", 16.8, "qt", 1], ["Pressure 1", 42, "psi", 0], ["Pressure 2", 41, "psi", 0], ["Temperature 1", 88, "°C", 0], ["Temperature 2", 90, "°C", 0]]),
        g("Engines", [["Vibration 1", 0.6, "", 1], ["Vibration 2", 0.7, "", 1], ["N1 limit climb", 89.1, "%", 1], ["N1 limit TOGA", 95.4, "%", 1], ["N1 limit FLEX", 91.0, "%", 1]]),
        g("Hydraulics", [["Green pressure", 3008, "psi", 0], ["Blue pressure", 2995, "psi", 0], ["Yellow pressure", 3011, "psi", 0], ["Green quantity", 14.1, "L", 1], ["Blue quantity", 6.4, "L", 1], ["Yellow quantity", 12.3, "L", 1]]),
        g("Electrical and air", [["Battery 1", 25.9, "V", 1], ["Battery 2", 26.1, "V", 1], ["Cabin pressure", 14.69, "psi", 2], ["Cabin differential", 0, "psi", 2], ["Cockpit air", 22, "°C", 0]]),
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
  // (01/11) Demo: without TechLog, the new screens say it is closed.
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
  // (02/11) Demo: sequences in memory; «Launch» opens nothing.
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
  // (03/11) Demo: modes and sets in memory; no addon is touched.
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
  async launchSequenceForFlight() {
    return null;
  },
  async launchTestStep() {
    return "opened";
  },
  async gsxAirportParkings(icao: string) {
    // (26/10) Demo: a few gates with `airlinecodes` (ICAO, IATA and handling).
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
  async gsxInstallProfile(_sourcePath) {
    return {
      archiveKind: "single",
      installedFiles: [],
      skippedFiles: [],
    };
  },
  async readTextFile(_path) {
    throw new Error("readTextFile not available in demo mode");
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
          name: "Demo mode",
          ok: false,
          detail: "Not available outside Tauri.",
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
    // In demo mode we always simulate that there is a new version, so
    // the banner can be iterated on without starting the real app.
    await sleep(120);
    return {
      currentVersion: "0.1.0",
      latestVersion: "0.2.0",
      releaseUrl: "https://github.com/Daniiel18/SimFleet/releases/latest",
      assetUrl: null,
      notesMarkdown:
        "## What's new\n\n- **GSX integration**: badge on every result with an available profile.\n- **World map**: world view with green clustering.\n- Fixed several crashes when cancelling torrents.\n",
      publishedAt: new Date().toISOString(),
    };
  },
  async installUpdate() {
    console.info("[demo] installUpdate called (no-op)");
  },
  async checkRollback() {
    return { available: true, version: "v8.4.1", releaseUrl: "" };
  },
  async rollbackToPrevious() {
    console.info("[demo] rollbackToPrevious called (no-op)");
  },
  async onUpdateProgress() {
    // In demo no event arrives, we only return an empty unsubscribe
    // so the caller can clean up without extra checks.
    return async () => {};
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
    // The demo pretends MDSD has an update available.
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
  async listSimbriefFlights() {
    return [];
  },
  async deleteSimbriefFlight() {},
  async simbriefExcludeOfp() {},
  async licenseStatus() {
    return { state: "ok", email: null, expiresAt: null, reauthAt: null, message: null } as LicenseStatus;
  },
  async licenseRefresh() {
    return { state: "ok", email: null, expiresAt: null, reauthAt: null, message: null } as LicenseStatus;
  },
  async licenseRequest() {
    return true;
  },
  async setActiveView() {},
  async licenseSignIn() {
    return { state: "ok", email: null, expiresAt: null, reauthAt: null, message: null } as LicenseStatus;
  },
  async licenseAccessToken() {
    return "";
  },
  async licenseSignOut() {
    return { state: "signed_out", email: null, expiresAt: null, reauthAt: null, message: null } as LicenseStatus;
  },
  async listSimbriefFlightsAll() {
    return [];
  },
  async fetchChangelog(pageUrl) {
    return {
      sourceUrl: pageUrl,
      lines: [
        "v2.4.0 — Demo changelog: new textures and glide path fix.",
        "v2.3.5 — Demo: fixed fit in MSFS 2024.",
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
      desktopNotices: true,
      onboardingCompleted: true, // demo: skip tour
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
      simVersion: "msfs2020", // demo: skip the choice modal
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
  async hangarInsight(_filter: HangarInsightFilter) {
    // (26/10) Demo: a sample sheet.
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
  // (v8.3) Demo: the aircraft is where its last sample flight ended.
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
  // (v8.3) Demo: no OpenSky keys.
  async openskyStatus() {
    return {
      configured: false,
      needsCode: false,
      enabled: true,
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
  async openskySetEnabled() {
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
  async flightGsxBaggage() {
    return [];
  },
  async bugReportCollect(area) {
    return {
      publicContext: { build: "demo", sim: "MSFS 2024", windows: "Windows 11" },
      context: { area, screen: area, navigation: [], flight: null, recentErrors: [] },
      logs: "[INFO] demo log line",
      logLines: 1,
    };
  },
  async bugReportSend() {
    return { status: "queued", reason: "test_env" } as const;
  },
  async bugReportPending() {
    return 0;
  },
  async bugReportMine() {
    return [
      {
        id: 1,
        code: "SF-R-0001",
        kind: "bug",
        title: "El mapa no carga al abrir FlightBook",
        status: "in_progress",
        issueUrl: null,
        createdAt: new Date(Date.now() - 86400000).toISOString(),
        updatedAt: new Date().toISOString(),
        isTest: false,
        replies: [
          {
            id: 1,
            body: "Gracias, ya lo reproduje. Sale en la próxima versión.",
            author: "dev",
            createdAt: new Date().toISOString(),
            seenAt: null,
          },
        ],
        doneAt: null,
        rating: null,
        ratingComment: null,
        ratedAt: null,
      },
    ] satisfies MyReport[];
  },
  async bugReportSeen() {},
  async bugReportMessage(_id, body) {
    return { id: Date.now(), body, author: "pilot", createdAt: new Date().toISOString(), seenAt: null };
  },
  async bugReportRate() {},
  async captureMainWindow() {
    return null;
  },
  async airlineEconomyStored() {
    return this.airlineEconomy();
  },
  async airlineBalanceHistory(key) {
    const all = await this.airlineEconomy();
    const led = all.find((a) => a.key === key) ?? all[0];
    if (!led) return [];
    const n = Math.max(led.flights, 1);
    const purchase = led.lowcost ? 55e6 : 120e6;
    // Deterministic PRNG per key → the curve is stable across reloads.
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
      label: "Start",
      kind: "start",
    });
    for (let i = 0; i < n; i++) {
      const t = new Date(now - (n - i) * 3 * dayMs).toISOString();
      if (i < led.fleetSize) {
        bal -= purchase;
        pts.push({ t, balance: bal, operating: op, delta: -purchase, label: "Aircraft purchase", kind: "purchase" });
      }
      const delta = avgNet * (0.6 + rnd() * 0.8);
      bal += delta;
      op += delta;
      const [o, d] = routes[i % routes.length];
      pts.push({ t, balance: bal, operating: op, delta, label: `${o} → ${d}`, kind: "flight" });
    }
    // It lands exactly on the card's balance (absorbs the jitter).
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
  async aircraftMaintenanceHistory() {
    return [
      { component: "tires", cost: 8000, servicedAt: new Date().toISOString() },
    ];
  },
  async aircraftPhoto() {
    return null; // no network in demo mode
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
      installedRevision: 1,
      addons: [],
      revisionUpdate: null,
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
      name: `Capitán ${demoPilotName}`,
      pilotName: demoPilotName,
      email: "pilot@simfleet.app",
      totalXp: 4820,
      level: 12,
      xpInLevel: 180,
      xpForNext: 860,
      flightsScored: 45,
      totalPoints: 1607,
    };
  },
  async crewGet() {
    return { ...demoCrew, friends: [...demoCrew.friends] };
  },
  async crewAdd(code: string) {
    if (code.trim().toUpperCase() === "ABCD2345") throw "self";
    demoCrew.friends.push({ identity: `demo-${code}`, name: "Demo Pilot", status: "outgoing", since: new Date().toISOString() });
    return demoApi.crewGet();
  },
  async crewRespond(identity: string, accept: boolean) {
    demoCrew.friends = demoCrew.friends
      .filter((f) => accept || f.identity !== identity)
      .map((f) => (f.identity === identity ? { ...f, status: "accepted" as const } : f));
    return demoApi.crewGet();
  },
  async crewRemove(identity: string) {
    demoCrew.friends = demoCrew.friends.filter((f) => f.identity !== identity);
    return demoApi.crewGet();
  },
  async crewActivity() {
    const now = Date.now();
    return demoCrew.friends
      .filter((f) => f.status === "accepted")
      .map((f, i) => ({
        identity: f.identity,
        name: f.name,
        seenAt: new Date(now - (i === 0 ? 20_000 : 3_600_000)).toISOString(),
        online: i === 0,
        live:
          i === 0
            ? {
                lat: 10.2, lon: -71.9, altFt: 36000, gsKt: 452, heading: 330, onGround: false,
                phase: "Cruise", aircraft: "FenixA320", registration: "N284AV", airline: "Avianca",
                callsign: "AVA357", flightNumber: "357", originIcao: "SKBO", destinationIcao: "KMIA",
                startedAt: new Date(now - 5_400_000).toISOString(), distanceNm: 420,
                track: [[4.7, -74.1], [6.5, -73.5], [8.4, -72.7], [10.2, -71.9]] as [number, number][],
              }
            : null,
        lastFlight: {
          startedAt: "2026-11-15T18:37:13Z", endedAt: "2026-11-15T19:33:32Z", originIcao: "SKSP",
          destinationIcao: "MPTO", aircraft: "FenixA320", registration: "N284AV", airline: null,
          flightNumber: null, flightTimeS: 3379, distanceNm: 251.7, landingFpm: -334, scoreGrade: "B",
        },
      }));
  },
  async pilotNameState() {
    return { name: demoPilotName, suggestion: "Demo Pilot", needsName: false };
  },
  async pilotNameSet(name: string) {
    demoPilotName = name.trim() || "Demo Pilot";
    return demoApi.pilotProfile();
  },
  async autosaveConfig() {
    return { ...demoAutosave };
  },
  async autosaveSetConfig(config: AutosaveConfig) {
    demoAutosave = {
      enabled: config.enabled,
      intervalMin: Math.min(120, Math.max(1, Math.round(config.intervalMin))),
      minAglFt: Math.min(40000, Math.max(0, Math.round(config.minAglFt))),
    };
    return { ...demoAutosave };
  },
  async flightSaves() {
    return [];
  },
  async autosaveFolders() {
    return {
      saves: "C:\\Users\\demo\\AppData\\Roaming\\Microsoft Flight Simulator 2024\\SimFleet Autosaves",
      defaultSaves: "C:\\Users\\demo\\AppData\\Roaming\\Microsoft Flight Simulator 2024\\SimFleet Autosaves",
      custom: false,
      pmdg: [{ name: "pmdg-aircraft-77w", path: "C:\\demo\\pmdg-aircraft-77w\\work\\PanelState" }],
    };
  },
  async autosaveSetDir() {
    return this.autosaveFolders();
  },
  async autosaveOpenDir() {},
  async autosaveSaveNow() {},
  async autosaveLoad() {
    throw "not_connected";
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
};

// Data the map sidebar draws in demo mode. We mix
// packages with coords (airports) and without coords (sound pack) to
// be able to validate both render paths in the browser.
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

// (19/10) Demo mode sample aircraft for the Hangar's TechLog panel.
/** (20/10) Demo: TechLog order queue (in memory). */
const demoTlQueue: TechLogPendingOrder[] = [];

/** (23/10) Demo: Fenix cabin (typical values at the gate). */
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

/** (26/10) Demo: all the parts of the sample aircraft (status view). */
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
