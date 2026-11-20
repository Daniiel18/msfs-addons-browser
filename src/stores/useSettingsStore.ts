import { create } from "zustand";
import type { AppSettings } from "../lib/types";
import { api } from "../lib/tauri";
import { persistLocale, setActiveLocale } from "../lib/i18n";
import {
  loadStoredUnitPrefs,
  persistUnitPrefs,
  IMPERIAL_PREFS,
  METRIC_PREFS,
  type UnitPrefs,
} from "../lib/unitsStorage";

/** (v3.39.0 #3) Unit fields in `AppSettings` (store key). */
type UnitField =
  | "unitWeight"
  | "unitAltitude"
  | "unitSpeed"
  | "unitVs"
  | "unitDistance"
  | "unitPressure"
  | "tempUnit";

/** Extracts the `UnitPrefs` (short form) from the settings object. */
function prefsOf(s: {
  unitWeight: string;
  unitAltitude: string;
  unitSpeed: string;
  unitVs: string;
  unitDistance: string;
  unitPressure: string;
  tempUnit: string;
}): UnitPrefs {
  return {
    weight: s.unitWeight as UnitPrefs["weight"],
    altitude: s.unitAltitude as UnitPrefs["altitude"],
    speed: s.unitSpeed as UnitPrefs["speed"],
    vs: s.unitVs as UnitPrefs["vs"],
    distance: s.unitDistance as UnitPrefs["distance"],
    pressure: s.unitPressure as UnitPrefs["pressure"],
    temp: s.tempUnit as UnitPrefs["temp"],
  };
}

/** Converts `UnitPrefs` → the unit fields of `AppSettings`. */
function unitFields(p: UnitPrefs) {
  return {
    unitWeight: p.weight,
    unitAltitude: p.altitude,
    unitSpeed: p.speed,
    unitVs: p.vs,
    unitDistance: p.distance,
    unitPressure: p.pressure,
    tempUnit: p.temp,
  };
}

/**
 * App settings — persisted preferences + autostart with
 * Windows. The source of truth is the backend (`settings` table +
 * Windows registry for autostart). This store is only a cache
 * so the UI is reactive.
 *
 * Update pattern:
 *   1. Component calls `update({ key: value })`.
 *   2. The store does an optimistic setState.
 *   3. Backend persists; if it fails, we revert and leave `lastError`.
 */
interface SettingsState {
  loaded: boolean;
  settings: AppSettings;
  lastError: string | null;

  bootstrap: () => Promise<void>;
  setBoolean: (
    key:
      | "showSimconnectLines"
      | "checkUpdatesOnStart"
      | "desktopNotices"
      | "discordRpcEnabled",
    value: boolean,
  ) => Promise<void>;
  setLanguage: (lang: "auto" | "es" | "en") => Promise<void>;
  setUnitPref: (field: UnitField, value: string) => Promise<void>;
  applyUnitPreset: (preset: "imperial" | "metric") => Promise<void>;
  setAutostart: (enabled: boolean) => Promise<void>;
  setMinimizeToTray: (enabled: boolean) => Promise<void>;
  setOnboardingCompleted: (done: boolean) => Promise<void>;
  /** (v5.1.0) Sets the active MSFS version. Does NOT restart: the caller
   *  decides whether to ask for confirmation + reload to reapply everything. */
  setSimVersion: (v: "msfs2020" | "msfs2024") => Promise<void>;
  /** (v7) Application ID de Discord (Rich Presence). */
  setDiscordAppId: (id: string) => Promise<void>;
  clearCaches: () => Promise<number>;
  resetSettings: () => Promise<number>;
}

const DEFAULTS: AppSettings = {
  showSimconnectLines: true,
  checkUpdatesOnStart: true,
  minimizeToTray: false,
  desktopNotices: true,
  onboardingCompleted: false,
  theme: "dark",
  language: "auto",
  unitWeight: "lb",
  unitAltitude: "ft",
  unitSpeed: "kt",
  unitVs: "fpm",
  unitDistance: "nm",
  unitPressure: "inHg",
  tempUnit: "C",
  autostartEnabled: false,
  simbriefPilotId: null,
  communityPath: null,
  logsPath: null,
  appDataPath: null,
  simVersion: "",
  vsSupabaseUrl: "",
  vsSupabaseKey: "",
  discordRpcEnabled: false,
  discordAppId: "",
};

const KEY_MAP: Record<string, string> = {
  showSimconnectLines: "pref_show_simconnect_lines",
  checkUpdatesOnStart: "pref_check_updates_on_start",
  minimizeToTray: "pref_minimize_to_tray",
  desktopNotices: "pref_desktop_notices",
  onboardingCompleted: "pref_onboarding_completed",
  language: "pref_language",
  unitWeight: "pref_unit_weight",
  unitAltitude: "pref_unit_altitude",
  unitSpeed: "pref_unit_speed",
  unitVs: "pref_unit_vs",
  unitDistance: "pref_unit_distance",
  unitPressure: "pref_unit_pressure",
  tempUnit: "pref_temp_unit",
  discordRpcEnabled: "pref_discord_rpc_enabled",
};

export const useSettingsStore = create<SettingsState>((set, get) => ({
  loaded: false,
  // (v3.28.0 P7.11) We seed units from localStorage so the
  // cold start paints in the correct system BEFORE the DB's async
  // bootstrap (same pattern as the language with preloadLocale).
  settings: {
    ...DEFAULTS,
    ...unitFields(loadStoredUnitPrefs()),
  },
  lastError: null,

  async bootstrap() {
    try {
      const s = await api.getAppSettings();
      set({ settings: s, loaded: true });
      // (v3.4.0) The source of truth for the language is the DB. After
      // bootstrapping we mirror the value to localStorage and to the
      // i18n module — so a later cold start of the app starts with the
      // correct language WITHOUT waiting for the bootstrap. It also covers the
      // case "cloud sync brought down preferences from another PC with another
      // language" — the DB changes, this mirror reflects it.
      const lang = (s.language ?? "auto") as "auto" | "es" | "en";
      persistLocale(lang);
      const resolved = setActiveLocale(lang);
      // (v7.1) Pushes the resolved locale to the backend so its user-facing
      // messages (errors, DownloadJob, events) come out in that language.
      void api.setBackendLocale(resolved).catch(() => {});
      // (v3.28.0 P7.11) Mirror of units to localStorage — the DB is the
      // source of truth; this syncs the cold start and the case of
      // cloud sync bringing down prefs from another PC.
      persistUnitPrefs(prefsOf(s));
    } catch (e) {
      console.warn("settings bootstrap failed:", e);
      // Even on error we mark `loaded:true` so the UI doesn't
      // block — we'll use the defaults.
      set({ loaded: true, lastError: String(e) });
    }
  },

  async setBoolean(field, value) {
    const prev = get().settings;
    set({ settings: { ...prev, [field]: value } });
    const dbKey = KEY_MAP[field];
    try {
      await api.setAppSetting(dbKey, value ? "1" : "0");
    } catch (e) {
      // Revertir y reportar.
      set({ settings: prev, lastError: String(e) });
    }
  },

  async setLanguage(lang) {
    // (v3.1.3) Write-first, then update store. Before it was an optimistic
    // update + write — if the write was slow, a component reading
    // state saw it as "es" but the DB still had "auto".
    // After restart, bootstrap read the DB ("auto") and reverted. Reported
    // bug: "it goes back to the previous state".
    //
    // (v3.4.0) After persisting to the DB we mirror to localStorage. Without
    // this the next cold start reads `preloadLocale()` with the
    // old value and the shell started in the previous language for
    // a frame (same bug the user reported "it doesn't translate anything
    // on changing"). We also call `setActiveLocale` so the
    // `t()` calls that run before the restart modal already return
    // strings of the new language.
    try {
      await api.setAppSetting(KEY_MAP.language, lang);
      persistLocale(lang);
      const resolved = setActiveLocale(lang);
      void api.setBackendLocale(resolved).catch(() => {});
      const prev = get().settings;
      set({ settings: { ...prev, language: lang } });
      console.info(`[settings] language persisted: ${lang}`);
    } catch (e) {
      console.warn("setLanguage failed:", e);
      set({ lastError: String(e) });
      throw e;
    }
  },

  async setUnitPref(field, value) {
    // (v3.39.0 #3) Optimistic + persist + mirror. Reactive: the
    // components that use `useUnits()` re-render instantly.
    const prev = get().settings;
    const next = { ...prev, [field]: value };
    set({ settings: next });
    persistUnitPrefs(prefsOf(next));
    try {
      await api.setAppSetting(KEY_MAP[field], value);
    } catch (e) {
      set({ settings: prev, lastError: String(e) });
      persistUnitPrefs(prefsOf(prev));
    }
  },

  async applyUnitPreset(preset) {
    // (v3.39.0 #3) Shortcut: fills in the 6 quantities (not temperature)
    // from an Imperial/Metric preset in a single pass.
    const prev = get().settings;
    const base = preset === "metric" ? METRIC_PREFS : IMPERIAL_PREFS;
    const next = {
      ...prev,
      unitWeight: base.weight,
      unitAltitude: base.altitude,
      unitSpeed: base.speed,
      unitVs: base.vs,
      unitDistance: base.distance,
      unitPressure: base.pressure,
    };
    set({ settings: next });
    persistUnitPrefs(prefsOf(next));
    try {
      await Promise.all([
        api.setAppSetting("pref_unit_weight", base.weight),
        api.setAppSetting("pref_unit_altitude", base.altitude),
        api.setAppSetting("pref_unit_speed", base.speed),
        api.setAppSetting("pref_unit_vs", base.vs),
        api.setAppSetting("pref_unit_distance", base.distance),
        api.setAppSetting("pref_unit_pressure", base.pressure),
      ]);
    } catch (e) {
      set({ settings: prev, lastError: String(e) });
      persistUnitPrefs(prefsOf(prev));
    }
  },

  async setAutostart(enabled) {
    const prev = get().settings;
    set({ settings: { ...prev, autostartEnabled: enabled } });
    try {
      const actual = await api.setAutostart(enabled);
      // The plugin returns the real state after the toggle — it may
      // have rejected due to permissions. We reflect it.
      set({ settings: { ...get().settings, autostartEnabled: actual } });
    } catch (e) {
      set({ settings: prev, lastError: String(e) });
    }
  },

  async setMinimizeToTray(enabled) {
    const prev = get().settings;
    set({ settings: { ...prev, minimizeToTray: enabled } });
    try {
      await api.setAppSetting(KEY_MAP.minimizeToTray, enabled ? "1" : "0");
    } catch (e) {
      set({ settings: prev, lastError: String(e) });
    }
  },

  async setOnboardingCompleted(done) {
    const prev = get().settings;
    set({ settings: { ...prev, onboardingCompleted: done } });
    try {
      await api.setAppSetting(KEY_MAP.onboardingCompleted, done ? "1" : "0");
    } catch (e) {
      set({ settings: prev, lastError: String(e) });
    }
  },

  async setSimVersion(v) {
    // Write-first (like the language) so an immediate restart reads the
    // correct value from the DB. The caller reloads the app to reapply.
    try {
      await api.setAppSetting("pref_sim_version", v);
      const prev = get().settings;
      set({ settings: { ...prev, simVersion: v } });
    } catch (e) {
      set({ lastError: String(e) });
      throw e;
    }
  },

  async setDiscordAppId(id) {
    const prev = get().settings;
    set({ settings: { ...prev, discordAppId: id } });
    try {
      await api.setAppSetting("discord_app_id", id);
    } catch (e) {
      set({ settings: prev, lastError: String(e) });
    }
  },

  async clearCaches() {
    try {
      return await api.clearCaches();
    } catch (e) {
      set({ lastError: String(e) });
      throw e;
    }
  },

  async resetSettings() {
    try {
      const n = await api.resetSettings();
      // We reload from the backend to reflect the defaults — more
      // robust than rebuilding here.
      await get().bootstrap();
      return n;
    } catch (e) {
      set({ lastError: String(e) });
      throw e;
    }
  },
}));
