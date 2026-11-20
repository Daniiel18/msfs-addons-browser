// (v6.2.3) Base AUTO-GENERATED from OpenFlights (~1180 airlines) — broad
// coverage so the logo of "all" airlines shows up, not just those of the
// curated map. The curated maps in this file ALWAYS take priority.
import {
  OF_ICAO_TO_IATA,
  OF_CALLSIGN_TO_IATA,
  OF_NAME_TO_IATA,
  OF_ICAO_TO_NAME,
} from "./airlineCodesData";

/**
 * (v4.9.0) Map of airline ICAO (3 letters) → IATA (2 letters).
 *
 * We store the ICAO code per flight (callsign/OFP), but free logo
 * CDNs (avs.io, daisycon) index by IATA. This CURATED map
 * covers the large airlines + modern carriers missing from
 * OpenFlights (e.g. Arajet). If an ICAO isn't here, we fall back to the
 * OpenFlights base (`OF_ICAO_TO_IATA`); if it isn't there either, AirlineLogo falls back to
 * a chip with the code.
 *
 * Keep in UPPERCASE. Add entries as needed.
 */
export const ICAO_TO_IATA: Record<string, string> = {
  // ─ North America ─
  AAL: "AA", // American Airlines
  ACA: "AC", // Air Canada
  ASA: "AS", // Alaska Airlines
  DAL: "DL", // Delta
  FFT: "F9", // Frontier
  HAL: "HA", // Hawaiian
  JBU: "B6", // JetBlue
  NKS: "NK", // Spirit
  SWA: "WN", // Southwest
  SCX: "SY", // Sun Country
  UAL: "UA", // United
  WJA: "WS", // WestJet
  AMX: "AM", // Aeroméxico
  VOI: "Y4", // Volaris
  VIV: "VB", // Viva Aerobus
  DWI: "DM", // Arajet (Dominican Rep.) — not in OpenFlights
  // ─ Latin America ─
  LAN: "LA", // LATAM
  LPE: "LA", // LATAM Peru
  TAM: "LA", // LATAM Brasil
  ARG: "AR", // Aerolíneas Argentinas
  AVA: "AV", // Avianca
  AZU: "AD", // Azul
  GLO: "G3", // GOL
  CMP: "CM", // Copa
  SKU: "H2", // Sky Airline
  // ─ Europe (network) ─
  BAW: "BA", // British Airways
  SHT: "BA", // BA Shuttle
  AFR: "AF", // Air France
  HOP: "A5", // Air France Hop
  CCM: "XK", // Air Corsica
  CTV: "QG", // Citilink (Indonesia)
  MAU: "MK", // Air Mauritius
  DLH: "LH", // Lufthansa
  CLH: "LH", // Lufthansa CityLine
  KLM: "KL", // KLM
  IBE: "IB", // Iberia
  IBS: "I2", // Iberia Express
  ANE: "YW", // Air Nostrum
  AEA: "UX", // Air Europa
  SWR: "LX", // SWISS
  AUA: "OS", // Austrian
  BEL: "SN", // Brussels Airlines
  TAP: "TP", // TAP Portugal
  SAS: "SK", // Scandinavian (SAS)
  FIN: "AY", // Finnair
  ICE: "FI", // Icelandair
  AFL: "SU", // Aeroflot
  SBI: "S7", // S7 Airlines
  AUI: "PS", // Ukraine International
  LOT: "LO", // LOT Polish
  CSA: "OK", // Czech Airlines
  ROT: "RO", // TAROM
  AEE: "A3", // Aegean
  THY: "TK", // Turkish Airlines
  PGT: "PC", // Pegasus
  BTI: "BT", // airBaltic
  LGL: "LG", // Luxair
  VIR: "VS", // Virgin Atlantic
  // ─ Europe (low-cost) ─
  RYR: "FR", // Ryanair
  EZY: "U2", // easyJet
  EZS: "DS", // easyJet Switzerland
  EJU: "EC", // easyJet Europe
  WZZ: "W6", // Wizz Air
  VLG: "VY", // Vueling
  EWG: "EW", // Eurowings
  NAX: "DY", // Norwegian
  NSZ: "DY", // Norwegian (long-haul)
  TRA: "HV", // Transavia
  TVF: "TO", // Transavia France
  TVS: "QS", // Smartwings
  CFG: "DE", // Condor
  TOM: "BY", // TUI Airways
  JAF: "TB", // TUI fly Belgium
  TFL: "OR", // TUI fly Netherlands
  VOE: "V7", // Volotea
  // ─ Middle East ─
  UAE: "EK", // Emirates
  ETD: "EY", // Etihad
  QTR: "QR", // Qatar Airways
  SVA: "SV", // Saudia
  GFA: "GF", // Gulf Air
  KAC: "KU", // Kuwait Airways
  OMA: "WY", // Oman Air
  RJA: "RJ", // Royal Jordanian
  MEA: "ME", // Middle East Airlines
  ELY: "LY", // El Al
  FDB: "FZ", // flydubai
  ABY: "G9", // Air Arabia
  JZR: "J9", // Jazeera Airways
  // ─ Africa ─
  MSR: "MS", // EgyptAir
  ETH: "ET", // Ethiopian
  KQA: "KQ", // Kenya Airways
  SAA: "SA", // South African
  RAM: "AT", // Royal Air Maroc
  DAH: "AH", // Air Algérie
  TAR: "TU", // Tunisair
  // ─ Asia (east) ─
  CCA: "CA", // Air China
  CES: "MU", // China Eastern
  CSN: "CZ", // China Southern
  CKK: "CK", // China Cargo Airlines
  TTW: "IT", // Tigerair Taiwan
  CHH: "HU", // Hainan Airlines
  CXA: "MF", // Xiamen Air
  CSC: "3U", // Sichuan Airlines
  CSZ: "ZH", // Shenzhen Airlines
  CDG: "SC", // Shandong Airlines
  CQH: "9C", // Spring Airlines
  CPA: "CX", // Cathay Pacific
  HDA: "UO", // HK Express
  CAL: "CI", // China Airlines
  EVA: "BR", // EVA Air
  SJX: "JX", // STARLUX
  JAL: "JL", // Japan Airlines
  ANA: "NH", // All Nippon Airways
  ADO: "HD", // AirDo
  SKY: "BC", // Skymark
  JJP: "GK", // Jetstar Japan
  KAL: "KE", // Korean Air
  AAR: "OZ", // Asiana
  ABL: "BX", // Air Busan
  JNA: "LJ", // Jin Air
  // ─ Asia (south / southeast) ─
  AIC: "AI", // Air India
  AXB: "IX", // Air India Express
  IGO: "6E", // IndiGo
  VTI: "UK", // Vistara
  SEJ: "SG", // SpiceJet
  PIA: "PK", // Pakistan International
  BBC: "BG", // Biman Bangladesh
  ULL: "UL", // SriLankan
  THA: "TG", // Thai Airways
  BKP: "PG", // Bangkok Airways
  NOK: "DD", // Nok Air
  TGW: "TR", // Scoot
  SIA: "SQ", // Singapore Airlines
  SLK: "MI", // SilkAir
  MAS: "MH", // Malaysia Airlines
  AXM: "AK", // AirAsia
  GIA: "GA", // Garuda Indonesia
  LNI: "JT", // Lion Air
  BTK: "ID", // Batik Air
  CEB: "5J", // Cebu Pacific
  PAL: "PR", // Philippine Airlines
  HVN: "VN", // Vietnam Airlines
  VJC: "VJ", // VietJet Air
  UZB: "HY", // Uzbekistan Airways
  // ─ Oceania ─
  QFA: "QF", // Qantas
  JST: "JQ", // Jetstar
  VOZ: "VA", // Virgin Australia
  ANZ: "NZ", // Air New Zealand
  // ─ Carga ─
  FDX: "FX", // FedEx
  UPS: "5X", // UPS Airlines
  GTI: "5Y", // Atlas Air
  CLX: "CV", // Cargolux
  NCA: "KZ", // Nippon Cargo
  CKS: "K4", // Kalitta Air
  DHL: "D0", // DHL (callsign WORLD EXPRESS; avs.io has no cargo → daisycon does)
  BOX: "3S", // AeroLogic (DHL/Lufthansa)
  GEC: "LH", // Lufthansa Cargo
  ABW: "RU", // AirBridgeCargo
};

/** Returns the IATA for a known ICAO, or `null`. */
export function icaoToIata(icao?: string | null): string | null {
  if (!icao) return null;
  const k = icao.toUpperCase().trim();
  // Curated first (better quality / modern), then the OpenFlights database.
  return ICAO_TO_IATA[k] ?? OF_ICAO_TO_IATA[k] ?? null;
}

/**
 * (v4.9.2) Resolution by airline NAME → IATA.
 *
 * Many imported flights (VAS-ACARS) carry no callsign or code, so
 * `airline_icao` ends up NULL — but we do have the aircraft's
 * name/title (e.g. "PMDG 737-800 Kenya Airways (5Y-CYC | 2015)" or
 * "iFly 737-MAX8 WestJet C-FEWJ (178Seat)"). We search for known
 * keywords WITHIN that text to resolve the logo.
 *
 * Ordered list: the most specific keys (multi-word) go first
 * to avoid false positives (e.g. "air india express" before
 * "air india"; "latam" before any partial match).
 */
const NAME_KEYWORD_TO_IATA: ReadonlyArray<readonly [string, string]> = [
  // multi-word / specific ones first
  ["air india express", "IX"],
  ["air india", "AI"],
  ["air france", "AF"],
  ["air corsica", "XK"],
  ["air canada", "AC"],
  ["air china", "CA"],
  ["air new zealand", "NZ"],
  ["air mauritius", "MK"],
  ["air europa", "UX"],
  ["air baltic", "BT"],
  ["air arabia", "G9"],
  ["air algerie", "AH"],
  ["air algérie", "AH"],
  ["air astana", "KC"],
  ["air serbia", "JU"],
  ["air transat", "TS"],
  ["air do", "HD"],
  ["airdo", "HD"],
  ["all nippon", "NH"],
  ["ana ", "NH"],
  ["american eagle", "AA"],
  ["american airlines", "AA"],
  ["british airways", "BA"],
  ["china eastern", "MU"],
  ["china southern", "CZ"],
  ["china airlines", "CI"],
  ["china united", "KN"],
  ["hainan", "HU"],
  ["xiamen", "MF"],
  ["sichuan", "3U"],
  ["shenzhen", "ZH"],
  ["shandong", "SC"],
  ["spring airlines", "9C"],
  ["cathay pacific", "CX"],
  ["cathay", "CX"],
  ["eva air", "BR"],
  ["starlux", "JX"],
  ["japan airlines", "JL"],
  ["skymark", "BC"],
  ["jetstar japan", "GK"],
  ["jetstar", "JQ"],
  ["korean air", "KE"],
  ["asiana", "OZ"],
  ["air busan", "BX"],
  ["jin air", "LJ"],
  ["kenya airways", "KQ"],
  ["ethiopian", "ET"],
  ["egyptair", "MS"],
  ["egypt air", "MS"],
  ["south african", "SA"],
  ["royal air maroc", "AT"],
  ["tunisair", "TU"],
  ["singapore airlines", "SQ"],
  ["singapore", "SQ"],
  ["silkair", "MI"],
  ["malaysia", "MH"],
  ["airasia", "AK"],
  ["garuda", "GA"],
  ["lion air", "JT"],
  ["batik", "ID"],
  ["cebu pacific", "5J"],
  ["cebu", "5J"],
  ["philippine", "PR"],
  ["vietnam airlines", "VN"],
  ["vietjet", "VJ"],
  ["uzbekistan", "HY"],
  ["thai airways", "TG"],
  ["thai ", "TG"],
  ["bangkok airways", "PG"],
  ["nok air", "DD"],
  ["scoot", "TR"],
  ["sri lankan", "UL"],
  ["srilankan", "UL"],
  ["pakistan", "PK"],
  ["biman", "BG"],
  ["indigo", "6E"],
  ["vistara", "UK"],
  ["spicejet", "SG"],
  ["tigerair", "TR"],
  ["citilink", "QG"],
  ["super air jet", "IU"],
  ["juneyao", "HO"],
  ["loong air", "GJ"],
  ["hong kong airlines", "HX"],
  ["greater bay", "HB"],
  ["bamboo", "QH"],
  ["pacific airlines", "BL"],
  ["myanmar", "8M"],
  ["royal brunei", "BI"],
  ["fiji airways", "FJ"],
  ["t'way", "TW"],
  ["tway air", "TW"],
  ["air premia", "YP"],
  ["jeju air", "7C"],
  ["jeju", "7C"],
  ["eastar", "ZE"],
  ["salam air", "OV"],
  ["flynas", "XY"],
  ["flyadeal", "F3"],
  ["nepal airlines", "RA"],
  // North America
  ["westjet", "WS"],
  ["delta", "DL"],
  ["united", "UA"],
  ["southwest", "WN"],
  ["jetblue", "B6"],
  ["spirit", "NK"],
  ["frontier", "F9"],
  ["alaska airlines", "AS"],
  ["hawaiian", "HA"],
  ["sun country", "SY"],
  ["aeromexico", "AM"],
  ["aeroméxico", "AM"],
  ["volaris", "Y4"],
  ["viva aerobus", "VB"],
  // Latin America
  ["latam", "LA"],
  ["aerolineas argentinas", "AR"],
  ["aerolíneas argentinas", "AR"],
  ["avianca", "AV"],
  ["azul", "AD"],
  ["gol ", "G3"],
  ["copa", "CM"],
  ["sky airline", "H2"],
  // Europe
  ["lufthansa", "LH"],
  ["klm", "KL"],
  ["iberia express", "I2"],
  ["iberia", "IB"],
  ["air nostrum", "YW"],
  ["swiss", "LX"],
  ["austrian", "OS"],
  ["brussels", "SN"],
  ["tap air portugal", "TP"],
  ["tap portugal", "TP"],
  ["scandinavian", "SK"],
  ["sas ", "SK"],
  ["finnair", "AY"],
  ["icelandair", "FI"],
  ["aeroflot", "SU"],
  ["s7 airlines", "S7"],
  ["ukraine international", "PS"],
  ["lot polish", "LO"],
  ["lot ", "LO"],
  ["czech airlines", "OK"],
  ["tarom", "RO"],
  ["aegean", "A3"],
  ["turkish", "TK"],
  ["pegasus", "PC"],
  ["luxair", "LG"],
  ["virgin atlantic", "VS"],
  ["virgin australia", "VA"],
  ["ryanair", "FR"],
  ["easyjet", "U2"],
  ["wizz", "W6"],
  ["vueling", "VY"],
  ["eurowings", "EW"],
  ["norwegian", "DY"],
  ["transavia", "HV"],
  ["smartwings", "QS"],
  ["condor", "DE"],
  ["tui ", "BY"],
  ["volotea", "V7"],
  // Middle East
  ["emirates", "EK"],
  ["etihad", "EY"],
  ["qatar", "QR"],
  ["saudia", "SV"],
  ["saudi arabian", "SV"],
  ["gulf air", "GF"],
  ["kuwait airways", "KU"],
  ["oman air", "WY"],
  ["royal jordanian", "RJ"],
  ["middle east airlines", "ME"],
  ["el al", "LY"],
  ["flydubai", "FZ"],
  ["jazeera", "J9"],
  // Oceania / others
  ["qantas", "QF"],
  ["aer lingus", "EI"],
  ["widerøe", "WF"],
  ["wideroe", "WF"],
  ["croatia airlines", "OU"],
  ["sunexpress", "XQ"],
  ["rwandair", "WB"],
  ["airlink", "4Z"],
  ["allegiant", "G4"],
  ["porter", "PD"],
  ["breeze", "MX"],
  ["play ", "OG"],
  // Carga
  ["fedex", "FX"],
  ["ups ", "5X"],
  ["atlas air", "5Y"],
  ["cargolux", "CV"],
];

/**
 * Tries to resolve the IATA from a free-form airline name/title.
 *
 * Title examples (MSFS): "PMDG 737-900ER DAL (N827DN - C.E.Woolman)",
 * "Fenix A320 - Tigerair 'Standard' 9V-TAR (2016)".
 *
 * Steps:
 *  1. CLEANUP: we strip parentheses (regs/variants/years) and discard
 *     tokens that look like a **registration** or aircraft variant — any
 *     with a digit or hyphen (A320, 737-900ER, 9V-TAR, PK-GQN, N827DN). This
 *     avoids resolving by the registration (e.g. "9V-TAR" contains "TAR" =
 *     Tunisair → false positive).
 *  2. Name keyword within the cleaned text.
 *  3. Last resort: a known 3-letter ICAO token embedded in the
 *     title (PMDG style, e.g. "DAL" → DL, "UAE" → EK, "BAW" → BA).
 */
export function nameToIata(name?: string | null): string | null {
  if (!name) return null;
  const raw = name.toUpperCase().trim();
  const tokens = name
    .replace(/\([^)]*\)/g, " ") // (N827DN - C.E.Woolman), (2016), (178Seat)
    .split(/\s+/)
    .filter((t) => t && !/[0-9-]/.test(t)); // registrations/variants out
  const cleaned = tokens.join(" ");
  const hay = " " + cleaned.toLowerCase() + " ";

  // 1) Curated keywords (they resolve the livery TITLE text, e.g.
  //    "iFly 737-MAX8 WestJet C-FEWJ" → WS).
  for (const [kw, iata] of NAME_KEYWORD_TO_IATA) {
    if (hay.includes(kw)) return iata;
  }
  // 2) (v6.2.3) EXACT callsign from OpenFlights — the sim's `ATC AIRLINE` is often
  //    the callsign ("COPA"→CM, "SOUTHWEST"→WN, "DOMINICANA"→DO).
  if (OF_CALLSIGN_TO_IATA[raw]) return OF_CALLSIGN_TO_IATA[raw];
  // 3) (v6.2.3) Full normalized name from OpenFlights ("Aerolane"→XL,
  //    "Vietnam Airlines"→VN) — for values that are the name, not the callsign.
  const nm = raw.replace(/[^A-Z0-9]/g, "");
  if (nm.length >= 4 && OF_NAME_TO_IATA[nm]) return OF_NAME_TO_IATA[nm];
  // 4) 3-letter ICAO token embedded in the text (curated or OpenFlights base).
  for (const tok of tokens) {
    const t = tok.toUpperCase().replace(/[^A-Z]/g, "");
    if (t.length === 3) {
      const iata = ICAO_TO_IATA[t] ?? OF_ICAO_TO_IATA[t];
      if (iata) return iata;
    }
  }
  return null;
}

/**
 * Combined resolution: ICAO first (authoritative callsign), if it fails
 * falls back to the name. Returns the IATA ready for the logo CDN, or `null`.
 */
export function resolveIata(
  icao?: string | null,
  name?: string | null,
): string | null {
  return icaoToIata(icao) ?? nameToIata(name);
}

/**
 * (v5.3.4) Airline name from the ICAO. The FlightBook's "Airline" row
 * was left empty when the sim didn't report `ATC AIRLINE` but we did
 * have the ICAO (from the OFP/callsign — the one that draws the logo). We map the
 * most common carriers; if it isn't there, the caller falls back to the ICAO code itself
 * (better than "—"). It doesn't aim to be exhaustive — it covers what people fly.
 */
const ICAO_TO_NAME: Record<string, string> = {
  AAL: "American Airlines",
  DAL: "Delta Air Lines",
  UAL: "United Airlines",
  SWA: "Southwest Airlines",
  JBU: "JetBlue",
  ASA: "Alaska Airlines",
  NKS: "Spirit Airlines",
  FFT: "Frontier Airlines",
  HAL: "Hawaiian Airlines",
  RPA: "Republic Airways",
  SKW: "SkyWest",
  ACA: "Air Canada",
  WJA: "WestJet",
  BAW: "British Airways",
  VIR: "Virgin Atlantic",
  DLH: "Lufthansa",
  AFR: "Air France",
  KLM: "KLM",
  IBE: "Iberia",
  RYR: "Ryanair",
  EZY: "easyJet",
  VLG: "Vueling",
  EWG: "Eurowings",
  SWR: "SWISS",
  AUA: "Austrian Airlines",
  TAP: "TAP Air Portugal",
  SAS: "SAS",
  FIN: "Finnair",
  THY: "Turkish Airlines",
  UAE: "Emirates",
  QTR: "Qatar Airways",
  ETD: "Etihad Airways",
  SVA: "Saudia",
  ELY: "El Al",
  QFA: "Qantas",
  ANZ: "Air New Zealand",
  SIA: "Singapore Airlines",
  CPA: "Cathay Pacific",
  ANA: "All Nippon Airways",
  JAL: "Japan Airlines",
  KAL: "Korean Air",
  AAR: "Asiana Airlines",
  CCA: "Air China",
  CES: "China Eastern",
  CSN: "China Southern",
  AIC: "Air India",
  AVA: "Avianca",
  LAN: "LATAM",
  LPE: "LATAM Perú",
  TAM: "LATAM Brasil",
  AMX: "Aeroméxico",
  CMP: "Copa Airlines",
  VOI: "Volaris",
  VIV: "Viva Aerobus",
  ARG: "Aerolíneas Argentinas",
  GLO: "GOL",
  AZU: "Azul",
  AZA: "ITA Airways",
  DWI: "Arajet", // not in OpenFlights
};

let IATA_TO_ICAO: Map<string, string> | null = null;

/** (26/10) ICAO of an airline by its IATA ("WS" → "WJA"). The curated map
 *  wins over the OpenFlights base (an IATA may have belonged to several). */
export function iataToIcao(iata?: string | null): string | null {
  if (!iata) return null;
  if (!IATA_TO_ICAO) {
    IATA_TO_ICAO = new Map();
    for (const [icao, i] of Object.entries(OF_ICAO_TO_IATA)) IATA_TO_ICAO.set(i, icao);
    for (const [icao, i] of Object.entries(ICAO_TO_IATA)) IATA_TO_ICAO.set(i, icao);
  }
  return IATA_TO_ICAO.get(iata.toUpperCase().trim()) ?? null;
}

/** Readable airline name by ICAO; `null` if it isn't mapped. */
export function icaoToName(icao?: string | null): string | null {
  if (!icao) return null;
  const k = icao.toUpperCase().trim();
  // Curated first; then the OpenFlights base (~1180 real names).
  return ICAO_TO_NAME[k] ?? OF_ICAO_TO_NAME[k] ?? null;
}

/**
 * (v6.2.36) CANONICAL airline key to deduplicate the FlightBook
 * chips and make the filter match all variants. Prioritizes
 * `airline_icao` (TRIM/UPPER); if missing, extracts the first token of
 * `aircraft_airline` stripping a "(REGISTRATION)" suffix. That way "DAL",
 * "DAL " and `aircraft_airline="DAL (N374DA)"` collapse to the same key
 * "DAL" and their flights are summed under a single logo.
 */
export function canonicalAirlineKey(
  icao?: string | null,
  name?: string | null,
): string {
  // (v6.2.37 B2) We resolve to IATA when possible, so that
  // ALL the variants of an airline merge: ICAO code, full name
  // ("Delta Air Lines") and dirty `aircraft_airline` ("DAL (N374DA)").
  const i = (icao ?? "").trim().toUpperCase();
  if (i) {
    const iata = icaoToIata(i);
    return iata ? `I:${iata}` : `C:${i}`;
  }
  const cleaned = (name ?? "").replace(/\s*\([^)]*\)\s*$/, "").trim();
  if (!cleaned) return "";
  const tok = (cleaned.split(/[\s\-/]+/)[0] ?? "").toUpperCase();
  // A 3-letter token is usually an ICAO code ("DAL") slipped into the
  // name — resolve it as such so it matches the real icao.
  if (/^[A-Z]{3}$/.test(tok)) {
    const iata = icaoToIata(tok);
    return iata ? `I:${iata}` : `C:${tok}`;
  }
  // Full name → try IATA; if not, fall back to the first token.
  const iata = nameToIata(cleaned);
  return iata ? `I:${iata}` : `N:${tok}`;
}
