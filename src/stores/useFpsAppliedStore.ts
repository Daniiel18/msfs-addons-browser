import { create } from "zustand";

/**
 * (v6.2.25) Remembers which FPS optimizations (option ids) you had APPLIED
 * per scenery (folderName). When an update reinstalls the scenery and wipes the
 * renamed .bgl files, this memory lets us offer "restore as it was"
 * in one click: the .bgl goes back to default on reinstall but SimFleet knows what
 * you had set.
 *
 * Source of truth: it is synced on every config read that shows
 * applied options, and on every user toggle. It is NOT overwritten with "0
 * applied" (which is exactly the post-update state), so the memory is not lost.
 */

const KEY = "simfleet.fps.applied.v1";

type AppliedMap = Record<string, string[]>; // folderName → applied option ids

function load(): AppliedMap {
  try {
    const raw = localStorage.getItem(KEY);
    return raw ? (JSON.parse(raw) as AppliedMap) : {};
  } catch {
    return {};
  }
}

function persist(map: AppliedMap) {
  try {
    localStorage.setItem(KEY, JSON.stringify(map));
  } catch {
    /* ignore */
  }
}

interface FpsAppliedState {
  applied: AppliedMap;
  get: (folder: string) => string[];
  /** Syncs the applied set from a freshly read/toggled config. It only
   *  overwrites if there is ≥1 applied (avoids wiping the memory after an update). */
  syncFromConfig: (folder: string, appliedIds: string[]) => void;
}

export const useFpsAppliedStore = create<FpsAppliedState>((set, get) => ({
  applied: load(),
  get: (folder) => get().applied[folder] ?? [],
  syncFromConfig: (folder, appliedIds) => {
    set((s) => {
      // If the scenery has just been reinstalled (0 applied) we keep the
      // previous memory so we can offer to restore.
      if (appliedIds.length === 0 && (s.applied[folder]?.length ?? 0) > 0) {
        return s;
      }
      const next = { ...s.applied, [folder]: appliedIds };
      persist(next);
      return { applied: next };
    });
  },
}));
