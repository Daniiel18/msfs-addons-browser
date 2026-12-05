import { createClient, type SupabaseClient } from "@supabase/supabase-js";
import { api } from "./tauri";
import { DEFAULT_VS_SUPABASE_KEY, DEFAULT_VS_SUPABASE_URL } from "./liveVsConfig";
import { isLicensedProject, licensedClientOptions } from "./supabaseAuth";

/** The signed-in user's id: the `sub` of the Supabase access token. */
function userIdOf(token: string): string | null {
  try {
    const part = token.split(".")[1].replace(/-/g, "+").replace(/_/g, "/");
    const sub = JSON.parse(atob(part)).sub;
    return typeof sub === "string" ? sub : null;
  } catch {
    return null;
  }
}

/**
 * (05/12) Calls `onChange` as soon as the owner changes this pilot's licence
 * (suspend, revoke, expiry, device blocked): the database broadcasts an empty
 * "changed" event on `license-<user id>` (migration 20261205020000). The
 * caller re-checks with the licence service, which has the final word.
 * Returns the function that stops listening.
 */
export function watchLicenseChanges(onChange: () => void): () => void {
  if (!isLicensedProject(DEFAULT_VS_SUPABASE_URL)) return () => {};
  let client: SupabaseClient | null = null;
  let stopped = false;
  void (async () => {
    const uid = userIdOf(await api.licenseAccessToken().catch(() => ""));
    if (!uid || stopped) return;
    client = createClient(DEFAULT_VS_SUPABASE_URL, DEFAULT_VS_SUPABASE_KEY, licensedClientOptions(DEFAULT_VS_SUPABASE_URL));
    client
      .channel(`license-${uid}`)
      .on("broadcast", { event: "changed" }, () => onChange())
      .subscribe();
  })();
  return () => {
    stopped = true;
    if (client) void client.removeAllChannels();
  };
}
