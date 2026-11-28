import { api, isTauri } from "./tauri";
import { DEFAULT_VS_SUPABASE_URL, normalizeSupabaseUrl } from "./liveVsConfig";
import { isTestEnv } from "./testEnv";

/**
 * Whether a Supabase project is SimFleet's own one, whose tables and live
 * channels only answer signed-in users with an active licence. The test
 * environment runs without a licence and uses its own open `*_test` tables
 * and public channels.
 */
export function isLicensedProject(url: string): boolean {
  return isTauri && !isTestEnv() && normalizeSupabaseUrl(url) === DEFAULT_VS_SUPABASE_URL;
}

/**
 * Client options that make supabase-js act as the signed-in user: the access
 * token comes from the backend, which keeps and refreshes the session.
 * Another project (overridden in Settings) keeps its own anonymous access.
 */
export function licensedClientOptions(url: string): { accessToken?: () => Promise<string | null> } {
  if (!isLicensedProject(url)) return {};
  return { accessToken: () => api.licenseAccessToken() };
}
