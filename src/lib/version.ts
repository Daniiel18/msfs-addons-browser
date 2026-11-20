/**
 * Tolerant semver version comparison. A replica of the backend `updates.rs`
 * helper so that the frontend can decide
 * "is this catalog version newer than the installed one?" without
 * a round-trip to the backend.
 *
 * Rules:
 *   · Accepts `v1.2.3`, `1.2.3`, `1.2`, `1` — pads zeros on the
 *     right until reaching three components.
 *   · Non-numeric tokens are compared lexicographically.
 *   · A tie between components prefers equality.
 *
 * Use this function instead of `localeCompare` directly on strings:
 * `"1.10.0".localeCompare("1.9.0")` returns negative because '1' < '9'
 * when not interpreted as a number — exactly the bug we
 * want to avoid.
 */
export function compareVersions(a: string, b: string): number {
  const pa = parseLenient(a);
  const pb = parseLenient(b);
  if (!pa || !pb) {
    // Without a valid parse we fall back to lexicographic comparison — it is
    // deterministic but not necessarily "correct".
    return a.trim().localeCompare(b.trim());
  }
  // (25/10) All the numbers, not just three: "2026.39.1.16" vs "2026.39.1.9".
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const x = pa[i] ?? 0;
    const y = pb[i] ?? 0;
    if (x !== y) return x - y;
  }
  return 0;
}

/**
 * (25/10) Parity with `align_year` of `updates.rs`. ChasePlane: its manifest
 * says "26.33.5" (two-digit year) and aerohub "2026.39.1.16". If one
 * version starts with a year 20AA and the other with its last two digits (±1
 * for the year change), the short one is rewritten with the full year. A regular
 * major ("10.2.0" versus "2026.01.03") stays far apart and is still of
 * a different format.
 */
function alignYear(a: string, b: string): [string, string] {
  const strip = (s: string) => s.trim().replace(/^v/i, "").trim();
  const sa = strip(a);
  const sb = strip(b);
  const widen = (short: string, long: string): string | null => {
    const ms = short.split(".")[0] ?? "";
    const ml = long.split(".")[0] ?? "";
    if (!/^\d{2}$/.test(ms) || !/^20\d{2}$/.test(ml)) return null;
    const yy = 2000 + parseInt(ms, 10);
    return Math.abs(yy - parseInt(ml, 10)) <= 1 ? `${yy}${short.slice(2)}` : null;
  };
  const wa = widen(sa, sb);
  if (wa) return [wa, sb];
  const wb = widen(sb, sa);
  if (wb) return [sa, wb];
  return [sa, sb];
}

/**
 * **Shape check** (parity with `versions_have_compatible_shape` in the
 * backend's `updates.rs`). Distinguishes "classic" versions (major
 * ≤3 digits, e.g. `1.0.0`) from "date-version" (major ≥4 digits,
 * e.g. `2026.01.03`). If the buckets differ, they are NOT the same
 * version identity — used to avoid the false positive
 * "v1.0.0 → v2026.01.03" reported by the user on the
 * "Boeing 737-800 Liveries" card from Simplaza.
 */
function versionsHaveCompatibleShape(a: string, b: string): boolean {
  const strip = (s: string) => s.trim().replace(/^v/i, "");
  const majorA = strip(a).split(".")[0] ?? "";
  const majorB = strip(b).split(".")[0] ?? "";
  const digitsA = (majorA.match(/\d/g) ?? []).length;
  const digitsB = (majorB.match(/\d/g) ?? []).length;
  // ≤3 digits = "classic", ≥4 = "date/build-number".
  const aIsDate = digitsA >= 4;
  const bIsDate = digitsB >= 4;
  return aIsDate === bIsDate;
}

/**
 * `latest` strictly greater than `installed`. Empty strings
 * return `false` — there is no update if one of the two versions is
 * unknown.
 *
 * Applies a **shape check** before comparing: if the two versions
 * are of incompatible formats (e.g. `1.0.0` vs `2026.01.03`),
 * we return false directly. That avoids the false positive of the
 * "UPDATE v1.0.0 → v2026.01.03" badge on Simplaza cards.
 */
export function isNewer(latest: string | null | undefined, installed: string | null | undefined): boolean {
  if (!latest || !installed) return false;
  if (!latest.trim() || !installed.trim()) return false;
  const [l, i] = alignYear(latest, installed);
  if (!versionsHaveCompatibleShape(l, i)) return false;
  return compareVersions(l, i) > 0;
}

function parseLenient(input: string): number[] | null {
  const s = input.trim().replace(/^v/i, "");
  if (!s) return null;
  const parts = s.split(".").map((p) => p.trim());
  const nums: number[] = [];
  for (const part of parts) {
    // We take the component's leading digits — `1.6.5-beta`
    // is treated as `1.6.5`, enough for update detection.
    const m = part.match(/^(\d+)/);
    if (!m) return null;
    nums.push(parseInt(m[1], 10));
  }
  while (nums.length < 3) nums.push(0);
  return nums;
}
