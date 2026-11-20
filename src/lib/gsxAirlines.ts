import { canonicalAirlineKey, iataToIcao, icaoToIata, icaoToName } from "./airlineCodes";
import type { GsxParking } from "./types";

/**
 * (26/10) Airlines of the gates of a GSX profile (`airlinecodes`).
 *
 * Profiles mix ICAO codes ("DAL"), IATA ("WS") and handling
 * agents ("SWISSPORT", "MENZ"). Those with 3 letters and the 2-character
 * IATA ones we know (with a name or logo) count as an airline; the rest is ignored.
 * The key is the same one the FlightBook filter uses (`canonicalAirlineKey`).
 */
export interface GsxAirline {
  key: string;
  icao: string;
  name: string;
}

export function gateAirlines(p: GsxParking): GsxAirline[] {
  const out = new Map<string, GsxAirline>();
  for (const raw of p.airlines ?? []) {
    const code = raw.toUpperCase().trim();
    const icao = /^[A-Z]{3}$/.test(code) ? code : /^[A-Z0-9]{2}$/.test(code) ? iataToIcao(code) : null;
    if (!icao) continue;
    const name = icaoToName(icao);
    if (!name && !icaoToIata(icao)) continue;
    const key = canonicalAirlineKey(icao, null);
    if (!out.has(key)) out.set(key, { key, icao, name: name ?? icao });
  }
  return [...out.values()];
}

/** Profile chips: each airline with how many gates it has, from most to least. */
export function airlineChips(parkings: GsxParking[]): (GsxAirline & { count: number })[] {
  const byKey = new Map<string, GsxAirline & { count: number }>();
  for (const p of parkings) {
    for (const a of gateAirlines(p)) {
      const prev = byKey.get(a.key);
      if (prev) prev.count++;
      else byKey.set(a.key, { ...a, count: 1 });
    }
  }
  return [...byKey.values()].sort((a, b) => b.count - a.count || a.name.localeCompare(b.name));
}

/** Key to match a flight's gate with the profile's ("Gate 40" ≈ "gate40"). */
export const gateKey = (s: string) => s.toLowerCase().replace(/\s+/g, "");
