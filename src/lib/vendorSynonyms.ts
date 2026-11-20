/**
 * (v4.33.0) Vendor synonyms for addon search. The user
 * types "fenix" but the folders/manifests use "fnx"; "flybywire"
 * vs "fbw"; etc. Without this, searching "fenix" only matches the base aircraft
 * (title "Fenix Airbus A320") and NOT its liveries (folder
 * "fnx-aircraft-320-…"). Shared by the grid (AddonsView) and the
 * Link Map.
 */
const VENDOR_SYNONYMS: Record<string, string[]> = {
  fenix: ["fnx"],
  fnx: ["fenix"],
  flybywire: ["fbw"],
  fbw: ["flybywire"],
  inibuilds: ["ini"],
  headwind: ["hdw", "headwindsim"],
  headwindsim: ["headwind"],
  aerosoft: ["asobo-aerosoft"],
  leonardo: ["fly-the-maddog", "maddog"],
  maddog: ["fly-the-maddog", "leonardo"],
};

/** Returns the original query + its vendor equivalents. */
export function expandVendorQuery(q: string): string[] {
  if (!q) return [q];
  const out = new Set([q]);
  for (const [k, syns] of Object.entries(VENDOR_SYNONYMS)) {
    if (q.includes(k)) syns.forEach((s) => out.add(q.replace(k, s)));
  }
  return [...out];
}
