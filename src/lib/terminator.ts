/**
 * (v4.0.0 — P6 · v7.4.2) Day/night terminator of RoutesMapView.
 *
 * Computes the GeoJSON polygon of the area where the sun is below
 * `altitudeDeg` (0° = geometric night, -6/-12/-18° = twilights) for a
 * UTC instant. Drawn as a `fill-layer` over the globe.
 *
 * ## Why it was rewritten (v7.4.2)
 *
 * The previous version looked for, for each longitude, ONE boundary latitude by
 * bisection between -90° and +90° and closed the polygon against a pole. That only
 * works if the dark zone touches a pole. For the twilight bands
 * (-12°/-18°) near the equinoxes (|declination| < |threshold|, e.g. in
 * October) the zone is a cap that touches NO pole: the bisection
 * found no sign change, returned `null` and the code jumped to the N
 * or S pole depending on the altitude at the equator → dark bands from pole to pole that
 * did not match the real time ("the night gets out of sync with the clock").
 *
 * ## Math
 *
 * Sun position with the same formulas as SunCalc (declination δ,
 * right ascension α, sidereal time θ₀). For a point (φ, λ):
 *
 *   sin(alt) = sin φ · sin δ + cos φ · cos δ · cos H,   H = θ₀ + λ − α
 *
 * With A = sin δ and B = cos δ · cos H: sin(alt) = R · sin(φ + γ), with
 * R = √(A² + B²) and γ = atan2(B, A). So, for each meridian, the zone
 * `alt < threshold` is ONE interval of latitudes [lo, hi] (or empty) that is
 * solved exactly with asin — no bisection.
 *
 * ## Polygon construction
 *
 *   · Night contains the N pole  → ring along `lo(λ)` + closure at +90°.
 *   · Night contains the S pole  → ring along `hi(λ)` + closure at −90°.
 *   · Touches no pole (cap) → for each continuous stretch of longitudes
 *     with night: `hi` from west to east and `lo` back. If the cap crosses
 *     the antimeridian two stretches result (MultiPolygon) sharing an edge.
 *
 * Cost: ~361 samples × 4 bands with direct trigonometry ≈ <1 ms.
 */

const RAD = Math.PI / 180;
const DEG = 180 / Math.PI;

/** Subsolar declination and longitude (rad) — SunCalc formulas. */
function sunPosition(date: Date): { dec: number; subLon: number } {
  const d = date.valueOf() / 86_400_000 - 0.5 + 2_440_588 - 2_451_545;
  const M = RAD * (357.5291 + 0.98560028 * d);
  const C = RAD * (1.9148 * Math.sin(M) + 0.02 * Math.sin(2 * M) + 0.0003 * Math.sin(3 * M));
  const L = M + C + RAD * 102.9372 + Math.PI;
  const e = RAD * 23.4397;
  const dec = Math.asin(Math.sin(e) * Math.sin(L));
  const ra = Math.atan2(Math.sin(L) * Math.cos(e), Math.cos(L));
  const theta0 = RAD * (280.16 + 360.9856235 * d);
  // H = θ₀ + λ − α = 0 at the subsolar point → λ = α − θ₀.
  const subLon = Math.atan2(Math.sin(ra - theta0), Math.cos(ra - theta0));
  return { dec, subLon };
}

/** Interval [lo, hi] (degrees) of latitudes with alt < threshold on meridian
 *  `lonDeg`, or `null` if there is no night on that meridian. */
function nightInterval(
  dec: number,
  subLon: number,
  lonDeg: number,
  sinThreshold: number,
): [number, number] | null {
  const H = lonDeg * RAD - subLon;
  const A = Math.sin(dec);
  const B = Math.cos(dec) * Math.cos(H);
  const R = Math.hypot(A, B);
  if (R < 1e-12) return sinThreshold > 0 ? [-90, 90] : null;
  const k = sinThreshold / R;
  if (k <= -1) return null; // the sun never drops below the threshold here
  if (k >= 1) return [-90, 90];
  const gamma = Math.atan2(B, A);
  const a = Math.asin(k);
  // sin(u) < sin(a)  ⇔  u ∈ (π − a, 2π + a)  (mod 2π),  with u = φ + γ.
  const start = Math.PI - a - gamma;
  const end = 2 * Math.PI + a - gamma;
  let best: [number, number] | null = null;
  for (let n = -2; n <= 2; n++) {
    const lo = Math.max(start + 2 * Math.PI * n, -Math.PI / 2);
    const hi = Math.min(end + 2 * Math.PI * n, Math.PI / 2);
    if (hi > lo && (!best || hi - lo > best[1] - best[0])) best = [lo, hi];
  }
  return best ? [best[0] * DEG, best[1] * DEG] : null;
}

/**
 * Polygon GeoJSON of the area with the sun below `altitudeDeg` at
 * instant `date`.
 *
 * @param date Instant (typically `new Date()`); used in UTC.
 * @param step Longitude spacing between samples (°).
 * @param altitudeDeg Solar altitude threshold (0, -6, -12, -18…).
 */
export function buildTerminatorPolygon(
  date: Date = new Date(),
  step: number = 2,
  altitudeDeg: number = 0,
): GeoJSON.Feature<GeoJSON.Polygon | GeoJSON.MultiPolygon> {
  const { dec, subLon } = sunPosition(date);
  const sinT = Math.sin(altitudeDeg * RAD);
  const lons: number[] = [];
  for (let lon = -180; lon < 180; lon += step) lons.push(lon);
  lons.push(180);
  const samples = lons.map((lon) => ({ lon, iv: nightInterval(dec, subLon, lon, sinT) }));

  // Sun altitude at each pole = ±δ → is the pole inside the night?
  const northNight = Math.sin(dec) < sinT;
  const southNight = -Math.sin(dec) < sinT;

  const feature = (
    geometry: GeoJSON.Polygon | GeoJSON.MultiPolygon,
  ): GeoJSON.Feature<GeoJSON.Polygon | GeoJSON.MultiPolygon> => ({
    type: "Feature",
    properties: {},
    geometry,
  });

  if (northNight || southNight) {
    // Night touches a pole → it exists on every meridian; the boundary is
    // the end opposite the pole.
    const ring: [number, number][] = samples.map(({ lon, iv }) => [
      lon,
      iv ? (northNight ? iv[0] : iv[1]) : northNight ? 90 : -90,
    ]);
    const pole = northNight ? 90 : -90;
    ring.push([180, pole], [-180, pole], ring[0]);
    return feature({ type: "Polygon", coordinates: [ring] });
  }

  // Cap that touches no poles: one polygon per continuous stretch with night.
  const polygons: [number, number][][][] = [];
  let run: { lon: number; iv: [number, number] }[] = [];
  const flush = () => {
    if (run.length >= 2) {
      const ring: [number, number][] = [
        ...run.map((s): [number, number] => [s.lon, s.iv[1]]),
        ...run
          .slice()
          .reverse()
          .map((s): [number, number] => [s.lon, s.iv[0]]),
      ];
      ring.push(ring[0]);
      polygons.push([ring]);
    }
    run = [];
  };
  for (const s of samples) {
    if (s.iv) run.push({ lon: s.lon, iv: s.iv });
    else flush();
  }
  flush();
  if (polygons.length === 0) {
    return feature({ type: "MultiPolygon", coordinates: [] });
  }
  return feature(
    polygons.length === 1
      ? { type: "Polygon", coordinates: polygons[0] }
      : { type: "MultiPolygon", coordinates: polygons },
  );
}
