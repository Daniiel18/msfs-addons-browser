/**
 * (v3.4.0 → v3.5.0) Centralized i18n system.
 *
 * Architecture:
 *   · Dictionaries **in JSON files** — `i18n/es.json` and `i18n/en.json`.
 *     Imported with Vite/TS magic for `resolveJsonModule`,
 *     emitted as an object literal in the bundle.
 *   · `t(key, args?)` does a lookup in the active language's dict; falls
 *     back to EN; if that does not exist either, it returns the raw key.
 *   · The active language lives in `useSettingsStore.settings.language`
 *     (persisted in SQLite). **Default `"auto"`** → resolves against
 *     `navigator.language` (OS locale in Tauri 2).
 *   · **(v3.4.0) `preloadLocale()` reads `localStorage["simfleet.locale"]`
 *     BEFORE the first render** — without this the shell mounted in EN
 *     because the DB bootstrap is async and `setActiveLocale` ran
 *     after the first paint. The store mirrors on save / on
 *     bootstrap via `persistLocale()`.
 *   · A manual language change persists to DB + localStorage and triggers
 *     a "restart to apply" modal — we do not re-render
 *     hot because `t()` calls happen at render time and
 *     we avoid forcing a reactive reload of the whole app.
 *
 * v3.5.0: the refactor to JSON makes future translations easier (a
 * third party can edit JSON without touching TypeScript) and separates the
 * data from the runtime code — a string change no longer requires
 * recompiling t()'s logic.
 */

import esDict from "./i18n/es.json";
import enDict from "./i18n/en.json";

export type Locale = "es" | "en";
export type LocaleSetting = Locale | "auto";

/** localStorage key used by preloadLocale / persistLocale. */
const LS_KEY = "simfleet.locale";

const DICTIONARIES: Record<Locale, Record<string, string>> = {
  es: esDict as Record<string, string>,
  en: enDict as Record<string, string>,
};

/** Resolves `"auto"` against `navigator.language` ("es-ES" → "es",
 *  "en-US" → "en", anything else → "en"). */
export function resolveLocale(setting: LocaleSetting): Locale {
  if (setting === "es" || setting === "en") return setting;
  if (typeof navigator !== "undefined") {
    const lang = navigator.language.toLowerCase();
    if (lang.startsWith("es")) return "es";
  }
  return "en";
}

let currentLocale: Locale = "en";

export function setActiveLocale(setting: LocaleSetting): Locale {
  currentLocale = resolveLocale(setting);
  return currentLocale;
}

export function getActiveLocale(): Locale {
  return currentLocale;
}

/** BCP 47 tag of the app's language, for dates (`toLocaleDateString`).
 *  Numbers keep the app's own grouping ("41,000") with "en-US". */
export function intlLocale(): string {
  return currentLocale === "es" ? "es-ES" : "en-US";
}

/**
 * (v3.4.0) SYNCHRONOUS locale loading before the first render.
 *
 * Called from `main.tsx` right before `ReactDOM.createRoot`.
 * Reads `localStorage[LS_KEY]` — written by `persistLocale()` every
 * time the user changes language (also in the store's bootstrap). If there is no
 * stored value, it falls back to `"auto"` and resolves
 * against `navigator.language`.
 *
 * **Why localStorage and not the DB:** Tauri's DB is async; by the
 * time React renders for the first time the bootstrap
 * has not finished. With localStorage we have a synchronous read and
 * the whole shell (tabs, splash) already starts in the correct language.
 */
export function preloadLocale(): Locale {
  let stored: string | null = null;
  try {
    stored =
      typeof localStorage !== "undefined" ? localStorage.getItem(LS_KEY) : null;
  } catch {
    // SecurityError en algunos contextos (iframe sandbox, etc).
    stored = null;
  }
  const setting: LocaleSetting =
    stored === "es" || stored === "en" || stored === "auto" ? stored : "auto";
  return setActiveLocale(setting);
}

/**
 * (v3.4.0) Mirrors the language setting to localStorage. Called by
 * the store every time `setLanguage()` runs and at the end of the
 * bootstrap (so it reflects what the DB has stored, in
 * case the user installs on another PC with cloud sync).
 */
export function persistLocale(setting: LocaleSetting): void {
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(LS_KEY, setting);
    }
  } catch {
    // Ignore — the user will keep seeing the locale resolved in memory
    // until the restart. The DB is still the source of truth.
  }
}

/** Lookup with EN → key fallback. Accepts an optional `args` for
 *  simple `{name}` → value interpolation. */
export function t(key: string, args?: Record<string, string | number>): string {
  const dict = DICTIONARIES[currentLocale] ?? DICTIONARIES.en;
  let value = dict[key] ?? DICTIONARIES.en[key] ?? key;
  if (args) {
    for (const [k, v] of Object.entries(args)) {
      value = value.replace(`{${k}}`, String(v));
    }
  }
  return value;
}
