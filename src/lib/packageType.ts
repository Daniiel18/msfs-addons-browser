import type { CommunityPackage } from "./types";

/**
 * Type derived for the package from the manifest. We use this instead
 * of the raw `contentType` because MSFS does not distinguish liveries
 * from full aircraft — both are `AIRCRAFT`. To tell them apart
 * we look at explicit signals (name, keywords, content_type).
 *
 * Keeping this as a single pure function, consumed by both
 * views (Map and Addons), guarantees that the filters are consistent.
 */
export type DerivedType =
  | "SCENERY"
  | "AIRCRAFT"
  | "LIVERY"
  | "INSTRUMENT"
  | "MISC"
  | "UNKNOWN";

// ---------------------------------------------------------------------------
// (v4.27.0) Rebalanced heuristics — misclassification reports:
//   · FBW A32NX / FBW A380X / Salty 747-8 → declare `AIRCRAFT` with
//     `dependencies>0` and my old heuristic sent them to LIVERY because
//     deps>0 (deps>0 does NOT imply livery: many aircraft derive from the
//     Asobo base). Now deps>0 alone is NOT enough; we ask for a textual signal.
//   · FSLTL Traffic Base, Library Driveable Car → declare AIRCRAFT
//     but are not aircraft (AI traffic / a car). UTILITIES and MISC by
//     keywords BEFORE accepting the content_type.
//   · GSX Cobus, FS2Crew Command → manifest says LIVERY/null but they are
//     utilities — intercepted by keyword.
// ---------------------------------------------------------------------------

/** Keywords that reveal UTILITY/INSTRUMENT (panel, EFB, mod, tweak,
 *  AI traffic, GSX extras, FS2Crew, Navigraph, SimBrief, AICopilot,
 *  Flow scripts…). */
const UTILITY_RE =
  /\b(fsltl|fs2crew|raaspro|aicopilot|ai\s*copilot|gsx[\s-]*(?:cobus|profile|fuel|hydrant|catering|menzies|haeco)|simbrief|navigraph|tablet|efb|companion|toolbar|enhancement|improver|plugin|module|tweak|flow\s*(?:pro|scripts?)|command\s*center|truflite|toliss|gauge|wxr|weather\s*radar|apronlife)\b/i;

/** Keywords for non-aircraft vehicles/objects → MISC. */
const VEHICLE_RE =
  /\b(driveable|driver|car\b|cars\b|vehicle|bus(?:es)?|truck|boat|train)\b/i;

/** Keywords for sound / visual effects → MISC. `soundset` covers the
 *  Boris Audio Works packs (xbaw-*-soundset-*). */
const SOUND_RE =
  /\b(sound\s*set|soundset|soundpack|sound\s*pack|audio\s*pack|immersion|vfx|boris\s*audio)\b/i;

/** Keywords for texture / cockpit modifications → MISC (it is not an aircraft
 *  even if it declares AIRCRAFT). "downscaled textures", "improve fps",
 *  "new cockpit", "rev"/"revisited" of textures. */
const TEXTURE_MOD_RE =
  /\b(downscaled|improve\s*fps|new\s*cockpit|cockpit\s*texture|texture\s*(?:pack|mod|overhaul)|retexture|4k\s*texture|cockpit\s*overhaul)\b/i;

/** Explicit TEXTUAL livery signals (not deps>0, which is misleading). */
function looksLikeLivery(p: CommunityPackage): boolean {
  const t = `${p.title} ${p.folderName}`;
  if (/\b(liver(?:y|ies)|repaint|skin|paintkit|paint\s*kit)\b/i.test(t))
    return true;
  // Real ICAO-style registrations: 1-2 LETTER prefix, hyphen, and a LETTER
  // followed by 1-4 alphanumerics (G-DHLV, D-AIMA, EC-NTO, PR-XMM, XA-MAG…).
  // (v7.2.1) We require a LETTER after the hyphen so as NOT to confuse
  // MODEL designations (MD-11, DC-10, CRJ-900, 737-800) with registrations —
  // that sent the TFDi MD-11 to LIVERY. Models have DIGITS after the hyphen.
  if (/\b[A-Z]{1,2}-[A-Z][A-Z0-9]{1,4}\b/.test(p.title)) return true;
  if (/\bN\d{1,5}[A-Z]{0,2}\b/.test(p.title)) return true;
  // Airlines: generic keywords + a short list of frequent operators.
  if (
    /\b(Airlines?|Airways|Aviation|Air\s+Lines|Cargo|Express|Charter|Connection|Holidays|Worldwide|Linhas|Lineas?|Aerol[ií]neas?)\b/i.test(
      p.title,
    )
  )
    return true;
  if (
    /\b(Lufthansa|Iberia|Vueling|Ryanair|EasyJet|British\s+Airways|KLM|Delta|United|American|Southwest|Alaska|JetBlue|Spirit|Frontier|Norwegian|Wizz|TUI|TAP|Aeromexico|LATAM|Avianca|Qatar|Emirates|Etihad|Singapore|Cathay|ANA|JAL|China\s+Eastern|Air\s+France|Aeroflot|Turkish|Aer\s+Lingus|Finnair|SAS|Swiss|Austrian|Brussels|Eurowings|Condor|TAROM|S7|Saudia|Qantas|Virgin|Air\s+Canada|WestJet|Hawaiian|FedEx|UPS|DHL)\b/i.test(
      p.title,
    )
  )
    return true;
  return false;
}

/** (v4.28.0) Structural diagnosis of the package from
 *  SimObjects/Airplanes + aircraft.cfg. What we saw in the real FS is
 *  the absolute truth:
 *
 *   · **AIRCRAFT (full aircraft)**: has its own containers under
 *     `SimObjects/Airplanes/<X>` AND every `base_container` it
 *     declares points to ONE OF ITS OWN containers (self-contained).
 *   · **LIVERY**: has its own container WITH `aircraft.cfg` that
 *     declares a `base_container` pointing to ANOTHER package (not to itself).
 *     Hint from the official spec: if there is
 *     `base_container = "..\Asobo_A320"` the 3D aircraft lives in Asobo,
 *     this pack is just textures.
 *   · **MOD/COCKPIT/SOUND**: has NO own containers. It modifies
 *     files of the base aircraft (panel, sound, lights) and so it
 *     declares `content_type=AIRCRAFT` with `deps>0` even though it adds no
 *     aircraft — those go to MISC/INSTRUMENT by keyword. */
export function diagnosePackage(p: CommunityPackage): {
  isLivery: boolean;
  liveryReason: string | null;
  baseContainer: string | null;
  hasOwnAirplane: boolean;
} {
  const dirs = parseJsonArray(p.simobjectDirsJson).map((s) => s.toLowerCase());
  const bases = parseJsonArray(p.baseContainersJson);
  const ownSet = new Set(dirs);
  const baseOutside = bases.find((b) => !ownSet.has(b.toLowerCase()));
  const ct = (p.contentType ?? "").toUpperCase().trim();
  // Signal #1 (the SDK's canonical one): aircraft.cfg with base_container
  // pointing outside → livery, no question.
  if (baseOutside) {
    return {
      isLivery: true,
      liveryReason: `aircraft.cfg base_container = "${baseOutside}" → another package`,
      baseContainer: baseOutside,
      hasOwnAirplane: false,
    };
  }
  // Signal #2: the manifest explicitly declares LIVERY.
  if (["LIVERY", "PAINT", "REPAINT", "PAINTKIT", "TEXTURE"].includes(ct)) {
    return {
      isLivery: true,
      liveryReason: 'manifest.json content_type = "LIVERY"',
      baseContainer: null,
      hasOwnAirplane: dirs.length > 0,
    };
  }
  return {
    isLivery: false,
    liveryReason: null,
    baseContainer: null,
    hasOwnAirplane: dirs.length > 0,
  };
}

function parseJsonArray(raw: string | undefined): string[] {
  if (!raw) return [];
  try {
    const v = JSON.parse(raw);
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

export function derivedType(p: CommunityPackage): DerivedType {
  // (06/11) What the user said takes precedence over what was detected.
  if (p.userType) return p.userType;

  const ct = p.contentType?.toUpperCase().trim() ?? "";
  const hay = `${p.title} ${p.folderName}`;

  // 1) Library packs (AIRAC, night lights, replacements) already marked
  //    by the backend → MISC.
  if (p.isLibraryPack) return "MISC";

  // 2) UTILITIES by keyword (FSLTL/FS2Crew/AICopilot/Flow/GSX extras).
  //    The user: "AICopilot FBW A320 must be other with a 3rd party tag".
  if (UTILITY_RE.test(hay)) return "INSTRUMENT";

  // 3) Non-aircraft vehicles (Library Driveable Car).
  if (VEHICLE_RE.test(hay)) return "MISC";

  // 4) Sonido (BAW soundsets, Boris Audio Works).
  if (["SOUND", "SOUNDPACK", "SOUND-PACK", "MUSIC"].includes(ct)) return "MISC";
  if (SOUND_RE.test(hay)) return "MISC";

  // 5) SCENERY no-airport → MISC.
  if (ct === "SCENERY") return "MISC";

  // 6) Explicit INSTRUMENTS from the manifest. Real MSFS manifests
  //    use the plural "INSTRUMENTS" (EFB, gauges); we accept both forms.
  //    "TOOL" are companion apps/tools (FBW's SimBridge) → Utilities.
  if (ct === "INSTRUMENT" || ct === "INSTRUMENTS" || ct === "TOOL")
    return "INSTRUMENT";

  // 7) base_container pointing OUTSIDE ⇒ LIVERY (MSFS spec).
  const diag = diagnosePackage(p);
  if (diag.isLivery) return "LIVERY";

  // 8) (v7.2.2) DEFINITIVE AIRCRAFT SIGNAL — `hasFlightModel`: the package ships
  //    its FLIGHT MODEL (flight_model.cfg / .air) in some
  //    SimObjects/Airplanes container. A real aircraft ALWAYS has it, EVEN the
  //    ENCRYPTED ones (PMDG, Fenix, iniBuilds). Liveries and mods NEVER
  //    have it — they inherit flight from the base aircraft, even if they declare
  //    content_type=AIRCRAFT.
  //    We do NOT use `hasOwnModel` (.gltf geometry): it gave FALSE NEGATIVES (encrypted
  //    ones do not expose .gltf → it removed PMDG/Fenix from Aircraft) and FALSE
  //    POSITIVES (a CABIN mod ships seat/magazine geometry and a lights/HUES
  //    mod references the container, without being aircraft).
  if (ct === "AIRCRAFT") {
    if (p.hasFlightModel) return "AIRCRAFT"; // ships a flight model → real aircraft
    // content_type=AIRCRAFT WITHOUT a flight model → it is NOT an aircraft: it is a livery
    // or a mod (zHUES cockpit, B748-ImproveLights lights, A320 Cabin). Order:
    //  1. LIVERY signal (airline/registration/"livery"; the base_container-outside
    //     was already caught in step 7) → LIVERY. A "weathered" airline
    //     repaint falls in here.
    if (looksLikeLivery(p)) return "LIVERY";
    //  2. Everything else that declares AIRCRAFT without a flight model is a MOD
    //     (cabin/lights/textures) or mislabeled content → MISC.
    return "MISC";
  }

  // 9) Textures/mods by keyword even if they don't declare AIRCRAFT.
  if (TEXTURE_MOD_RE.test(hay)) return "MISC";

  // 10) Textual livery signals (wrongly declared manifest).
  if (looksLikeLivery(p)) return "LIVERY";

  // 11) No content_type declared: if it ships its FLIGHT MODEL
  //     (flight_model.cfg / .air) it is a real aircraft (manifest missing/
  //     unreadable but aircraft structure present). We NO longer promote by
  //     hasOwnModel (fails on encrypted ones and cabin mods) nor by name regex
  //     (a title with "A320"/"737" without flight is a livery or a mod).
  if (p.hasFlightModel) return "AIRCRAFT";
  if (ct === "MISC") return "MISC";
  return "UNKNOWN";
}

/** (v4.31.0) Is it non-standard 3rd-party content? The user's
 *  criterion: "addons without a manifest are 3rd party by logic". The
 *  UI consumes it for the badge. */
export function is3rdParty(p: CommunityPackage): boolean {
  return p.hasManifest === false;
}

/** True if the package's thumbnail is probably a placeholder
 *  (the creator did not bother to make a real image). We detect it
 *  by the TITLE — if it contains "NTEST", "Template", "Placeholder",
 *  "Generic" or variants, it is not worth loading the thumbnail (it is
 *  the same grey PNG everywhere). We return true → render the
 *  category icon instead. */
export function looksLikePlaceholderTitle(title: string): boolean {
  return /\b(N?TEST|TEMPLATE|PLACEHOLDER|DEFAULT|SAMPLE|EXAMPLE|GENERIC|TEMP|DEV)\b/i.test(
    title,
  );
}

/**
 * Strict: SCENERY only, no fallbacks.
 */
export function isScenery(p: CommunityPackage): boolean {
  return (p.contentType ?? "").trim().toUpperCase() === "SCENERY";
}

/** Local library pack detector — fallback for demo mode.
 *  The backend (Rust `is_library_pack`) is the source of truth. */
function looksLikeLibraryPack(p: CommunityPackage): boolean {
  const t = `${p.title} ${p.folderName}`.toLowerCase();
  return /\b(librar(?:y|ies)|developers?\s*pack|object\s*pack|asset\s*pack|jetways?|vehicles?|vehicle\s*pack|vegetation|trees?|grass|autogen|landmark\s*pack|asobo\s*objects?|simobjects?|sdk|placeholder|fsdreamteam-gsx|gsx[\s-]*pro|gsx\s*world)\b/i.test(
    t,
  );
}

/**
 * SCENERY + real airport (ICAO in airports + coordinates) + not a
 * library. What the map and the sidebar draw.
 */
/** (v5.0.0) SAMPLE / template package from the MSFS SDK, not a real
 *  addon. The SDK creates projects with the placeholder author "My Company" and an
 *  example airport (e.g. fictitious ICAO "SIKK" / "Calciolândia").
 *  The user often has one forgotten in Community after using DevMode.
 *  It must not count as an airport in the Map or the Link Map. */
export function isSdkSamplePackage(p: CommunityPackage): boolean {
  const creator = (p.creator ?? "")
    .toLowerCase()
    .replace(/[^a-z0-9]/g, "");
  return creator === "mycompany";
}

export function isAirport(p: CommunityPackage): boolean {
  return (
    isScenery(p) &&
    !!p.icao &&
    p.latitude !== null &&
    p.longitude !== null &&
    !isSdkSamplePackage(p) &&
    !(p.isLibraryPack ?? looksLikeLibraryPack(p))
  );
}

/** Everything non-airport (including SCENERY mods without a resolvable ICAO) →
 *  Addons tab. */
export function isAddon(p: CommunityPackage): boolean {
  return !isAirport(p);
}
