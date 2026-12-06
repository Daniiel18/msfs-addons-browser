import { invoke } from "@tauri-apps/api/core";

/**
 * (05/12) Each SimFleet account has its own data profile on the PC (see
 * `profiles.rs`). The interface's own saved state (localStorage: cached
 * photo, layout, language, last views…) is kept per profile too: when the
 * app opens on another profile, the previous profile's keys are put aside
 * and the new profile's are brought back.
 */
const CURRENT = "simfleet.profile";
const STASH = "simfleet.profileStash:";

/** Keys of the current profile (everything but the stashes and the marker). */
function ownKeys(): string[] {
  const keys: string[] = [];
  for (let i = 0; i < localStorage.length; i++) {
    const k = localStorage.key(i);
    if (k && k !== CURRENT && !k.startsWith(STASH)) keys.push(k);
  }
  return keys;
}

/** Pure swap, given the profile now open (`""`: the PC's original data). */
export function swapStorageProfile(id: string): void {
  // Before profiles existed the saved state belonged to the original data.
  const prev = localStorage.getItem(CURRENT) ?? "";
  if (prev === id) {
    localStorage.setItem(CURRENT, id);
    return;
  }
  const saved: Record<string, string> = {};
  for (const k of ownKeys()) {
    saved[k] = localStorage.getItem(k) ?? "";
    localStorage.removeItem(k);
  }
  try {
    localStorage.setItem(STASH + prev, JSON.stringify(saved));
  } catch {
    /* storage full: the previous profile starts its interface fresh */
  }
  const back = localStorage.getItem(STASH + id);
  if (back) {
    try {
      for (const [k, v] of Object.entries(JSON.parse(back) as Record<string, string>)) localStorage.setItem(k, v);
    } catch {
      /* corrupt stash: start fresh */
    }
    localStorage.removeItem(STASH + id);
  }
  localStorage.setItem(CURRENT, id);
}

/** Startup (main window, before the first render). Outside Tauri: nothing. */
export async function applyProfileStorage(): Promise<void> {
  let id: string;
  try {
    id = await invoke<string>("profile_id");
  } catch {
    return;
  }
  try {
    swapStorageProfile(id);
  } catch {
    /* localStorage unavailable */
  }
}
