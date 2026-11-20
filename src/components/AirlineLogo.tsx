import { useState } from "react";
import { resolveIata } from "../lib/airlineCodes";

/**
 * (v4.9.1) Airline logo by ICAO code.
 *
 * We store the 3-letter ICAO per flight, but the free logo CDNs
 * (avs.io) index by 2-letter IATA. We map ICAO→IATA
 * with `airlineCodes.ts` and request the bitmap from avs.io.
 *
 * We use the `al_square` endpoint (SQUARE isotype, transparent PNG)
 * instead of the rectangular one: it looks clean in chips and the panel, without a
 * white box. Transparent logos (e.g. China Eastern's red
 * "swift") blend into the dark background; those that bring their own
 * brand box (e.g. blue SAS) look like an app icon.
 *
 * Important: we only hit the network when we HAVE a mapped IATA. For an
 * unknown code the CDNs return 200 with a generic placeholder
 * (it does not trigger onError) — so in that case we directly show a
 * chip with the code, with no network. If the mapped logo fails to load,
 * we also fall back to the chip.
 *
 * (airhex was ruled out: it returns 403 without an API key.)
 */
const avsUrl = (iata: string, px: number) =>
  `https://pics.avs.io/al_square/${px}/${px}/${iata}.png`;

// (v6.1) Fallback: avs.io has NO CARGO logos (DHL, FedEx, etc. give 404).
// daisycon does serve them by IATA. We use it only when avs.io fails and we already
// have a mapped IATA (known airline) — this way we do not pull in its generic
// placeholder for unknown codes (those go straight to the chip).
const daisyconUrl = (iata: string, px: number) =>
  `https://images.daisycon.io/airline/?width=${px}&height=${px}&color=ffffff&iata=${iata}`;

export function AirlineLogo({
  icao,
  name,
  size = 20,
  className = "",
}: {
  icao?: string | null;
  name?: string | null;
  size?: number;
  className?: string;
}) {
  const code = (icao ?? "").toUpperCase().trim();
  // Authoritative ICAO first; if it does not map, we resolve by name
  // (imported flights without a callsign only carry the name/title).
  const iata = resolveIata(code, name);
  // Logo loading stage: avs.io → daisycon (cargo) → chip.
  const [stage, setStage] = useState<"avs" | "daisycon" | "chip">("avs");

  if (!iata || stage === "chip") {
    const initials =
      code ||
      (name ?? "")
        .replace(/[^A-Za-z]/g, "")
        .slice(0, 2)
        .toUpperCase() ||
      "✈";
    return (
      <span
        title={name ?? code ?? undefined}
        style={{
          width: size,
          height: size,
          fontSize: Math.max(7, Math.round(size * 0.38)),
        }}
        className={`inline-flex shrink-0 items-center justify-center rounded bg-slate-700/60 font-mono font-semibold leading-none text-slate-300 ring-1 ring-slate-600/50 ${className}`}
      >
        {initials.slice(0, 3)}
      </span>
    );
  }

  // 2× para nitidez en pantallas HiDPI.
  const px = Math.round(size * 2);
  const src = stage === "avs" ? avsUrl(iata, px) : daisyconUrl(iata, px);
  return (
    <img
      // `key` forces the <img> to be recreated when the CDN changes (re-triggers the load).
      key={stage}
      src={src}
      alt={name ?? code}
      title={name ?? code}
      width={size}
      height={size}
      loading="lazy"
      onError={() => setStage((s) => (s === "avs" ? "daisycon" : "chip"))}
      style={{ width: size, height: size, objectFit: "contain" }}
      className={`inline-block shrink-0 rounded ${className}`}
    />
  );
}
