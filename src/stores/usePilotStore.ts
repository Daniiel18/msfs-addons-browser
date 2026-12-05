import { create } from "zustand";
import { api } from "../lib/tauri";
import type { PilotProfile } from "../lib/types";

interface PilotStore {
  profile: PilotProfile | null;
  /** The name dialog: "first" (first start, cannot be skipped) or "edit". */
  nameDialog: null | { mode: "first" | "edit"; suggestion: string };
  load: () => Promise<PilotProfile | null>;
  /** Replaces the profile (e.g. the backend's `pilot://profile`). */
  set: (profile: PilotProfile) => void;
  /** First start: asks for the name when the pilot has none yet. */
  checkName: () => Promise<void>;
  openEdit: () => void;
  closeName: () => void;
  saveName: (name: string) => Promise<PilotProfile>;
}

/**
 * (04/12) The pilot's profile (name, level) shared by every view, so a new
 * name shows everywhere at once.
 */
export const usePilotStore = create<PilotStore>((set, get) => ({
  profile: null,
  nameDialog: null,
  load: async () => {
    try {
      const profile = await api.pilotProfile();
      set({ profile });
      return profile;
    } catch {
      return get().profile;
    }
  },
  set: (profile) => set({ profile }),
  checkName: async () => {
    try {
      const st = await api.pilotNameState();
      if (st.needsName) set({ nameDialog: { mode: "first", suggestion: st.suggestion } });
      else if (st.name && get().profile?.pilotName !== st.name) void get().load();
    } catch {
      /* offline or signed out: asked on a later start */
    }
  },
  openEdit: () =>
    set({ nameDialog: { mode: "edit", suggestion: get().profile?.pilotName ?? "" } }),
  closeName: () => set({ nameDialog: null }),
  saveName: async (name) => {
    const profile = await api.pilotNameSet(name);
    set({ profile, nameDialog: null });
    return profile;
  },
}));
