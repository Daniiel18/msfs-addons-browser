import { create } from "zustand";
import { api, isTauri, type MaintAlert } from "../lib/tauri";

/**
 * (v6.2.19) Maintenance alerts for the bell: aircraft with some
 * component >=75% worn. They are refreshed at startup and every time the
 * flight log changes (you landed → wear went up).
 *
 * Dismissals: by registration+component in localStorage, saving the wear
 * at dismissal; the alert REAPPEARS if the wear rises >=5 more points (or if
 * the user does the service and the component starts accumulating again).
 */

const DISMISS_KEY = "simfleet.maint.dismissed.v1";

type DismissMap = Record<string, number>; // "REG|component" -> wearPct al descartar

function loadDismissed(): DismissMap {
  try {
    const raw = localStorage.getItem(DISMISS_KEY);
    return raw ? (JSON.parse(raw) as DismissMap) : {};
  } catch {
    return {};
  }
}

function saveDismissed(map: DismissMap) {
  try {
    localStorage.setItem(DISMISS_KEY, JSON.stringify(map));
  } catch {
    /* ignore */
  }
}

function alertKey(a: MaintAlert): string {
  return `${a.registration.toUpperCase()}|${a.component}`;
}

interface MaintAlertsState {
  alerts: MaintAlert[];
  dismissed: DismissMap;
  /** Visible alerts (not dismissed, or whose wear grew after dismissal). */
  visible: () => MaintAlert[];
  refresh: () => Promise<void>;
  dismiss: (a: MaintAlert) => void;
  /** (8.4.x) Dismisses all the maintenance/Tech Log notices at once. */
  dismissAll: (list: MaintAlert[]) => void;
  /** Starts the cycle: initial fetch + re-fetch on every flight log change. */
  start: () => void;
}

let started = false;

export const useMaintAlertsStore = create<MaintAlertsState>((set, get) => ({
  alerts: [],
  dismissed: loadDismissed(),

  visible: () => {
    const { alerts, dismissed } = get();
    return alerts.filter((a) => {
      const at = dismissed[alertKey(a)];
      return at == null || a.wearPct >= at + 5;
    });
  },

  refresh: async () => {
    try {
      const alerts = await api.maintenanceAlerts();
      set({ alerts });
    } catch (e) {
      console.warn("maintenanceAlerts failed:", e);
    }
  },

  dismiss: (a) => {
    const next = { ...get().dismissed, [alertKey(a)]: a.wearPct };
    set({ dismissed: next });
    saveDismissed(next);
  },

  dismissAll: (list) => {
    const next = { ...get().dismissed };
    for (const a of list) next[alertKey(a)] = a.wearPct;
    set({ dismissed: next });
    saveDismissed(next);
  },

  start: () => {
    if (started) return;
    started = true;
    void get().refresh();
    if (!isTauri) return;
    void import("@tauri-apps/api/event").then(({ listen }) => {
      void listen("flightlog://changed", () => void get().refresh());
      // (19/10) The notices come from the Tech Log (SimFleet and Fenix/PMDG).
      void listen("mx://changed", () => void get().refresh());
      void listen("techlog://changed", () => void get().refresh());
    });
  },
}));
