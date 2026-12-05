export type DownloadKind = "torrent" | "mirror" | "direct";

export interface DownloadMethod {
  kind: DownloadKind;
  name: string;
  url: string;
  /** (v7) ADDITIONAL parts of a multi-part file (Skybound). When
   *  it is present, `url` is part 1 and the rest is downloaded/joined in the backend.
   *  The frontend only carries it back to `start_download`. */
  parts?: string[];
  /** (v7) File key (Skybound states it on the listing). The frontend only
   *  carries it; the backend uses it when extracting so as not to ask for a password. */
  password?: string | null;
}

export interface Addon {
  id: string;
  source: string;
  title: string;
  developer: string | null;
  name: string;
  version: string | null;
  icao: string | null;
  simulator: string;
  pageUrl: string;
  downloadMethods: DownloadMethod[];
  /** Featured thumbnail scraped from the source's search page, if present. */
  imageUrl: string | null;
  /** Publication date scraped from the listing. ISO-8601 when
   *  the `<time datetime>` was present; raw text if there was only
   *  visible content; `null` when the parser found nothing. */
  releasedAt: string | null;
  /** (v8.3) Installation notes from the listing (aerohub). */
  notes?: string | null;
}

export interface SourceDescriptor {
  id: string;
  name: string;
  homeUrl: string;
}

/** Catalog page when the user hasn't typed a search. */
export interface BrowsePage {
  addons: Addon[];
  page: number;
  hasMore: boolean;
}

export type DownloadPhase =
  | "queued"
  | "resolving"
  | "downloading"
  | "paused"
  | "installing"
  | "completed"
  | "cancelled"
  | "error";

/** (26/10) Reading of the flightsim.to account ("My Downloads"). */
export interface FstoAccountStatus {
  /** `null`: it has never been read yet. */
  loggedIn: boolean | null;
  checkedAt: string | null;
  /** Account downloads with a new version (installed or not). */
  updates: number;
}

export interface DownloadJob {
  id: string;
  addonId: string;
  addonTitle: string;
  source: string;
  methodKind: DownloadKind;
  methodName: string;
  url: string;
  phase: DownloadPhase;
  bytesTotal: number;
  bytesDone: number;
  speedBps: number;
  etaSeconds: number | null;
  message: string | null;
  error: string | null;
  installPath: string | null;
  createdAt: string;
  /** (25/10) Addon image in its catalog (panel row). */
  imageUrl: string | null;
  /** (25/10) Can be paused right now (torrent, direct download or the
   *  hoster window's browser one). */
  pausable: boolean;
  /** (25/10) Continues from what was already downloaded, also after restarting or after a
   *  failure (torrents and SimFleet direct downloads). */
  resumable: boolean;
  /** (04/11) Community folder that this download replaces when it finishes. */
  replaces?: string | null;
}

export interface CommunityInfo {
  path: string;
  variant: "msstore" | "steam";
  exists: boolean;
}

/** Result of extracting + copying a file to Community. Mirror of Rust's
 *  `InstallResult` (`install/mod.rs`). */
export interface InstalledPackage {
  name: string;
  installPath: string;
  sizeBytes: number;
}

export interface InstallResult {
  packages: InstalledPackage[];
  totalBytes: number;
  /** If the file was an installer (.exe/.msi) instead of an
   *  MSFS package. When populated, `packages` is empty and
   *  the frontend must offer the user to open the installer. */
  installerPayload: InstallerPayload | null;
}

export interface InstallerPayload {
  extractedDir: string;
  primaryInstaller: string;
  otherInstallers: string[];
}

/** (v6 #1) 2020/2024 cross-link — a package to link in the other Community. */
export interface CrossLinkPkg {
  name: string;
  sourcePath: string;
}

/** (v6 #1) Cross-link offer emitted by the backend after installing an
 *  "MSFS 2020/2024" scenery when both versions are installed. */
export interface CrossLinkOffer {
  /** "msfs2020" | "msfs2024" — the OTHER version (target of the link). */
  otherVersion: string;
  /** Human-readable label ("MSFS 2020" / "MSFS 2024"). */
  otherLabel: string;
  /** Target Community folder. */
  otherCommunity: string;
  packages: CrossLinkPkg[];
}

/** (v6 #1) Result of creating the junctions. */
export interface CrossLinkResult {
  linked: string[];
  skipped: string[];
  failed: string[];
}

/** (v6 #2a) Hangar — un aterrizaje individual. */
export interface HangarLanding {
  fpm: number;
  icao: string | null;
  airportName: string | null;
  date: string;
  model: string | null;
  registration: string | null;
  flightTimeS: number | null;
  /** "butter" | "acceptable" | "hard" */
  grade: string;
}

/** (v6 #2a) Hangar — an aircraft aggregated by registration/model. */
export interface HangarAircraft {
  key: string;
  registration: string | null;
  model: string | null;
  airlineIcao: string | null;
  airlineName: string | null;
  flights: number;
  totalNm: number;
  totalTimeS: number;
  avgLandingFpm: number | null;
  worstLandingFpm: number | null;
  hardLandings: number;
  /** Landing gear health 0..100. */
  healthPct: number;
  /** "good" | "watch" | "alert" */
  health: string;
  lastFlightAt: string | null;
  /** (v8.3) Includes ferries: if there was one afterwards, its destination. */
  lastIcao: string | null;
  lastAirportName: string | null;
  recentLandings: HangarLanding[];
  /** (v8.3) Ferry in progress: destination and arrival time (ISO). */
  ferryToIcao: string | null;
  ferryArrivesAt: string | null;
}

/** (v6 #2a) Hangar — frequently visited airport. */
export interface HangarAirport {
  icao: string;
  name: string | null;
  visits: number;
}

/** (v6.1 #29) Generic label→number of flights count (airlines, types…). */
export interface HangarCount {
  label: string;
  code: string | null;
  count: number;
  /** (26/10) Grouping key to request its card (`hangarInsight`). */
  key?: string | null;
}

/** (26/10) Which flights go into a Hangar card. */
export interface HangarInsightFilter {
  kind: "type" | "airline" | "airports";
  key?: string | null;
  icaos?: string[];
}

/** (26/10) Card of an aircraft type, airline, destination or country. */
export interface HangarInsight {
  flights: number;
  totalNm: number;
  totalTimeS: number;
  passengers: number;
  avgFpm: number | null;
  bestFpm: number | null;
  bestFlightId: number | null;
  firstAt: string | null;
  lastAt: string | null;
  airlines: HangarCount[];
  types: HangarCount[];
  destinations: HangarCount[];
  origins: HangarCount[];
  aircraft: { key: string; registration: string | null; model: string | null; flights: number }[];
  recent: {
    id: number;
    startedAt: string;
    origin: string | null;
    destination: string | null;
    label: string | null;
    registration: string | null;
    model: string | null;
    fpm: number | null;
    distanceNm: number | null;
  }[];
}

/** (v6 #2a) Hangar analytics bundle. */
export interface HangarAnalytics {
  totalFlights: number;
  totalNm: number;
  totalTimeS: number;
  totalLandings: number;
  globalAvgFpm: number | null;
  /** (v6.1 #33) Full fleet, sorted; the frontend renders the top 10 + search. */
  aircraft: HangarAircraft[];
  airports: HangarAirport[];
  topDestinations: HangarAirport[];
  topAirlines: HangarCount[];
  topAircraftTypes: HangarCount[];
  bestLandings: HangarLanding[];
}

/** (v6.2.17) Best Landings recording config (engine: windows-capture,
 *  WGC + hardware encoder). `clipSeconds`/`unlimited` were removed in
 *  v6.2.18: the clip covers the whole final approach, with no trimming. */
/** (#22) Own flight autosave settings. */
export interface AutosaveConfig {
  enabled: boolean;
  intervalMin: number;
  minAglFt: number;
}

/** (#22) One autosave of a flight. */
/** (#22) Folders the autosave settings open. */
export interface AutosaveFolders {
  /** Where saves go now (inside the sim's folder unless the pilot chose one). */
  saves: string;
  /** The default folder, inside the sim's own user folder. */
  defaultSaves: string;
  /** The pilot chose `saves` himself. */
  custom: boolean;
  /** PMDG PanelState folders, one per installed PMDG aircraft. */
  pmdg: { name: string; path: string }[];
}

export interface FlightSave {
  id: number;
  flightId: number;
  path: string;
  createdAt: string;
  trigger: "auto" | "manual";
  lat: number | null;
  lon: number | null;
  altFt: number | null;
  aglFt: number | null;
  phase: string | null;
}

export interface RecordingConfig {
  enabled: boolean;
  /** 0 = Top · 1 = Bottom (OSD) */
  osdPosition: number;
  outputPath: string;
  /** Also capture the microphone (not supported by the new engine). */
  captureMicrophone: boolean;
  maxClips: number;
  /** Show the landing OSD (toast with the FPM) on touching the runway. */
  osdEnabled: boolean;
  /** Recording FPS (30 = performance, 60 = smooth). */
  fps: number;
}

/** (v6 #2b) State of the recording engine. */
export interface EngineStatus {
  /** true if the engine is available (Windows). */
  available: boolean;
  engine: string;
}

/** (v6 #2b) A recorded landing clip. */
export interface LandingClip {
  id: string;
  path: string;
  recordedAt: string;
  fpm: number | null;
  grade: string | null;
  airportIcao: string | null;
  airportName: string | null;
  model: string | null;
  registration: string | null;
  favorite: boolean;
  durationS: number;
  isTest: boolean;
  /** (8.4.x) FlightBook flight it belongs to (new clips). */
  flightId?: number | null;
}

/** (v6 #2a) Pilot profile + level/XP. */
export interface PilotProfile {
  /** "daniel" | "hector" (the crew) | "guest" (any other installation: no crew features). */
  identity: string;
  /** Visible name: "Capitán <pilotName>" (or "Piloto" before choosing one). */
  name: string;
  /** (04/12) The pilot's own name, without the rank; null until chosen. */
  pilotName: string | null;
  email: string | null;
  totalXp: number;
  level: number;
  xpInLevel: number;
  xpForNext: number;
  flightsScored: number;
  totalPoints: number;
}

/** (04/12) A friend of the pilot's crew (Crew VS). */
export interface CrewFriend {
  identity: string;
  name: string | null;
  /** "accepted" | "incoming" (asks to be friends) | "outgoing" (waiting for him). */
  status: "accepted" | "incoming" | "outgoing";
  since: string | null;
}

/** (04/12) The pilot's crew: his identity, friend code and friends. */
export interface CrewState {
  identity: string;
  code: string;
  friends: CrewFriend[];
}

/** (04/12) A friend flying right now (server live status). */
export interface CrewLiveFlight {
  lat: number | null;
  lon: number | null;
  altFt: number | null;
  gsKt: number | null;
  heading: number | null;
  onGround: boolean | null;
  phase: string | null;
  aircraft: string | null;
  registration: string | null;
  airline: string | null;
  callsign: string | null;
  flightNumber: string | null;
  originIcao: string | null;
  destinationIcao: string | null;
  startedAt: string | null;
  /** Great-circle distance from the origin to the aircraft. */
  distanceNm: number | null;
  /** Simplified track, `[lat, lon]` pairs. */
  track: [number, number][] | null;
}

/** (04/12) A friend's latest finished flight. */
export interface CrewLastFlight {
  startedAt: string | null;
  endedAt: string | null;
  originIcao: string | null;
  destinationIcao: string | null;
  aircraft: string | null;
  registration: string | null;
  airline: string | null;
  flightNumber: string | null;
  flightTimeS: number | null;
  distanceNm: number | null;
  landingFpm: number | null;
  scoreGrade: string | null;
}

/** (04/12) One friend in the friends' activity panel (`crew_activity`). */
export interface CrewActivity {
  identity: string;
  name: string | null;
  seenAt: string | null;
  online: boolean;
  live: CrewLiveFlight | null;
  lastFlight: CrewLastFlight | null;
}

/** (04/12) Where the pilot name stands (`pilot_name_state`). */
export interface PilotNameState {
  name: string | null;
  /** Suggested when asking: the Google name (or the e-mail's user part). */
  suggestion: string;
  /** Ask now: signed in and no name on this PC or the server. */
  needsName: boolean;
}

/** Persisted flight of the SimBrief history. The app accumulates
 *  one per refresh against the public API (which only exposes the
 *  latest OFP). The map draws one LineString for each. */
/** (v3.32.0 #4/#6) Briefing of the latest SimBrief OFP: real-life
 *  METAR/TAF for origin/destination/alternate + NOTAMs. Ephemeral: it is
 *  requested on demand and only shown if it matches the flight's origin+destination. */
export interface SimBriefNotam {
  location: string | null;
  text: string;
}
export interface SimBriefBriefing {
  originIcao: string | null;
  destinationIcao: string | null;
  alternateIcao: string | null;
  origMetar: string | null;
  origTaf: string | null;
  destMetar: string | null;
  destTaf: string | null;
  altnMetar: string | null;
  altnTaf: string | null;
  notams: SimBriefNotam[];
  generatedAt: string | null;
}

/** (v4.11.0) Lightweight airport info by ICAO (name/city/country). */
export interface AirportBrief {
  icao: string;
  name: string;
  municipality: string | null;
  isoCountry: string | null;
  latitude?: number | null;
  longitude?: number | null;
}

/** (24/10) Money spent at an airport by service group. */
export interface AirportCardMoney {
  /** catering | boarding | ground | water | bus | deice | fuel | other | landing */
  group: string;
  usd: number;
}

/** (24/10) FlightBook airport card (click on the map). */
export interface AirportCardData {
  icao: string;
  name: string | null;
  municipality: string | null;
  isoCountry: string | null;
  /** (26/10) For the map focus and the fallback satellite photo. */
  latitude: number | null;
  longitude: number | null;
  departures: number;
  arrivals: number;
  paxBoarded: number;
  paxDisembarked: number;
  money: AirportCardMoney[];
  moneyTotal: number;
  bestFpm: number | null;
  avgFpm: number | null;
  landingsMeasured: number;
  bestLandingAt: string | null;
  /** Your aircraft parked there now. */
  parked: string[];
  topGate: string | null;
  topGateCount: number;
  topRoute: string | null;
  topRouteCount: number;
  lastVisitAt: string | null;
  lastVisitLabel: string | null;
}

/** (26/10) A runway (or heliport) of an airport (OurAirports). */
export interface AirportRunway {
  /** "08/26", "H1"… */
  ident: string;
  lengthFt: number | null;
  lengthM: number | null;
  widthM: number | null;
  surface: string | null;
  lighted: boolean;
  helipad: boolean;
  /** Runway ends [lat, lon]. */
  le: [number, number] | null;
  he: [number, number] | null;
}

/** (v4.10.0) A point of the route plan (SimBrief navlog). */
export interface RouteFix {
  ident: string;
  fixType: string | null;
  lat: number;
  lon: number;
  stage: string | null;
  isSidStar: boolean;
}

export interface SimBriefFlight {
  ofpId: string;
  pilotId: string;
  flightNumber: string | null;
  callsign: string | null;
  aircraftIcao: string | null;
  originIcao: string;
  originName: string | null;
  originLat: number;
  originLon: number;
  destinationIcao: string;
  destinationName: string | null;
  destinationLat: number;
  destinationLon: number;
  route: string | null;
  distanceNm: number | null;
  estTimeEnrouteS: number | null;
  generatedAt: string | null;
  fetchedAt: string;
  /** (v1.1.0) Planned passengers from the OFP. Used by the watcher at
   *  OUT to pre-populate `flightLog.passengers` automatically. */
  paxCount: number | null;
  /** Planned payload in kg (normalized from lbs if applicable). */
  cargoKg: number | null;
  /** Planned fuel to burn (taxi+enroute) in kg. */
  fuelBurnKg: number | null;
  /** "lbs" or "kgs" from the OFP — traceability only. */
  units: string | null;
  /** (v4.17.0) Registration of the OFP — used by the link's double
   *  validation and shown in the confirmation modal. */
  aircraftReg?: string | null;
  /** (03/11) The plan's alternate airports, in order. */
  alternateIcaos?: string[];
  /** (v4.10.0) Route plan points (navlog). Empty if the OFP
   *  has no navlog. Used to draw the planned route on the map. */
  routeFixes?: RouteFix[];
}

export interface SimBriefRefreshResult {
  added: number;
  alreadyKnown: boolean;
  flight: SimBriefFlight | null;
}

/** State of the "flight in progress" watcher. Two layers:
 *  · `simRunning` — MSFS process detected (sysinfo).
 *  · `simconnectConnected` — real handshake with SimConnect.dll;
 *    the `currentLat/Lon/AltFt/GroundSpeedKt/onGround` fields
 *    are populated live (refreshed every second).
 *  Cross-matching with the latest SimBrief OFP still fills in the
 *  origin/destination fields even if SimConnect isn't available. */
export interface FlightStatus {
  simRunning: boolean;
  simconnectConnected: boolean;
  originIcao: string | null;
  originName: string | null;
  destinationIcao: string | null;
  destinationName: string | null;
  aircraftIcao: string | null;
  /** (v6.2.2) REAL aircraft in flight (from the sim, not the OFP) — for Crew VS. */
  aircraftRegistration?: string | null;
  aircraftAirline?: string | null;
  distanceNm: number | null;
  /** Live position of the user aircraft (SimConnect only). */
  currentLat: number | null;
  currentLon: number | null;
  currentAltFt: number | null;
  currentGroundSpeedKt: number | null;
  /** (v1.1.4) True heading 0..360°. Used to rotate the aircraft
   *  icon on the FlightBook map. */
  currentHeadingDeg: number | null;
  onGround: boolean | null;
  /** (v0.1.25) Granular phase: "preflight" | "engine_running" |
   *  "pushback" | "taxi_out" | "takeoff" | "climbing" | "cruise" |
   *  "descent" | "approach" | "landed_rollout" | "taxi_in" |
   *  "parking" | "deboarding". `null` when SimConnect isn't
   *  connected or it couldn't be derived yet. */
  phaseLabel: string | null;
  /** (v3.0.0) Current gate / parking when the aircraft is on the ground.
   *  Populated from the SimConnect Facility Data API on connecting
   *  ("preflight" request) and persisted to flight_log at OUT.
   *  Examples: "A34", "C7", "Ramp 4", "Gate 12B". */
  currentGate: string | null;
  /** (v3.0.0) ICAO of the airport nearest to the aircraft (nearest).
   *  Used in the frontend to stop the SimBrief auto-refresh
   *  when the plan already matches the current position. */
  currentAirportIcao: string | null;
  lastCheckedAt: string;
}

/** Result of a backup of the Community folder. */
export interface BackupResult {
  outputPath: string;
  packageCount: number;
  totalBytes: number;
  elapsedMs: number;
}

/** Result of an inventory export. */
export interface ExportResult {
  outputPath: string;
  rowCount: number;
}

export type ExportFormat = "csv" | "txt" | "json";

/** Snapshot of the app's preferences. Returned by
 *  `getAppSettings`; the frontend stores it in `useSettingsStore`. */
export interface AppSettings {
  showSimconnectLines: boolean;
  checkUpdatesOnStart: boolean;
  minimizeToTray: boolean;
  /** Notices in a small window over the desktop and the sim. */
  desktopNotices: boolean;
  onboardingCompleted: boolean;
  /** Visual theme: "dark" or "light". */
  theme: string;
  /** (v3.1.0) UI language: "auto" | "es" | "en". Auto resolves
   *  against `navigator.language` on first launch. */
  language: string;
  /** (v3.39.0 #3) Units PER CATEGORY. Reactive across the whole UI
   *  (FlightBook, Weather, Performance, badge). Values: weight kg|lb,
   *  altitude ft|m, speed kt|kmh|mph, vs fpm|ms, distance nm|km|mi,
   *  pressure inHg|hPa. */
  unitWeight: string;
  unitAltitude: string;
  unitSpeed: string;
  unitVs: string;
  unitDistance: string;
  unitPressure: string;
  /** (v3.28.0 P7.11) Temperature unit: "C" | "F". */
  tempUnit: string;
  autostartEnabled: boolean;
  simbriefPilotId: string | null;
  communityPath: string | null;
  logsPath: string | null;
  appDataPath: string | null;
  /** (v5.1.0) Active MSFS version: "msfs2020" | "msfs2024". Empty =
   *  not chosen → the frontend shows the selection modal at startup. */
  simVersion: string;
  /** (v6 #3) Live VS — credenciales de Supabase Realtime (multiplayer). */
  vsSupabaseUrl: string;
  vsSupabaseKey: string;
  /** (v7) Discord Rich Presence enabled. */
  discordRpcEnabled: boolean;
  /** (v7) Application ID of the Discord portal. */
  discordAppId: string;
}

/** Flight recorded by the SimConnect watcher. Unlike
 *  `SimBriefFlight` (which captures *plans*), this captures the flight
 *  actually flown. `endedAt = null` indicates a flight in progress
 *  or interrupted (the app closed before landing). */
export interface FlightLogEntry {
  id: number;
  startedAt: string;
  endedAt: string | null;
  originLat: number;
  originLon: number;
  originIcao: string | null;
  originName: string | null;
  destinationLat: number | null;
  destinationLon: number | null;
  destinationIcao: string | null;
  destinationName: string | null;
  aircraftTitle: string | null;
  aircraftAtcType: string | null;
  /** (v3.5.0) `ATC MODEL` — internal addon reference. Allows
   *  grouping flights by aircraft type even if the livery changes. */
  aircraftModel: string | null;
  /** (v3.5.0) `ATC AIRLINE` — visible airline configured in the
   *  aircraft's Hangar / livery. */
  aircraftAirline: string | null;
  /** (v3.5.0) `ATC ID` — real registration ("EC-MXY"). In MSFS 2024
   *  it replaces `ATC TAIL NUMBER` (deprecated). */
  aircraftRegistration: string | null;
  distanceNm: number | null;
  /** Total duration between `startedAt` and `endedAt` in seconds. */
  flightTimeS: number | null;
  maxAltitudeFt: number | null;
  /** Vertical speed (FPM) at the moment of touchdown — negative
   *  = descent. -100 to -500 is a "good landing"; -600 to
   *  -1000 firm; below -1000 abusive. `null` if it wasn't captured. */
  landingFpm: number | null;
  /** Maximum ground speed during the flight (knots). */
  maxGroundSpeedKt: number | null;
  /** Maximum true airspeed during the flight (knots). */
  maxTrueAirspeedKt: number | null;
  /** Departure parking spot / gate — typically "Position: lat,lon"
   *  when we don't detect a specific parking. */
  departureGate: string | null;
  arrivalGate: string | null;
  /** Passengers (manual until GSX integration). */
  passengers: number | null;
  /** Payload in kg (manual). */
  cargoKg: number | null;
  /** Fuel consumed in kg — automatic when SimConnect
   *  was connected at OUT (initial fuel) and at IN (final fuel). */
  fuelUsedKg: number | null;
  /** Total seconds with the sim paused during the flight. Already
   *  subtracted from `flightTimeS` (real block time). */
  pausedSeconds: number;
  source: string;
  /** (v3.6.0 Phase H) VA flight number ("DL115"). For VAS-ACARS
   *  it comes from the summary; for SimConnect from the cross-match with the SimBrief
   *  OFP when the flight starts. */
  flightNumber: string | null;
  /** (v3.6.0) ATC callsign ("DAL115"). Same source as flightNumber. */
  callsign: string | null;
  /** (v3.6.0) Airline ICAO (3 letters: "DAL", "IBE"). Canonical
   *  for grouping by airline — more robust than `aircraftAirline`. */
  airlineIcao: string | null;
  /** (v3.6.0) `completed` | `partial`. The UI only shows `completed`. */
  status: string;
  /** (v3.6.0 Epic E) Total score reached (sum of the items). */
  scoreTotal: number | null;
  /** (v3.6.0) Maximum possible score (sum of points_max). */
  scoreMax: number | null;
  /** (v3.6.0) Grade derived from the %: 'A'|'B'|'C'|'D'|'F'. */
  scoreGrade: string | null;
  /**
   * (v4.0.0 P7.6b iter 3) `true` if the landing had a bounce
   * (Stream B detected 2+ 0→1 edges of SIM_ON_GROUND with
   * radio_alt < 50ft). The UI marks it with a "Bouncing
   * Detected" badge next to the FPM. Matches LandingToast's
   * detection.
   */
  bounced: boolean;
  /**
   * Highest brake temperature (°C) during the flight, read from the
   * aircraft's L-vars through SimConnect (FlyByWire A32NX). `null` for
   * aircraft that do not publish it.
   */
  maxBrakeTempC: number | null;
  /** (v4.16.1 #5b) Real departure/arrival METAR (real life) captured from the
   *  SimBrief OFP on finishing — for historical lookup. `null` for
   *  VAS imports / flights without an OFP. */
  metarOrigin?: string | null;
  metarDest?: string | null;
  /** (#32) Highest simulation rate when flown with time acceleration
   *  (4 = 4x); `null` = real time. */
  maxSimRate?: number | null;
}

/** (v3.6.0 Phase H — Epic E) Scoring report for a flight. */
export interface ScoreReport {
  flightId: number;
  total: number;
  max: number;
  percentage: number;
  grade: string;
  items: ScoreItem[];
}

export interface ScoreItem {
  phase: string;
  ruleId: string;
  label: string;
  pointsEarned: number;
  pointsMax: number;
  passed: boolean;
  severity: string;
  /** (v4.1.0) Checklist status: "done" (✓) | "missed" (✗) | "na" (—). */
  status: string;
  evidence: unknown;
}

/** (v3.6.0 Phase H — Epic D) Airline tag for the horizontal
 *  chips above the map. */
export interface AirlineTag {
  /** 3-letter ICAO — preferred. `null` for fallback by aircraft_airline. */
  icao: string | null;
  /** Readable name shown in the chip. */
  name: string;
  /** Number of completed flights — for the "N flights" badge. */
  flightCount: number;
}

/** (v3.6.0 Phase H — Epic D) Aggregated KPIs of an airline. */
export interface AirlineKpis {
  airlineIcao: string | null;
  airlineName: string | null;
  flightCount: number;
  totalPassengers: number;
  totalCargoKg: number;
  totalFuelKg: number;
  totalDistanceNm: number;
  totalBlockSeconds: number;
  avgLandingFpm: number | null;
}

/** (v6.1) Economic ledger per airline. The backend starts each airline
 *  with a realistic base value ("bank") and accumulates revenue (tickets +
 *  ancillaries) vs costs (fuel, catering, handling, maintenance, fees and
 *  GSX fees) by consuming the current flights. The screen doesn't exist yet;
 *  this is the contract it will consume when built. */
export interface AirlineLedger {
  /** Ledger key (ICAO or normalized name). */
  key: string;
  icao: string | null;
  name: string;
  lowcost: boolean;
  /** Cargo operator (no passengers; freight revenue). */
  cargo: boolean;
  /** Base value in USD ("bank"). */
  valuation: number;
  revenue: number;
  costs: number;
  /** Accumulated `revenue - costs`. */
  net: number;
  /** `valuation + net` — current balance. */
  balance: number;
  flights: number;
  passengers: number;
  revenueTickets: number;
  revenueAncillary: number;
  costFuel: number;
  costCatering: number;
  costHandling: number;
  costMaintenance: number;
  costFees: number;
  /** Average FPM on touching the runway (negative). null if no flight measured it. */
  avgLandingFpm: number | null;
  /** Passenger satisfaction 0-100 (affected by the landing FPM). */
  satisfaction: number | null;
  /** Number of flights whose costs came from real GSX invoices. */
  gsxFlights: number;
  /** Distinct aircraft purchased (registrations/liveries flown). */
  fleetSize: number;
  /** Total fleet investment (USD) — already deducted from the balance. */
  fleetValue: number;
  /** (v8.3) Cost of ferries (already included in `costs`) and how many there were. */
  costFerry: number;
  ferries: number;
  /** (v8.3 · 6.2c) Autonomous operation (already included in revenue / costs and in
   *  the breakdown): full days operated, real flights, revenue, costs
   *  (with fixed), fixed costs and fleet of the last day. */
  autoDays: number;
  autoFlights: number;
  autoRevenue: number;
  autoCosts: number;
  costFixed: number;
  autoFleet: number;
  /** (v8.3) Cargo of your flights (kg; from the SimBrief OFP or estimated) and
   *  estimated passengers and cargo of the autonomous operation. The passengers of
   *  your flights are in `passengers` (freighters, at most 3). */
  cargoKg: number;
  autoPax: number;
  autoCargoKg: number;
}

/** (v8.3 · Stage 6.1) Ferry (positioning flight without passengers). */
export interface Ferry {
  id: number;
  /** Normalized registration (A-Z0-9). */
  registration: string;
  fromIcao: string;
  toIcao: string;
  distanceNm: number;
  requestedAt: string;
  arrivesAt: string;
  costTotal: number;
  /** "requested" | "auto" */
  source: string;
  flightId: number | null;
}

/** (v8.3) Cost and duration of a ferry. */
export interface FerryQuote {
  fromIcao: string;
  toIcao: string;
  distanceNm: number;
  /** Real block time of the trip (basis of the cost). */
  blockMinutes: number;
  /** (24/10) How long it takes to arrive if requested (5 min). */
  arriveMinutes?: number;
  costFuel: number;
  costCrew: number;
  costMaintenance: number;
  costFees: number;
  costTotal: number;
}

/** (v8.3 · Stage 6.2a) State of the real OpenSky flights. */
/** (05/12) #7 — GSX service states as its manual lists them: 1 can be
 *  called, 2 not available, 3 bypassed, 4 requested, 5 being performed,
 *  6 completed (0: unknown). */
export interface GsxServices {
  boarding: number;
  deboarding: number;
  catering: number;
  refueling: number;
  /** Pushback. */
  departure: number;
  deice: number;
  boardingCargoPct: number;
  deboardingCargoPct: number;
  paxBoarded: number;
  paxDeboarded: number;
}

export interface OpenSkyStatus {
  /** The build carries OpenSky keys (encrypted) and they can be used. */
  configured: boolean;
  /** (v8.3) Keys exist but the activation code is missing (or invalid). */
  needsCode: boolean;
  /** (05/12) Real flights switched on (default on). */
  enabled: boolean;
  running: boolean;
  lastFetchAt: string | null;
  lastError: string | null;
  /** 2 h windows of the last 2 closed UTC days: downloaded / pending. */
  windowsDone: number;
  windowsPending: number;
  /** Saved flights of the last closed UTC day (`lastDay`, YYYY-MM-DD). */
  flightsLastDay: number;
  lastDay: string | null;
  flightsTotal: number;
  creditsToday: number;
  dailyBudget: number;
  /** Credits the account has left today, according to OpenSky. */
  remaining: number | null;
  airlines: { icao: string; flights: number }[];
  /** (6.2b) Aircraft in the local database, version of the OpenSky database
   *  (Last-Modified) and adsbdb queries today. */
  aircraftDbRows: number;
  aircraftDbVersion: string | null;
  adsbdbToday: number;
}

/** (v8.3 · Stage 6.2b) Aircraft of an airline's real fleet. */
export interface FleetAircraft {
  icao24: string | null;
  registration: string | null;
  typecode: string | null;
  model: string | null;
  flights30d: number;
  /** Last landing seen (Unix, s) and its airport. */
  lastSeen: number | null;
  lastAirport: string | null;
  /** User aircraft (flew it with this airline). */
  mine: boolean;
}

/** (v8.3) Real fleet: seen flying in 30 days + user aircraft. */
export interface AirlineFleet {
  airlineIcao: string;
  aircraft: FleetAircraft[];
  seen: number;
  mine: number;
  /** Registered in its name (2024 database) with no flights seen. */
  registeredNotSeen: number;
  /** Seen with no known registration or type (yet). */
  unknown: number;
  dbReady: boolean;
}

/** (v8.3) Result of an OpenSky download. */
export interface OpenSkySyncReport {
  windows: number;
  kept: number;
  credits: number;
  /** Why it stopped before finishing ("daily_budget", "rate_limited", …). */
  stopped: string | null;
}

/** (v8.3) Where an aircraft is: its last landing or ferry. */
export interface AircraftLocation {
  registration: string;
  /** Airport where it is — or where it is going, if a ferry is in progress. */
  icao: string | null;
  airportName: string | null;
  since: string | null;
  /** The user is flying it (unclosed flight). */
  inFlight: boolean;
  /** Ferry in progress (hasn't arrived yet). */
  ferry: Ferry | null;
  model: string | null;
  /** (6.2d) The location came from a REAL flight of the aircraft (OpenSky). */
  real: boolean;
  /** (6.2d) Mode-S code of the real aircraft (if it is in the aircraft database). */
  icao24: string | null;
  /** (6.2d) Active reservation. */
  reservation: Reservation | null;
  /** (6.2d) The real aircraft right now (live OpenSky), if it could be seen. */
  live: { airborne: boolean; callsign: string | null } | null;
}

/** (v8.3 · Stage 6.2d) Reservation: the aircraft stays for the user on landing. */
export interface Reservation {
  id: number;
  reservedAt: string;
  expiresAt: string;
  /** It was actually flying when it was booked. */
  airborne: boolean;
  /** Landing detected live. */
  landedIcao: string | null;
  landedAt: string | null;
}

/** (v6.1) Point of the balance curve over time (detail chart). */
/** (#23) What an in-app problem report carries, for the pilot to review. */
export interface ReportCollected {
  /** Public too (GitHub issue): build, sim, Windows. */
  publicContext: Record<string, unknown>;
  /** Private: screen, navigation, flight, sim, recent errors. */
  context: Record<string, unknown>;
  logs: string;
  logLines: number;
}

export type ReportKind = "bug" | "feature" | "feedback";

export interface ReportInput {
  kind: ReportKind;
  area: string;
  title: string;
  description: string;
  steps?: string | null;
  expected?: string | null;
  actual?: string | null;
  includeLogs: boolean;
  /** Images, base64 without the data-URL prefix. */
  files: { name: string; mime: string; data: string }[];
}

/** (#23) An answer from the developer to one of the pilot's reports. */
export interface ReportReply {
  id: number;
  body: string;
  /** Who wrote it: the developer or the pilot himself. */
  author: "dev" | "pilot";
  createdAt: string;
  seenAt: string | null;
}

/** (#23) One of the pilot's reports, as the server keeps it. */
export interface MyReport {
  id: number;
  code: string;
  kind: string;
  title: string;
  status: "open" | "in_progress" | "done";
  issueUrl: string | null;
  createdAt: string;
  updatedAt: string | null;
  isTest: boolean;
  replies: ReportReply[];
  /** When the developer marked it done. */
  doneAt: string | null;
  /** The pilot's verdict once done (null = not given yet). */
  rating: "satisfied" | "unsatisfied" | null;
  ratingComment: string | null;
  ratedAt: string | null;
}

export type ReportOutcome =
  | { status: "sent"; code: string; issueUrl: string | null; test: boolean }
  | { status: "queued"; reason: string };

/** (#10) One hold loaded by GSX, from the flight's handling receipt. */
export interface GsxHold {
  /** "front", "rear" or the receipt's own name in lowercase. */
  hold: string;
  count: number;
  unit: "bags" | "ulds";
  volumeM3: number | null;
  weightKg: number | null;
  /** GSX estimated the weight. */
  estimated: boolean;
}

export interface BalancePoint {
  /** ISO-8601 timestamp of the event. */
  t: string;
  /** Balance ("bank") accumulated after this event. */
  balance: number;
  /** (v8.3) Balance without aircraft purchases: the curve is drawn with this value
   *  so each flight is noticeable; purchases go as marks. */
  operating: number;
  /** Change in the balance at this event. */
  delta: number;
  /** Readable label (route, operation time, purchase or maintenance). */
  label: string;
  /** "start" | "flight" | "purchase" | "maint" | "ferry" | "auto". */
  kind: string;
}

/** (v6.1) Management decisions per airline (the "ecosystem"). They feed the
 *  P&L: the maintenance level moves cost/satisfaction; each onboard
 *  service adds ancillary revenue. */
export interface AirlinePolicy {
  /** 0 = basic, 1 = standard, 2 = premium. */
  maintenanceLevel: number;
  snacks: boolean;
  meals: boolean;
  wifi: boolean;
  seatUpgrades: boolean;
  priorityBoarding: boolean;
  extraBaggage: boolean;
}

/** (v6.1) Maintainable component of an aircraft (PMDG EFB style). */
export interface MaintComponent {
  /** id: tires/brakes/engine_oil/hydraulics/fire_bottles/oxygen/egt/idg. */
  id: string;
  /** Silhouette zone: engines/gears/fuselage. */
  zone: string;
  /** Wear 0-100. */
  wearPct: number;
  /** ok / watch / due. */
  status: string;
  /** Service cost (USD). */
  actionCost: number;
}

/** (v6.1) Maintenance state of an aircraft, derived from its flights. */
/** (v6.1 real data) Real sim telemetry aggregated per aircraft. */
export interface RealTelemetry {
  /** Number of flights that contributed real engine telemetry. */
  flightsWithData: number;
  /** Cycles (≈ flights). */
  cycles: number;
  /** Accumulated flight hours. */
  hours: number;
  /** Peak EGT (°C) recorded. */
  peakEgtC: number | null;
  /** Peak oil temperature (°C). */
  peakOilTempC: number | null;
  /** Peak brake temperature (°C) — only with the addon's LVar. */
  peakBrakeTempC: number | null;
  /** (v6.1 Layer 2) Real max tire wear (%) — only if the addon
   *  publishes it (iniBuilds). Source of tire wear when it exists. */
  peakTireWearPct: number | null;
  /** Hardest landing (FPM, negative). */
  worstLandingFpm: number | null;
}

export interface AircraftMaint {
  registration: string;
  model: string | null;
  flights: number;
  /** Worst component (to sort and paint the silhouette). */
  overallWear: number;
  components: MaintComponent[];
  /** (v6.1) Real sim telemetry backing the wear. */
  telemetry: RealTelemetry;
}

/** (v6.1) Maintenance service actually performed (real history). */
export interface MaintRecord {
  component: string;
  cost: number;
  servicedAt: string;
}

/** Aggregated statistics painted by the «Dashboard» view. It comes from
 *  `community_packages` + `compute_available`; the backend does the whole
 *  group-by in SQL so the UI only renders. */
export interface DashboardStats {
  totalPackages: number;
  totalSizeBytes: number;
  updatesAvailable: number;
  byType: TypeStat[];
  topCreators: CreatorStat[];
  largestPackages: PackageRef[];
  recentlyAdded: PackageRef[];
  airportsCount: number;
  liveriesCount: number;
  aircraftCount: number;
}

/** (v7.3.0) Addon health center — read-only report for the Dashboard. */
export interface SimCompatMismatch {
  folderName: string;
  title: string;
  /** "2020" | "2024" — the Community where it is installed. */
  communitySim: string;
  /** "2020" | "2024" — the sim it was compiled for (`builder` field). */
  builderSim: string;
  installPath: string;
}

export interface HealthArtifact {
  /** "cvt" | "orphan_tracked" */
  kind: string;
  folderName: string;
  title: string | null;
  sizeBytes: number;
  detail: string;
}

export interface OrphanLivery {
  folderName: string;
  title: string;
  sizeBytes: number;
  /** Container of the base aircraft it references (the one that is missing). */
  base: string | null;
}

export interface AddonHealth {
  totalPackages: number;
  issueCount: number;
  reclaimableBytes: number;
  orphanedLiveries: OrphanLivery[];
  simCompatMismatches: SimCompatMismatch[];
  artifacts: HealthArtifact[];
}

export interface TypeStat {
  label: string;
  count: number;
  sizeBytes: number;
}

export interface CreatorStat {
  creator: string;
  count: number;
  sizeBytes: number;
}

export interface PackageRef {
  folderName: string;
  title: string;
  creator: string | null;
  sizeBytes: number | null;
  contentType: string | null;
}

/** Point serialized by `airports::list_addons_on_map` — an addon
 *  from the local catalog whose ICAO exists in the airports table.
 *  Consumed by the map view. */
export interface AddonOnMap {
  addonId: string;
  source: string;
  title: string;
  icao: string;
  airportName: string;
  latitude: number;
  longitude: number;
}

/** Real package living in the Community folder, read by the
 *  scanner. `latitude`/`longitude` are filled in when the ICAO is
 *  resolvable against the airports table. */
/** (v6.1) A livery inside a pack (`[FLTSIM.N]` entry of aircraft.cfg). */
export interface PackLivery {
  title: string;
  registration: string | null;
  airline: string | null;
  texture: string | null;
  container: string;
}

export interface CommunityPackage {
  folderName: string;
  installPath: string;
  title: string;
  creator: string | null;
  contentType: string | null;
  packageVersion: string | null;
  minimumGameVersion: string | null;
  icao: string | null;
  sizeBytes: number | null;
  folderModifiedAt: string | null;
  /** How many dependencies the manifest declares. AIRCRAFT with
   *  deps>0 are liveries (they depend on the base aircraft). */
  dependenciesCount: number;
  scannedAt: string;
  airportName: string | null;
  latitude: number | null;
  longitude: number | null;
  /** (v4.24.1) Computed in the backend: true if the package is a
   *  library/complement (AIRAC, night lights, enhancements,
   *  excludes…) and NOT an airport. Single source of truth shared
   *  between the map and the dashboard count. */
  isLibraryPack?: boolean;
  /** (v4.25.0) State of the package in the sim. `false` = SimFleet
   *  renamed its layout.json → layout.json.disabled and MSFS ignores it.
   *  Optional for demo mode; treat undefined as active. */
  enabled?: boolean;
  /** (v4.28.0) JSON-encoded array of the containers living in the package's
   *  `SimObjects/Airplanes` (e.g. ["FNX_320"]). If it is
   *  empty, the package contributes no aircraft of its own (it is not AIRCRAFT). */
  simobjectDirsJson?: string;
  /** (v4.28.0) JSON-encoded array of the `base_container`s referenced
   *  by the package's `aircraft.cfg` files (last path component).
   *  If ALL base_containers are in `simobjectDirsJson` →
   *  self-contained AIRCRAFT; if they point outside → LIVERY. */
  baseContainersJson?: string;
  /** (v4.31.0) true if it has its own 3D geometry under
   *  SimObjects/Airplanes (real aircraft). ⚠️ Unreliable for classifying:
   *  false on encrypted aircraft (PMDG/Fenix), true on cockpit mods. */
  hasOwnModel?: boolean;
  /** (03/11) JSON: ICAO types declared by the `aircraft.cfg`. */
  icaoTypesJson?: string;
  /** (04/11) Real last update: enabling and disabling don't change it. */
  lastUpdate?: string | null;
  /** (04/11) User's stars (1-5). */
  rating?: number | null;
  /** (05/11) Real folder, if in Community it is a link. */
  linkTarget?: string | null;
  /** (05/11) That real folder belongs to an installer: SimFleet doesn't replace
   *  or delete it. */
  linkManaged?: boolean;
  /** (05/11) Where else this package is (`Community2024`). */
  alsoIn?: string | null;
  /** (06/11) Type given by the user. Takes precedence over the detected one. */
  userType?: AddonUserType | null;
  /** (06/11) JSON: user's tags. */
  userTagsJson?: string | null;
  /** (v7.2.2) true if any container carries its FLIGHT MODEL
   *  (flight_model.cfg / .air). DEFINITIVE signal of an aircraft: valid for
   *  encrypted ones (PMDG/Fenix/iniBuilds) and excludes liveries/mods (cockpit,
   *  lights, textures) that declare content_type=AIRCRAFT without being one. */
  hasFlightModel?: boolean;
  /** (v4.31.0) false if the package has no manifest.json → 3rd-party. */
  hasManifest?: boolean;
}

/** (v4.25.0) Report of an enable/disable toggle (individual with
 *  cascade, or bulk). `changed` includes the addons reached by the
 *  Link Map cascade to animate the switches in a chain. */
export interface ToggleReport {
  enabled: boolean;
  changed: string[];
  failed: { path: string; error: string }[];
}

/** (v4.25.0) Directed edge of the Link Map: source (base package, e.g.
 *  the aircraft) → target (dependent: livery, soundpack, tweak).
 *  origin 'auto' = seeded from manifest.dependencies on each scan;
 *  'manual' = created by the user. */
export interface AddonLink {
  id: number;
  sourceFolder: string;
  targetFolder: string;
  origin: "auto" | "manual";
  /** (05/11) The link only applies to certain flights. Only on the manual ones. */
  conditions?: LinkConditions | null;
}

/** (05/11) Within one type one is enough; across types, all must
 *  be met. Mirror of `link_conditions::LinkConditions` (Rust). */
export interface LinkConditions {
  country: string[];
  airport: string[];
  aircraft: string[];
  airline: string[];
}

/** (v4.25.0) Persisted position of a node on the Link Map canvas. */
export interface AddonNodePosition {
  folderName: string;
  x: number;
  y: number;
}

/** (v5.0.0) An option of an airport's performance (FPS) engine:
 *  a group of optional `.bgl` files (cars, passengers, GSE…) that
 *  can be disabled by renaming them to `.bgl.off`. `files` is an array
 *  because an option can touch 2-3 files at once. Mirror of
 *  `perf_config::PerfOption` (Rust). */
/** (v5.0.0) A file operation inside a multi-state option. */
export interface PerfOp {
  /** Path relative to the addon of the active `.bgl`. */
  path: string;
  /** Path of the DISABLED form, literal from the note (`.disabled`,
   *  `.off`, `.bak`, `.HD`…). The extension is not assumed. */
  disabledPath: string;
  /** On APPLYING the option, does this file end up active (`.bgl`)? For a
   *  swap, some are true and others false. */
  activeWhenApplied: boolean;
}

export interface PerfOption {
  id: string;
  /** LITERAL label from the dev (page note) when `fromNote`; by
   *  category (English) for the local scan — the frontend localizes it. */
  label: string;
  description: string;
  /** Theoretical savings estimate, e.g. "+2–5 FPS". */
  fpsHint: string;
  category: string;
  /** true if the option came from the "Optional Configuration" note. */
  fromNote: boolean;
  /** File operations (multi-state: BGL ⇄ OFF per file). */
  ops: PerfOp[];
  /** Current state: is the option APPLIED? (all ops in their applied
   *  state). */
  applied: boolean;
}

/** Performance manifest read from
 *  `config/simfleet_perf.json` inside the addon. */
export interface PerfConfig {
  icao: string | null;
  folderName: string;
  /** "sceneryaddons" | "local-scan" | "mixed". */
  source: string;
  options: PerfOption[];
}

/** (v5.0.0) Result of a performance toggle. */
export interface PerfToggleResult {
  option: PerfOption;
  renamed: number;
}

/** Result of a Community folder scan. */
export interface ScanReport {
  packages: CommunityPackage[];
  skippedNoManifest: number;
  skippedInvalidManifest: number;
  communityPath: string;
  /** (05/11) Links whose real folder no longer exists. */
  brokenLinks?: BrokenLink[];
}

export interface BrokenLink {
  folderName: string;
  target: string;
}

/** (v3.0.0 / v3.1.0) Aircraft addon livery detected in Community.
 *  One entry for each `[fltsim.N]` inside the `aircraft.cfg` files of
 *  any `{vendor}-aircraft-{model}[-liveries]` package. Covers
 *  PMDG, Fenix, iniBuilds, FlyByWire, etc. */
export interface PmdgLivery {
  /** Vendor: "pmdg" | "fnx" | "inibuilds" | "fbw" | "aerosoft" | ... */
  vendor: string;
  /** Package-level model: "77er" | "77w" | "738" | "320" |
   *  "a350" | "crj" | ... When the package contains multiple
   *  variants (CRJ 550/700/900/1000), `variantFolder` tells them apart. */
  model: string;
  /** Specific sub-model: name of the subdirectory in
   *  SimObjects/Airplanes/. For Aerosoft CRJ it shows up here as
   *  "Aerosoft_CRJ_700", "Aerosoft_CRJ_900", etc. Null when there is
   *  a single variant in the package. */
  variantFolder: string | null;
  /** Package name as it appears in Community. */
  packageFolder: string;
  /** `title` of the [fltsim.N] section. */
  title: string;
  /** `ui_variation` or `ui_type` — friendly name. */
  variation: string | null;
  /** `atc_id` — registro / tail number. */
  tailNumber: string | null;
  /** `atc_airline` — operator in plain text. */
  airline: string | null;
  /** `texture` — the livery's subfolder. */
  texture: string | null;
  /** Thumbnail data URL (base64 JPG/PNG) or `null` if the livery
   *  has no renderable image. The backend filters out DDS because the
   *  WebView doesn't support them. */
  thumbnailDataUrl: string | null;
}


/** An update detected by cross-checking Community with the catalog. */
export interface AvailableUpdate {
  folderName: string;
  title: string;
  icao: string;
  installedVersion: string;
  latestVersion: string;
  source: string;
  addonId: string;
  pageUrl: string;
  /** (25/10) Addon image and developer in the catalog (card of the
   *  updates modal). `null` until the catalog lists it again. */
  imageUrl: string | null;
  developer: string;
}

/** Changelog scraped from the detail page. List of lines in order. */
export interface Changelog {
  sourceUrl: string;
  lines: string[];
}

/** Input for `update_flight_log_entry` (v0.1.25). Every field is
 *  optional — the frontend sends only those the user edited.
 *  `null` in an Option means "clear this field" for strings;
 *  for numbers it doesn't apply, you just omit the key. */
export interface UpdateFlightInput {
  flightTimeS?: number | null;
  passengers?: number | null;
  cargoKg?: number | null;
  fuelUsedKg?: number | null;
  departureGate?: string | null;
  arrivalGate?: string | null;
  /** (v3.5.0 F2) Aircraft registration. Needed so the planespotters
   *  photo lookup works when the livery didn't contain
   *  a real tail (e.g. Fenix liveries with internal codes). */
  aircraftRegistration?: string | null;
  /** (v4.0.0 — P6.2) Editable origin/destination ICAO. The watcher
   *  sometimes detects the spawn airport wrongly, or an imported VAS
   *  flight carries a wrong ICAO. The backend does .to_uppercase()
   *  before persisting. */
  originIcao?: string | null;
  destinationIcao?: string | null;
  /** (19/10) Flight number and callsign corrected by hand ("" = clear). */
  flightNumber?: string | null;
  callsign?: string | null;
}

/** (v3.5.0 F2) Report after deleting all flights from a source. */
export interface DeleteBySourceReport {
  flightsDeleted: number;
  tracksDeleted: number;
}

/** Individual point of a flight's trace (v0.1.23). One row
 *  per sampling (~every 10s) in `flight_log_track`. The frontend
 *  requests them to draw the flight's real route on the map. */
export interface FlightTrackPoint {
  lat: number;
  lon: number;
  altFt: number | null;
  gsKt: number | null;
  ts: string;
}

/** (v4.0.0 P7.9b) Weather captured per sample during the flight.
 *  Read by the Weather modal to draw real wind/temp/precip
 *  of past flights without depending on historical weather APIs. */
export interface WeatherSample {
  ts: string;
  lat: number;
  lon: number;
  altFt: number | null;
  windDirDeg: number | null;
  windSpeedKt: number | null;
  oatC: number | null;
  baroHpa: number | null;
  visibilityM: number | null;
  precipState: number | null;
  /** (v3.19.0 P7.9c) REAL cloud cover (Open-Meteo) %, 0..100.
   *  Captured during the flight at the aircraft's position. */
  cloudCoverPct: number | null;
  cloudLowPct: number | null;
  cloudMidPct: number | null;
  cloudHighPct: number | null;
}

/** (v3.26.0 — P7.10) Damage/overstress verdict of the flight. */
export interface DamageReport {
  verdict: "clean" | "forced" | "damaged" | "no_data";
  hasData: boolean;
  overspeedSamples: number;
  stallSamples: number;
  oilPressSamples: number;
  maxG: number | null;
  minG: number | null;
  reasons: string[];
}

/** (v4.0.0 — P5) Full point with extended telemetry for the
 *  Performance modal. Includes attitude, lights/gear/flaps and 6
 *  metrics × 4 engine slots. For VAS-imported flights many
 *  fields come `null` — the modal detects empty series and hides
 *  the corresponding curves. */
export interface FlightTrackFullPoint {
  ts: string;
  lat: number;
  lon: number;
  altFt: number | null;
  gsKt: number | null;
  iasKt: number | null;
  vsFpm: number | null;
  pitchDeg: number | null;
  bankDeg: number | null;
  gForce: number | null;
  flapsPct: number | null;
  gearDown: number | null;
  spoilersPct: number | null;
  engN11: number | null;
  engN12: number | null;
  engN13: number | null;
  engN14: number | null;
  engN21: number | null;
  engN22: number | null;
  engN23: number | null;
  engN24: number | null;
  engEgt1: number | null;
  engEgt2: number | null;
  engEgt3: number | null;
  engEgt4: number | null;
  engFfPph1: number | null;
  engFfPph2: number | null;
  engFfPph3: number | null;
  engFfPph4: number | null;
  engOilTemp1: number | null;
  engOilTemp2: number | null;
  engOilTemp3: number | null;
  engOilTemp4: number | null;
  engOilPress1: number | null;
  engOilPress2: number | null;
  engOilPress3: number | null;
  engOilPress4: number | null;
}

/** Report of the total uninstall (v0.1.19). The backend deletes
 *  the folder in EACH detected Community + extra folders
 *  (Documents\MSFS Sceneries\…). Returns which paths were deleted
 *  and which failed so the UI can show the result. */
export interface UninstallReport {
  folderName: string;
  removedPaths: string[];
  failedPaths: { path: string; error: string }[];
  /** (05/11) Real folders of the removed links, which remain on disk. */
  keptTargets?: string[];
  dbRowsCleared: number;
}

/** Exhaustive diagnostics of the update detection state for
 *  a specific package. Returned by `diagnose_update_for_package`.
 *  The UI consumes it to show the user which link breaks
 *  the chain when an update doesn't show up. */
export interface UpdateDiagnostic {
  folderName: string;
  package: DiagPackage | null;
  airportMatch: DiagAirport | null;
  catalogEntries: DiagCatalog[];
  cacheEntries: DiagCache[];
  blocker: string | null;
  wouldEmit: DiagWouldEmit | null;
}

export interface DiagPackage {
  icao: string | null;
  packageVersion: string | null;
  contentType: string | null;
  title: string;
}

export interface DiagAirport {
  icao: string;
  name: string;
}

export interface DiagCatalog {
  source: string;
  addonId: string;
  title: string;
  version: string | null;
  lastSeenAt: string;
}

export interface DiagCache {
  source: string;
  lastKnownVersion: string | null;
  checkedAt: string;
}

export interface DiagWouldEmit {
  installedVersion: string;
  latestVersion: string;
  source: string;
}

/** Summary of the active updates refresh. */
export interface RefreshSummary {
  icaosChecked: number;
  queriesRun: number;
  queriesSkippedCached: number;
  queriesFailed: number;
  addonsSeen: number;
  elapsedMs: number;
}

/** Update information published on GitHub Releases.
 *  Mirror of `updater::UpdateInfo` (Rust). It only reaches the frontend
 *  when there is a strictly greater version. */
export interface UpdateInfo {
  currentVersion: string;
  latestVersion: string;
  releaseUrl: string;
  /** URL of the first Windows asset (.msix/.msi/.exe). `null` when the
   *  release doesn't have binaries published yet. */
  assetUrl: string | null;
  /** Markdown body of the release as it comes from the API. */
  notesMarkdown: string;
  /** ISO-8601 publication date. */
  publishedAt: string | null;
}

/** (v6.2.4) GSX/couatl (FSDreamTeam) update state. The backend
 *  parses `couatl_liveupdate_notes.html` and compares with the persisted
 *  installed version. */
export interface GsxUpdateInfo {
  installedVersion: string;
  latestVersion: string | null;
  latestDate: string | null;
  hasUpdate: boolean;
  notesUrl: string;
}

/** (v6.2.8) AIRAC (navigation data) update state. The current
 *  cycle is computed from the fixed 28-day calendar; no scraping. */
export interface AiracUpdateInfo {
  installedCycle: string;
  latestCycle: string;
  effectiveDate: string;
  hasUpdate: boolean;
  /** (v7.4.2) "navigraph" = read from the navdata installed in Community;
   *  "manual" = mark saved on pressing "Update" in the app. */
  installedSource: "navigraph" | "manual";
  /** (v7.4.2) Next cycle and its effective date (YYYY-MM-DD). */
  nextCycle: string;
  nextEffectiveDate: string;
  /** (28/11) Revision of the installed cycle ("rev.1"), when the navdata says it. */
  installedRevision: number | null;
  /** (28/11) Navdata of each add-on, from Navigraph Hub's log. */
  addons: AiracAddon[];
  /** (05/12) #12 — newer revision of the installed cycle, from Navigraph's
   *  public release notes for this sim. */
  revisionUpdate: { cycle: string; revision: number; date: string } | null;
}

/** (28/11) The navdata Navigraph Hub last installed for one add-on format. */
export interface AiracAddon {
  format: string;
  name: string;
  cycle: string;
  /** Each format numbers its own revisions. */
  revision: number;
  installedAt: string;
  /** Older than the cycle in force. */
  behind: boolean;
}

/** GSX Pro profile available on flightsim.to for a specific ICAO.
 *  Serialized mirror of `gsx::GsxProfile` (Rust) — the
 *  `gsx_lookup` command returns zero or several. */
/** (19/10) Stage 2 — sync with Fenix/PMDG TechLog. */
export type TechLogSource = "fenix" | "pmdg" | "simfleet" | "other";

export interface TechLogDefect {
  id: number;
  ata: number;
  title: string;
  detail: string | null;
  /** "NoGo" | "A" | "B" | "C" | "D" | … */
  category: string;
  /** "Open" | "Deferred" */
  status: string;
  melId: string | null;
  position: string | null;
  raisedUtc: string | null;
  deferredUntil: string | null;
  latestDeferral: string | null;
  canDefer: boolean;
  failure: string | null;
  placard: string | null;
  restrictions: string | null;
  /** (06/11) TechLog 1.2: written report of the defect. */
  report?: string | null;
  /** (06/11) TechLog 1.2: when the spare part arrives (live only). */
  partsExpectedUtc?: string | null;
  /** (13/11) TechLog 1.3.5: "Performance" | "Non-performance" | "Cabin". */
  label?: string | null;
}

export interface TechLogPart {
  id: number;
  key: string;
  name: string;
  position: string | null;
  ata: number;
  system: string;
  kind: string;
  remainingPct: number;
  /** "Ok" | "Degraded" | "Failed" */
  status: string;
  repairs: number;
  /** (26/10) Below the catalog's "worn" threshold. */
  worn: boolean;
}

/** (26/10) Aircraft counters (status view: engines and APU). */
export interface TechLogStats {
  blockHours: number;
  landings: number;
  apuHours: number;
  apuStarts: number;
  engHours: number[];
  engCycles: number[];
  engStarts: number[];
}

export interface TechLogConsumable {
  key: string;
  position: string | null;
  name: string;
  unit: string;
  level: number;
  capacity: number;
  minDispatch: number;
  low: number;
  fills: boolean;
  /** "ok" | "low" | "below_min" */
  status: string;
  serviceKind: string;
  serviceLabel: string;
  /** (23/10) The level is carried by the sim aircraft (Fenix TechLog 2.2: engine oil): it is not filled in. */
  followsSim?: boolean;
}

export interface TechLogCheck {
  key: string;
  name: string;
  lastDoneUtc: string | null;
  dueUtc: string | null;
  overdue: boolean;
  hoursLeft: number | null;
  /** (13/11) TechLog 1.3.5: heavy check (A-check, C-check). */
  heavy?: boolean;
  /** (13/11) Work hours of the check. */
  workHours?: number | null;
  /** (13/11) Interval in flight hours. */
  intervalFh?: number | null;
  /** (13/11) Interval in cycles. */
  intervalFc?: number | null;
  /** (13/11) Interval in days. */
  intervalDays?: number | null;
  /** (13/11) Due by flight hours. */
  dueFh?: number | null;
  /** (13/11) Due by cycles. */
  dueFc?: number | null;
}

/** (06/11) What the unified TechLog adds. Fuel and reliability only
 *  arrive with TechLog open and this aircraft active. */
/** (13/11) Engine load (wear accumulated by flights). */
export interface TechLogEngineLoad {
  chargedPct: number[];
  lastFlightId: number | null;
  lastTakeoff: string | null;
  lastFlightParts: { item: string; pct: number }[];
}

export interface TechLogExtras {
  familyLabel: string | null;
  maintenanceBy: "pilot" | "airline" | string | null;
  fuelFactorPct: number | null;
  simbriefFactor: string | null;
  systemsFhPerFailure: number | null;
  cabinFhPerFailure: number | null;
  /** (13/11) TechLog 1.3.5: freighter aircraft. */
  freighter?: boolean;
  /** (13/11) "new" | "used". */
  origin?: string | null;
  /** (13/11) Total flights of the aircraft. */
  flightCount?: number | null;
  /** (13/11) Remaining cycles of life-limited parts (LLP). */
  llpCycles?: number | null;
  /** (13/11) % thrust loss per engine. */
  thrustLossPct?: number[];
  /** (13/11) Active AIRAC cycle. */
  navCycle?: string | null;
  /** (13/11) Capabilities of the loaded aircraft ("cockpit:pmdg", "perf:pmdg"…). */
  capabilities?: string[];
  /** (13/11) Active conditions (structural damage, etc.). */
  conditions?: unknown[];
  /** (13/11) Engine load. */
  engineLoad?: TechLogEngineLoad | null;
}

export interface TechLogAircraft {
  source: TechLogSource;
  appName: string;
  tabletUrl: string;
  /** TechLog is open. */
  running: boolean;
  /** This aircraft is the active one of an open TechLog → possible actions. */
  active: boolean;
  airframeId: number;
  registration: string;
  variant: string;
  engine: string;
  maintenance: string;
  flightHours: number;
  cycles: number;
  egtMarginC: number[];
  dispatch: { status: "GO" | "GO_MEL" | "NO_GO" | string; reasons: string[] };
  /** (29/11) The dispatch once the orders waiting for the sim are applied. */
  dispatchPending?: { status: "GO" | "GO_MEL" | "NO_GO" | string; reasons: string[] } | null;
  defects: TechLogDefect[];
  /** Only the worn, degraded or failed ones. */
  parts: TechLogPart[];
  /** (26/10) All the parts (status view). */
  allParts?: TechLogPart[];
  stats?: TechLogStats;
  /** (20/10) `avgRemainingPct` = average remaining life of all the parts. */
  condition: { good: number; low: number; failed: number; avgRemainingPct: number };
  consumables: TechLogConsumable[];
  checks: TechLogCheck[];
  lastSeenUtc: string | null;
  /** (24/10) Why an order would be queued: the simulator is closed,
   *  has another aircraft or isn't parked. `null`: orders go out right away. */
  orderWait?: "sim_closed" | "not_loaded" | "not_parked" | string | null;
  /** (24/10) Work in progress in TechLog (realistic times): charged when it finishes. */
  pendingWork?: string | null;
  extras?: TechLogExtras | null;
}

export interface TechLogAppStatus {
  source: TechLogSource;
  appName: string;
  installed: boolean;
  running: boolean;
  tabletUrl: string;
  airframes: number;
}

export type TechLogActionKind =
  | "fix"
  | "defer"
  | "deferAll"
  | "partFix"
  | "partReplace"
  | "service"
  | "check"
  | "callMaintenance";

export interface TechLogActionRequest {
  registration: string;
  action: TechLogActionKind;
  id?: number;
  ids?: number[];
  until?: string;
  key?: string;
  /** (20/10) Text of the order if it is queued ("Repair · Brake 3"). */
  label?: string;
}

/** (20/10) Result of an order: `queued` = queued (the sim has another aircraft). */
export interface TechLogActionResult {
  ok: boolean;
  message: string;
  queued?: boolean;
}

/** (14/11) A failure SimFleet has set on the aircraft because of a part of its Tech Log. */
export interface MxAppliedFailure {
  failureId: string;
  registration: string;
  componentKey: string;
  position: string;
  /** "Failed" | "Degraded" */
  level: string;
  title: string | null;
}

/** (14/11) Failures on the aircraft from SimFleet's Tech Log (Fenix without TechLog). */
export interface MxFailuresStatus {
  enabled: boolean;
  /** "idle" no compatible aircraft · "techlog" TechLog is in charge · "active" · "off" · "unreachable" the aircraft doesn't respond yet. */
  state: "idle" | "techlog" | "active" | "off" | "unreachable" | "eula";
  registration: string | null;
  applied: MxAppliedFailure[];
  /** With "unreachable": why the aircraft could not be reached. */
  detail: string | null;
  /** When PMDG's EULA was accepted; without it PMDG aircraft are not touched. */
  pmdgEula: string | null;
}

/** (16/11) AMD Adrenalin fix: a line of what a step said. */
export type AdrenalinLineKind = "step" | "ok" | "info" | "warn" | "fail" | "would" | "done";
export interface AdrenalinLine {
  k: AdrenalinLineKind;
  text: string;
}

/** (16/11) A check of the Adrenalin fix (log). */
export interface AdrenalinRun {
  id: number;
  startedAt: string;
  finishedAt: string;
  trigger: "inicio" | "hora" | "manual";
  outcome: "sin_cambios" | "cambios" | "fallo" | "pendiente";
  changed: boolean;
  lines: AdrenalinLine[];
}

export interface AdrenalinStatus {
  installed: boolean;
  enabled: boolean;
  running: boolean;
  /** "real" · "sandbox" tests on copies · "readOnly" tests, only checks. */
  mode: "real" | "sandbox" | "readOnly";
  /** The script's scheduled task is still there. */
  oldTask: boolean;
  /** The SimFleet task that only closes Adrenalin exists (permission to fix). */
  canFix: boolean;
  skippedAt: string | null;
  skipped: string | null;
  /** Consecutive days without having to fix anything (if the last one came out clean). */
  quietDays: number | null;
  idleDays: number;
  fixDir: string | null;
  profiles: { sim: string; date: string }[];
  /** (28/11) The saved GPU tuning (Performance › Tuning), if any. */
  gpu: { date: string; cards: string[]; preset: string | null; paused: boolean } | null;
}

/** (28/11) The recommended GPU tuning offered once per PC. */
export interface AdrenalinGpuOffer {
  card: string;
  model: string;
  /** Null when that value does not change (or the card can't tune it). */
  voltageFrom: number | null;
  voltage: number | null;
  powerFrom: number | null;
  power: number | null;
  /** The fan curve that will be set (empty if it does not change). */
  fanCurve: { temp: number; speed: number }[];
  zeroRpmOff: boolean;
}

/** (16/11) PMDG's EULA, read from the installed PMDG. */
export interface PmdgEula {
  package: string;
  text: string;
}

/** (20/10) Queued order for Fenix/PMDG TechLog. */
export interface TechLogPendingOrder {
  id: number;
  source: TechLogSource;
  registration: string;
  action: TechLogActionKind;
  label: string | null;
  createdAt: string;
}

/** (23/10) Fenix cabin lights (TechLog 2.1). */
export type TechLogCabinLights = "Bright" | "Dim1" | "Dim2" | "Off";

/**
 * (23/10) Cabin of the Fenix loaded in the sim (TechLog 2.1's "Cabin" page).
 * `values` uses TechLog's keys (`cabWaterPct`, `cabDoorD1L`…); booleans
 * arrive as 0/1 and those the Fenix doesn't provide are absent.
 */
export interface TechLogCabin {
  live: boolean;
  utc: string | null;
  lights: TechLogCabinLights | null;
  canSetLights: boolean;
  canSetPreselect: boolean;
  values: Record<string, number>;
}

/** (23/10) Live readings from the Fenix (TechLog 2.2, `/api/fenix-readings`). */
export interface TechLogReadings {
  live: boolean;
  groups: {
    name: string;
    items: { label: string; value: number | null; unit: string; digits: number }[];
  }[];
}

/** (20/10) Queue order already applied (`techlog://pending` event). */
export interface TechLogPendingResult {
  registration: string;
  label: string;
  ok: boolean;
  message: string;
}

export interface TechLogFlight {
  source: TechLogSource;
  appName: string;
  flightId: number;
  status: string;
  score: number | null;
  scoreNotes: string[];
  summary: string | null;
  events: { phase: string | null; kind: string; severity: string; text: string }[];
  wear: { item: string; amount: number; unit: string }[];
  /** (19/10) Took off with open NO-GO items (dispatch violation). */
  dispatchViolation: boolean;
}

// ── (01/11) Stage 5a: Cockpit, Cabin and Flights screens of Fenix/PMDG TechLog ──

/** Where the aircraft is for its TechLog: `live` = it is its active aircraft. */
export type TechLogPageState = "live" | "not_active" | "closed" | "unsupported" | "unmanaged";

export interface TechLogCockpitControl {
  id: string;
  name: string;
  /** "step" (named positions) | "level" (from 0 to `max`). */
  kind: string;
  max: number | null;
  positions: { value: number; label: string }[];
  saved: number | null;
  live: number | null;
  /** Goes into the profile (TechLog's «Keep» checkbox). */
  keep: boolean;
  /** TechLog has never read it: it isn't compared. */
  never: boolean;
}

export interface TechLogCockpitPanel {
  key: string;
  name: string;
  controls: TechLogCockpitControl[];
}

export interface TechLogCockpitZone {
  key: string;
  name: string;
  panels: TechLogCockpitPanel[];
}

export interface TechLogCockpitProfile {
  id: number;
  name: string;
  /** It restores itself when loading the aircraft cold and dark. */
  auto: boolean;
}

export interface TechLogCockpit {
  registration: string | null;
  /** The simulator has the aircraft: it can be read and moved. */
  connected: boolean;
  /** TechLog task in progress; `null` = idle. */
  busy: string | null;
  last: string | null;
  /** «Restore on loading cold and dark» (general). */
  restore: boolean;
  savedUtc: string | null;
  savedAirport: string | null;
  liveUtc: string | null;
  zones: TechLogCockpitZone[];
  profiles: TechLogCockpitProfile[];
  profileId: number | null;
}

export interface TechLogCockpitPage {
  state: TechLogPageState;
  source: TechLogSource | null;
  activeRegistration: string | null;
  cockpit: TechLogCockpit | null;
}

export type TechLogCockpitAction =
  | "read"
  | "save"
  | "restore"
  | "auto"
  | "set"
  | "keep"
  | "select"
  | "profileAuto"
  | "rename"
  | "delete";

export interface TechLogCockpitRequest {
  registration: string;
  action: TechLogCockpitAction;
  profile?: number | null;
  name?: string;
  on?: boolean;
  /** Control (`set`/`keep`) or panel (`restore` of a single panel). */
  id?: string;
  value?: number;
  keep?: boolean;
}

export interface TechLogSeat {
  seat: string;
  row: number;
  letter: string;
  cycles: number;
  /** Broken parts of the seat. */
  broken: string[];
  /** Life left of its most worn part (%). */
  worstRemainingPct: number | null;
  blocked: boolean;
  /** (02/11) Own cabin: keys of what is broken and each part with its order. */
  brokenKeys?: string[];
  items?: { id: number; key: string; remainingPct: number; status: string }[];
}

export interface TechLogFitting {
  /** TechLog part id: repair / replace use the parts orders. */
  id: number;
  key: string;
  name: string;
  position: string | null;
  ata: number;
  system: string;
  kind: string;
  basis: string;
  life: number;
  used: number;
  remainingPct: number;
  /** "Ok" | "Degraded" | "Failed" */
  status: string;
  defectId: number | null;
  mel: string | null;
  repairs: number;
  repairsLeft: number | null;
  repairToPct: number | null;
  worn: boolean;
  /** Work in progress in TechLog. */
  work: unknown;
}

export interface TechLogCabinPlan {
  rows: number;
  letters: string;
  seats: TechLogSeat[];
  fittings: TechLogFitting[];
  blockedSeats: number;
}

export interface TechLogCabinPage {
  state: TechLogPageState;
  source: TechLogSource | null;
  activeRegistration: string | null;
  /** Date of the saved cabin when it doesn't arrive live. */
  savedAt: string | null;
  plan: TechLogCabinPlan | null;
}

/** Seats and blocked seats (preflight warning). */
export interface TechLogSeatInfo {
  total: number;
  blocked: string[];
}

export interface TechLogLandingSummary {
  airport: string | null;
  runway: string | null;
  vsFpm: number | null;
  peakG: number | null;
  ias: number | null;
  bounces: number | null;
  stable: boolean | null;
}

export interface TechLogFlightRow {
  id: number;
  /** "closed" | "open"… */
  status: string;
  openedUtc: string | null;
  outUtc: string | null;
  inUtc: string | null;
  from: string | null;
  to: string | null;
  blockMin: number | null;
  airMin: number | null;
  score: number | null;
  flags: string[];
  pax: number | null;
  distanceNm: number | null;
  maxAltFt: number | null;
  landing: TechLogLandingSummary | null;
  /** Caution or warning events. */
  warnings: number;
  /** Defects and restrictions the flight left behind. */
  effects: number;
}

export interface TechLogFlightsPage {
  source: TechLogSource;
  appName: string;
  flights: TechLogFlightRow[];
}

export interface TechLogFlightEvent {
  id: number;
  utc: string | null;
  /** Seconds since the flight was opened. */
  t: number | null;
  phase: string | null;
  altFt: number | null;
  kind: string;
  /** "Info" | "Caution" | "Warning" */
  severity: string;
  ata: number | null;
  text: string;
  value: number | null;
  limit: number | null;
}

export interface TechLogFlightEffect {
  defectId: number | null;
  ata: number | null;
  system: string;
  title: string;
  origin: string | null;
  restriction: string | null;
  complied: boolean | null;
  complianceNote: string | null;
  outcome: string | null;
}

export interface TechLogFlightWearItem {
  item: string;
  amount: number;
  unit: string;
  detail: string | null;
}

export interface TechLogReportItem {
  item: string;
  leftPct: number;
  usedPct: number;
  stage: string;
}

/** Life of the parts before and after the flight. */
export interface TechLogReport {
  before: { good: number; low: number; failed: number };
  after: { good: number; low: number; failed: number };
  healthBefore: number;
  healthAfter: number;
  groups: { name: string; parts: number; usedPct: number; maxUsedPct: number }[];
  agedMost: TechLogReportItem[];
  crossed: TechLogReportItem[];
}

/** Takeoff as TechLog stores it (each version may carry more or fewer fields). */
export interface TechLogTakeoff {
  runway?: string | null;
  airport?: string | null;
  weightKg?: number | null;
  mtowKg?: number | null;
  flapsHandle?: number | null;
  thrust?: string | null;
  flexTempC?: number | null;
  maxN1?: number | null;
  maxEgtC?: number | null;
  rotateIas?: number | null;
  liftoffIas?: number | null;
  liftoffGs?: number | null;
  maxPitchOnGround?: number | null;
  tailstrikePitch?: number | null;
  brakeTempAtReleaseC?: number[] | null;
  rollDistanceM?: number | null;
  windHeadKt?: number | null;
  windCrossKt?: number | null;
}

export interface TechLogLandingGate {
  ias?: number | null;
  vsFpm?: number | null;
  gearDown?: boolean | null;
  flapsHandle?: number | null;
  maxSinkFpm?: number | null;
  maxBank?: number | null;
}

/** A capture as TechLog stores it. */
export interface TechLogLanding {
  index?: number;
  utc?: string | null;
  runway?: string | null;
  airport?: string | null;
  ias?: number | null;
  gs?: number | null;
  vsFpm?: number | null;
  peakG?: number | null;
  pitch?: number | null;
  bank?: number | null;
  crabDeg?: number | null;
  windDir?: number | null;
  windKt?: number | null;
  headwindKt?: number | null;
  crosswindKt?: number | null;
  distancePastThresholdM?: number | null;
  centrelineOffsetM?: number | null;
  runwayLengthM?: number | null;
  flareSec?: number | null;
  bounces?: number | null;
  flapsHandle?: number | null;
  weightKg?: number | null;
  mlwKg?: number | null;
  touchAndGo?: boolean | null;
  gate1000?: TechLogLandingGate | null;
  gate500?: TechLogLandingGate | null;
  stable?: boolean | null;
  gearDownFt?: number | null;
  landingFlapFt?: number | null;
  maxReversePct?: number | null;
  reverseStowGs?: number | null;
  rolloutDistanceM?: number | null;
  peakBrakeTempC?: number[] | null;
}

/** Reduced flight trace (columns `t`, `alt`, `ias`, `gs`, `vs`, …). */
export interface TechLogTrack {
  columns: string[];
  rows: (number | null)[][];
}

export interface TechLogFlightDetail {
  source: TechLogSource | null;
  flight: TechLogFlightRow;
  offUtc: string | null;
  onUtc: string | null;
  fuelOutKg: number | null;
  fuelOffKg: number | null;
  fuelOnKg: number | null;
  fuelInKg: number | null;
  zfwKg: number | null;
  towKg: number | null;
  lwKg: number | null;
  takeoff: TechLogTakeoff | null;
  landings: TechLogLanding[];
  summary: string | null;
  scoreNotes: string[];
  events: TechLogFlightEvent[];
  effects: TechLogFlightEffect[];
  wear: TechLogFlightWearItem[];
  report: TechLogReport | null;
  track: TechLogTrack | null;
  /** There is a text log of the flight. */
  hasLog: boolean;
  /** (02/11) Own Tech Log flights: fuel burned and points lost per rule. */
  fuelBurnKg?: number | null;
  scoreItems?: { ruleId: string; label: string; lost: number }[];
}

/** (19/10) Position type of a GSX profile (to color pins). */
export type GsxParkingKind =
  | "gate"
  | "parking"
  | "ramp"
  | "cargo"
  | "military"
  | "pad"
  | "other";

/** (19/10) A gate/parking of an airport's installed GSX profile. */
export interface GsxParking {
  name: string;
  lat: number;
  lon: number;
  kind: GsxParkingKind;
  /** (26/10) The profile's `airlinecodes` as is (ICAO, IATA or handling);
   *  empty = it serves any airline. See `lib/gsxAirlines.ts`. */
  airlines: string[];
}

/** (19/10) Gates and parkings of an airport's installed GSX profile. */
export interface GsxAirportParkings {
  icao: string;
  /** GSX INI they come from (the most recent for that ICAO). */
  fileName: string;
  parkings: GsxParking[];
}

export interface GsxProfile {
  id: number;
  title: string;
  link: string;
  thumbnail: string | null;
  authorName: string | null;
  simulator: string | null;
  /** (v6.2.44) Published version + update date (from the filter API). */
  version?: string | null;
  updatedAt?: string | null;
  /** (v6.2.64) Downloads + rating (0-5) + number of votes — for the offer modal. */
  downloads?: number | null;
  rating?: number | null;
  ratingCount?: number | null;
}

/** (v6.2.44) Update notice for an installed GSX profile. */
export interface GsxProfileUpdate {
  icao: string;
  hasUpdate: boolean;
  latestVersion: string | null;
  link: string;
  /** (26/10) Title and image on flightsim.to (from the account), if any. */
  title?: string | null;
  thumbnail?: string | null;
}

/** (v7) Progress of an achievement. Mirror of `achievements::AchievementProgress`.
 *  The name/description come from i18n (`ach.<id>.name` / `ach.<id>.desc`). */
export interface AchievementProgress {
  id: string;
  /** flights | landings | exploration | aircraft | airline | milestones */
  category: string;
  /** Icon key for the medal. */
  icon: string;
  current: number;
  tiers: number[];
  /** Index of the level reached (0 = bronze…), null if not yet unlocked. */
  tier: number | null;
  nextThreshold: number | null;
  unlocked: boolean;
}

/** (v6.2.74) 2020/2024 compatibility of a flightsim.to download. */
export interface FlightsimMeta {
  fileId: string;
  title: string | null;
  msfs2020: boolean | null;
  msfs2024: boolean | null;
  link: string;
}

/** (v6.2.74) Community destinations per MSFS version + active version. */
export interface CommunityTargets {
  currentIs2024: boolean;
  has2020: boolean;
  has2024: boolean;
  folder2020: string | null;
  folder2024: string | null;
}

/** (v6.2.60) Update of an addon downloaded from flightsim.to by the embedded one.
 *  Mirror of `flightsim_track::FlightsimUpdate`. Indexed by `folderName`
 *  (= Community folder) to match the badge in Addons. */
export interface FlightsimUpdate {
  folderName: string;
  fileId: string;
  title: string | null;
  hasUpdate: boolean;
  /** Installed version (baseline). */
  currentVersion: string | null;
  /** Current version published on flightsim.to. */
  latestVersion: string | null;
  /** URL of the addon page (to re-download). */
  link: string;
  /** (v6.2.75) Addon image on flightsim.to (for the card/modal). */
  thumbnail: string | null;
}

/** (v2.0.0) Result of installing GSX profile(s). Mirror of
 *  `commands::gsx::GsxInstallReport`. `archiveKind` is "single"
 *  (a loose .ini/.py), "zip" or "rar". */
export interface GsxInstallReport {
  archiveKind: string;
  installedFiles: string[];
  skippedFiles: string[];
}

/** (v2.1.0) Item detected inside a dropped file. Mirror of
 *  `drop_install::DropItem`. */
export interface DropItem {
  /** "gsx_profile" | "community_package" | "pmdg_livery" | "ifly_livery" |
   *  "pmdg_config" | "ifly_config" | (v8.3) "external_content" (nothing goes to
   *  MSFS: saved to a folder) | "external_rest" (what is left next to
   *  MSFS content) */
  kind: string;
  label: string;
  icao: string | null;
  /** (v2.1.1) Detected variants (VDGS, noVDGS, handler, locale, etc). */
  variants: string[];
  sourcePath: string;
  relativePath: string;
  sizeBytes: number;
  /** (v2.1.1) First lines of the .ini, useful to tell apart items
   *  with the same filename but different content. */
  description: string | null;
  /** (v8.3) Checked by default in the modal (false: a "rest" without .exe). */
  preselect?: boolean;
}

/** (v2.1.0) Result of the inspection of a dropped file. */
export interface DropInspection {
  sessionId: string;
  archivePath: string;
  items: DropItem[];
  /** True if the file was a loose .ini/.py. Skip modal. */
  isSingle: boolean;
  /** (v5.2.0) True if what was dropped was a FOLDER — deleting the
   *  original is not offered. */
  isFolder?: boolean;
  /** (v8.3) Frontend only: name of the download's addon (catalog) for
   *  the external content folder, and its installation notes. */
  displayName?: string;
  notes?: string | null;
}

/** (v8.3) External content saved to the user's folder. */
export interface SavedExternal {
  /** Folder created, or the copied file if `isFile`. */
  path: string;
  isFile: boolean;
}

/** (v2.1.0) Result of installing the selected items. */
export interface DropCommitReport {
  installedGsx: string[];
  installedPackages: string[];
  /** (v6.1) Aircraft configs (iFly/PMDG) installed in their work folder. */
  installedConfigs?: string[];
  /** (v6.2.45) PMDG/iFly liveries installed in Community (open format). */
  installedLiveries?: string[];
  errors: string[];
}

/** (v2.0.0) State of the Google Drive integration. Mirror of
 *  `cloud_sync::CloudConfig`. */
export interface CloudConfig {
  connected: boolean;
  hasCredentials: boolean;
  /** (v7.4.2) Google revoked/expired the session (`invalid_grant`): reconnect. */
  sessionExpired: boolean;
  userEmail: string | null;
  lastSyncAt: string | null;
}

/** (v2.0.0) Start of the OAuth flow — the URL the UI opens in the
 *  user's browser and the loopback listener's port. */
export interface CloudOauthStart {
  authUrl: string;
  redirectUri: string;
  port: number;
}

/** (v2.0.0) Event emitted when the OAuth flow ends. */
export interface CloudOauthCompletedEvent {
  ok: boolean;
  userEmail: string | null;
  error: string | null;
}

/** (v4.14.0 #2) Cloud transfer progress (`cloud://progress` event).
 *  The speed (MB/s) and ETA are derived by the frontend from the deltas of
 *  `transferred` between consecutive events. */
export interface CloudProgress {
  /** "upload" | "download". */
  phase: "upload" | "download";
  /** Bytes transferred so far. */
  transferred: number;
  /** Total size in bytes. 0 = unknown. */
  total: number;
  /** true on the last event of the phase. */
  done: boolean;
}

/** (v2.0.0) Report after a successful sync — counts uploads and
 *  downloads per collection. */
export interface CloudSyncReport {
  uploadedFlights: number;
  uploadedTracks: number;
  uploadedSettings: number;
  downloadedFlights: number;
  downloadedTracks: number;
  downloadedSettings: number;
}

/** (v3.5.0 F3) Upload-only report — only counts of what was sent. */
export interface CloudUploadReport {
  uploadedFlights: number;
  uploadedTracks: number;
  uploadedSettings: number;
}

/** (v3.5.0 F3) Download-missing report — the new flights that
 *  were brought from the cloud and those skipped for already being local. */
export interface CloudDownloadReport {
  cloudFlights: number;
  newFlights: number;
  skippedExisting: number;
  newTracks: number;
  newSettings: number;
  /** (24/10) Flights deleted here because they were deleted on another PC. */
  deletedFlights: number;
  /** (24/10) Ledger changes brought in (Tech Log, charges, GSX lines…). */
  ledgerChanges: number;
}

/** (v2.0.2) A step of the Cloud Sync diagnostics. Mirror of
 *  `cloud_sync::CloudTestStep`. */
export interface CloudTestStep {
  name: string;
  ok: boolean;
  detail: string;
}

/** (v2.0.2) Full diagnostics report. */
export interface CloudTestReport {
  overallOk: boolean;
  steps: CloudTestStep[];
  hint: string | null;
}

/** (v3.5.0) Cloud purge report. Counts of the remote snapshot
 *  before deleting it + a flag for whether the file existed. */
export interface CloudPurgeReport {
  deletedFlights: number;
  deletedTracks: number;
  deletedSettings: number;
  /** True if we found and deleted the snapshot file in Drive.
   *  False if there was no snapshot (purge = successful no-op). */
  fileDeleted: boolean;
}

/** (v3.5.0) Report of the MSFS LOGBOOK.BIN import.
 *  `sourcePath` and `sim` are `null` when no logbook was found. */
export interface MsfsLogbookImportReport {
  sourcePath: string | null;
  /** "msfs-2020" | "msfs-2024" | null if no logbook was found. */
  sim: string | null;
  candidatesFound: number;
  importedCount: number;
  skippedDuplicates: number;
}

/** (v3.5.0 F2) VAS-ACARS candidate detected on disk — one `.bin`
 *  file per flight. */
export interface VasFlightCandidate {
  uuid: string;
  path: string;
  sizeBytes: number;
}

/** (v3.5.0 F2) VAS-ACARS import report. `sourceDir` null
 *  means VAS-ACARS is not installed (folder doesn't exist). */
export interface VasImportReport {
  sourceDir: string | null;
  candidatesFound: number;
  importedCount: number;
  /** Flights that already existed (by external_id) and were updated with
   *  new derived fields (registration, airline, gate). Allows
   *  re-import without losing manual timestamp edits. */
  updatedCount: number;
  skippedDuplicates: number;
  /** Files that could not be parsed (corrupt, incompatible
   *  version, etc.). For diagnostics — they are not fatal errors. */
  skippedInvalid: number;
}

/** (v2.0.1) Folder sync state — a simple alternative to OAuth.
 *  Mirror of `cloud_sync::FolderSyncConfig`. */
export interface FolderSyncConfig {
  folderPath: string | null;
  lastSyncAt: string | null;
  folderExists: boolean;
  dataFileExists: boolean;
}

/** (v2.0.1) Report after a save to the folder. */
export interface FolderSyncSaveReport {
  outputPath: string;
  bytesWritten: number;
  flights: number;
  tracks: number;
  settings: number;
}

/** (v2.0.1) Report after a load from the folder. */
export interface FolderSyncLoadReport {
  sourcePath: string;
  bytesRead: number;
  restoredFlights: number;
  restoredTracks: number;
  restoredSettings: number;
}

/** Row of the persistent history. Mirror of `repo::InstalledAddonRow`. */
export interface InstalledAddon {
  id: string;
  /** ID of the source addon, if this installation came from a torrent
   *  resolved from the catalog. `null` for manual installations. */
  addonId: string | null;
  /** ID of the source ("sceneryaddons", "simplaza"), if applicable. */
  source: string | null;
  /** Readable title — for manual ones, usually the file name. */
  title: string;
  /** Folder inside Community (the one we copied). */
  name: string | null;
  developer: string | null;
  version: string | null;
  installPath: string;
  sizeBytes: number | null;
  /** ISO-8601 (UTC) — comes as TEXT from SQLite. */
  installedAt: string;
}

// ---------------------------------------------------------------------------
// (02/11) Stage 6 — startup sequence (apps, webs, folders and the simulator)
// ---------------------------------------------------------------------------

/** (07/11) Stage F — how a document is shown inside SimFleet. */
export interface AddonDocPreview {
  kind: "pdf" | "text" | "markdown" | "external";
  text: string | null;
}

/** (07/11) Stage F — MSFS 2024's `Content.xml`. */
export interface ContentChange {
  name: string;
  active: boolean;
}

export interface ContentPackage {
  name: string;
  active: boolean;
  /** Why it can't be changed. `null`: it can. */
  locked: "base" | "system" | null;
  kind: string;
}

export interface ContentBackup {
  file: string;
  savedAt: string | null;
  disabled: number;
}

export interface ContentReport {
  users: string[];
  user: string | null;
  /** Fingerprint of the file read: checked when applying. */
  stamp: string | null;
  simRunning: boolean;
  unknownFormat: boolean;
  packages: ContentPackage[];
  community: number;
  /** What you adjusted and MSFS undid. */
  drift: ContentChange[];
  backups: ContentBackup[];
}

/** (07/11) Stage F — a script that doesn't have your permission yet. */
export interface LaunchScriptPermission {
  name: string;
  path: string;
  hash: string;
  preview: string;
}

export type LaunchStepKind = "app" | "web" | "folder" | "sim" | "script";
export type LaunchOpen = "normal" | "minimized" | "admin";
/** Wait BEFORE the step: seconds, MSFS open (menu) or aircraft loaded. */
export type LaunchWait = "seconds" | "menu" | "loaded";
/** `exit` = closes on leaving the simulator. */
export type LaunchClose = "stay" | "exit";

export interface LaunchStep {
  id: string;
  kind: LaunchStepKind;
  name: string;
  /** Path of the .exe, web address or folder (empty for the simulator). */
  target: string;
  args: string;
  /** App processes when it is opened with a launcher. */
  process: string[];
  open: LaunchOpen;
  wait: LaunchWait;
  waitSeconds: number;
  close: LaunchClose;
}

export interface LaunchSequence {
  /** 0 = new. */
  id: number;
  name: string;
  /** ICAO types of the OFP that use it (A20N, B738…). */
  aircraft: string[];
  isDefault: boolean;
  steps: LaunchStep[];
  /** Steps whose .exe or folder no longer exists. */
  missing?: string[];
}

export interface LaunchDetectedApp {
  key: string;
  name: string;
  target: string;
  args: string;
  process: string[];
  open: LaunchOpen;
  wait: LaunchWait;
  waitSeconds: number;
  close: LaunchClose;
}

export interface LaunchSimInfo {
  available: boolean;
  /** «MSFS 2024 (Steam)»… */
  label: string;
  running: boolean;
  testEnv: boolean;
}

export type LaunchRunStatus =
  | "pending"
  | "waiting"
  | "opening"
  | "opened"
  | "already"
  | "skipped"
  | "failed"
  | "cancelled";

export interface LaunchRunStep {
  id: string;
  name: string;
  kind: LaunchStepKind | "addons" | "adrenalin";
  status: LaunchRunStatus;
  wait: LaunchWait;
  /** End of the wait in seconds (epoch ms). */
  waitUntilMs: number | null;
  /** Code: not_found, uac_cancelled, no_sim, failed:… */
  error: string | null;
  /** (03/11) Result of the addons step. */
  addons?: { on: number; off: number; failed: number } | null;
}

export interface LaunchRun {
  runId: number;
  sequenceId: number;
  name: string;
  /** «Test all»: without simulator or waits. */
  testAll: boolean;
  /** `stopped`: a script failed and stopped the startup. */
  state: "running" | "done" | "cancelled" | "stopped";
  current: number | null;
  steps: LaunchRunStep[];
  /** Apps that will be closed on leaving the simulator. */
  closing: string[];
  /** (03/11) Addons were changed with the simulator open. */
  restartSim?: boolean;
}

// (03/11) Stage 7 — launch modes and addon sets.
export type DispatchMode = "just" | "add" | "focus" | "set";

export interface ContentSet {
  id: number;
  name: string;
  /** `user` is saved by the user; `restore` is automatic before shutting down. */
  kind: "user" | "restore";
  enabled: string[];
  known: string[];
  createdAt: string;
  updatedAt: string;
}

export interface DispatchState {
  mode: DispatchMode;
  setId: number | null;
  keep: string[];
  sets: ContentSet[];
  pendingRestore: number | null;
  /** (03/11) Also turn on the alternate's scenery. */
  useAlternate: boolean;
  /** (04/11) Active multi-stop trip. */
  trip: DispatchTrip | null;
  /** (05/11) Scenery chosen per airport when several are turned on. */
  sceneryChoices: SceneryChoice[];
  /** (06/11) Last set applied or saved. */
  activeSet: number | null;
}

/** (06/11) Optimizer: what is checked of MSFS and of this PC. */
export interface GpuInfo {
  name: string;
  driverVersion: string | null;
  driverDate: string | null;
}

/** What `UserCfg.opt` says. Read only. */
export interface SimSettings {
  adapter: string | null;
  /** Names a card this PC doesn't have. */
  otherAdapter: boolean;
  /** The tool in the sim's folder that shows MSFS another card (OptiScaler). */
  adapterSpoofedBy: string | null;
  preset: string | null;
  antiAliasing: string | null;
  upscalingMode: string | null;
  frameGeneration: string | null;
  frameLimiter: string | null;
  vsync: boolean | null;
}

export interface CacheItem {
  id: string;
  path: string;
  sizeBytes: number;
  files: number;
}

export interface WindowsTip {
  id: string;
  value: string;
}

export interface OptimizerReport {
  gpus: GpuInfo[];
  sim: SimSettings | null;
  caches: CacheItem[];
  windows: WindowsTip[];
  simRunning: boolean;
}

export interface CleanedCache {
  id: string;
  beforeBytes: number;
  afterBytes: number;
  removedFiles: number;
  skippedFiles: number;
}

/** (06/11) Types that can be set by hand in Installed. */
export type AddonUserType = "AIRCRAFT" | "LIVERY" | "INSTRUMENT" | "MISC";

/** (06/11) METAR of an airport (real weather). */
export interface AirportMetar {
  icao: string;
  raw: string;
  category: string | null;
  tempC: number | null;
  windDir: string | null;
  windKt: number | null;
  gustKt: number | null;
  observedAt: number | null;
}

/** (05/11) Airport that the simulator itself brings. */
export interface SimAirport {
  icao: string;
  publisher: string;
  name: string | null;
  latitude: number | null;
  longitude: number | null;
}

/** (05/11) A GSX profile from disk. */
export interface GsxLocalProfile {
  icao: string;
  file: string;
  path: string;
  creator: string | null;
  /** Scenery developer that the file names, according to the catalog. */
  sceneryDev: string | null;
}

/** (05/11) What to do at an airport with several sceneries turned on. */
export interface SceneryChoice {
  icao: string;
  /** Folder of the chosen scenery. */
  folder: string | null;
  /** Don't warn at this airport: they all stay on. */
  ignored: boolean;
}

/** (04/11) Several flights in a day: stops in order and aircraft type. */
export interface DispatchTrip {
  stops: string[];
  aircraft: string | null;
}

/** (04/11) A manual, guide or note that an addon brings. */
export interface AddonDoc {
  folder: string;
  name: string;
  path: string;
  kind: "pdf" | "text" | "web";
  sizeBytes: number;
}

/** (03/11) An installed livery with its registration. */
export interface LiveryEntry {
  folder: string;
  title: string;
  /** Without hyphens or spaces, in uppercase. */
  registration: string;
}

export interface DispatchChanges {
  on: string[];
  off: string[];
  restoreName?: string | null;
  markPending?: boolean;
  clearPending?: boolean;
  /** (06/11) Set that remains active on applying this. */
  activeSet?: number | null;
}

export interface DispatchApplyReport {
  enabled: string[];
  disabled: string[];
  failed: string[];
  pendingRestore: number | null;
}

/** Licence state (backend `licensing::LicenseStatus`). */
export interface LicenseStatus {
  state:
    | "ok"
    | "signed_out"
    | "pending"
    | "suspended"
    | "revoked"
    | "expired"
    | "device_limit"
    | "device_blocked"
    | "reauth_required"
    | "offline_expired"
    | "error";
  email: string | null;
  /** Unix seconds: end of the offline allowance. */
  expiresAt: number | null;
  /** Unix seconds: Google sign-in needed again. */
  reauthAt: number | null;
  message: string | null;
}
