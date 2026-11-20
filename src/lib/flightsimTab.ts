import { useAppStore } from "../stores/useAppStore";
import { useFstoEmbedStore } from "../components/FlightsimEmbed";

/**
 * (26/10) Opens a flightsim.to page in its Browse tab (not in the
 * separate window), like the update cards.
 */
export function openInFlightsimTab(url: string) {
  useFstoEmbedStore.getState().openUrl(url);
  useAppStore.getState().openFlightsimTab();
}

/** (03/11) Livery search on flightsim.to (by registration). */
export const liverySearchUrl = (term: string) =>
  `https://flightsim.to/search?q=${encodeURIComponent(term)}&cat=liveries`;

/** Search of GSX profiles for an ICAO on flightsim.to. */
export const gsxSearchUrl = (icao: string) =>
  `https://flightsim.to/miscellaneous/gsx-pro?q=${encodeURIComponent(icao)}`;
