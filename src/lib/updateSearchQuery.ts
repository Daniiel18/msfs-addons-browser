/**
 * Derives a reasonable search query from an available
 * update. The AIRCRAFT branch of the SQL in `catalog_versions_for_community`
 * emits `icao = ""` for non-SCENERY packages (aircraft, liveries, sounds),
 * so using `u.icao` directly as the query produces `search("",
 * source)` → 0 results ("No results for """).
 *
 * Heuristic:
 *   1. If `icao` looks like a real ICAO (exactly 4 ASCII letters),
 *      we use it as is — the catalogs support it well.
 *   2. Otherwise, we pull a keyword from the title: first pair of
 *      alphanumeric tokens ≥ 3 chars, ignoring generic words like
 *      "the" / "and" / "pack" / "for".
 *   3. If for some reason we extract nothing, we return the full
 *      trimmed title — worse than a keyword but better than empty.
 *
 * Used by `NotificationsBell` and `UpdateWizard` to avoid running
 * empty searches that confuse the user.
 */
const GENERIC_STOPWORDS = new Set([
  "the",
  "and",
  "for",
  "with",
  "pack",
  "from",
  "this",
  "that",
  "msfs",
  "scenery",
  "airport",
  "aircraft",
  "livery",
  "liveries",
]);

export function looksLikeIcao(s: string): boolean {
  return /^[a-z]{4}$/i.test(s.trim());
}

export function deriveUpdateSearchQuery(icao: string, title: string): string {
  const i = (icao ?? "").trim();
  if (looksLikeIcao(i)) return i;
  const t = (title ?? "").trim();
  if (!t) return "";

  const tokens = t
    .split(/[\s\-_/]+/)
    .map((w) => w.replace(/[^A-Za-z0-9]/g, ""))
    .filter((w) => w.length >= 3 && !GENERIC_STOPWORDS.has(w.toLowerCase()));

  // Primeros dos tokens significativos — suele bastar para
  // discriminar (ej. "iniBuilds A350" o "Fenix A320").
  const picked = tokens.slice(0, 2).join(" ").trim();
  return picked || t;
}
