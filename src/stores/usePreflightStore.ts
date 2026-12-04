import { create } from "zustand";
import type { LaunchPrep } from "../lib/preflight";

/**
 * (v6.2.34) State of the "Ready to fly?" pre-flight.
 *
 * · `open`: the modal is shown at App level (so it can be auto-opened when
 *   detecting the day's OFP from any screen).
 * · `bypass`: ICAOs marked as "I'll use the default scenery";
 *   persisted, so that item is not flagged as pending again.
 * · `lastAlertedOfp`: id of the last OFP for which the alert + focus
 *   fired, persisted so the same plan's notice is not repeated.
 */

const BYPASS_KEY = "simfleet.preflight.bypass.v1";
const ALERTED_KEY = "simfleet.preflight.alerted_ofp.v1";

function loadBypass(): Record<string, boolean> {
  try {
    const raw = localStorage.getItem(BYPASS_KEY);
    return raw ? (JSON.parse(raw) as Record<string, boolean>) : {};
  } catch {
    return {};
  }
}
function persistBypass(map: Record<string, boolean>) {
  try {
    localStorage.setItem(BYPASS_KEY, JSON.stringify(map));
  } catch {
    /* ignore */
  }
}

interface PreflightState {
  open: boolean;
  bypass: Record<string, boolean>;
  lastAlertedOfp: string | null;
  setOpen: (v: boolean) => void;
  setBypass: (icao: string, val: boolean) => void;
  setLastAlertedOfp: (id: string) => void;
  /** (04/12) What Launch has to do first, kept up to date by PreflightHost. */
  launchPrep: LaunchPrep;
  setLaunchPrep: (p: LaunchPrep) => void;
}

export const usePreflightStore = create<PreflightState>((set) => ({
  open: false,
  bypass: loadBypass(),
  lastAlertedOfp: (() => {
    try {
      return localStorage.getItem(ALERTED_KEY);
    } catch {
      return null;
    }
  })(),
  setOpen: (v) => set({ open: v }),
  launchPrep: {},
  setLaunchPrep: (p) => set({ launchPrep: p }),
  setBypass: (icao, val) =>
    set((s) => {
      const next = { ...s.bypass, [icao.toUpperCase()]: val };
      if (!val) delete next[icao.toUpperCase()];
      persistBypass(next);
      return { bypass: next };
    }),
  setLastAlertedOfp: (id) => {
    try {
      localStorage.setItem(ALERTED_KEY, id);
    } catch {
      /* ignore */
    }
    set({ lastAlertedOfp: id });
  },
}));
