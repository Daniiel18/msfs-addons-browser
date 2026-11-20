import type { Addon, CommunityPackage, DownloadMethod } from "./types";
import { isNewer } from "./version";

/**
 * When a catalog listing is the addon you have installed. Used by the
 * «Installed» of Search, the Reinstall list and the Update wizard,
 * so that all three understand the same thing by «this addon».
 */

/**
 * Normalizes a title to compare it with the manifest's folder/title.
 * Strips version, `MSFS 2020` suffixes, parentheses with
 * labels like `(Merged)` / `(Converted)` to use them as a
 * signal but without breaking the exact match.
 */
export function normalizeTitle(s: string): string {
  return s
    .toLowerCase()
    .replace(/\sv\d+(?:\.\d+)+\b.*$/i, "")
    .replace(/\bmsfs\s*\d{4}(?:\/\d+)?\b/gi, "")
    .replace(/[\s ]+/g, " ")
    .trim();
}

/** (v5.4.1) Collapses developer sub-brands to a canonical token
 *  (alphanumerics only). Some houses publish scenery under another
 *  brand: the manifest says "iniScene" but the catalog lists "iniBuilds" —
 *  same house. Without this KLAX (iniScene) wasn't marked installed. */
export function canonDev(s: string | null | undefined): string {
  const n = (s ?? "").replace(/[^a-z0-9]/gi, "").toLowerCase();
  if (n === "iniscene") return "inibuilds";
  return n;
}

/** True if two strings (manifest creator and catalog
 *  developer) plausibly correspond to the same owner.
 *  Case-insensitive substring — tolerates "Aerosoft" vs "Aerosoft GmbH". */
export function sameCreator(a: string | null | undefined, b: string | null | undefined): boolean {
  const aa = canonDev(a);
  const bb = canonDev(b);
  if (!aa || !bb) return false;
  return aa.includes(bb) || bb.includes(aa);
}

/** Extracts aircraft model identifiers from the text.
 *  Covers Airbus (A320/A330/A350/A380…), Boeing (737/747/757/767/777/787),
 *  variants with suffixes (-200, -300ER, -800), and common GA/regional
 *  models (CRJ, ATR, MD-11, DC-6, TBM930, C172).
 *
 *  The user reported: "I have an A350 installed, I search for A350 in
 *  Simplaza, it doesn't mark me as installed". Cause: Simplaza's catalog
 *  said "Airbus A350" but the package manifest
 *  said "iniBuilds A350-900" — the title substring
 *  didn't match. By extracting the common model (A350) both match.
 */
function aircraftModels(text: string): string[] {
  const out: string[] = [];
  // (25/10) The freighter: "777-Freighter" (aerohub) is the "777F" of PMDG's
  // manifest; otherwise it stayed as plain "777" and matched the 777-200ER.
  text = text.replace(/\b(77\d)[\s-]?freighter\b/gi, "$1F");
  const re =
    /\b(A\d{3}(?:-?\d{3})?|B\d{3}(?:-?\d{3}[A-Z]{0,3})?|73[6-9](?:-?\d{3})?|74[478](?:-?\d{1,3})?|76\d|77\d(?:F|-?\d{3}[A-Z]{0,3})?|78\d|CRJ\d?\d?|ATR-?\d{2}\d?|MD-?\d{2}|DC-?\d|TBM\d{3}|C\d{3,4}|CJ\d|Q\d{3})\b/gi;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    // We normalize: "A350-900" → "A350900"; "737-800" → "737800";
    // without hyphens so the match is robust (the source and the
    // manifest may or may not include the hyphen).
    out.push(m[1].toUpperCase().replace(/-/g, ""));
  }
  return out;
}

/** True if both texts share at least one aircraft
 *  model identifier (A350, B777, etc.). Tolerant to suffixes:
 *  "A350" matches "A350-900" because after normalization both
 *  contain "A350" as a prefix. */
function shareAircraftModel(a: string, b: string): boolean {
  const am = aircraftModels(a);
  if (am.length === 0) return false;
  const bm = aircraftModels(b);
  if (bm.length === 0) return false;
  for (const x of am) {
    for (const y of bm) {
      // Match exacto o por prefijo (A350 ⊂ A350900).
      if (x === y || x.startsWith(y) || y.startsWith(x)) return true;
    }
  }
  return false;
}

/** True if the name gives away a "category" addon (livery, sound,
 *  preset, paint, etc.) — used for the asymmetric filter that
 *  avoids marking a livery pack as "installed/update available"
 *  when what the user has is the base aircraft. */
function isCategoryAddonName(s: string): boolean {
  return /\b(liver(y|ies)|paint|texture|sound\s*pack|sound\b|preset|profile|config|tweak|enhancement|\bmod\b|\bpack\b|repaint)/i.test(
    s,
  );
}

/** The installed package that corresponds to this catalog listing. */
export function findInstalled(
  addon: Addon,
  packages: CommunityPackage[],
): CommunityPackage | undefined {
  // Match consistent with the backend detector:
  //   A. SCENERY → ICAO + creator/developer.
  //   B. AIRCRAFT/livery/etc → creator/developer + title (substring).
  //
  // A strict match by creator avoids false "Installed" when
  // there are two sceneries of the same ICAO from different devs (Aerosoft
  // EBBR + JustSim EBBR — only the really installed one should be marked).

  let exactMatch: CommunityPackage | undefined;

  // Camino A — ICAO + creator
  if (addon.icao) {
    const target = addon.icao.toUpperCase();
    const sameIcao = packages.filter(
      (p) => p.icao && p.icao.toUpperCase() === target,
    );
    if (sameIcao.length > 0 && addon.developer) {
      exactMatch = sameIcao.find((p) => sameCreator(p.creator, addon.developer));
    }
    if (!exactMatch) {
      // Fallback by normalized title — useful when the installed package's
      // manifest doesn't expose a parseable creator. BUT:
      // if both sides have a developer and they are DIFFERENT, it is NOT a
      // match. The bug reported by the user: they had ACO Design Studio's RCTP
      // v1.2.0 installed, and the card of Double T's RCTP in the catalog
      // showed as "Installed" only because normalizeTitle(ACO) === normalizeTitle(Double T).
      // Asymmetry: if the devs exist and differ → different
      // products for the same airport.
      const addonNorm = normalizeTitle(addon.name);
      exactMatch = sameIcao.find((p) => {
        if (normalizeTitle(p.title) !== addonNorm) return false;
        if (
          addon.developer &&
          p.creator &&
          !sameCreator(p.creator, addon.developer)
        ) {
          return false;
        }
        return true;
      });
    }
  }

  // Path B — creator + (title substring OR shared aircraft
  // model). The model match covers the case "iniBuilds –
  // Airbus A350" in the catalog vs "iniBuilds A350-900" in the manifest:
  // the creator matches by substring (iniBuilds ⊂ iniBuilds Limited)
  // and both contain the A350 model.
  //
  // **Asymmetric anti-category filter** (v0.1.10, same principle
  // as the SQL in compute_available): if the catalog addon is
  // of another "category" (livery, sound, preset, paint, mod, pack)
  // but the installed package is NOT, it does NOT match — a base
  // aircraft isn't "updated" with a livery pack. Bug reported
  // by the user: they had the base PMDG 737-800 and it showed as UPDATE
  // available "Boeing 737-700/800/900 Liveries by PMDG".
  if (!exactMatch && addon.developer) {
    exactMatch = packages.find((p) => {
      if (!sameCreator(p.creator, addon.developer)) return false;
      const a = addon.name.toLowerCase();
      const b = p.title.toLowerCase();
      const titlesOverlap =
        a.includes(b) ||
        b.includes(a) ||
        shareAircraftModel(addon.name, p.title);
      if (!titlesOverlap) return false;
      // Asymmetry: a (catalog) contains a category, b (installed) doesn't → reject.
      if (isCategoryAddonName(a) && !isCategoryAddonName(b)) return false;
      return true;
    });
  }

  // **There is no Path C for AIRCRAFT/livery.** Before we tried to
  // detect by model only (without creator) for Simplaza — but that
  // gave massive false positives: searching "737" marked as installed
  // all the 737 addons (FS2Crew SOP, MSFS Wear, repaints…)
  // because the user had the base PMDG 737-800. The heuristic by
  // model without creator is inherently ambiguous: two different
  // products can be for the same aircraft.
  //
  // **(v3.7.0 fix O1) Path D — SCENERY with a unique ICAO**:
  // if the addon is for an airport (has an ICAO) and the user has
  // **exactly ONE** package with that ICAO in Community, we mark it
  // as installed even if the catalog doesn't expose a parseable developer
  // (KATL Imagine Simulation case: the catalog returned addon.developer
  // null and a long title, Paths A/B failed). The false-positive
  // risk is low: pilots rarely have 2 sceneries of the same
  // airport installed at the same time. If they have 2+, the
  // strict match remains active (multi-ICAO ones are handled in Path A).
  if (!exactMatch && addon.icao) {
    const target = addon.icao.toUpperCase();
    const sameIcao = packages.filter(
      (p) => p.icao && p.icao.toUpperCase() === target,
    );
    if (sameIcao.length === 1) {
      const only = sameIcao[0];
      // (v5.0.0) SHIELDING by creator: Path D existed for the case of a
      // catalog WITHOUT a parseable developer. But if the catalog DOES
      // declare a developer and it does NOT match the installed package's,
      // it is ANOTHER product for the same airport — we don't mark it. Reported
      // bug: with Aerosoft ENGM installed, the Orbx and
      // JustSim listings (same ICAO) showed as "Installed/Update".
      const devConflict =
        !!addon.developer &&
        !!only.creator &&
        !sameCreator(only.creator, addon.developer);
      if (!devConflict) {
        exactMatch = only;
      }
    }
  }

  return exactMatch;
}

/** (05/11) Is it from that developer? By the manifest or by the house in the
 *  folder name, which don't always coincide. */
export function isFromDeveloper(pkg: CommunityPackage, developer: string): boolean {
  const dev = canonDev(developer);
  return sameCreator(pkg.creator, developer) || (!!dev && canonDev(pkg.folderName).startsWith(dev));
}

/** (04/11) Is this catalog listing the addon installed in `pkg`? The rule
 *  above, and also the house in the folder name: the manifest
 *  sometimes signs another (LIMESIM in Aerosoft's EDDB, WSM in WingSim's SKBO). */
export function isSameAddon(addon: Addon, pkg: CommunityPackage): boolean {
  if (findInstalled(addon, [pkg])) return true;
  const dev = canonDev(addon.developer);
  return (
    !!dev &&
    !!addon.icao &&
    addon.icao.toUpperCase() === pkg.icao?.toUpperCase() &&
    canonDev(pkg.folderName).startsWith(dev)
  );
}

/** A row of the Reinstall list: a listing with its sorted links. */
export interface ReinstallChoice {
  addon: Addon;
  methods: DownloadMethod[];
}

const METHOD_ORDER: Record<string, number> = { torrent: 0, mirror: 1, direct: 2 };

/** (04/11) What Reinstall offers: `own` is this very addon and `others` is everything else
 *  the search brought. One row per product and simulator, with its highest
 *  version in each source. Before, a single row per source came out, and in CYOW Roman
 *  Design v1.4.0 covered Simaddons v1.0.1, which didn't even appear. */
export function reinstallChoices(
  matches: Addon[],
  pkg: CommunityPackage,
): { own: ReinstallChoice[]; others: ReinstallChoice[] } {
  const newest = new Map<string, Addon>();
  for (const a of matches) {
    if (a.downloadMethods.length === 0) continue;
    const key = [a.source, canonDev(a.developer), normalizeTitle(a.name), a.simulator].join("|");
    const prev = newest.get(key);
    if (!prev || (a.version && (!prev.version || isNewer(a.version, prev.version)))) {
      newest.set(key, a);
    }
  }
  const choices = [...newest.values()].map((addon) => ({
    addon,
    methods: [...addon.downloadMethods].sort(
      (x, y) => (METHOD_ORDER[x.kind] ?? 9) - (METHOD_ORDER[y.kind] ?? 9),
    ),
  }));
  return {
    own: choices.filter((c) => isSameAddon(c.addon, pkg)),
    others: choices.filter((c) => !isSameAddon(c.addon, pkg)),
  };
}
