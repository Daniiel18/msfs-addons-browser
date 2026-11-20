/**
 * (v7.4.2) TEST ENVIRONMENT — frontend side.
 *
 * The backend (test instance, see `src-tauri/src/test_env.rs`) injects
 * `window.__SIMFLEET_TEST_ENV__ = true` into the webview BEFORE loading the
 * page, so this is known synchronously from the first render — without
 * waiting for an IPC. Important for Live VS: if it started against the real channel
 * even for an instant, the rival would see the test instance.
 *
 * In tests, everything that goes to Supabase uses its own space:
 *   · `<name>_test` tables (`vs_results_test`, `pilot_avatars_test`)
 *   · Realtime channels `simfleet-test-vs-…`
 */

declare global {
  interface Window {
    __SIMFLEET_TEST_ENV__?: boolean;
    __SIMFLEET_NO_LOCK__?: boolean;
  }
}

export function isTestEnv(): boolean {
  return typeof window !== "undefined" && window.__SIMFLEET_TEST_ENV__ === true;
}

/** (25/10) No Windows Hello lock: only the test instance in
 *  a development build (the backend only sets the mark there). */
export function lockDisabled(): boolean {
  return isTestEnv() && window.__SIMFLEET_NO_LOCK__ === true;
}

/** Supabase table name for this environment. */
export function supabaseTable(name: string): string {
  return isTestEnv() ? `${name}_test` : name;
}

/** Prefix of Live VS's Realtime channels for this environment. */
export function vsChannelPrefix(): string {
  return isTestEnv() ? "simfleet-test-vs-" : "simfleet-vs-";
}
