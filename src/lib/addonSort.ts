import type { CommunityPackage } from "./types";

/** (04/11) Stage 9 — order of Installed and of the Scenery Map. */
export type AddonSort = "name" | "updated" | "rating";

export const ADDON_SORTS: AddonSort[] = ["name", "updated", "rating"];

const label = (p: CommunityPackage) => p.airportName ?? p.title;
const byName = (a: CommunityPackage, b: CommunityPackage) => label(a).localeCompare(label(b));

/** Newest and best rated first; whatever has no data, last. */
export function compareAddons(sort: AddonSort): (a: CommunityPackage, b: CommunityPackage) => number {
  if (sort === "updated") return (a, b) => (b.lastUpdate ?? "").localeCompare(a.lastUpdate ?? "") || byName(a, b);
  if (sort === "rating") return (a, b) => (b.rating ?? 0) - (a.rating ?? 0) || byName(a, b);
  return byName;
}

export function readSort(key: string): AddonSort {
  try {
    const saved = localStorage.getItem(key);
    return ADDON_SORTS.find((s) => s === saved) ?? "name";
  } catch {
    return "name";
  }
}

export function saveSort(key: string, sort: AddonSort) {
  try {
    localStorage.setItem(key, sort);
  } catch {
    // No storage: the order lives in memory.
  }
}
