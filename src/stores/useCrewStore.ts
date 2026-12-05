import { create } from "zustand";
import { api, isTauri } from "../lib/tauri";
import type { CrewFriend, CrewState } from "../lib/types";

interface CrewStore {
  crew: CrewState | null;
  /** Last error code (`crew.err.<code>`), cleared on success. */
  error: string | null;
  loading: boolean;
  load: () => Promise<void>;
  add: (code: string) => Promise<boolean>;
  respond: (identity: string, accept: boolean) => Promise<void>;
  remove: (identity: string) => Promise<void>;
}

const code = (e: unknown) => (typeof e === "string" ? e : "other");

/**
 * (04/12) The pilot's crew (Crew VS friends): identity, friend code and
 * friends. Crew VS and the live presence only run with accepted friends.
 */
export const useCrewStore = create<CrewStore>((set) => ({
  crew: null,
  error: null,
  loading: false,
  load: async () => {
    if (!isTauri) {
      set({ crew: await api.crewGet() });
      return;
    }
    set({ loading: true });
    try {
      set({ crew: await api.crewGet(), error: null });
    } catch (e) {
      set({ error: code(e) });
    } finally {
      set({ loading: false });
    }
  },
  add: async (friendCode) => {
    try {
      set({ crew: await api.crewAdd(friendCode), error: null });
      return true;
    } catch (e) {
      set({ error: code(e) });
      return false;
    }
  },
  respond: async (identity, accept) => {
    try {
      set({ crew: await api.crewRespond(identity, accept), error: null });
    } catch (e) {
      set({ error: code(e) });
    }
  },
  remove: async (identity) => {
    try {
      set({ crew: await api.crewRemove(identity), error: null });
    } catch (e) {
      set({ error: code(e) });
    }
  },
}));

/** Accepted friends only. */
export function acceptedFriends(crew: CrewState | null): CrewFriend[] {
  return crew?.friends.filter((f) => f.status === "accepted") ?? [];
}

/** The original two pilots, whose older apps use the shared channels. */
export const isLegacyCrew = (identity: string | null | undefined) =>
  identity === "daniel" || identity === "hector";
