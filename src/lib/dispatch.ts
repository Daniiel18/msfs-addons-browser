import { derivedType, isAirport } from "./packageType";
import type {
  AddonLink,
  CommunityPackage,
  ContentSet,
  DispatchMode,
  DispatchTrip,
  LiveryEntry,
  SceneryChoice,
} from "./types";

/**
 * (03/11) Stage 7 — what a flight needs and what each mode changes. Uses the same
 * classification as Installed, so that «aircraft» and «airports» mean
 * the same throughout the app.
 */

/** The flight that is going to be launched. */
export interface DispatchFlight {
  /** The aircraft choice applies to this flight, not to the following ones. */
  key: string;
  origin: string | null;
  destination: string | null;
  aircraft: string | null;
  /** (04/11) Intermediate stops of a trip. */
  stops: string[];
  /** (03/11) Alternativos del OFP. */
  alternates: string[];
  /** (03/11) Registration from the OFP. */
  registration: string | null;
  /** (05/11) Airline from the OFP's callsign. */
  airline: string | null;
}

/** «WJA617» → «WJA». The same rule as `derive_airline_icao`. */
function airlineOf(callsign: string | null | undefined): string | null {
  const text = callsign?.trim().toUpperCase() ?? "";
  return /^[A-Z]{3}[A-Z0-9]/.test(text) ? text.slice(0, 3) : null;
}

export function dispatchFlight(
  origin: string | null | undefined,
  destination: string | null | undefined,
  aircraft: string | null | undefined,
  /** The OFP, if the flight comes from it: the alternate and registration come from there. */
  ofp?: { alternateIcaos?: string[]; aircraftReg?: string | null; callsign?: string | null } | null,
): DispatchFlight | null {
  const clean = (v: string | null | undefined) => v?.trim().toUpperCase() || null;
  const o = clean(origin);
  const d = clean(destination);
  const a = clean(aircraft);
  if (!o && !d) return null;
  return {
    key: `${o ?? ""}-${d ?? ""}-${a ?? ""}`,
    origin: o,
    destination: d,
    aircraft: a,
    stops: [],
    alternates: ofp?.alternateIcaos ?? [],
    registration: clean(ofp?.aircraftReg),
    airline: airlineOf(ofp?.callsign),
  };
}

/** (04/11) Airport codes from a text: separated however you like. */
export const parseStops = (text: string): string[] =>
  text
    .toUpperCase()
    .split(/[^A-Z0-9]+/)
    .filter((code) => code.length >= 3 && code.length <= 5);

/** (04/11) A trip is prepared like a flight with stops in between. */
export function tripFlight(trip: DispatchTrip): DispatchFlight {
  const { stops, aircraft } = trip;
  return {
    key: `viaje-${stops.join("-")}-${aircraft ?? ""}`,
    origin: stops[0] ?? null,
    destination: stops[stops.length - 1] ?? null,
    aircraft,
    stops: stops.slice(1, -1),
    alternates: [],
    registration: null,
    airline: null,
  };
}

/** (05/11) What a link's condition looks at. */
export interface FlightFacts {
  airports: string[];
  countries: string[];
  aircraft: string | null;
  airline: string | null;
}

/** Departure, stops and arrival. The alternate doesn't count: the plan isn't to fly to it. */
export const flightAirports = (flight: DispatchFlight): string[] =>
  [flight.origin, ...flight.stops, flight.destination].filter((code): code is string => !!code);

/** `countries`: ICAO → country. An unknown airport contributes no country. */
export function flightFacts(flight: DispatchFlight, countries: Record<string, string>): FlightFacts {
  const airports = flightAirports(flight);
  return {
    airports,
    countries: airports.map((code) => countries[code]).filter(Boolean),
    aircraft: flight.aircraft,
    airline: flight.airline,
  };
}

/** Within one type one is enough; across types, all must be met. */
export function linkApplies(link: AddonLink, facts: FlightFacts): boolean {
  const c = link.conditions;
  if (!c) return true;
  const anyOf = (wanted: string[], have: (string | null)[]) =>
    wanted.length === 0 || wanted.some((value) => have.includes(value));
  return (
    anyOf(c.country, facts.countries) &&
    anyOf(c.airport, facts.airports) &&
    anyOf(c.aircraft, [facts.aircraft]) &&
    anyOf(c.airline, [facts.airline])
  );
}

/** Choice «flight with a simulator aircraft, no addon». */
export const SIM_AIRCRAFT = "-";

export type FocusKind = "airport" | "aircraft" | "livery";

const key = (folder: string) => folder.toLowerCase();
const isOn = (p: CommunityPackage) => p.enabled !== false;
/** Without a manifest there is no `layout.json` to rename: it can't be turned off. */
const canToggle = (p: CommunityPackage) => p.hasManifest !== false;

function parseList(json: string | undefined): string[] {
  if (!json) return [];
  try {
    const v: unknown = JSON.parse(json);
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

/** The only things Focus can turn off: airports, aircraft and liveries. */
export function focusKind(p: CommunityPackage): FocusKind | null {
  if (!canToggle(p)) return null;
  if (isAirport(p)) return "airport";
  const d = derivedType(p);
  if (d === "AIRCRAFT") return "aircraft";
  if (d === "LIVERY") return "livery";
  return null;
}

/**
 * Sceneries of an airport. `icao` stores a single code per package: packs
 * with several airports (`…-airports-tncm-tffg-…`) only state the rest
 * in the name.
 */
export function sceneriesFor(code: string, packages: CommunityPackage[]): CommunityPackage[] {
  const icao = code.toUpperCase();
  const own = packages.filter((p) => p.icao?.toUpperCase() === icao && !p.isLibraryPack);
  if (own.length > 0 || icao.length !== 4) return own;
  const word = icao.toLowerCase();
  return packages.filter(
    (p) =>
      focusKind(p) === "airport" &&
      `${p.title} ${p.folderName}`.toLowerCase().split(/[^a-z0-9]+/).includes(word),
  );
}

/** Real aircraft: the ones that can be chosen to fly. */
export function isPlane(p: CommunityPackage): boolean {
  return canToggle(p) && !!p.hasFlightModel && derivedType(p) === "AIRCRAFT";
}

// OFP ICAO type → how that aircraft is named in title, folder or container.
// By variant where each one is a package (737, 777); by family for the rest.
const TYPE_TEXT: [RegExp, RegExp][] = [
  [/^A318$/, /\ba318\b/],
  [/^A(319|19N)$/, /\ba319\b|\ba19n\b/],
  [/^A(320|20N)$/, /\ba320\b|\ba20n\b|\ba32nx\b/],
  [/^A(321|21N)$/, /\ba321\b|\ba21n\b/],
  [/^A33/, /\ba33[0-9n]\b/],
  [/^A34/, /\ba34[0-9]\b/],
  [/^A35/, /\ba35[0-9k]\b/],
  [/^A38/, /\ba38[0-9]x?\b/],
  [/^BCS/, /\ba220\b|\bcs[13]00\b|\bbcs[13]\b/],
  [/^B736$/, /\b737-?600\b|\bb?736\b/],
  [/^B737$/, /\b737-?700\b|\bb737\b|\baircraft-737\b/],
  [/^B738$/, /\b737-?800\b|\bb?738\b/],
  [/^B739$/, /\b737-?900\b|\bb?739\b/],
  [/^B37M$/, /\b737[ -]?max[ -]?7|\bb37m\b/],
  [/^B38M$/, /\b737[ -]?max[ -]?8|\b737[ -]?max\b|\bb38m\b/],
  [/^B39M$/, /\b737[ -]?max[ -]?9|\bb39m\b/],
  [/^B3XM$/, /\b737[ -]?max[ -]?10|\bb3xm\b/],
  [/^B74/, /\b747\b|\bb?74[478]\b/],
  [/^B75/, /\b757\b|\bb?75[23]\b/],
  [/^B76/, /\b767\b|\bb?76[234]\b/],
  [/^B772$/, /\b777-?200(er)?\b|\bb?772\b|\b77er\b/],
  [/^B77L$/, /\b777-?200lr\b|\bb?77l\b/],
  [/^B773$/, /\b777-?300\b|\bb?773\b/],
  [/^B77W$/, /\b777-?300er\b|\bb?77w\b/],
  [/^B77F$/, /\b777-?f\b|\bb?77f\b/],
  [/^B78/, /\b787\b|\bb?78[89x]\b/],
  [/^(E17|E75)/, /\be1?7[05x]\b|\be75[sl]\b/],
  [/^(E19|E29)/, /\be19[05x]\b|\be29[05]\b/],
  [/^CRJ/, /\bcrj\b|\bcrj[ -]?\d{3,4}\b/],
  [/^AT[47]/, /\batr\b|\bat[47][256]\b/],
  [/^DH8/, /\bdhc?[ -]?8|\bq400\b/],
  [/^MD1/, /\bmd-?11\b/],
  [/^MD[89]/, /\bmd-?8[0-9]\b|\bmd-?90\b/],
];

function typePattern(type: string): RegExp | null {
  const clean = type.replace(/[^A-Z0-9]/g, "");
  if (!clean) return null;
  return TYPE_TEXT.find(([t]) => t.test(clean))?.[1] ?? new RegExp(`\\b${clean.toLowerCase()}\\b`);
}

/** Installed aircraft that serve that OFP type. */
export function aircraftCandidates(type: string | null, packages: CommunityPackage[]): CommunityPackage[] {
  if (!type) return [];
  const pattern = typePattern(type);
  if (!pattern) return [];
  return packages
    .filter((p) => {
      if (!isPlane(p)) return false;
      const dirs = parseList(p.simobjectDirsJson);
      if (pattern.test(`${p.title} ${p.folderName} ${dirs.join(" ")}`.toLowerCase())) return true;
      // Only with its own model: helpers also declare a type.
      return !!p.hasOwnModel && parseList(p.icaoTypesJson).includes(type);
    })
    .sort((a, b) => Number(isOn(b)) - Number(isOn(a)) || a.title.localeCompare(b.title));
}

/**
 * What an aircraft needs to fly. The Link Map isn't enough: common
 * packages (Fenix) have no link, and their automatic family links join
 * aircraft of different brands.
 *
 *  1. What its SimObjects container shares or inherits: common package,
 *     liveries and sounds. Utilities (AICopilot) are left as they are.
 *  2. Manual links, always: the user set them.
 *  3. Automatic links, only toward packages without their own container: what
 *     has a container and doesn't match belongs to another aircraft.
 *
 * (05/11) An unmet condition overrides the shared container: that
 * addon doesn't come with the aircraft, and the chain is cut there.
 */
export function aircraftNeeds(
  aircraft: CommunityPackage,
  packages: CommunityPackage[],
  links: AddonLink[],
  facts: FlightFacts,
): CommunityPackage[] {
  const mine = new Set(parseList(aircraft.simobjectDirsJson).map(key));
  const containers = (p: CommunityPackage) =>
    [...parseList(p.simobjectDirsJson), ...parseList(p.baseContainersJson)].map(key);
  const byFolder = new Map(packages.map((p) => [key(p.folderName), p]));
  const out = new Map([[key(aircraft.folderName), aircraft]]);
  const held = new Set(links.filter((l) => !linkApplies(l, facts)).map((l) => key(l.targetFolder)));

  for (const p of packages) {
    if (derivedType(p) === "INSTRUMENT") continue;
    const directlyNeeded = containers(p).some((c) => mine.has(c));
    if (!directlyNeeded && held.has(key(p.folderName))) continue;
    if (directlyNeeded) out.set(key(p.folderName), p);
  }

  const queue = [...out.values()];
  while (queue.length > 0) {
    const current = queue.pop() as CommunityPackage;
    for (const l of links) {
      if (key(l.sourceFolder) !== key(current.folderName)) continue;
      const target = byFolder.get(key(l.targetFolder));
      if (!target || out.has(key(target.folderName)) || !linkApplies(l, facts)) continue;
      if (l.origin !== "manual" && containers(target).length > 0) continue;
      out.set(key(target.folderName), target);
      queue.push(target);
    }
  }
  // What the aircraft declares it needs, in the opposite direction.
  for (const l of links) {
    if (l.origin === "manual" || key(l.targetFolder) !== key(aircraft.folderName)) continue;
    if (!linkApplies(l, facts)) continue;
    const source = byFolder.get(key(l.sourceFolder));
    if (source && containers(source).length === 0) out.set(key(source.folderName), source);
  }
  return [...out.values()];
}

/**
 * (05/11) Links with a condition that come out of `sources`. The target of one that
 * is met also brings what the user linked to it; whatever else hangs from an
 * enabled addon is no longer the flight's business.
 */
function followConditions(
  sources: CommunityPackage[],
  packages: CommunityPackage[],
  links: AddonLink[],
  facts: FlightFacts,
): { met: CommunityPackage[]; unmet: CommunityPackage[] } {
  const met = new Map<string, CommunityPackage>();
  const unmet = new Map<string, CommunityPackage>();
  const byFolder = new Map(packages.map((p) => [key(p.folderName), p]));
  const seen = new Set(sources.map((p) => key(p.folderName)));
  const queue = [...sources];
  while (queue.length > 0) {
    const current = queue.pop() as CommunityPackage;
    const broughtIn = met.has(key(current.folderName));
    for (const l of links) {
      if (key(l.sourceFolder) !== key(current.folderName)) continue;
      const target = byFolder.get(key(l.targetFolder));
      if (!target || (!l.conditions && !(broughtIn && l.origin === "manual"))) continue;
      const k = key(target.folderName);
      if (!linkApplies(l, facts)) {
        unmet.set(k, target);
        continue;
      }
      met.set(k, target);
      if (!seen.has(k)) {
        seen.add(k);
        queue.push(target);
      }
    }
  }
  return { met: [...met.values()], unmet: [...unmet.values()].filter((p) => !met.has(key(p.folderName))) };
}

/** Without signs or spaces: «C-GORP» and «CGORP» are the same registration. */
const normalizeReg = (reg: string) => reg.replace(/[^A-Za-z0-9]/g, "").toUpperCase();

/**
 * Some liveries don't declare a registration: the name remains. «B-304N» arrives split
 * into two pieces and «CESB304N» stuck to the airline.
 */
function nameHasRegistration(p: CommunityPackage, reg: string): boolean {
  const words = `${p.title} ${p.folderName}`.toUpperCase().split(/[^A-Z0-9]+/).filter(Boolean);
  return words.some(
    (w, i) => w === reg || `${w}${words[i + 1] ?? ""}` === reg || (reg.length >= 5 && w.endsWith(reg)),
  );
}

interface FoundLivery {
  pkg: CommunityPackage;
  title: string;
}

/** Where the livery with that exact registration is. */
function liveriesWith(registration: string, liveries: LiveryEntry[], packages: CommunityPackage[]): FoundLivery[] {
  const reg = normalizeReg(registration);
  if (!reg) return [];
  const byFolder = new Map(packages.map((p) => [key(p.folderName), p]));
  const found = new Map<string, FoundLivery>();
  for (const l of liveries) {
    const pkg = byFolder.get(key(l.folder));
    if (pkg && l.registration === reg) found.set(key(pkg.folderName), { pkg, title: l.title });
  }
  if (found.size === 0) {
    for (const p of packages) {
      if (focusKind(p) === "livery" && nameHasRegistration(p, reg)) found.set(key(p.folderName), { pkg: p, title: p.title });
    }
  }
  return [...found.values()];
}

/** The aircraft of that livery: first among those that serve the OFP's type. */
function liveryOwner(
  found: FoundLivery[],
  candidates: CommunityPackage[],
  packages: CommunityPackage[],
  links: AddonLink[],
  facts: FlightFacts,
): CommunityPackage | undefined {
  if (found.length === 0) return undefined;
  const owns = (plane: CommunityPackage) => {
    const needs = aircraftNeeds(plane, packages, links, facts);
    return found.some((l) => needs.includes(l.pkg));
  };
  return candidates.find(owns) ?? packages.filter(isPlane).find(owns);
}

export interface NeedRow {
  role: "departure" | "stop" | "arrival" | "alternate" | "aircraft" | "livery";
  /** ICAO of the airport, aircraft type or registration. */
  code: string | null;
  pkg: CommunityPackage | null;
  /** Name of the livery, if it isn't the package's. */
  title?: string;
  /** (05/11) Turned-on sceneries among which one has to be chosen. */
  clash?: CommunityPackage[];
  /**
   * `on` turned on · `turns_on` gets turned on · `none` no addon · `choose` still
   * to choose · `missing` you don't have that livery · `other` the livery belongs to another aircraft.
   */
  status: "on" | "turns_on" | "none" | "choose" | "missing" | "other";
  candidates: CommunityPackage[];
}

export interface DispatchPlan {
  rows: NeedRow[];
  on: CommunityPackage[];
  off: CommunityPackage[];
  /** They would be turned off, but they are in «Never turn off». */
  kept: CommunityPackage[];
  /** (05/11) Out of this flight because its link asks for something else. */
  skipped: CommunityPackage[];
  needsChoice: boolean;
  /** Addons of the set that are no longer installed. */
  missing: number;
}

export const EMPTY_PLAN: DispatchPlan = {
  rows: [],
  on: [],
  off: [],
  kept: [],
  skipped: [],
  needsChoice: false,
  missing: 0,
};

interface FlightInput {
  mode: DispatchMode;
  flight: DispatchFlight;
  packages: CommunityPackage[];
  links: AddonLink[];
  keep: string[];
  liveries: LiveryEntry[];
  useAlternate: boolean;
  /** Aircraft chosen for this flight: folder or `SIM_AIRCRAFT`. */
  pick: string | undefined;
  /** (05/11) Escenario recordado por aeropuerto. */
  sceneryChoices?: SceneryChoice[];
  /** (05/11) Country of the flight's airports, for the conditions. */
  countries?: Record<string, string>;
}

export function planFlight({
  mode,
  flight,
  packages,
  links,
  keep,
  liveries,
  useAlternate,
  pick,
  sceneryChoices = [],
  countries = {},
}: FlightInput): DispatchPlan {
  const facts = flightFacts(flight, countries);
  const needed = new Map<string, CommunityPackage>();
  const need = (p: CommunityPackage) => needed.set(key(p.folderName), p);
  const rowStatus = (p: CommunityPackage | null): NeedRow["status"] => (!p ? "none" : isOn(p) ? "on" : "turns_on");

  // (05/11) With several turned on the user decides, and Launch only touches nothing.
  const prepares = mode === "add" || mode === "focus";
  const clashing: CommunityPackage[] = [];
  let sceneryUndecided = false;
  const airportRow = (role: "departure" | "stop" | "arrival" | "alternate", code: string | null): NeedRow => {
    const all = code ? sceneriesFor(code, packages) : [];
    const lit = all.filter(isOn);
    const choice = sceneryChoices.find((c) => c.icao === code?.toUpperCase());
    const clash = prepares && lit.length > 1 && !choice?.ignored;
    const chosen = clash ? lit.find((p) => key(p.folderName) === key(choice?.folder ?? "")) : undefined;
    const use = chosen ? [chosen] : lit.length > 0 ? lit : all.slice(0, 1);
    use.forEach(need);
    if (chosen) clashing.push(...lit.filter((p) => p !== chosen));
    if (clash && !chosen) sceneryUndecided = true;
    return {
      role,
      code,
      pkg: use[0] ?? null,
      status: clash && !chosen ? "choose" : rowStatus(use[0] ?? null),
      candidates: [],
      clash: clash ? lit : undefined,
    };
  };

  const candidates = aircraftCandidates(flight.aircraft, packages);
  const simAircraft = pick === SIM_AIRCRAFT;
  const found = flight.registration && !simAircraft ? liveriesWith(flight.registration, liveries, packages) : [];
  const picked = pick && !simAircraft ? packages.find((p) => p.folderName === pick) : undefined;
  // A registration is only on one aircraft: if you have it, that is the aircraft.
  const owner = pick ? undefined : liveryOwner(found, candidates, packages, links, facts);
  const chosen = picked ?? owner ?? (!pick && candidates.length === 1 ? candidates[0] : undefined);
  const needs = chosen ? aircraftNeeds(chosen, packages, links, facts) : [];
  const livery = found.find((l) => needs.includes(l.pkg));
  // With the flight's livery located, the other ones of that aircraft are unnecessary.
  needs.filter((p) => !livery || p === livery.pkg || focusKind(p) !== "livery").forEach(need);

  // A repeated stop or one equal to the departure needs only one row.
  const stops = [...new Set(flight.stops)].filter((code) => code !== flight.origin && code !== flight.destination);
  const rows = [
    airportRow("departure", flight.origin),
    ...stops.map((code) => airportRow("stop", code)),
    airportRow("arrival", flight.destination),
  ];
  if (useAlternate) {
    flight.alternates
      .filter((code) => code !== flight.origin && code !== flight.destination)
      .forEach((code) => rows.push(airportRow("alternate", code)));
  }
  // With «Add» we only have to ask if the answer changes anything.
  const decides =
    mode === "focus" ||
    (mode === "add" && candidates.some((c) => aircraftNeeds(c, packages, links, facts).some((p) => !isOn(p))));
  const undecided = !pick && !chosen;
  const needsChoice = undecided && decides && (mode === "focus" || candidates.length > 1);
  rows.push({
    role: "aircraft",
    code: flight.aircraft,
    pkg: chosen ?? null,
    status: needsChoice ? "choose" : rowStatus(chosen ?? null),
    candidates,
  });
  if (flight.registration && !simAircraft) {
    rows.push({
      role: "livery",
      code: flight.registration,
      pkg: livery?.pkg ?? null,
      title: livery?.title,
      status: livery ? rowStatus(livery.pkg) : found.length > 0 ? "other" : "missing",
      candidates: [],
    });
  }

  if (mode !== "add" && mode !== "focus") return { ...EMPTY_PLAN, rows };

  const protect = new Set(keep.map(key));
  // (05/11) A link with a condition comes from the aircraft or from what stays turned on.
  const stays = (p: CommunityPackage) =>
    isOn(p) && (mode !== "focus" || focusKind(p) === null || protect.has(key(p.folderName)));
  const { met, unmet } = followConditions([...needed.values(), ...packages.filter(stays)], packages, links, facts);
  met.forEach(need);
  const skipped = unmet.filter((p) => !needed.has(key(p.folderName)));
  const on = [...needed.values()].filter((p) => !isOn(p) && canToggle(p));
  const rest =
    mode === "focus"
      ? [
          ...new Set([
            ...packages.filter((p) => isOn(p) && focusKind(p) !== null && !needed.has(key(p.folderName))),
            ...skipped.filter((p) => isOn(p) && canToggle(p)),
          ]),
        ]
      : clashing.filter((p, i) => !needed.has(key(p.folderName)) && canToggle(p) && clashing.indexOf(p) === i);
  return {
    rows,
    on,
    off: rest.filter((p) => !protect.has(key(p.folderName))),
    kept: rest.filter((p) => protect.has(key(p.folderName))),
    skipped,
    needsChoice: needsChoice || sceneryUndecided,
    missing: 0,
  };
}

/** (05/11) Airports a package covers: its own and those of a pack, which go in
 *  the folder name (`…-airports-tncm-tffg-…`). */
export function airportCodes(p: CommunityPackage): string[] {
  const codes = p.icao ? [p.icao.toUpperCase()] : [];
  const pack = p.folderName.toLowerCase().match(/-airports-((?:[a-z0-9]{4}-)+)/);
  for (const code of pack?.[1].split("-").filter(Boolean) ?? []) {
    if (!codes.includes(code.toUpperCase())) codes.push(code.toUpperCase());
  }
  return codes;
}

/** (05/11) Airports with more than one scenery turned on, except those that
 *  don't need a warning. */
export function duplicateSceneries(
  packages: CommunityPackage[],
  choices: SceneryChoice[],
): Map<string, CommunityPackage[]> {
  const ignored = new Set(choices.filter((c) => c.ignored).map((c) => c.icao));
  const byCode = new Map<string, CommunityPackage[]>();
  for (const p of packages) {
    if (p.isLibraryPack || !isOn(p) || !isAirport(p)) continue;
    for (const code of airportCodes(p)) byCode.set(code, [...(byCode.get(code) ?? []), p]);
  }
  for (const [code, list] of byCode) {
    if (list.length < 2 || ignored.has(code)) byCode.delete(code);
  }
  return byCode;
}

/** Changes to leave everything as in the set. What was installed afterwards isn't touched. */
export function planSet(set: ContentSet, packages: CommunityPackage[], keep: string[]): DispatchPlan {
  const enabled = new Set(set.enabled.map(key));
  const known = new Set(set.known.map(key));
  const protect = new Set(keep.map(key));
  const installed = new Set(packages.map((p) => key(p.folderName)));
  const plan: DispatchPlan = { ...EMPTY_PLAN, rows: [], on: [], off: [], kept: [] };
  for (const p of packages) {
    const k = key(p.folderName);
    if (!known.has(k) || !canToggle(p)) continue;
    if (enabled.has(k) && !isOn(p)) plan.on.push(p);
    else if (!enabled.has(k) && isOn(p)) (protect.has(k) ? plan.kept : plan.off).push(p);
  }
  plan.missing = set.known.filter((f) => !installed.has(key(f))).length;
  return plan;
}

export const folders = (list: CommunityPackage[]) => list.map((p) => p.folderName);
