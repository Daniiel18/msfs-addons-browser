/**
 * (v5.2.9 / v5.3.0) Normalizes SimConnect's `ATC TYPE` to display it
 * in the FlightBook, working on MSFS 2020 **and** 2024.
 *
 * - **MSFS 2020**: the `ATC TYPE` SimVar already comes resolved (e.g. "Boeing",
 *   "Airbus") → we return it as is.
 * - **MSFS 2024**: it returns the UNRESOLVED localization token, e.g.
 *   `ATCCOM.ATC_NAME BOEING.0.text` / `ATCCOM.ATC_NAME AIRBUS.0.text`. The
 *   manufacturer is INSIDE the token; we extract it and capitalize it to
 *   show "Boeing"/"Airbus" just like in 2020.
 * - Other placeholders with no useful info → null (the UI falls back to the aircraft title).
 */
export function cleanAtcType(s: string | null | undefined): string | null {
  if (!s) return null;
  const t = s.trim();
  if (!t) return null;

  // MSFS 2024: "ATCCOM.ATC_NAME <MANUFACTURER>.<n>.text" → extracts the manufacturer.
  const m = t.match(/ATC_NAME\s+(.+?)\.\d+\.text\s*$/i);
  if (m) {
    const name = titleCase(m[1].replace(/[._]+/g, " ").trim());
    return name || null;
  }

  // Any other localization token we cannot parse → null.
  const lower = t.toLowerCase();
  if (
    lower.includes("atccom") ||
    lower.endsWith(".text") ||
    lower.startsWith("tt:") ||
    lower.startsWith("$$:")
  ) {
    return null;
  }

  // MSFS 2020 / values already readable → as they are.
  return t;
}

/** "BOEING" → "Boeing", "airbus a320" → "Airbus A320". */
function titleCase(s: string): string {
  return s
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .map((w) => w.charAt(0).toUpperCase() + w.slice(1))
    .join(" ");
}
