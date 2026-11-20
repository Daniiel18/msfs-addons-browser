import { create } from "zustand";
import { api } from "../lib/tauri";

/**
 * (v5.0.0) Store of the "optimizable" state of sceneries: which
 * airports have optional objects that can be turned off (cars, passengers,
 * GSE, clutter…) and therefore can show the gear badge + open the
 * performance modal.
 *
 * It is filled on demand with `ensure(items)` from the views that list
 * airports (Map, Addons/Link Map). The scan is done in the backend
 * (`perf_list_optimizable`, which looks at the `installPath`), so it also covers
 * LOCAL sceneries that the user will never download
 * again. It caches by `folderName` so it does not re-scan what it has already seen.
 */
interface PerfState {
  /** folderName → true if it has optional objects. */
  optimizable: Set<string>;
  /** folderName entries already scanned (with or without options) — avoids re-scanning. */
  scanned: Set<string>;
  scanning: boolean;
  /** Scans the ones missing from the given list and updates the set. */
  ensure: (items: { folderName: string; installPath: string }[]) => Promise<void>;
  /** (v5.0.0) Bulk scanner: downloads the "Optional Configuration" note from
   *  SceneryAddons for all the airports and marks the ones that have it.
   *  Returns how many ended up optimizable and how many were tried. */
  scanAllFromSource: (
    items: {
      folderName: string;
      installPath: string;
      icao: string | null;
      creator: string | null;
    }[],
  ) => Promise<{ found: number; total: number }>;
  /** Marks one as optimizable (e.g. after opening the modal and finding
   *  options via SceneryAddons). */
  markOptimizable: (folderName: string) => void;
}

export const usePerfStore = create<PerfState>((set, get) => ({
  optimizable: new Set<string>(),
  scanned: new Set<string>(),
  scanning: false,
  async ensure(items) {
    const { scanned } = get();
    const pending = items.filter(
      (it) => it.folderName && it.installPath && !scanned.has(it.folderName),
    );
    if (pending.length === 0) return;
    set({ scanning: true });
    try {
      const hits = await api.perfListOptimizable(
        pending.map((it) => ({
          folderName: it.folderName,
          installPath: it.installPath,
        })),
      );
      set((s) => {
        const optimizable = new Set(s.optimizable);
        for (const f of hits) optimizable.add(f);
        const nextScanned = new Set(s.scanned);
        for (const it of pending) nextScanned.add(it.folderName);
        return { optimizable, scanned: nextScanned, scanning: false };
      });
    } catch (e) {
      console.warn("perfListOptimizable failed:", e);
      set({ scanning: false });
    }
  },
  async scanAllFromSource(items) {
    const list = items.filter((it) => it.folderName && it.installPath);
    if (list.length === 0) return { found: 0, total: 0 };
    set({ scanning: true });
    try {
      const hits = await api.perfScanAllFromSource(list);
      set((s) => {
        const optimizable = new Set(s.optimizable);
        for (const f of hits) optimizable.add(f);
        const scanned = new Set(s.scanned);
        for (const it of list) scanned.add(it.folderName);
        return { optimizable, scanned, scanning: false };
      });
      return { found: hits.length, total: list.length };
    } catch (e) {
      console.warn("perfScanAllFromSource failed:", e);
      set({ scanning: false });
      return { found: 0, total: list.length };
    }
  },
  markOptimizable(folderName) {
    set((s) => {
      if (s.optimizable.has(folderName)) return s;
      const optimizable = new Set(s.optimizable);
      optimizable.add(folderName);
      const scanned = new Set(s.scanned);
      scanned.add(folderName);
      return { optimizable, scanned };
    });
  },
}));
