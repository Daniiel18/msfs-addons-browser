import type { CommunityPackage } from "./types";

/**
 * (v7.2.5) Resolution of flightsim.to's liveries page for ANY
 * aircraft: it always returns a useful URL.
 *
 * TWO levels:
 *  1. Dedicated page `https://flightsim.to/liveries/<slug>` for known
 *     aircraft (RESOLVERS table of slugs VERIFIED against the real
 *     pages). The <slug> is the developer's marketing name + model and
 *     flightsim.to is inconsistent (pmdg-boeing-777f BUT pmdg-777-200lr;
 *     Headwind A330-900 = airbus-a330-900 WITHOUT a brand prefix), which is why
 *     they are hardcoded and verified.
 *  2. FALLBACK that works for any aircraft, including NEW ones
 *     you add: flightsim.to's real SEARCH
 *       https://flightsim.to/search?q=<term>&cat=liveries
 *     (the parameter is `q`, NOT `search`; `cat=liveries` narrows to the
 *     Liveries category; the results are painted by the site's JS → it works inside the
 *     Chromium WebView). The search is AND-type by tokens, so the term
 *     must be SHORT and clean (brand + model family, without variant suffixes
 *     or version noise): "Headwind A330-900" gives 0 but "Headwind"
 *     gives hundreds.
 *
 * Matching rules by SUBSTRING over the haystack (creator+title+folder in
 * lowercase), NOT `\b`, because the codes come stuck together ("737max8", "77w").
 * To EXTEND: add a resolver to RESOLVERS. Uncovered ones fall back to the
 * search fallback automatically.
 */

const BASE = "https://flightsim.to";
const LIVERIES = `${BASE}/liveries`;

/** (v7.4.2) A liveries destination: visible name + flightsim.to slug. */
export interface LiveryTarget {
  label: string;
  url: string;
}

/** A resolver returns the dedicated slug, or SEVERAL when the package carries
 *  more than one model (e.g. "Fenix Airbus A319 & A321" = a single package
 *  `fnx-aircraft-319-321` with both aircraft inside). */
type Resolver = (h: string) => string | { label: string; slug: string }[] | null;

const RESOLVERS: { label: string; resolve: Resolver }[] = [
  {
    label: "iFly 737 MAX",
    resolve: (h) => (h.includes("ifly") ? "ifly-boeing-737-max" : null),
  },
  {
    label: "FlightSim Studio E-Jets 170/175",
    resolve: (h) => {
      if (
        h.includes("flightsim studio") ||
        /\bfss\b/.test(h) ||
        h.includes("e17x") ||
        h.includes("e170") ||
        h.includes("e175") ||
        h.includes("e-jet") ||
        h.includes("ejet")
      )
        return "flightsim-studio-e-jets-175";
      return null;
    },
  },
  {
    label: "Fenix A319 / A320 / A321",
    resolve: (h) => {
      if (!h.includes("fenix") && !h.includes("fnx")) return null;
      // (v7.4.2) The "A319 & A321" package carries BOTH models: before only
      // one was chosen and the other was left without a liveries page.
      const models = ["319", "320", "321"].filter((m) => h.includes(m));
      if (models.length > 1) {
        return models.map((m) => ({ label: `Fenix A${m}`, slug: `fenix-simulations-a${m}` }));
      }
      return `fenix-simulations-a${models[0] ?? "320"}`;
    },
  },
  {
    label: "iniBuilds A350 / A320neo",
    resolve: (h) => {
      if (!h.includes("inibuilds")) return null;
      if (h.includes("a350") || h.includes("350")) return "inibuilds-a350";
      if (h.includes("a320") || h.includes("320neo")) return "inibuilds-a320neo";
      return null;
    },
  },
  {
    label: "PMDG 737 / 777 / DC-6 (slug exacto por variante)",
    resolve: (h) => {
      if (!h.includes("pmdg")) return null;
      if (h.includes("dc-6") || h.includes("dc6")) return "pmdg-dc-6";
      // Familia 777
      if (h.includes("77f") || h.includes("777f")) return "pmdg-boeing-777f";
      if (h.includes("77l") || h.includes("200lr")) return "pmdg-777-200lr"; // no "boeing"!
      if (h.includes("772") || h.includes("200er")) return "pmdg-boeing-777-200er";
      if (h.includes("77w") || h.includes("300er") || h.includes("777"))
        return "pmdg-boeing-777-300er";
      // Familia 737
      if (h.includes("739") || h.includes("737-900") || h.includes("737900"))
        return "pmdg-boeing-737-900";
      if (h.includes("737-700") || h.includes("737700"))
        return "pmdg-boeing-737-700";
      if (h.includes("736") || h.includes("737-600"))
        return "pmdg-boeing-737-600";
      if (h.includes("738") || h.includes("737")) return "pmdg-boeing-737-800";
      return null;
    },
  },
  {
    label: "FlyByWire A32NX / A380X",
    resolve: (h) => {
      if (!h.includes("flybywire") && !/\bfbw\b/.test(h) && !h.includes("a32nx"))
        return null;
      if (h.includes("a380") || h.includes("380x")) return "flybywire-a380x";
      return "flybywire-a32nx";
    },
  },
  {
    label: "Headwind A330-900 (A339X)",
    resolve: (h) => {
      if (!h.includes("headwind")) return null;
      // flightsim.to's page is `airbus-a330-900` (no brand prefix).
      return "airbus-a330-900";
    },
  },
  {
    label: "Salty 747-8",
    resolve: (h) => {
      if (h.includes("salty") && (h.includes("747") || h.includes("74"))) {
        return "salty-simulations-b747-8";
      }
      return null;
    },
  },
  {
    label: "TFDi Design MD-11",
    resolve: (h) =>
      h.includes("tfdi") || h.includes("md-11") || h.includes("md11")
        ? "tfdi-design-md-11"
        : null,
  },
  {
    label: "Aerosoft CRJ (550 · 700 · 900/1000)",
    resolve: (h) => {
      if (!h.includes("aerosoft") || !h.includes("crj")) return null;
      // NOTE: the combined slug 550-700 does NOT exist (404); they are separate.
      if (h.includes("550")) return "aerosoft-crj-550";
      if (h.includes("700")) return "aerosoft-crj-700";
      return "aerosoft-crj-900-1000";
    },
  },
  {
    label: "Leonardo / Fly the Maddog X (MD-80)",
    resolve: (h) => {
      if (h.includes("maddog")) return "fly-the-maddog-x";
      if (h.includes("leonardo") && /md[-_ ]?8\d/.test(h))
        return "fly-the-maddog-x";
      return null;
    },
  },
  {
    label: "Black Square (Caravan · TBM-850)",
    resolve: (h) => {
      if (!h.includes("black square") && !h.includes("blacksquare")) return null;
      if (h.includes("caravan")) return "black-square-caravan-professional";
      if (h.includes("tbm")) return "black-square-tbm-850";
      return null;
    },
  },
  {
    label: "Just Flight Fokker F100 Professional",
    resolve: (h) => {
      if (!h.includes("just flight") && !h.includes("justflight")) return null;
      if (h.includes("f100") || h.includes("fokker"))
        return "just-flight-fokker-f100-professional";
      return null;
    },
  },
];

/** Search haystack: creator + title + folder, in lowercase. */
function haystack(pkg: CommunityPackage): string {
  return `${pkg.creator ?? ""} ${pkg.title ?? ""} ${pkg.folderName ?? ""}`
    .toLowerCase()
    .trim();
}

/** flightsim.to slug(s) of the package, or `null` if there is no dedicated page. */
function resolveSlugs(pkg: CommunityPackage): { label: string; slug: string }[] | null {
  const h = haystack(pkg);
  for (const r of RESOLVERS) {
    const res = r.resolve(h);
    if (!res) continue;
    if (typeof res === "string") return [{ label: pkg.title ?? res, slug: res }];
    if (res.length > 0) return res;
  }
  return null;
}

/** flightsim.to slug or `null` if there is no known dedicated page. (With
 *  several models, the first one; use `liveryTargetsFor` to get them all.) */
export function liverySlugFor(pkg: CommunityPackage): string | null {
  return resolveSlugs(pkg)?.[0]?.slug ?? null;
}

/**
 * (v7.4.2) All the package's liveries destinations: one per model when the
 * package merges several aircraft (the UI shows a menu), or just one (dedicated
 * page or flightsim.to's search as a fallback).
 */
export function liveryTargetsFor(pkg: CommunityPackage): LiveryTarget[] {
  const slugs = resolveSlugs(pkg);
  if (slugs) return slugs.map((s) => ({ label: s.label, url: `${LIVERIES}/${s.slug}` }));
  return [{ label: pkg.title ?? "", url: liveryUrlFor(pkg) }];
}

/**
 * CLEAN and SHORT search term for the fallback. flightsim.to's search is
 * AND by tokens, so:
 *  · we remove noise: parentheses "(branch HEAD)"/"(Early Access)", versions,
 *    build markers;
 *  · we trim the variant suffix after a dash ("747-8"→"747",
 *    "A330-900"→"A330") that triggers 0 results;
 *  · we compose brand (1st word of the creator) + model, without duplicating, max 3
 *    tokens. So "Headwind Simulations / A339X (branch HEAD)" → "Headwind A339X",
 *    and any new aircraft falls into "<brand> <model>" with real results.
 */
export function liverySearchTermFor(pkg: CommunityPackage): string {
  const creator = (pkg.creator ?? "").trim();
  const brand = (creator.split(/[\s|/,]+/).filter(Boolean)[0] ?? "").trim();
  const cleanedTitle = (pkg.title ?? "")
    .replace(/\([^)]*\)/g, " ") // (branch HEAD), (Early Access), (PMDG772)
    .replace(/\b(branch\s+\S+|early\s+access|development|beta|wip|rev\d*)\b/gi, " ")
    .replace(/\bv?\d+\.\d[\w.-]*/gi, " ") // v1.2.3 / 2024.2.0-hash
    .replace(/\s+/g, " ")
    .trim();

  const out: string[] = [];
  const seen = new Set<string>();
  for (const raw of `${brand} ${cleanedTitle}`.split(/\s+/)) {
    // Trims the variant suffix after a dash: "747-8" → "747".
    const tok = raw.split(/[-–—]/)[0];
    const key = tok.toLowerCase().replace(/[^a-z0-9]/g, "");
    if (!key || seen.has(key)) continue;
    seen.add(key);
    out.push(tok);
    if (out.length >= 3) break; // short (the search is AND)
  }
  return (out.join(" ") || cleanedTitle || brand || (pkg.title ?? "")).trim();
}

/**
 * flightsim.to URL to see this aircraft's liveries. It ALWAYS returns
 * something useful: the dedicated page if we know it, or the real search narrowed to
 * Liveries for any other aircraft (including those you add later).
 */
export function liveryUrlFor(pkg: CommunityPackage): string {
  const slug = liverySlugFor(pkg);
  if (slug) return `${LIVERIES}/${slug}`;
  const term = liverySearchTermFor(pkg);
  return `${BASE}/search?q=${encodeURIComponent(term)}&cat=liveries`;
}
