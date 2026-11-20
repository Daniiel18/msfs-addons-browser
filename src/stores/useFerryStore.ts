import { create } from "zustand";
import { api } from "../lib/tauri";
import type { AircraftLocation, Ferry, FerryQuote, Reservation } from "../lib/types";

/**
 * (v8.3 · Stage 6.1) Location of the aircraft and transfers for the pre-flight.
 *
 * `load` fetches where the OFP's aircraft is and, if it is at an airport other than
 * the plan's origin, how much it would cost to transfer it. `epoch` goes up with each
 * transfer requested/cancelled so the pre-flight reloads.
 */
export interface FerryInfo {
  location: AircraftLocation;
  /** Transfer from where it is to the plan's origin (if needed). */
  quote: FerryQuote | null;
  /** Plan origin for which `quote` was computed. */
  origin: string | null;
}

interface FerryState {
  epoch: number;
  info: Record<string, FerryInfo>;
  load: (registration: string, originIcao: string | null, model: string | null) => Promise<void>;
  request: (registration: string, toIcao: string, model: string | null) => Promise<Ferry>;
  cancel: (id: number) => Promise<void>;
  /** (6.2d) Reserve the aircraft (it stays for you on landing) / cancel. */
  reserve: (registration: string) => Promise<Reservation>;
  cancelReservation: (id: number) => Promise<void>;
}

/** Igual que `airline_economy::normalize_reg` en Rust. */
export function normalizeFerryReg(reg: string): string {
  return reg.replace(/[^A-Za-z0-9]/g, "").toUpperCase();
}

const inflight = new Set<string>();

export const useFerryStore = create<FerryState>((set, get) => ({
  epoch: 0,
  info: {},
  async load(registration, originIcao, model) {
    const key = normalizeFerryReg(registration);
    const origin = originIcao?.trim().toUpperCase() || null;
    const stamp = `${key}|${origin}|${get().epoch}`;
    if (!key || inflight.has(stamp)) return;
    inflight.add(stamp);
    try {
      const location = await api.aircraftLocation(registration);
      let quote: FerryQuote | null = null;
      if (origin && location.icao && location.icao !== origin && !location.ferry && !location.inFlight) {
        quote = await api
          .ferryQuote(location.icao, origin, model ?? location.model)
          .catch(() => null);
      }
      set((s) => ({ info: { ...s.info, [key]: { location, quote, origin } } }));
    } catch {
      /* no location: the pre-flight skips it */
    } finally {
      inflight.delete(stamp);
    }
  },
  async request(registration, toIcao, model) {
    const ferry = await api.ferryRequest(registration, toIcao, model);
    set((s) => ({ epoch: s.epoch + 1 }));
    return ferry;
  },
  async cancel(id) {
    await api.ferryCancel(id);
    set((s) => ({ epoch: s.epoch + 1 }));
  },
  async reserve(registration) {
    const r = await api.aircraftReserve(registration);
    set((s) => ({ epoch: s.epoch + 1 }));
    return r;
  },
  async cancelReservation(id) {
    await api.aircraftReservationCancel(id);
    set((s) => ({ epoch: s.epoch + 1 }));
  },
}));
