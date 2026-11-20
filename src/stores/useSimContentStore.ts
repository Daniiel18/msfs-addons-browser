import { create } from "zustand";
import { api } from "../lib/tauri";
import type { SimAirport } from "../lib/types";

/** (05/11) Airports that the simulator itself brings. That one is not here does not
 *  prove it does not exist: it is what is seen in their folders. */
interface SimContentState {
  airports: SimAirport[];
  icaos: Set<string>;
  load: () => Promise<void>;
}

export const useSimContentStore = create<SimContentState>((set) => ({
  airports: [],
  icaos: new Set<string>(),
  async load() {
    try {
      const airports = await api.simAirports();
      set({ airports, icaos: new Set(airports.map((a) => a.icao)) });
    } catch (e) {
      console.warn("simAirports failed:", e);
    }
  },
}));
