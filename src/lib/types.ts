export type DownloadKind = "torrent" | "mirror" | "direct";

export interface DownloadMethod {
  kind: DownloadKind;
  name: string;
  url: string;
  /** (v7) Partes ADICIONALES de un archivo multi-parte (Skybound). Cuando
   *  está presente, `url` es la parte 1 y el resto se baja/une en el backend.
   *  El frontend sólo lo transporta de vuelta a `start_download`. */
  parts?: string[];
  /** (v7) Clave del archivo (Skybound la indica en la ficha). El frontend sólo
   *  la transporta; el backend la usa al extraer para no pedir contraseña. */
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
  /** Fecha de publicación scrapeada del listado. ISO-8601 cuando
   *  el `<time datetime>` estaba presente; texto crudo si sólo
   *  había contenido visible; `null` cuando el parser no halló nada. */
  releasedAt: string | null;
  /** (v8.3) Notas de instalación de la ficha (aerohub). */
  notes?: string | null;
}

export interface SourceDescriptor {
  id: string;
  name: string;
  homeUrl: string;
}

/** Página de catálogo cuando el usuario no ha tecleado búsqueda. */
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

/** (26/10) Lectura de la cuenta de flightsim.to ("My Downloads"). */
export interface FstoAccountStatus {
  /** `null`: todavía no se leyó nunca. */
  loggedIn: boolean | null;
  checkedAt: string | null;
  /** Descargas de la cuenta con versión nueva (instaladas o no). */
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
  /** (25/10) Imagen del addon en su catálogo (fila del panel). */
  imageUrl: string | null;
  /** (25/10) Se puede pausar ahora mismo (torrent, descarga directa o la
   *  del navegador de la ventana de hoster). */
  pausable: boolean;
  /** (25/10) Sigue desde lo ya bajado, también tras reiniciar o tras un
   *  fallo (torrents y descargas directas de SimFleet). */
  resumable: boolean;
  /** (04/11) Carpeta de Community que esta descarga sustituye al terminar. */
  replaces?: string | null;
}

export interface CommunityInfo {
  path: string;
  variant: "msstore" | "steam";
  exists: boolean;
}

/** Resultado de extraer + copiar un archivo a Community. Espejo del
 *  `InstallResult` de Rust (`install/mod.rs`). */
export interface InstalledPackage {
  name: string;
  installPath: string;
  sizeBytes: number;
}

export interface InstallResult {
  packages: InstalledPackage[];
  totalBytes: number;
  /** Si el archivo era un instalador (.exe/.msi) en vez de un
   *  paquete MSFS. Cuando viene poblado, `packages` está vacío y
   *  el frontend debe ofrecer al usuario abrir el instalador. */
  installerPayload: InstallerPayload | null;
}

export interface InstallerPayload {
  extractedDir: string;
  primaryInstaller: string;
  otherInstallers: string[];
}

/** (v6 #1) Cross-link 2020/2024 — un paquete a enlazar en la otra Community. */
export interface CrossLinkPkg {
  name: string;
  sourcePath: string;
}

/** (v6 #1) Oferta de cross-link emitida por el backend tras instalar un
 *  escenario "MSFS 2020/2024" cuando ambas versiones están instaladas. */
export interface CrossLinkOffer {
  /** "msfs2020" | "msfs2024" — la OTRA versión (destino del enlace). */
  otherVersion: string;
  /** Etiqueta legible ("MSFS 2020" / "MSFS 2024"). */
  otherLabel: string;
  /** Carpeta Community destino. */
  otherCommunity: string;
  packages: CrossLinkPkg[];
}

/** (v6 #1) Resultado de crear los junctions. */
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

/** (v6 #2a) Hangar — un avión agregado por matrícula/modelo. */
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
  /** Salud del tren 0..100. */
  healthPct: number;
  /** "good" | "watch" | "alert" */
  health: string;
  lastFlightAt: string | null;
  /** (v8.3) Incluye los traslados: si después hubo uno, su destino. */
  lastIcao: string | null;
  lastAirportName: string | null;
  recentLandings: HangarLanding[];
  /** (v8.3) Traslado en curso: destino y hora de llegada (ISO). */
  ferryToIcao: string | null;
  ferryArrivesAt: string | null;
}

/** (v6 #2a) Hangar — aeropuerto frecuentado. */
export interface HangarAirport {
  icao: string;
  name: string | null;
  visits: number;
}

/** (v6.1 #29) Conteo genérico etiqueta→nº de vuelos (aerolíneas, tipos…). */
export interface HangarCount {
  label: string;
  code: string | null;
  count: number;
  /** (26/10) Clave de agrupación para pedir su ficha (`hangarInsight`). */
  key?: string | null;
}

/** (26/10) Qué vuelos entran en una ficha del Hangar. */
export interface HangarInsightFilter {
  kind: "type" | "airline" | "airports";
  key?: string | null;
  icaos?: string[];
}

/** (26/10) Ficha de un tipo de avión, aerolínea, destino o país. */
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

/** (v6 #2a) Bundle de analítica del Hangar. */
export interface HangarAnalytics {
  totalFlights: number;
  totalNm: number;
  totalTimeS: number;
  totalLandings: number;
  globalAvgFpm: number | null;
  /** (v6.1 #33) Flota completa ordenada; el frontend pinta top 10 + busca. */
  aircraft: HangarAircraft[];
  airports: HangarAirport[];
  topDestinations: HangarAirport[];
  topAirlines: HangarCount[];
  topAircraftTypes: HangarCount[];
  bestLandings: HangarLanding[];
}

/** (v6.2.17) Config de grabación de Best Landings (motor: windows-capture,
 *  WGC + encoder por hardware). `clipSeconds`/`unlimited` se retiraron en
 *  v6.2.18: el clip cubre toda la aproximación final, sin recorte. */
export interface RecordingConfig {
  enabled: boolean;
  /** 0 = Arriba · 1 = Abajo (OSD) */
  osdPosition: number;
  outputPath: string;
  /** Capturar también el micrófono (no soportado por el motor nuevo). */
  captureMicrophone: boolean;
  maxClips: number;
  /** Mostrar el OSD de aterrizaje (toast con el FPM) al tocar pista. */
  osdEnabled: boolean;
  /** FPS de grabación (30 = rendimiento, 60 = fluido). */
  fps: number;
}

/** (v6 #2b) Estado del motor de grabación. */
export interface EngineStatus {
  /** true si el motor está disponible (Windows). */
  available: boolean;
  engine: string;
}

/** (v6 #2b) Un clip de aterrizaje grabado. */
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
  /** (8.4.x) Vuelo del FlightBook al que pertenece (clips nuevos). */
  flightId?: number | null;
}

/** (v6 #2a) Perfil del piloto + nivel/XP. */
export interface PilotProfile {
  /** "daniel" | "hector" (the crew) | "guest" (any other installation: no crew features). */
  identity: string;
  name: string;
  email: string | null;
  totalXp: number;
  level: number;
  xpInLevel: number;
  xpForNext: number;
  flightsScored: number;
  totalPoints: number;
}

/** Vuelo persistido del historial SimBrief. La app va acumulando
 *  uno por refresh contra la API pública (que solo expone el
 *  último OFP). El mapa pinta una LineString por cada uno. */
/** (v3.32.0 #4/#6) Briefing del OFP más reciente de SimBrief: METAR/TAF
 *  reales (vida real) de origen/destino/alterno + NOTAMs. Efímero: se
 *  pide on-demand y sólo se muestra si matchea origen+destino del vuelo. */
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

/** (v4.11.0) Info liviana de aeropuerto por ICAO (nombre/ciudad/país). */
export interface AirportBrief {
  icao: string;
  name: string;
  municipality: string | null;
  isoCountry: string | null;
}

/** (24/10) Dinero gastado en un aeropuerto por grupo de servicios. */
export interface AirportCardMoney {
  /** catering | boarding | ground | water | bus | deice | fuel | other | landing */
  group: string;
  usd: number;
}

/** (24/10) Tarjeta de aeropuerto del FlightBook (clic en el mapa). */
export interface AirportCardData {
  icao: string;
  name: string | null;
  municipality: string | null;
  isoCountry: string | null;
  /** (26/10) Para el foco del mapa y la foto satélite de respaldo. */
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
  /** Tus aviones aparcados ahí ahora. */
  parked: string[];
  topGate: string | null;
  topGateCount: number;
  topRoute: string | null;
  topRouteCount: number;
  lastVisitAt: string | null;
  lastVisitLabel: string | null;
}

/** (26/10) Una pista (o helipuerto) de un aeropuerto (OurAirports). */
export interface AirportRunway {
  /** "08/26", "H1"… */
  ident: string;
  lengthFt: number | null;
  lengthM: number | null;
  widthM: number | null;
  surface: string | null;
  lighted: boolean;
  helipad: boolean;
  /** Cabeceras [lat, lon]. */
  le: [number, number] | null;
  he: [number, number] | null;
}

/** (v4.10.0) Un punto del plan de ruta (navlog de SimBrief). */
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
  /** (v1.1.0) Pasajeros planificados del OFP. Lo usa el watcher al
   *  OUT para pre-popular `flightLog.passengers` automáticamente. */
  paxCount: number | null;
  /** Carga útil planificada en kg (normalizada desde lbs si aplica). */
  cargoKg: number | null;
  /** Combustible planificado a quemar (taxi+enroute) en kg. */
  fuelBurnKg: number | null;
  /** "lbs" o "kgs" del OFP — sólo trazabilidad. */
  units: string | null;
  /** (v4.17.0) Matrícula (registration) del OFP — usada por la doble
   *  validación del link y mostrada en el modal de confirmación. */
  aircraftReg?: string | null;
  /** (03/11) Aeropuertos alternativos del plan, en orden. */
  alternateIcaos?: string[];
  /** (v4.10.0) Puntos del plan de ruta (navlog). Vacío si el OFP no
   *  trae navlog. Se usa para dibujar la ruta planificada en el mapa. */
  routeFixes?: RouteFix[];
}

export interface SimBriefRefreshResult {
  added: number;
  alreadyKnown: boolean;
  flight: SimBriefFlight | null;
}

/** Estado del watcher de "vuelo en curso". Dos capas:
 *  · `simRunning` — proceso MSFS detectado (sysinfo).
 *  · `simconnectConnected` — handshake real con SimConnect.dll;
 *    los campos `currentLat/Lon/AltFt/GroundSpeedKt/onGround`
 *    están poblados en vivo (refresco cada segundo).
 *  El cruce con la última OFP de SimBrief sigue rellenando los
 *  campos de origen/destino aunque SimConnect no esté disponible. */
export interface FlightStatus {
  simRunning: boolean;
  simconnectConnected: boolean;
  originIcao: string | null;
  originName: string | null;
  destinationIcao: string | null;
  destinationName: string | null;
  aircraftIcao: string | null;
  /** (v6.2.2) Avión REAL en vuelo (del sim, no del OFP) — para Crew VS. */
  aircraftRegistration?: string | null;
  aircraftAirline?: string | null;
  distanceNm: number | null;
  /** Posición en vivo del user aircraft (sólo con SimConnect). */
  currentLat: number | null;
  currentLon: number | null;
  currentAltFt: number | null;
  currentGroundSpeedKt: number | null;
  /** (v1.1.4) Rumbo verdadero 0..360°. Usado para rotar el icono
   *  del avión en el mapa del FlightBook. */
  currentHeadingDeg: number | null;
  onGround: boolean | null;
  /** (v0.1.25) Fase granular: "preflight" | "engine_running" |
   *  "pushback" | "taxi_out" | "takeoff" | "climbing" | "cruise" |
   *  "descent" | "approach" | "landed_rollout" | "taxi_in" |
   *  "parking" | "deboarding". `null` cuando SimConnect no está
   *  conectado o no se pudo derivar todavía. */
  phaseLabel: string | null;
  /** (v3.0.0) Gate / parking actual cuando el avión está en tierra.
   *  Se popula desde SimConnect Facility Data API al conectar
   *  (request "preflight") y se persiste en el flight_log al OUT.
   *  Ejemplos: "A34", "C7", "Ramp 4", "Gate 12B". */
  currentGate: string | null;
  /** (v3.0.0) ICAO del aeropuerto más cercano al avión (nearest).
   *  Se usa en el frontend para detener el auto-refresh de SimBrief
   *  cuando el plan ya coincide con la posición actual. */
  currentAirportIcao: string | null;
  lastCheckedAt: string;
}

/** Resultado de un backup de la carpeta Community. */
export interface BackupResult {
  outputPath: string;
  packageCount: number;
  totalBytes: number;
  elapsedMs: number;
}

/** Resultado de un export del inventario. */
export interface ExportResult {
  outputPath: string;
  rowCount: number;
}

export type ExportFormat = "csv" | "txt" | "json";

/** Snapshot de las preferencias de la app. Lo devuelve
 *  `getAppSettings`; el frontend lo guarda en `useSettingsStore`. */
export interface AppSettings {
  showSimconnectLines: boolean;
  checkUpdatesOnStart: boolean;
  minimizeToTray: boolean;
  onboardingCompleted: boolean;
  defaultView: string;
  /** Tema visual: "dark" o "light". */
  theme: string;
  /** (v3.1.0) Idioma de la UI: "auto" | "es" | "en". Auto resuelve
   *  contra `navigator.language` al primer arranque. */
  language: string;
  /** (v3.39.0 #3) Unidades POR CATEGORÍA. Reactivo en toda la UI
   *  (FlightBook, Weather, Performance, badge). Valores: weight kg|lb,
   *  altitude ft|m, speed kt|kmh|mph, vs fpm|ms, distance nm|km|mi,
   *  pressure inHg|hPa. */
  unitWeight: string;
  unitAltitude: string;
  unitSpeed: string;
  unitVs: string;
  unitDistance: string;
  unitPressure: string;
  /** (v3.28.0 P7.11) Unidad de temperatura: "C" | "F". */
  tempUnit: string;
  autostartEnabled: boolean;
  simbriefPilotId: string | null;
  communityPath: string | null;
  logsPath: string | null;
  appDataPath: string | null;
  /** (v5.1.0) Versión de MSFS activa: "msfs2020" | "msfs2024". Vacío =
   *  no elegida → el frontend muestra el modal de elección al arrancar. */
  simVersion: string;
  /** (v6 #3) Live VS — credenciales de Supabase Realtime (multiplayer). */
  vsSupabaseUrl: string;
  vsSupabaseKey: string;
  /** (v7) Discord Rich Presence activo. */
  discordRpcEnabled: boolean;
  /** (v7) Application ID del portal de Discord. */
  discordAppId: string;
}

/** Vuelo registrado por el watcher de SimConnect. A diferencia de
 *  `SimBriefFlight` (que captura *planes*), esto captura el vuelo
 *  efectivamente volado. `endedAt = null` indica un vuelo en curso
 *  o interrumpido (la app cerró antes del aterrizaje). */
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
  /** (v3.5.0) `ATC MODEL` — referencia interna del addon. Permite
   *  agrupar vuelos por tipo de avión aunque la livery cambie. */
  aircraftModel: string | null;
  /** (v3.5.0) `ATC AIRLINE` — aerolínea visible configurada en el
   *  Hangar / livery del avión. */
  aircraftAirline: string | null;
  /** (v3.5.0) `ATC ID` — matrícula real ("EC-MXY"). En MSFS 2024
   *  reemplaza a `ATC TAIL NUMBER` (deprecada). */
  aircraftRegistration: string | null;
  distanceNm: number | null;
  /** Duración total entre `startedAt` y `endedAt` en segundos. */
  flightTimeS: number | null;
  maxAltitudeFt: number | null;
  /** Vertical speed (FPM) en el momento del touchdown — negativo
   *  = descenso. -100 a -500 es un "buen aterrizaje"; -600 a
   *  -1000 áspero; bajo -1000 abusivo. `null` si no se capturó. */
  landingFpm: number | null;
  /** Ground speed máxima durante el vuelo (knots). */
  maxGroundSpeedKt: number | null;
  /** True airspeed máxima durante el vuelo (knots). */
  maxTrueAirspeedKt: number | null;
  /** Parking spot / gate de salida — typically "Position: lat,lon"
   *  cuando no detectamos parking específico. */
  departureGate: string | null;
  arrivalGate: string | null;
  /** Pasajeros (manual hasta integración GSX). */
  passengers: number | null;
  /** Carga útil en kg (manual). */
  cargoKg: number | null;
  /** Combustible consumido en kg — automático cuando SimConnect
   *  estaba conectado al OUT (initial fuel) y al IN (final fuel). */
  fuelUsedKg: number | null;
  /** Segundos totales con el sim pausado durante el vuelo. Ya
   *  están restados del `flightTimeS` (block time real). */
  pausedSeconds: number;
  source: string;
  /** (v3.6.0 Phase H) Número de vuelo VA ("DL115"). Para VAS-ACARS
   *  viene del summary; para SimConnect del cross-match con el OFP
   *  de SimBrief al iniciar el vuelo. */
  flightNumber: string | null;
  /** (v3.6.0) Callsign ATC ("DAL115"). Misma fuente que flightNumber. */
  callsign: string | null;
  /** (v3.6.0) ICAO de aerolínea (3 letras: "DAL", "IBE"). Canónico
   *  para agrupar por aerolínea — más robusto que `aircraftAirline`. */
  airlineIcao: string | null;
  /** (v3.6.0) `completed` | `partial`. La UI sólo muestra `completed`. */
  status: string;
  /** (v3.6.0 Epic E) Score total alcanzado (suma de items). */
  scoreTotal: number | null;
  /** (v3.6.0) Score máximo posible (suma de points_max). */
  scoreMax: number | null;
  /** (v3.6.0) Grade derivada del %: 'A'|'B'|'C'|'D'|'F'. */
  scoreGrade: string | null;
  /**
   * (v4.0.0 P7.6b iter 3) `true` si el aterrizaje tuvo rebote
   * (Stream B detectó 2+ flancos 0→1 de SIM_ON_GROUND con
   * radio_alt < 50ft). La UI lo marca con un badge "Bouncing
   * Detected" al lado del FPM. Coincide con la detección de
   * LandingToast.
   */
  bounced: boolean;
  /**
   * (v4.0.0 P7.4b) Temperatura máxima de frenos (°C) durante el vuelo.
   * Solo se puebla si el avión publica el LVar de brake temp (FBW
   * A32NX, etc.) Y el usuario tiene el módulo WASM de MobiFlight
   * instalado (puente LVar opcional). `null` en la gran mayoría de
   * vuelos.
   */
  maxBrakeTempC: number | null;
  /** (v4.16.1 #5b) METAR real de salida/llegada (vida real) capturado del
   *  OFP de SimBrief al finalizar — para consulta histórica. `null` para
   *  imports VAS / vuelos sin OFP. */
  metarOrigin?: string | null;
  metarDest?: string | null;
}

/** (v3.6.0 Phase H — Epic E) Reporte de scoring para un vuelo. */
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
  /** (v4.1.0) Estado de checklist: "done" (✓) | "missed" (✗) | "na" (—). */
  status: string;
  evidence: unknown;
}

/** (v3.6.0 Phase H — Epic D) Tag de aerolínea para los chips
 *  horizontales sobre el mapa. */
export interface AirlineTag {
  /** ICAO 3-letter — preferido. `null` para fallback por aircraft_airline. */
  icao: string | null;
  /** Nombre legible mostrado en el chip. */
  name: string;
  /** Cantidad de vuelos completados — para badge "N flights". */
  flightCount: number;
}

/** (v3.6.0 Phase H — Epic D) KPIs agregados de una aerolínea. */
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

/** (v6.1) Ledger económico por aerolínea. El backend arranca cada aerolínea
 *  con un valor base realista ("banco") y acumula ingresos (billetes +
 *  ancillaries) vs costes (fuel, catering, handling, mantenimiento, tasas y
 *  fees de GSX) consumiendo los vuelos actuales. La pantalla aún no existe;
 *  este es el contrato que consumirá cuando se construya. */
export interface AirlineLedger {
  /** Clave de ledger (ICAO o nombre normalizado). */
  key: string;
  icao: string | null;
  name: string;
  lowcost: boolean;
  /** Operador de carga (sin pasajeros; ingreso por flete). */
  cargo: boolean;
  /** Valor base USD ("banco"). */
  valuation: number;
  revenue: number;
  costs: number;
  /** `revenue - costs` acumulado. */
  net: number;
  /** `valuation + net` — saldo actual. */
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
  /** Media de FPM al tocar pista (negativo). null si ningún vuelo lo midió. */
  avgLandingFpm: number | null;
  /** Satisfacción del pasajero 0-100 (la afecta el FPM de aterrizaje). */
  satisfaction: number | null;
  /** Nº de vuelos cuyos costes salieron de facturas GSX reales. */
  gsxFlights: number;
  /** Aviones distintos comprados (matrículas/liveries voladas). */
  fleetSize: number;
  /** Inversión total en flota (USD) — ya descontada del saldo. */
  fleetValue: number;
  /** (v8.3) Costo de los traslados (ya incluido en `costs`) y cuántos hubo. */
  costFerry: number;
  ferries: number;
  /** (v8.3 · 6.2c) Operación autónoma (ya incluida en revenue / costs y en
   *  el desglose): días completos operados, vuelos reales, ingresos, costos
   *  (con fijos), costos fijos y flota del último día. */
  autoDays: number;
  autoFlights: number;
  autoRevenue: number;
  autoCosts: number;
  costFixed: number;
  autoFleet: number;
  /** (v8.3) Carga de tus vuelos (kg; del OFP de SimBrief o estimada) y
   *  pasajeros y carga estimados de la operación autónoma. Los pasajeros de
   *  tus vuelos están en `passengers` (los cargueros, como mucho 3). */
  cargoKg: number;
  autoPax: number;
  autoCargoKg: number;
}

/** (v8.3 · Etapa 6.1) Traslado (vuelo de posicionamiento sin pasajeros). */
export interface Ferry {
  id: number;
  /** Matrícula normalizada (A-Z0-9). */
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

/** (v8.3) Costo y duración de un traslado. */
export interface FerryQuote {
  fromIcao: string;
  toIcao: string;
  distanceNm: number;
  /** Bloque real del trayecto (base del costo). */
  blockMinutes: number;
  /** (24/10) Lo que tarda en llegar si se pide (5 min). */
  arriveMinutes?: number;
  costFuel: number;
  costCrew: number;
  costMaintenance: number;
  costFees: number;
  costTotal: number;
}

/** (v8.3 · Etapa 6.2a) Estado de los vuelos reales de OpenSky. */
export interface OpenSkyStatus {
  /** La build trae claves de OpenSky (cifradas) y se pueden usar. */
  configured: boolean;
  /** (v8.3) Hay claves pero falta (o no sirve) el código de activación. */
  needsCode: boolean;
  running: boolean;
  lastFetchAt: string | null;
  lastError: string | null;
  /** Ventanas de 2 h de los 2 últimos días UTC cerrados: bajadas / pendientes. */
  windowsDone: number;
  windowsPending: number;
  /** Vuelos guardados del último día UTC cerrado (`lastDay`, AAAA-MM-DD). */
  flightsLastDay: number;
  lastDay: string | null;
  flightsTotal: number;
  creditsToday: number;
  dailyBudget: number;
  /** Créditos que le quedan hoy a la cuenta, según OpenSky. */
  remaining: number | null;
  airlines: { icao: string; flights: number }[];
  /** (6.2b) Aviones en la base local, versión de la base de OpenSky
   *  (Last-Modified) y consultas a adsbdb hoy. */
  aircraftDbRows: number;
  aircraftDbVersion: string | null;
  adsbdbToday: number;
}

/** (v8.3 · Etapa 6.2b) Avión de la flota real de una aerolínea. */
export interface FleetAircraft {
  icao24: string | null;
  registration: string | null;
  typecode: string | null;
  model: string | null;
  flights30d: number;
  /** Último aterrizaje visto (Unix, s) y su aeropuerto. */
  lastSeen: number | null;
  lastAirport: string | null;
  /** Avión del usuario (lo voló con esta aerolínea). */
  mine: boolean;
}

/** (v8.3) Flota real: vistos volando en 30 días + aviones del usuario. */
export interface AirlineFleet {
  airlineIcao: string;
  aircraft: FleetAircraft[];
  seen: number;
  mine: number;
  /** Registrados a su nombre (base 2024) sin vuelos vistos. */
  registeredNotSeen: number;
  /** Vistos sin matrícula ni tipo conocidos (aún). */
  unknown: number;
  dbReady: boolean;
}

/** (v8.3) Resultado de una descarga de OpenSky. */
export interface OpenSkySyncReport {
  windows: number;
  kept: number;
  credits: number;
  /** Por qué paró antes de terminar ("daily_budget", "rate_limited", …). */
  stopped: string | null;
}

/** (v8.3) Dónde está un avión: su último aterrizaje o traslado. */
export interface AircraftLocation {
  registration: string;
  /** Aeropuerto donde está — o al que va, si hay traslado en curso. */
  icao: string | null;
  airportName: string | null;
  since: string | null;
  /** El usuario lo está volando (vuelo sin cerrar). */
  inFlight: boolean;
  /** Traslado en curso (aún no ha llegado). */
  ferry: Ferry | null;
  model: string | null;
  /** (6.2d) La ubicación la dio un vuelo REAL del avión (OpenSky). */
  real: boolean;
  /** (6.2d) Código Mode-S del avión real (si está en la base de aviones). */
  icao24: string | null;
  /** (6.2d) Reserva activa. */
  reservation: Reservation | null;
  /** (6.2d) El avión real ahora mismo (OpenSky en vivo), si se pudo ver. */
  live: { airborne: boolean; callsign: string | null } | null;
}

/** (v8.3 · Etapa 6.2d) Reserva: el avión queda para el usuario al aterrizar. */
export interface Reservation {
  id: number;
  reservedAt: string;
  expiresAt: string;
  /** Estaba volando de verdad al reservarlo. */
  airborne: boolean;
  /** Aterrizaje detectado en vivo. */
  landedIcao: string | null;
  landedAt: string | null;
}

/** (v6.1) Punto de la curva de saldo en el tiempo (gráfica del detalle). */
export interface BalancePoint {
  /** Timestamp ISO-8601 del evento. */
  t: string;
  /** Saldo ("banco") acumulado tras este evento. */
  balance: number;
  /** (v8.3) Saldo sin compras de aviones: la curva se dibuja con este valor
   *  para que cada vuelo se note; las compras van como marcas. */
  operating: number;
  /** Variación del saldo en este evento. */
  delta: number;
  /** Etiqueta legible (ruta, hora de operación, compra o mantenimiento). */
  label: string;
  /** "start" | "flight" | "purchase" | "maint" | "ferry" | "auto". */
  kind: string;
}

/** (v6.1) Decisiones de gestión por aerolínea (el "ecosistema"). Alimentan el
 *  P&L: el nivel de mantenimiento mueve coste/satisfacción; cada servicio a
 *  bordo añade ingreso ancillary. */
export interface AirlinePolicy {
  /** 0 = básico, 1 = estándar, 2 = premium. */
  maintenanceLevel: number;
  snacks: boolean;
  meals: boolean;
  wifi: boolean;
  seatUpgrades: boolean;
  priorityBoarding: boolean;
  extraBaggage: boolean;
}

/** (v6.1) Componente mantenible de una aeronave (estilo EFB de PMDG). */
export interface MaintComponent {
  /** id: tires/brakes/engine_oil/hydraulics/fire_bottles/oxygen/egt/idg. */
  id: string;
  /** Zona de la silueta: engines/gears/fuselage. */
  zone: string;
  /** Desgaste 0-100. */
  wearPct: number;
  /** ok / watch / due. */
  status: string;
  /** Coste del servicio (USD). */
  actionCost: number;
}

/** (v6.1) Estado de mantenimiento de una aeronave, derivado de sus vuelos. */
/** (v6.1 datos reales) Telemetría real del sim agregada por aeronave. */
export interface RealTelemetry {
  /** Nº de vuelos que aportaron telemetría real de motor. */
  flightsWithData: number;
  /** Ciclos (≈ vuelos). */
  cycles: number;
  /** Horas de vuelo acumuladas. */
  hours: number;
  /** Pico de EGT (°C) registrado. */
  peakEgtC: number | null;
  /** Pico de temperatura de aceite (°C). */
  peakOilTempC: number | null;
  /** Pico de temperatura de frenos (°C) — sólo con LVar del addon. */
  peakBrakeTempC: number | null;
  /** (v6.1 Layer 2) Desgaste de neumático real máximo (%) — sólo si el addon
   *  lo publica (iniBuilds). Fuente del desgaste de neumáticos cuando existe. */
  peakTireWearPct: number | null;
  /** Aterrizaje más duro (FPM, negativo). */
  worstLandingFpm: number | null;
}

export interface AircraftMaint {
  registration: string;
  model: string | null;
  flights: number;
  /** Peor componente (para ordenar y pintar la silueta). */
  overallWear: number;
  components: MaintComponent[];
  /** (v6.1) Telemetría real del sim que respalda el desgaste. */
  telemetry: RealTelemetry;
}

/** (v6.1) Servicio de mantenimiento realmente hecho (historial real). */
export interface MaintRecord {
  component: string;
  cost: number;
  servicedAt: string;
}

/** Estadísticas agregadas que pinta la vista «Dashboard». Sale de
 *  `community_packages` + `compute_available`; el backend hace todo
 *  el group-by en SQL para que la UI sólo renderice. */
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

/** (v7.3.0) Centro de salud de addons — reporte read-only para el Dashboard. */
export interface SimCompatMismatch {
  folderName: string;
  title: string;
  /** "2020" | "2024" — la Community donde está instalado. */
  communitySim: string;
  /** "2020" | "2024" — el sim para el que fue compilado (campo `builder`). */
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
  /** Container del avión base que referencia (el que falta). */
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

/** Punto serializado por `airports::list_addons_on_map` — un addon
 *  del catálogo local cuyo ICAO existe en la tabla de aeropuertos.
 *  Lo consume la vista de mapa. */
export interface AddonOnMap {
  addonId: string;
  source: string;
  title: string;
  icao: string;
  airportName: string;
  latitude: number;
  longitude: number;
}

/** Paquete real que vive en el folder Community, leído por el
 *  scanner. `latitude`/`longitude` se rellenan cuando el ICAO es
 *  resolvible contra la tabla de aeropuertos. */
/** (v6.1) Una livery dentro de un pack (entrada `[FLTSIM.N]` del aircraft.cfg). */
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
  /** Cuántas dependencies declara el manifest. AIRCRAFT con
   *  deps>0 son liveries (dependen del aircraft base). */
  dependenciesCount: number;
  scannedAt: string;
  airportName: string | null;
  latitude: number | null;
  longitude: number | null;
  /** (v4.24.1) Computado en el backend: true si el paquete es una
   *  librería/complemento (AIRAC, night lights, enhancements,
   *  excludes…) y NO un aeropuerto. Única fuente de verdad compartida
   *  entre el mapa y el conteo del dashboard. */
  isLibraryPack?: boolean;
  /** (v4.25.0) Estado del paquete en el sim. `false` = SimFleet
   *  renombró su layout.json → layout.json.disabled y MSFS lo ignora.
   *  Optional para el modo demo; tratar undefined como activo. */
  enabled?: boolean;
  /** (v4.28.0) JSON-encoded array de los containers que viven en
   *  `SimObjects/Airplanes` del paquete (p.ej. ["FNX_320"]). Si está
   *  vacío, el paquete no aporta avión propio (no es AIRCRAFT). */
  simobjectDirsJson?: string;
  /** (v4.28.0) JSON-encoded array de los `base_container` referenciados
   *  por los `aircraft.cfg` del paquete (último componente del path).
   *  Si TODOS los base_containers están en `simobjectDirsJson` →
   *  AIRCRAFT self-contained; si apuntan fuera → LIVERY. */
  baseContainersJson?: string;
  /** (v4.31.0) true si tiene geometría 3D propia bajo
   *  SimObjects/Airplanes (avión real). ⚠️ Poco fiable para clasificar:
   *  falso en aviones encriptados (PMDG/Fenix), verdadero en mods de cabina. */
  hasOwnModel?: boolean;
  /** (03/11) JSON: tipos ICAO que declara el `aircraft.cfg`. */
  icaoTypesJson?: string;
  /** (04/11) Última actualización real: encender y apagar no la cambian. */
  lastUpdate?: string | null;
  /** (04/11) Estrellas del usuario (1-5). */
  rating?: number | null;
  /** (05/11) Carpeta real, si en Community es un enlace. */
  linkTarget?: string | null;
  /** (05/11) Esa carpeta real es de un instalador: SimFleet no la reemplaza
   *  ni la borra. */
  linkManaged?: boolean;
  /** (05/11) Dónde más está este paquete (`Community2024`). */
  alsoIn?: string | null;
  /** (06/11) Tipo que le dio el usuario. Manda sobre el detectado. */
  userType?: AddonUserType | null;
  /** (06/11) JSON: etiquetas del usuario. */
  userTagsJson?: string | null;
  /** (v7.2.2) true si algún container trae su MODELO DE VUELO
   *  (flight_model.cfg / .air). Señal DEFINITIVA de avión: vale para los
   *  encriptados (PMDG/Fenix/iniBuilds) y excluye liveries/mods (cabina,
   *  luces, texturas) que declaran content_type=AIRCRAFT sin serlo. */
  hasFlightModel?: boolean;
  /** (v4.31.0) false si el paquete no trae manifest.json → 3rd-party. */
  hasManifest?: boolean;
}

/** (v4.25.0) Reporte de un toggle enable/disable (individual con
 *  cascada, o masivo). `changed` incluye los addons alcanzados por la
 *  cascada del Link Map para animar los switches en cadena. */
export interface ToggleReport {
  enabled: boolean;
  changed: string[];
  failed: { path: string; error: string }[];
}

/** (v4.25.0) Arista dirigida del Link Map: source (paquete base, p.ej.
 *  el aircraft) → target (dependiente: livery, soundpack, tweak).
 *  origin 'auto' = sembrada desde manifest.dependencies en cada scan;
 *  'manual' = creada por el usuario. */
export interface AddonLink {
  id: number;
  sourceFolder: string;
  targetFolder: string;
  origin: "auto" | "manual";
  /** (05/11) El enlace solo vale en ciertos vuelos. Solo en los manuales. */
  conditions?: LinkConditions | null;
}

/** (05/11) Dentro de un tipo basta con uno; entre tipos, hay que cumplirlos
 *  todos. Espejo de `link_conditions::LinkConditions` (Rust). */
export interface LinkConditions {
  country: string[];
  airport: string[];
  aircraft: string[];
  airline: string[];
}

/** (v4.25.0) Posición persistida de un nodo en el lienzo del Link Map. */
export interface AddonNodePosition {
  folderName: string;
  x: number;
  y: number;
}

/** (v5.0.0) Una opción del motor de rendimiento (FPS) de un aeropuerto:
 *  un grupo de archivos `.bgl` opcionales (autos, pasajeros, GSE…) que
 *  se pueden desactivar renombrándolos a `.bgl.off`. `files` es un array
 *  porque una opción puede tocar 2-3 archivos a la vez. Espejo de
 *  `perf_config::PerfOption` (Rust). */
/** (v5.0.0) Una operación de archivo dentro de una opción multiestado. */
export interface PerfOp {
  /** Ruta relativa al addon del `.bgl` activo. */
  path: string;
  /** Ruta de la forma DESACTIVADA, literal de la nota (`.disabled`,
   *  `.off`, `.bak`, `.HD`…). No se asume la extensión. */
  disabledPath: string;
  /** Al APLICAR la opción, ¿este archivo queda activo (`.bgl`)? Para un
   *  swap, unos van true y otros false. */
  activeWhenApplied: boolean;
}

export interface PerfOption {
  id: string;
  /** Etiqueta LITERAL del dev (nota de la página) cuando `fromNote`; por
   *  categoría (inglés) para el escaneo local — el frontend la localiza. */
  label: string;
  description: string;
  /** Estimado teórico de ahorro, ej. "+2–5 FPS". */
  fpsHint: string;
  category: string;
  /** true si la opción vino de la nota "Optional Configuration". */
  fromNote: boolean;
  /** Operaciones de archivo (multiestado: BGL ⇄ OFF por archivo). */
  ops: PerfOp[];
  /** Estado actual: ¿la opción está APLICADA? (todos los ops en su estado
   *  aplicado). */
  applied: boolean;
}

/** (v5.0.0) Manifiesto de rendimiento leído de
 *  `config/simfleet_perf.json` dentro del addon. */
export interface PerfConfig {
  icao: string | null;
  folderName: string;
  /** "sceneryaddons" | "local-scan" | "mixed". */
  source: string;
  options: PerfOption[];
}

/** (v5.0.0) Resultado de un toggle de rendimiento. */
export interface PerfToggleResult {
  option: PerfOption;
  renamed: number;
}

/** Resultado de un scan de la carpeta Community. */
export interface ScanReport {
  packages: CommunityPackage[];
  skippedNoManifest: number;
  skippedInvalidManifest: number;
  communityPath: string;
  /** (05/11) Enlaces cuya carpeta real ya no existe. */
  brokenLinks?: BrokenLink[];
}

export interface BrokenLink {
  folderName: string;
  target: string;
}

/** (v3.0.0 / v3.1.0) Livery de aircraft addon detectada en Community.
 *  Una entrada por cada `[fltsim.N]` dentro de los `aircraft.cfg` de
 *  cualquier paquete `{vendor}-aircraft-{model}[-liveries]`. Cubre
 *  PMDG, Fenix, iniBuilds, FlyByWire, etc. */
export interface PmdgLivery {
  /** Vendor: "pmdg" | "fnx" | "inibuilds" | "fbw" | "aerosoft" | ... */
  vendor: string;
  /** Modelo a nivel de paquete: "77er" | "77w" | "738" | "320" |
   *  "a350" | "crj" | ... Cuando el paquete contiene múltiples
   *  variantes (CRJ 550/700/900/1000), `variantFolder` distingue. */
  model: string;
  /** Sub-modelo concreto: nombre del subdirectorio en
   *  SimObjects/Airplanes/. Para Aerosoft CRJ aquí aparece
   *  "Aerosoft_CRJ_700", "Aerosoft_CRJ_900", etc. Null cuando hay
   *  un único variant en el paquete. */
  variantFolder: string | null;
  /** Nombre del paquete tal como aparece en Community. */
  packageFolder: string;
  /** `title` de la sección [fltsim.N]. */
  title: string;
  /** `ui_variation` o `ui_type` — nombre amigable. */
  variation: string | null;
  /** `atc_id` — registro / tail number. */
  tailNumber: string | null;
  /** `atc_airline` — operador en plain text. */
  airline: string | null;
  /** `texture` — subcarpeta del livery. */
  texture: string | null;
  /** Data URL del thumbnail (base64 JPG/PNG) o `null` si el livery
   *  no trae imagen renderizable. El backend filtra DDS porque el
   *  WebView no las soporta. */
  thumbnailDataUrl: string | null;
}


/** Una actualización detectada al cruzar Community con el catálogo. */
export interface AvailableUpdate {
  folderName: string;
  title: string;
  icao: string;
  installedVersion: string;
  latestVersion: string;
  source: string;
  addonId: string;
  pageUrl: string;
  /** (25/10) Imagen y desarrollador del addon en el catálogo (tarjeta del
   *  modal de updates). `null` hasta que el catálogo la vuelve a listar. */
  imageUrl: string | null;
  developer: string;
}

/** Changelog scrapeado del detail page. Lista de líneas en orden. */
export interface Changelog {
  sourceUrl: string;
  lines: string[];
}

/** Input para `update_flight_log_entry` (v0.1.25). Cada campo es
 *  opcional — el frontend envía sólo los que el usuario editó.
 *  `null` en un Option significa "borrar este campo" para strings;
 *  para números no aplica, simplemente omites la clave. */
export interface UpdateFlightInput {
  flightTimeS?: number | null;
  passengers?: number | null;
  cargoKg?: number | null;
  fuelUsedKg?: number | null;
  departureGate?: string | null;
  arrivalGate?: string | null;
  /** (v3.5.0 F2) Matrícula del avión. Necesaria para que el lookup
   *  de foto en planespotters funcione cuando el livery no contenía
   *  un tail real (ej. liveries Fenix con códigos internos). */
  aircraftRegistration?: string | null;
  /** (v4.0.0 — P6.2) ICAO de origen/destino editables. El watcher
   *  a veces detecta mal el aeropuerto de spawn, o un vuelo VAS
   *  importado trae un ICAO erróneo. El backend hace .to_uppercase()
   *  antes de persistir. */
  originIcao?: string | null;
  destinationIcao?: string | null;
  /** (19/10) Nº de vuelo y callsign corregidos a mano ("" = borrar). */
  flightNumber?: string | null;
  callsign?: string | null;
}

/** (v3.5.0 F2) Reporte tras borrar todos los vuelos de una fuente. */
export interface DeleteBySourceReport {
  flightsDeleted: number;
  tracksDeleted: number;
}

/** Punto individual de la traza de un vuelo (v0.1.23). Una fila
 *  por muestreo (~cada 10s) en `flight_log_track`. El frontend los
 *  pide para pintar la ruta real del vuelo en el mapa. */
export interface FlightTrackPoint {
  lat: number;
  lon: number;
  altFt: number | null;
  gsKt: number | null;
  ts: string;
}

/** (v4.0.0 P7.9b) Weather capturado por sample durante el vuelo.
 *  Lo lee el Weather modal para dibujar viento/temp/precip reales
 *  de vuelos pasados sin depender de APIs de clima histórico. */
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
  /** (v3.19.0 P7.9c) Cobertura de nubes REAL (Open-Meteo) %, 0..100.
   *  Capturada durante el vuelo en la posición del avión. */
  cloudCoverPct: number | null;
  cloudLowPct: number | null;
  cloudMidPct: number | null;
  cloudHighPct: number | null;
}

/** (v3.26.0 — P7.10) Veredicto de daños/forzado del vuelo. */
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

/** (v4.0.0 — P5) Punto completo con telemetría extendida para el
 *  Performance modal. Incluye attitude, lights/gear/flaps y 6
 *  métricas × 4 engine slots. Para vuelos VAS imports muchos
 *  campos vienen `null` — el modal detecta series vacías y oculta
 *  las curvas correspondientes. */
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

/** Reporte de la desinstalación total (v0.1.19). El backend borra
 *  el folder en CADA Community detectada + carpetas extras
 *  (Documents\MSFS Sceneries\…). Devuelve qué paths se eliminaron
 *  y cuáles fallaron para que la UI pueda enseñar el resultado. */
export interface UninstallReport {
  folderName: string;
  removedPaths: string[];
  failedPaths: { path: string; error: string }[];
  /** (05/11) Carpetas reales de los enlaces quitados, que siguen en disco. */
  keptTargets?: string[];
  dbRowsCleared: number;
}

/** Diagnóstico exhaustivo del estado de detección de updates para
 *  un paquete concreto. Lo devuelve `diagnose_update_for_package`.
 *  La UI lo consume para enseñar al usuario qué eslabón rompe la
 *  cadena cuando una update no aparece. */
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

/** Resumen del refresh activo de updates. */
export interface RefreshSummary {
  icaosChecked: number;
  queriesRun: number;
  queriesSkippedCached: number;
  queriesFailed: number;
  addonsSeen: number;
  elapsedMs: number;
}

/** Información de actualización publicada en GitHub Releases.
 *  Espejo de `updater::UpdateInfo` (Rust). Sólo llega al frontend
 *  cuando hay una versión estrictamente mayor. */
export interface UpdateInfo {
  currentVersion: string;
  latestVersion: string;
  releaseUrl: string;
  /** URL del primer asset Windows (.msix/.msi/.exe). `null` cuando la
   *  release todavía no tiene binarios publicados. */
  assetUrl: string | null;
  /** Cuerpo Markdown de la release tal como llega de la API. */
  notesMarkdown: string;
  /** Fecha ISO-8601 de publicación. */
  publishedAt: string | null;
}

/** (v6.2.4) Estado de actualización de GSX/couatl (FSDreamTeam). El backend
 *  parsea `couatl_liveupdate_notes.html` y compara con la versión instalada
 *  persistida. */
export interface GsxUpdateInfo {
  installedVersion: string;
  latestVersion: string | null;
  latestDate: string | null;
  hasUpdate: boolean;
  notesUrl: string;
}

/** (v6.2.8) Estado de actualización del AIRAC (datos de navegación). El ciclo
 *  vigente se calcula del calendario fijo de 28 días; no hay scraping. */
export interface AiracUpdateInfo {
  installedCycle: string;
  latestCycle: string;
  effectiveDate: string;
  hasUpdate: boolean;
  /** (v7.4.2) "navigraph" = leído de la navdata instalada en la Community;
   *  "manual" = marca guardada al pulsar "Actualizar" en la app. */
  installedSource: "navigraph" | "manual";
  /** (v7.4.2) Próximo ciclo y su fecha efectiva (YYYY-MM-DD). */
  nextCycle: string;
  nextEffectiveDate: string;
}

/** Perfil GSX Pro disponible en flightsim.to para un ICAO concreto.
 *  Espejo serializado de `gsx::GsxProfile` (Rust) — el comando
 *  `gsx_lookup` devuelve cero o varios. */
/** (19/10) Etapa 2 — sincronía con Fenix/PMDG TechLog. */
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
  /** (06/11) TechLog 1.2: informe escrito del defecto. */
  report?: string | null;
  /** (06/11) TechLog 1.2: cuándo llega el repuesto (sólo en vivo). */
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
  /** (26/10) Bajo el umbral de "gastada" del catálogo. */
  worn: boolean;
}

/** (26/10) Contadores del avión (vista de estado: motores y APU). */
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
  /** (23/10) El nivel lo lleva el avión del sim (Fenix TechLog 2.2: aceite de motor): no se rellena. */
  followsSim?: boolean;
}

export interface TechLogCheck {
  key: string;
  name: string;
  lastDoneUtc: string | null;
  dueUtc: string | null;
  overdue: boolean;
  hoursLeft: number | null;
  /** (13/11) TechLog 1.3.5: chequeo pesado (A-check, C-check). */
  heavy?: boolean;
  /** (13/11) Horas de trabajo del chequeo. */
  workHours?: number | null;
  /** (13/11) Intervalo en horas de vuelo. */
  intervalFh?: number | null;
  /** (13/11) Intervalo en ciclos. */
  intervalFc?: number | null;
  /** (13/11) Intervalo en días. */
  intervalDays?: number | null;
  /** (13/11) Vencimiento por horas de vuelo. */
  dueFh?: number | null;
  /** (13/11) Vencimiento por ciclos. */
  dueFc?: number | null;
}

/** (06/11) Lo que añade el TechLog unificado. Combustible y fiabilidad sólo
 *  llegan con TechLog abierto y este avión activo. */
/** (13/11) Carga de motores (desgaste acumulado por vuelos). */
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
  /** (13/11) TechLog 1.3.5: avión carguero. */
  freighter?: boolean;
  /** (13/11) "new" | "used". */
  origin?: string | null;
  /** (13/11) Total de vuelos del avión. */
  flightCount?: number | null;
  /** (13/11) Ciclos restantes de piezas con vida limitada (LLP). */
  llpCycles?: number | null;
  /** (13/11) % de pérdida de empuje por motor. */
  thrustLossPct?: number[];
  /** (13/11) Ciclo AIRAC activo. */
  navCycle?: string | null;
  /** (13/11) Capacidades del avión cargado ("cockpit:pmdg", "perf:pmdg"…). */
  capabilities?: string[];
  /** (13/11) Condiciones activas (daño estructural, etc.). */
  conditions?: unknown[];
  /** (13/11) Carga de motores. */
  engineLoad?: TechLogEngineLoad | null;
}

export interface TechLogAircraft {
  source: TechLogSource;
  appName: string;
  tabletUrl: string;
  /** TechLog abierto. */
  running: boolean;
  /** Este avión es el activo de un TechLog abierto → acciones posibles. */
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
  defects: TechLogDefect[];
  /** Sólo las gastadas, degradadas o falladas. */
  parts: TechLogPart[];
  /** (26/10) Todas las piezas (vista de estado). */
  allParts?: TechLogPart[];
  stats?: TechLogStats;
  /** (20/10) `avgRemainingPct` = vida media restante de todas las piezas. */
  condition: { good: number; low: number; failed: number; avgRemainingPct: number };
  consumables: TechLogConsumable[];
  checks: TechLogCheck[];
  lastSeenUtc: string | null;
  /** (24/10) Por qué una orden quedaría en cola: el simulador está cerrado,
   *  tiene otro avión o no está estacionado. `null`: las órdenes salen ya. */
  orderWait?: "sim_closed" | "not_loaded" | "not_parked" | string | null;
  /** (24/10) Trabajo en curso en TechLog (tiempos realistas): se cobra al terminar. */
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
  /** (20/10) Texto de la orden si queda en cola ("Reparar · Brake 3"). */
  label?: string;
}

/** (20/10) Resultado de una orden: `queued` = en cola (el sim tiene otro avión). */
export interface TechLogActionResult {
  ok: boolean;
  message: string;
  queued?: boolean;
}

/** (14/11) Un fallo que SimFleet tiene puesto en el avión por una pieza de su Tech Log. */
export interface MxAppliedFailure {
  failureId: string;
  registration: string;
  componentKey: string;
  position: string;
  /** "Failed" | "Degraded" */
  level: string;
  title: string | null;
}

/** (14/11) Fallos en el avión desde el Tech Log de SimFleet (Fenix sin TechLog). */
export interface MxFailuresStatus {
  enabled: boolean;
  /** "idle" sin avión compatible · "techlog" manda TechLog · "active" · "off" · "unreachable" el avión aún no responde. */
  state: "idle" | "techlog" | "active" | "off" | "unreachable" | "eula";
  registration: string | null;
  applied: MxAppliedFailure[];
  /** Con "unreachable": por qué no se llegó al avión. */
  detail: string | null;
  /** Cuándo se aceptó la EULA de PMDG; sin ella no se tocan los PMDG. */
  pmdgEula: string | null;
}

/** (16/11) Arreglo de AMD Adrenalin: una línea de lo que dijo un paso. */
export type AdrenalinLineKind = "step" | "ok" | "info" | "warn" | "fail" | "would" | "done";
export interface AdrenalinLine {
  k: AdrenalinLineKind;
  text: string;
}

/** (16/11) Una revisión del arreglo de Adrenalin (registro). */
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
  /** "real" · "sandbox" pruebas sobre copias · "readOnly" pruebas, solo revisa. */
  mode: "real" | "sandbox" | "readOnly";
  /** Sigue la tarea programada del script. */
  oldTask: boolean;
  /** Existe la tarea de SimFleet que solo cierra Adrenalin (permiso para corregir). */
  canFix: boolean;
  skippedAt: string | null;
  skipped: string | null;
  /** Días seguidos sin tener que corregir nada (si la última salió limpia). */
  quietDays: number | null;
  idleDays: number;
  fixDir: string | null;
  profiles: { sim: string; date: string }[];
}

/** (16/11) La EULA de PMDG, leída del PMDG instalado. */
export interface PmdgEula {
  package: string;
  text: string;
}

/** (20/10) Orden en cola para Fenix/PMDG TechLog. */
export interface TechLogPendingOrder {
  id: number;
  source: TechLogSource;
  registration: string;
  action: TechLogActionKind;
  label: string | null;
  createdAt: string;
}

/** (23/10) Luces de cabina del Fenix (TechLog 2.1). */
export type TechLogCabinLights = "Bright" | "Dim1" | "Dim2" | "Off";

/**
 * (23/10) Cabina del Fenix cargado en el sim (página "Cabin" de TechLog 2.1).
 * `values` usa las claves de TechLog (`cabWaterPct`, `cabDoorD1L`…); las
 * booleanas llegan como 0/1 y las que el Fenix no da, no están.
 */
export interface TechLogCabin {
  live: boolean;
  utc: string | null;
  lights: TechLogCabinLights | null;
  canSetLights: boolean;
  canSetPreselect: boolean;
  values: Record<string, number>;
}

/** (23/10) Lecturas en vivo del Fenix (TechLog 2.2, `/api/fenix-readings`). */
export interface TechLogReadings {
  live: boolean;
  groups: {
    name: string;
    items: { label: string; value: number | null; unit: string; digits: number }[];
  }[];
}

/** (20/10) Orden de la cola ya aplicada (evento `techlog://pending`). */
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
  /** (19/10) Despegó con ítems NO-GO abiertos (violación de despacho). */
  dispatchViolation: boolean;
}

// ── (01/11) Etapa 5a: pantallas Cockpit, Cabina y Vuelos de Fenix/PMDG TechLog ──

/** Dónde está el avión para su TechLog: `live` = es su avión activo. */
export type TechLogPageState = "live" | "not_active" | "closed" | "unsupported" | "unmanaged";

export interface TechLogCockpitControl {
  id: string;
  name: string;
  /** "step" (posiciones con nombre) | "level" (de 0 a `max`). */
  kind: string;
  max: number | null;
  positions: { value: number; label: string }[];
  saved: number | null;
  live: number | null;
  /** Entra en el perfil (casilla «Keep» de TechLog). */
  keep: boolean;
  /** TechLog nunca lo ha leído: no se compara. */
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
  /** Se restaura solo al cargar el avión en frío y oscuro. */
  auto: boolean;
}

export interface TechLogCockpit {
  registration: string | null;
  /** El simulador tiene el avión: se puede leer y mover. */
  connected: boolean;
  /** Tarea en curso de TechLog; `null` = libre. */
  busy: string | null;
  last: string | null;
  /** «Restaurar al cargar en frío y oscuro» (general). */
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
  /** Mando (`set`/`keep`) o panel (`restore` de un solo panel). */
  id?: string;
  value?: number;
  keep?: boolean;
}

export interface TechLogSeat {
  seat: string;
  row: number;
  letter: string;
  cycles: number;
  /** Piezas rotas del asiento. */
  broken: string[];
  /** Vida que le queda a su pieza más gastada (%). */
  worstRemainingPct: number | null;
  blocked: boolean;
  /** (02/11) Cabina propia: claves de lo roto y cada pieza con su orden. */
  brokenKeys?: string[];
  items?: { id: number; key: string; remainingPct: number; status: string }[];
}

export interface TechLogFitting {
  /** Id de pieza de TechLog: reparar / reemplazar usan las órdenes de piezas. */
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
  /** Trabajo en curso en TechLog. */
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
  /** Fecha de la cabina guardada cuando no llega en vivo. */
  savedAt: string | null;
  plan: TechLogCabinPlan | null;
}

/** Plazas y asientos bloqueados (aviso del pre-vuelo). */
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
  /** Eventos de aviso o alerta. */
  warnings: number;
  /** Defectos y restricciones que dejó el vuelo. */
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
  /** Segundos desde la apertura del vuelo. */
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

/** Vida de las piezas antes y después del vuelo. */
export interface TechLogReport {
  before: { good: number; low: number; failed: number };
  after: { good: number; low: number; failed: number };
  healthBefore: number;
  healthAfter: number;
  groups: { name: string; parts: number; usedPct: number; maxUsedPct: number }[];
  agedMost: TechLogReportItem[];
  crossed: TechLogReportItem[];
}

/** Despegue tal cual lo guarda TechLog (cada versión puede traer más o menos). */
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

/** Una toma tal cual la guarda TechLog. */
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

/** Traza del vuelo reducida (columnas `t`, `alt`, `ias`, `gs`, `vs`, …). */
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
  /** Hay registro de texto del vuelo. */
  hasLog: boolean;
  /** (02/11) Vuelos del Tech Log propio: combustible gastado y puntos perdidos por regla. */
  fuelBurnKg?: number | null;
  scoreItems?: { ruleId: string; label: string; lost: number }[];
}

/** (19/10) Tipo de posición de un perfil GSX (para colorear pines). */
export type GsxParkingKind =
  | "gate"
  | "parking"
  | "ramp"
  | "cargo"
  | "military"
  | "pad"
  | "other";

/** (19/10) Un gate/parking del perfil GSX instalado de un aeropuerto. */
export interface GsxParking {
  name: string;
  lat: number;
  lon: number;
  kind: GsxParkingKind;
  /** (26/10) `airlinecodes` del perfil tal cual (ICAO, IATA o handling);
   *  vacío = sirve a cualquier aerolínea. Ver `lib/gsxAirlines.ts`. */
  airlines: string[];
}

/** (19/10) Gates y parkings del perfil GSX instalado de un aeropuerto. */
export interface GsxAirportParkings {
  icao: string;
  /** INI de GSX del que salen (el más reciente de ese ICAO). */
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
  /** (v6.2.44) Versión publicada + fecha de update (de la API filter). */
  version?: string | null;
  updatedAt?: string | null;
  /** (v6.2.64) Descargas + rating (0-5) + nº de votos — para el modal de oferta. */
  downloads?: number | null;
  rating?: number | null;
  ratingCount?: number | null;
}

/** (v6.2.44) Aviso de update de un perfil GSX instalado. */
export interface GsxProfileUpdate {
  icao: string;
  hasUpdate: boolean;
  latestVersion: string | null;
  link: string;
  /** (26/10) Título e imagen en flightsim.to (de la cuenta), si los hay. */
  title?: string | null;
  thumbnail?: string | null;
}

/** (v7) Progreso de un logro. Espejo de `achievements::AchievementProgress`.
 *  El nombre/descripción salen de i18n (`ach.<id>.name` / `ach.<id>.desc`). */
export interface AchievementProgress {
  id: string;
  /** flights | landings | exploration | aircraft | airline | milestones */
  category: string;
  /** Clave del icono para la medalla. */
  icon: string;
  current: number;
  tiers: number[];
  /** Índice del nivel alcanzado (0 = bronce…), null si aún no desbloquea. */
  tier: number | null;
  nextThreshold: number | null;
  unlocked: boolean;
}

/** (v6.2.74) Compatibilidad 2020/2024 de una descarga de flightsim.to. */
export interface FlightsimMeta {
  fileId: string;
  title: string | null;
  msfs2020: boolean | null;
  msfs2024: boolean | null;
  link: string;
}

/** (v6.2.74) Destinos Community por versión de MSFS + versión activa. */
export interface CommunityTargets {
  currentIs2024: boolean;
  has2020: boolean;
  has2024: boolean;
  folder2020: string | null;
  folder2024: string | null;
}

/** (v6.2.60) Update de un addon descargado de flightsim.to por el embebido.
 *  Espejo de `flightsim_track::FlightsimUpdate`. Indexado por `folderName`
 *  (= carpeta de Community) para casar el badge en Addons. */
export interface FlightsimUpdate {
  folderName: string;
  fileId: string;
  title: string | null;
  hasUpdate: boolean;
  /** Versión instalada (baseline). */
  currentVersion: string | null;
  /** Versión actual publicada en flightsim.to. */
  latestVersion: string | null;
  /** URL de la página del addon (para re-descargar). */
  link: string;
  /** (v6.2.75) Imagen del addon en flightsim.to (para la card/modal). */
  thumbnail: string | null;
}

/** (v2.0.0) Resultado de instalar perfil(es) GSX. Espejo de
 *  `commands::gsx::GsxInstallReport`. `archiveKind` es "single"
 *  (un .ini/.py suelto), "zip" o "rar". */
export interface GsxInstallReport {
  archiveKind: string;
  installedFiles: string[];
  skippedFiles: string[];
}

/** (v2.1.0) Item detectado dentro de un archivo dropeado. Espejo de
 *  `drop_install::DropItem`. */
export interface DropItem {
  /** "gsx_profile" | "community_package" | "pmdg_livery" | "ifly_livery" |
   *  "pmdg_config" | "ifly_config" | (v8.3) "external_content" (nada va a
   *  MSFS: se guarda en una carpeta) | "external_rest" (lo que sobra junto a
   *  contenido de MSFS) */
  kind: string;
  label: string;
  icao: string | null;
  /** (v2.1.1) Variantes detectadas (VDGS, noVDGS, handler, locale, etc). */
  variants: string[];
  sourcePath: string;
  relativePath: string;
  sizeBytes: number;
  /** (v2.1.1) Primeras líneas del .ini, útil para distinguir items
   *  con el mismo filename pero diferente contenido. */
  description: string | null;
  /** (v8.3) Marcado por defecto en el modal (false: un "resto" sin .exe). */
  preselect?: boolean;
}

/** (v2.1.0) Resultado de la inspección de un archivo dropeado. */
export interface DropInspection {
  sessionId: string;
  archivePath: string;
  items: DropItem[];
  /** True si el archivo era un .ini/.py suelto. Skip modal. */
  isSingle: boolean;
  /** (v5.2.0) True si lo dropeado era una CARPETA — no se ofrece borrar
   *  el original. */
  isFolder?: boolean;
  /** (v8.3) Sólo frontend: nombre del addon de la descarga (catálogo) para
   *  la carpeta del contenido externo, y sus notas de instalación. */
  displayName?: string;
  notes?: string | null;
}

/** (v8.3) Contenido externo guardado en la carpeta del usuario. */
export interface SavedExternal {
  /** Carpeta creada, o el archivo copiado si `isFile`. */
  path: string;
  isFile: boolean;
}

/** (v2.1.0) Resultado de instalar los items seleccionados. */
export interface DropCommitReport {
  installedGsx: string[];
  installedPackages: string[];
  /** (v6.1) Configs de avión (iFly/PMDG) instaladas en su carpeta work. */
  installedConfigs?: string[];
  /** (v6.2.45) Liveries PMDG/iFly instaladas en Community (formato abierto). */
  installedLiveries?: string[];
  errors: string[];
}

/** (v2.0.0) Estado de la integración con Google Drive. Espejo de
 *  `cloud_sync::CloudConfig`. */
export interface CloudConfig {
  connected: boolean;
  hasCredentials: boolean;
  /** (v7.4.2) Google revocó/expiró la sesión (`invalid_grant`): reconectar. */
  sessionExpired: boolean;
  userEmail: string | null;
  lastSyncAt: string | null;
}

/** (v2.0.0) Inicio del flow OAuth — la URL que la UI abre en el
 *  navegador del usuario y el puerto del listener loopback. */
export interface CloudOauthStart {
  authUrl: string;
  redirectUri: string;
  port: number;
}

/** (v2.0.0) Evento emitido al terminar el flow OAuth. */
/** (v4.17.0) Resultado del link de OFP con doble validación de matrícula.
 *  `status`: "linked" (guardado OK) | "regMismatch" (conflicto — la UI
 *  debe pedir la última confirmación y reintentar con force=true). */
export interface LinkOutcome {
  status: "linked" | "regMismatch";
  simbriefReg: string | null;
  simReg: string | null;
}

export interface CloudOauthCompletedEvent {
  ok: boolean;
  userEmail: string | null;
  error: string | null;
}

/** (v4.14.0 #2) Progreso de transferencia cloud (evento `cloud://progress`).
 *  La velocidad (MB/s) y el ETA los deriva el frontend de los deltas de
 *  `transferred` entre eventos consecutivos. */
export interface CloudProgress {
  /** "upload" | "download". */
  phase: "upload" | "download";
  /** Bytes transferidos hasta ahora. */
  transferred: number;
  /** Tamaño total en bytes. 0 = desconocido. */
  total: number;
  /** true en el último evento de la fase. */
  done: boolean;
}

/** (v2.0.0) Reporte tras un sync exitoso — cuenta uploads y
 *  downloads por colección. */
export interface CloudSyncReport {
  uploadedFlights: number;
  uploadedTracks: number;
  uploadedSettings: number;
  downloadedFlights: number;
  downloadedTracks: number;
  downloadedSettings: number;
}

/** (v3.5.0 F3) Reporte del upload-only — solo conteos enviados. */
export interface CloudUploadReport {
  uploadedFlights: number;
  uploadedTracks: number;
  uploadedSettings: number;
}

/** (v3.5.0 F3) Reporte del download-missing — los nuevos vuelos que
 *  se trajeron del cloud y los que se omitieron por estar ya en local. */
export interface CloudDownloadReport {
  cloudFlights: number;
  newFlights: number;
  skippedExisting: number;
  newTracks: number;
  newSettings: number;
  /** (24/10) Vuelos borrados aquí porque se borraron en otra PC. */
  deletedFlights: number;
  /** (24/10) Cambios del libro traídos (Tech Log, cobros, líneas GSX…). */
  ledgerChanges: number;
}

/** (v2.0.2) Un paso del diagnóstico de Cloud Sync. Espejo de
 *  `cloud_sync::CloudTestStep`. */
export interface CloudTestStep {
  name: string;
  ok: boolean;
  detail: string;
}

/** (v2.0.2) Reporte completo del diagnóstico. */
export interface CloudTestReport {
  overallOk: boolean;
  steps: CloudTestStep[];
  hint: string | null;
}

/** (v3.5.0) Reporte de la purga del cloud. Conteos del snapshot
 *  remoto antes de borrarlo + flag si el archivo existía. */
export interface CloudPurgeReport {
  deletedFlights: number;
  deletedTracks: number;
  deletedSettings: number;
  /** True si encontramos y borramos el snapshot file de Drive.
   *  False si no había snapshot (purga = no-op exitoso). */
  fileDeleted: boolean;
}

/** (v3.5.0) Reporte de la importación del LOGBOOK.BIN de MSFS.
 *  `sourcePath` y `sim` son `null` cuando no se encontró logbook. */
export interface MsfsLogbookImportReport {
  sourcePath: string | null;
  /** "msfs-2020" | "msfs-2024" | null si no se encontró logbook. */
  sim: string | null;
  candidatesFound: number;
  importedCount: number;
  skippedDuplicates: number;
}

/** (v3.5.0 F2) Candidato VAS-ACARS detectado en disco — un archivo
 *  `.bin` por vuelo. */
export interface VasFlightCandidate {
  uuid: string;
  path: string;
  sizeBytes: number;
}

/** (v3.5.0 F2) Reporte del import de VAS-ACARS. `sourceDir` null
 *  significa que VAS-ACARS no está instalado (carpeta no existe). */
export interface VasImportReport {
  sourceDir: string | null;
  candidatesFound: number;
  importedCount: number;
  /** Vuelos que ya existían (por external_id) y se actualizaron con
   *  campos derivados nuevos (matrícula, airline, gate). Permite
   *  re-import sin perder ediciones manuales de timestamps. */
  updatedCount: number;
  skippedDuplicates: number;
  /** Archivos que no pudieron parsearse (corruptos, versión
   *  incompatible, etc.). Para diagnóstico — no son errores fatales. */
  skippedInvalid: number;
}

/** (v2.0.1) Estado del folder sync — alternativa simple a OAuth.
 *  Espejo de `cloud_sync::FolderSyncConfig`. */
export interface FolderSyncConfig {
  folderPath: string | null;
  lastSyncAt: string | null;
  folderExists: boolean;
  dataFileExists: boolean;
}

/** (v2.0.1) Reporte tras un save al folder. */
export interface FolderSyncSaveReport {
  outputPath: string;
  bytesWritten: number;
  flights: number;
  tracks: number;
  settings: number;
}

/** (v2.0.1) Reporte tras un load desde folder. */
export interface FolderSyncLoadReport {
  sourcePath: string;
  bytesRead: number;
  restoredFlights: number;
  restoredTracks: number;
  restoredSettings: number;
}

/** Fila del historial persistente. Espejo de `repo::InstalledAddonRow`. */
export interface InstalledAddon {
  id: string;
  /** ID del addon de origen, si esta instalación nació de un torrent
   *  resuelto desde el catálogo. `null` para instalaciones manuales. */
  addonId: string | null;
  /** ID del source ("sceneryaddons", "simplaza"), si aplica. */
  source: string | null;
  /** Título legible — para manuales, suele ser el nombre del archivo. */
  title: string;
  /** Carpeta dentro de Community (la que copiamos). */
  name: string | null;
  developer: string | null;
  version: string | null;
  installPath: string;
  sizeBytes: number | null;
  /** ISO-8601 (UTC) — viene como TEXT desde SQLite. */
  installedAt: string;
}

// ---------------------------------------------------------------------------
// (02/11) Etapa 6 — secuencia de arranque (apps, webs, carpetas y el simulador)
// ---------------------------------------------------------------------------

/** (07/11) Etapa F — cómo se ve un documento dentro de SimFleet. */
export interface AddonDocPreview {
  kind: "pdf" | "text" | "markdown" | "external";
  text: string | null;
}

/** (07/11) Etapa F — `Content.xml` de MSFS 2024. */
export interface ContentChange {
  name: string;
  active: boolean;
}

export interface ContentPackage {
  name: string;
  active: boolean;
  /** Por qué no se puede cambiar. `null`: se puede. */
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
  /** Huella del archivo leído: se comprueba al aplicar. */
  stamp: string | null;
  simRunning: boolean;
  unknownFormat: boolean;
  packages: ContentPackage[];
  community: number;
  /** Lo que ajustaste y MSFS deshizo. */
  drift: ContentChange[];
  backups: ContentBackup[];
}

/** (07/11) Etapa F — un script que aún no tiene tu permiso. */
export interface LaunchScriptPermission {
  name: string;
  path: string;
  hash: string;
  preview: string;
}

export type LaunchStepKind = "app" | "web" | "folder" | "sim" | "script";
export type LaunchOpen = "normal" | "minimized" | "admin";
/** Espera ANTES del paso: segundos, MSFS abierto (menú) o avión cargado. */
export type LaunchWait = "seconds" | "menu" | "loaded";
/** `exit` = se cierra al salir del simulador. */
export type LaunchClose = "stay" | "exit";

export interface LaunchStep {
  id: string;
  kind: LaunchStepKind;
  name: string;
  /** Ruta del .exe, dirección web o carpeta (vacío en el simulador). */
  target: string;
  args: string;
  /** Procesos de la app cuando se abre con un lanzador. */
  process: string[];
  open: LaunchOpen;
  wait: LaunchWait;
  waitSeconds: number;
  close: LaunchClose;
}

export interface LaunchSequence {
  /** 0 = nueva. */
  id: number;
  name: string;
  /** Tipos ICAO del OFP que la usan (A20N, B738…). */
  aircraft: string[];
  isDefault: boolean;
  steps: LaunchStep[];
  /** Pasos cuyo .exe o carpeta ya no existe. */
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
  kind: LaunchStepKind | "addons";
  status: LaunchRunStatus;
  wait: LaunchWait;
  /** Fin de la espera en segundos (epoch ms). */
  waitUntilMs: number | null;
  /** Código: not_found, uac_cancelled, no_sim, failed:… */
  error: string | null;
  /** (03/11) Resultado del paso de addons. */
  addons?: { on: number; off: number; failed: number } | null;
}

export interface LaunchRun {
  runId: number;
  sequenceId: number;
  name: string;
  /** «Probar todo»: sin simulador ni esperas. */
  testAll: boolean;
  /** `stopped`: un script falló y detuvo el arranque. */
  state: "running" | "done" | "cancelled" | "stopped";
  current: number | null;
  steps: LaunchRunStep[];
  /** Apps que se cerrarán al salir del simulador. */
  closing: string[];
  /** (03/11) Se cambiaron addons con el simulador abierto. */
  restartSim?: boolean;
}

// (03/11) Etapa 7 — modos de lanzamiento y conjuntos de addons.
export type DispatchMode = "just" | "add" | "focus" | "set";

export interface ContentSet {
  id: number;
  name: string;
  /** `user` lo guarda el usuario; `restore` es automático antes de apagar. */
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
  /** (03/11) Encender también el escenario del alternativo. */
  useAlternate: boolean;
  /** (04/11) Viaje de varias paradas activo. */
  trip: DispatchTrip | null;
  /** (05/11) Escenario elegido por aeropuerto cuando hay varios encendidos. */
  sceneryChoices: SceneryChoice[];
  /** (06/11) Último conjunto aplicado o guardado. */
  activeSet: number | null;
}

/** (06/11) Optimizador: lo que se revisa de MSFS y de este PC. */
export interface GpuInfo {
  name: string;
  driverVersion: string | null;
  driverDate: string | null;
}

/** Lo que dice `UserCfg.opt`. Solo se lee. */
export interface SimSettings {
  adapter: string | null;
  /** Nombra una tarjeta que este PC no tiene. */
  otherAdapter: boolean;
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

/** (06/11) Tipos que se pueden poner a mano en Instalados. */
export type AddonUserType = "AIRCRAFT" | "LIVERY" | "INSTRUMENT" | "MISC";

/** (06/11) METAR de un aeropuerto (clima real). */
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

/** (05/11) Aeropuerto que trae el propio simulador. */
export interface SimAirport {
  icao: string;
  publisher: string;
  name: string | null;
  latitude: number | null;
  longitude: number | null;
}

/** (05/11) Un perfil GSX del disco. */
export interface GsxLocalProfile {
  icao: string;
  file: string;
  path: string;
  creator: string | null;
  /** Desarrollador de escenario que nombra el archivo, según el catálogo. */
  sceneryDev: string | null;
}

/** (05/11) Qué hacer en un aeropuerto con varios escenarios encendidos. */
export interface SceneryChoice {
  icao: string;
  /** Carpeta del escenario elegido. */
  folder: string | null;
  /** No avisar en este aeropuerto: se quedan todos encendidos. */
  ignored: boolean;
}

/** (04/11) Varios vuelos en un día: paradas en orden y tipo de avión. */
export interface DispatchTrip {
  stops: string[];
  aircraft: string | null;
}

/** (04/11) Un manual, guía o nota que trae un addon. */
export interface AddonDoc {
  folder: string;
  name: string;
  path: string;
  kind: "pdf" | "text" | "web";
  sizeBytes: number;
}

/** (03/11) Una livery instalada con su matrícula. */
export interface LiveryEntry {
  folder: string;
  title: string;
  /** Sin guiones ni espacios, en mayúsculas. */
  registration: string;
}

export interface DispatchChanges {
  on: string[];
  off: string[];
  restoreName?: string | null;
  markPending?: boolean;
  clearPending?: boolean;
  /** (06/11) Conjunto que queda como activo al aplicar esto. */
  activeSet?: number | null;
}

export interface DispatchApplyReport {
  enabled: string[];
  disabled: string[];
  failed: string[];
  pendingRestore: number | null;
}
