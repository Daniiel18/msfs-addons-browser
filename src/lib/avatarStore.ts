import { createClient, type SupabaseClient } from "@supabase/supabase-js";
import { licensedClientOptions } from "./supabaseAuth";
import { useSettingsStore } from "../stores/useSettingsStore";
import {
  DEFAULT_VS_SUPABASE_URL,
  DEFAULT_VS_SUPABASE_KEY,
  normalizeSupabaseUrl,
} from "./liveVsConfig";
import { supabaseTable } from "./testEnv";

/**
 * (v6.1 #30) Persistence of the pilot's avatar: LOCAL (localStorage) + CLOUD
 * (Supabase, ONLY the photo). By the user's order we enable the cloud only
 * for the avatar — NO points or flights are uploaded (the general sync remains inactive).
 *
 * Expected table in Supabase (create it once in the SQL editor):
 *
 *   create table if not exists pilot_avatars (
 *     identity text primary key,
 *     data_url text not null,
 *     updated_at timestamptz default now()
 *   );
 *   alter table pilot_avatars enable row level security;
 *   create policy "anon all" on pilot_avatars for all using (true) with check (true);
 *
 * If the table does not exist, everything degrades to LOCAL only without breaking anything.
 */

const localKey = (identity: string) => `simfleet:pilot-avatar:${identity}`;
const LEGACY_KEY = "simfleet:pilot-avatar"; // old single key (no identity)

// Per-identity listeners so the header (and any view) refresh
// when the avatar changes (local upload or arrival from the cloud).
const listeners = new Map<string, Set<(url: string | null) => void>>();

function emit(identity: string, url: string | null) {
  listeners.get(identity)?.forEach((cb) => cb(url));
}

export function subscribeAvatar(
  identity: string,
  cb: (url: string | null) => void,
): () => void {
  let set = listeners.get(identity);
  if (!set) {
    set = new Set();
    listeners.set(identity, set);
  }
  set.add(cb);
  return () => {
    set?.delete(cb);
  };
}

function readLocal(identity: string): string | null {
  try {
    return (
      localStorage.getItem(localKey(identity)) ??
      localStorage.getItem(LEGACY_KEY)
    );
  } catch {
    return null;
  }
}

function writeLocal(identity: string, url: string) {
  try {
    localStorage.setItem(localKey(identity), url);
  } catch {
    /* localStorage full/disabled — the cloud remains as a backup */
  }
}

// Shared Supabase client (only for the avatar). Credentials from Settings
// if any, otherwise the embedded ones (the same as Live VS).
let client: SupabaseClient | null = null;
function getClient(): SupabaseClient | null {
  if (client) return client;
  try {
    const s = useSettingsStore.getState().settings;
    const url = normalizeSupabaseUrl(
      (s.vsSupabaseUrl ?? "").trim() || DEFAULT_VS_SUPABASE_URL,
    );
    const key = (s.vsSupabaseKey ?? "").trim() || DEFAULT_VS_SUPABASE_KEY;
    if (!url || !key) return null;
    client = createClient(url, key, licensedClientOptions(url));
    return client;
  } catch {
    return null;
  }
}

/** (04/12) Every signed-in pilot shares his avatar with his friends (the server
 *  lets only them read it); a guest's stays on this PC. */
const isCrew = (identity: string) => !!identity && identity !== "guest";

/**
 * Loads the avatar: returns the local value RIGHT AWAY (no flicker) and, in parallel,
 * queries the cloud; if the cloud brings something different, it updates local + notifies.
 */
export async function loadAvatar(identity: string): Promise<string | null> {
  const local = readLocal(identity);
  if (!isCrew(identity)) return local;
  // Cloud fetch in the background (doesn't block the local return).
  void (async () => {
    const c = getClient();
    if (!c) return;
    try {
      const { data, error } = await c
        .from(supabaseTable("pilot_avatars"))
        .select("data_url")
        .eq("identity", identity)
        .maybeSingle();
      if (error || !data?.data_url) return;
      if (data.data_url !== local) {
        writeLocal(identity, data.data_url);
        emit(identity, data.data_url);
      }
    } catch {
      /* missing table / offline → local only */
    }
  })();
  return local;
}

/** Saves the avatar locally + uploads to the cloud (only the photo). */
export async function saveAvatar(identity: string, dataUrl: string): Promise<void> {
  writeLocal(identity, dataUrl);
  emit(identity, dataUrl);
  const c = isCrew(identity) ? getClient() : null;
  if (!c) return;
  try {
    await c
      .from(supabaseTable("pilot_avatars"))
      .upsert({ identity, data_url: dataUrl, updated_at: new Date().toISOString() });
  } catch {
    /* no table/connection → stays local only, retried on the next save */
  }
}
