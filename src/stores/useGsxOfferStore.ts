import { create } from "zustand";
import { api } from "../lib/tauri";
import { useCommunityStore } from "./useCommunityStore";
import type { GsxProfile } from "../lib/types";

/**
 * (v6.2.64) Offer of GSX profiles when installing an airport scenery.
 *
 * When a NEW folder with an ICAO appears in Community (a freshly installed
 * scenery), we query flightsim.to for GSX profiles of that airport and, if
 * there are any, we show a modal with name, image, downloads and stars. The click
 * opens that page in the embedded browser to download (GSX profiles cannot be
 * downloaded headless because of flightsim.to's Cloudflare).
 *
 * Same mechanics as [[useFpsNoticesStore]]: persisted map of known folders;
 * the first time it SEEDS without offering (what is already installed is not new).
 */

const KNOWN_KEY = "simfleet.gsxoffer.known.v1";

export interface GsxOffer {
  icao: string;
  airportTitle: string;
  /** Developer of the installed scenery, to mark the compatible profile. */
  sceneryCreator: string | null;
  profiles: GsxProfile[];
}

interface GsxOfferState {
  /** Oferta actualmente abierta en el modal (o null). */
  offer: GsxOffer | null;
  /** Offers closed WITHOUT selecting a profile → they stay as a notice in the bell
   *  until the user opens or dismisses them. */
  pending: GsxOffer[];
  /** Close the modal WITHOUT selecting (X or click outside): it moves it to `pending`. */
  dismissToPending: () => void;
  /** Close after selecting a profile: it does NOT leave a notice in the bell. */
  closeSelected: () => void;
  /** Reopen a pending offer from the bell. */
  reopen: (icao: string) => void;
  /** Dismiss the bell's pending notice (without opening it). */
  clearPending: (icao: string) => void;
  start: () => void;
}

function loadKnown(): Record<string, true> | null {
  try {
    const raw = localStorage.getItem(KNOWN_KEY);
    return raw ? (JSON.parse(raw) as Record<string, true>) : null;
  } catch {
    return null;
  }
}
function saveKnown(v: Record<string, true>) {
  try {
    localStorage.setItem(KNOWN_KEY, JSON.stringify(v));
  } catch {
    /* ignore */
  }
}

let started = false;
let checking = false;

export const useGsxOfferStore = create<GsxOfferState>((set, get) => ({
  offer: null,
  pending: [],
  dismissToPending: () => {
    const o = get().offer;
    if (!o) return;
    const pending = [o, ...get().pending.filter((x) => x.icao !== o.icao)];
    set({ offer: null, pending });
  },
  closeSelected: () => {
    const o = get().offer;
    set({
      offer: null,
      pending: o
        ? get().pending.filter((x) => x.icao !== o.icao)
        : get().pending,
    });
  },
  reopen: (icao) => {
    const found = get().pending.find((x) => x.icao === icao);
    if (found) {
      set({
        offer: found,
        pending: get().pending.filter((x) => x.icao !== icao),
      });
    }
  },
  clearPending: (icao) =>
    set({ pending: get().pending.filter((x) => x.icao !== icao) }),
  start: () => {
    if (started) return;
    started = true;

    const check = async () => {
      if (checking) return;
      const pkgs = useCommunityStore.getState().packages;
      if (pkgs.length === 0) return;
      checking = true;
      try {
        let known = loadKnown();
        if (known == null) {
          // First time: seed everything installed, offering nothing.
          const seeded: Record<string, true> = {};
          for (const p of pkgs) if (p.folderName) seeded[p.folderName] = true;
          saveKnown(seeded);
          return;
        }
        // (v6.2.68) PRUNE: remove from `known` the folders that are NO longer
        // installed. This way, if the user uninstalls and REINSTALLS a scenery,
        // it counts as new again → the modal reappears.
        const currentFolders = new Set(pkgs.map((p) => p.folderName));
        let pruned = false;
        for (const f of Object.keys(known)) {
          if (!currentFolders.has(f)) {
            delete known[f];
            pruned = true;
          }
        }
        if (pruned) saveKnown(known);
        // New folders with an ICAO = freshly installed airport sceneries.
        const fresh = pkgs.filter(
          (p) => p.folderName && !known![p.folderName] && p.icao,
        );
        // Register ALL the new ones (with or without ICAO) so as not to reprocess them.
        if (pkgs.some((p) => p.folderName && !known![p.folderName])) {
          const next = { ...known };
          for (const p of pkgs) if (p.folderName) next[p.folderName] = true;
          saveKnown(next);
        }
        if (fresh.length === 0 || get().offer) return;
        // We ALWAYS show the modal for the first new scenery with an ICAO,
        // whether or not it has GSX profiles (if there are none, the modal says so).
        const p = fresh[0];
        const icao = (p.icao || "").toUpperCase();
        if (!icao) return;
        let profiles: GsxProfile[] = [];
        try {
          profiles = await api.gsxLookup(icao);
        } catch (e) {
          console.warn("gsxLookup (offer) failed:", e);
        }
        set({
          offer: {
            icao,
            airportTitle: p.title || icao,
            sceneryCreator: p.creator ?? null,
            profiles,
          },
        });
      } catch (e) {
        console.warn("gsx offer check failed:", e);
      } finally {
        checking = false;
      }
    };

    void check();
    let lastPkgs = useCommunityStore.getState().packages;
    useCommunityStore.subscribe((s) => {
      if (s.packages !== lastPkgs) {
        lastPkgs = s.packages;
        void check();
      }
    });
  },
}));
