/**
 * (v2.2.0) Polyline smoothing with a Catmull-Rom spline.
 *
 * The SimConnect watcher samples position every 10 s. At 250 kt that
 * is ~1.3 km between each point, which when rendered as a
 * LineString shows very polygonal turns (especially on
 * approaches and tight patterns). Applying a spline that passes through
 * the raw points gives a fluid trace without altering the real
 * trajectory.
 *
 * Catmull-Rom is ideal here because:
 *   · It passes EXACTLY through each input point (unlike
 *     Bézier), so we don't falsify the route.
 *   · Tension is continuous → natural curves.
 *   · Linear cost O(n) in `n` points, negligible.
 *
 * Implementation: for each segment between P[i] and P[i+1] we interpolate
 * `segments` subdivisions using the neighboring points P[i-1] and P[i+2]
 * as control points. At the ends we duplicate the first/last
 * point so the spline starts/ends where it should.
 *
 * We work DIRECTLY in lat/lon coordinates — it is an approximation
 * (we don't project to 3D to do slerp) but at short sampling
 * distances (<2 km) the error is invisible on the map. For
 * transoceanic flights where the segments are long, the great circles
 * of `flightLogGeojson` still use `greatCircleLine`, which does
 * project to 3D.
 */

export type LngLat = [number, number];

/** (v3.4.0) Point with an optional timestamp — lets sanitize()
 *  detect time gaps (paused sim, SimConnect reconnection) that
 *  visually generate long straight lines even when the lat/lon
 *  delta is small. */
export interface LngLatTs {
  lon: number;
  lat: number;
  /** ISO timestamp of the sample. If absent, only geometric
   *  thresholds are validated. */
  ts?: string;
}

/** Threshold of the allowed geometric jump between consecutive samples
 *  (in degrees, max of |dlat| and |dlon-normalized-for-dateline|).
 *
 *  (v3.5.0 F3) Bumped to 3.0° — the previous 1.5° threshold was
 *  too strict for VAS-ACARS imports with a strong tailwind in
 *  cruise (GS 600+ kt × 5s = 50 nm = 0.83°, but sampling gaps
 *  can make a pair of consecutive samples go to 15-20s →
 *  150 nm = 2.5°). The user reported "the route fails at certain
 *  points" — they were legitimate samples being dropped by the sanitizer.
 *
 *  3.0° = ~180 nm. Covers any civil jet + tailwind + short sampling
 *  gaps, but discards teleports/slew (which typically jump
 *  >500 nm in a single sample).
 *
 *  Before (v3.4.0–v3.5.0 F2): 1.5° → fell short in cruise with a tailwind. */
const MAX_DEG_PER_SAMPLE = 3.0;

/** Time threshold between samples (seconds). If two points are
 *  separated by >`MAX_TS_GAP_SECONDS`, we assume a pause/reconnection and
 *  cut the trace (we don't draw a line joining the segments).
 *  Normal sampling is every 10s — a gap >120s means the
 *  user paused MSFS or SimConnect disconnected. */
const MAX_TS_GAP_SECONDS = 120;

// (v4.22.0) `sanitizeTrackCoords` and `sanitizeTrackCoordsWithTs`
// removed — `segmentTrackCoords` (which sanitizes AND cuts into segments)
// replaced them in all renders and nobody imported them anymore.

/**
 * (v3.23.0) Segments the track into sub-traces, CUTTING where there is an
 * impossible geometric jump (>`MAX_DEG_PER_SAMPLE`) or a time gap
 * (>`MAX_TS_GAP_SECONDS`). Returns an array of segments (each one a
 * list of `[lon,lat]`). The render emits a **MultiLineString** so
 * the "seams" between stretches are NOT drawn as straight lines crossing the map.
 *
 * Why: some old/imported tracks (or re-restored flights)
 * come with the points of several sessions concatenated, or with a teleported
 * point. The sequential sanitizer only discarded 1 point per
 * seam, but the next block stayed joined to the previous one by a
 * long straight line. By cutting at each jump, each block is drawn
 * separately (they overlap visually = a clean route) and isolated
 * outliers end up in 1-point segments that are not rendered.
 */
export function segmentTrackCoords(
  points: LngLatTs[],
  /** How a crossing of the 180° meridian is drawn: `split` (globe) ends the
   *  stretch on the meridian and starts another on the other side; `unwrap`
   *  (flat maps) keeps one line whose longitudes go past ±180. */
  antimeridian: "split" | "unwrap" = "split",
): LngLat[][] {
  const segments: LngLat[][] = [];
  let cur: LngLat[] = [];
  let offset = 0;
  let prev: { lon: number; lat: number; epoch: number | null } | null = null;
  const flush = () => {
    if (cur.length) {
      segments.push(cur);
      cur = [];
    }
  };
  for (const p of points) {
    if (!Number.isFinite(p.lon) || !Number.isFinite(p.lat)) continue;
    if (p.lon < -180 || p.lon > 180 || p.lat < -90 || p.lat > 90) continue;
    if (Math.abs(p.lon) < 0.05 && Math.abs(p.lat) < 0.05) continue;
    const epoch = p.ts ? Date.parse(p.ts) : NaN;
    const epochOk = Number.isFinite(epoch);
    if (prev) {
      const dlon = Math.abs(p.lon - prev.lon);
      const dlat = Math.abs(p.lat - prev.lat);
      const dlonNorm = dlon > 180 ? 360 - dlon : dlon;
      const geoJump =
        dlonNorm > MAX_DEG_PER_SAMPLE || dlat > MAX_DEG_PER_SAMPLE;
      const tsGap =
        epochOk &&
        prev.epoch != null &&
        (epoch - prev.epoch) / 1000 > MAX_TS_GAP_SECONDS;
      if (geoJump || tsGap) {
        flush(); // cut: the next block starts a new trace.
      } else if (dlon > 180 && antimeridian === "unwrap") {
        offset += prev.lon > 0 ? 360 : -360;
      } else if (dlon > 180) {
        // (04/12) Crossing the 180° meridian (e.g. Japan → Canada): the
        // stretch ends exactly on it and the next one starts on the other
        // side. Joined as plain numbers (+179.9 → -179.9) the line went the
        // long way round the planet.
        const edge = prev.lon > 0 ? 180 : -180;
        const lat = antimeridianLat(prev, p);
        cur.push([edge, lat]);
        flush();
        cur.push([-edge, lat]);
      }
    }
    cur.push([p.lon + offset, p.lat]);
    prev = { lon: p.lon, lat: p.lat, epoch: epochOk ? epoch : null };
  }
  flush();
  return segments;
}

/** Latitude where the straight stretch a→b crosses the 180° meridian. */
function antimeridianLat(a: { lon: number; lat: number }, b: { lon: number; lat: number }): number {
  // b's longitude on a's side of the meridian (continuous numbers).
  const bLon = a.lon > 0 ? b.lon + 360 : b.lon - 360;
  const edge = a.lon > 0 ? 180 : -180;
  const span = bLon - a.lon;
  const t = span === 0 ? 0 : (edge - a.lon) / span;
  return a.lat + (b.lat - a.lat) * Math.max(0, Math.min(1, t));
}

/** (04/12) Longitude a fraction `f` of the way from `a` to `b` by the
 *  short side (across the 180° meridian when that is shorter), in -180..180. */
export function lerpLon(a: number, b: number, f: number): number {
  let d = b - a;
  if (d > 180) d -= 360;
  else if (d < -180) d += 360;
  let lon = a + d * f;
  if (lon > 180) lon -= 360;
  else if (lon < -180) lon += 360;
  return lon;
}

/**
 * Smooths a list of lat/lon `points` with a **centripetal**
 * Catmull-Rom spline (α = 0.5).
 *
 * (v4.0.1) Before we used UNIFORM Catmull-Rom, which has a known
 * flaw: on sharp direction changes it *overshoots* and forms
 * self-intersecting loops/cusps. That produced the "double
 * trace" the user reported on **pushback**: the aircraft goes
 * backwards and then taxies forward (≈180° reversal), and the
 * uniform spline drew a protruding loop that looked like a second
 * line.
 *
 * The CENTRIPETAL variant (Catmull-Rom, α = 0.5) is mathematically
 * guaranteed to have NO loops, cusps or self-intersections — it still
 * passes exactly through each input point. Implemented with the
 * Barry–Goldman pyramidal formula.
 *
 * `segmentsPerStep` controls how many intermediate points are generated
 * between each pair of input points. Default 8.
 */
export function smoothCatmullRom(
  points: LngLat[],
  segmentsPerStep = 8,
): LngLat[] {
  // Dedupe of consecutive (nearly) identical points. A stopped aircraft
  // (paused pushback, waiting on the apron) generates repeated
  // points that would make the knot spacing degenerate (t_i==t_{i+1}).
  const pts: LngLat[] = [];
  for (const p of points) {
    const last = pts[pts.length - 1];
    if (
      !last ||
      Math.abs(last[0] - p[0]) > 1e-9 ||
      Math.abs(last[1] - p[1]) > 1e-9
    ) {
      pts.push(p);
    }
  }
  if (pts.length < 3) return pts.slice();

  // REFLECTED ends (instead of duplicated) so the curve passes
  // through start/end WITHOUT creating a zero-length knot interval.
  const first: LngLat = [
    2 * pts[0][0] - pts[1][0],
    2 * pts[0][1] - pts[1][1],
  ];
  const n = pts.length;
  const last: LngLat = [
    2 * pts[n - 1][0] - pts[n - 2][0],
    2 * pts[n - 1][1] - pts[n - 2][1],
  ];
  const ext: LngLat[] = [first, ...pts, last];

  const ALPHA = 0.5; // centripetal
  const knot = (ti: number, a: LngLat, b: LngLat): number => {
    const d = Math.hypot(b[0] - a[0], b[1] - a[1]);
    return ti + Math.pow(Math.max(d, 1e-9), ALPHA);
  };

  const result: LngLat[] = [];
  for (let i = 1; i < ext.length - 2; i++) {
    const p0 = ext[i - 1];
    const p1 = ext[i];
    const p2 = ext[i + 1];
    const p3 = ext[i + 2];
    // (v4.16.3) ADAPTIVE smoothing by BLEND. Although the centripetal
    // Catmull-Rom makes no loops, its C1 tangent "anticipates" turns and
    // bulges the curve out of the straight stretch. In the AIR (gentle turns) it
    // looks perfect; on the GROUND (90° taxiway corners) it looked as if the
    // aircraft left the taxiway.
    //
    // Solution: on SHORT stretches (taxi, points very close together) we mix the
    // spline with the real STRAIGHT line between points at `GROUND_SMOOTH_BLEND` → the
    // corners are rounded halfway (neither leaving like the pure spline, nor
    // angular like the pure straight line). On LONG stretches (flight) we use the
    // full spline, identical to before.
    const chord = Math.hypot(p2[0] - p1[0], p2[1] - p1[1]);
    const blend = chord < GROUND_CHORD_DEG ? GROUND_SMOOTH_BLEND : 1;
    const t0 = 0;
    const t1 = knot(t0, p0, p1);
    const t2 = knot(t1, p1, p2);
    const t3 = knot(t2, p2, p3);
    for (let s = 0; s < segmentsPerStep; s++) {
      const f = s / segmentsPerStep;
      const t = t1 + f * (t2 - t1);
      const sx = centripetalComponent(p0[0], p1[0], p2[0], p3[0], t0, t1, t2, t3, t);
      const sy = centripetalComponent(p0[1], p1[1], p2[1], p3[1], t0, t1, t2, t3, t);
      if (blend >= 1) {
        result.push([sx, sy]);
      } else {
        // Linear position along the straight line p1→p2, mixed with the
        // spline. blend=0 → exact straight line; blend=1 → pure spline.
        const lx = p1[0] + (p2[0] - p1[0]) * f;
        const ly = p1[1] + (p2[1] - p1[1]) * f;
        result.push([lx + (sx - lx) * blend, ly + (sy - ly) * blend]);
      }
    }
  }
  result.push(pts[n - 1]); // exact last point
  return result;
}

/** (v4.16.2) Chord length threshold (in degrees) below which
 *  a stretch is considered "on the ground / low speed". ~0.003° ≈ 330 m: taxi
 *  (≈15 kt × 10 s ≈ 77 m ≈ 0.0007°) is well below, while
 *  climb/cruise/descent (≥130 kt × 10 s ≈ 670 m ≈ 0.006°) are
 *  above → full spline. */
const GROUND_CHORD_DEG = 0.003;

/** (v4.16.3) Spline↔straight-line blend for ground stretches. 0 = pure straight line
 *  (angular but exact), 1 = pure spline (smooth but it "leaves" on sharp
 *  corners). 0.5 = midpoint: rounds corners halfway without leaving
 *  the taxiway. */
const GROUND_SMOOTH_BLEND = 0.5;

/**
 * Scalar component of the centripetal Catmull-Rom spline via the
 * Barry–Goldman pyramidal formula, evaluated at parameter `t ∈ [t1, t2]`
 * with non-uniform knots `t0 < t1 < t2 < t3`.
 */
function centripetalComponent(
  p0: number,
  p1: number,
  p2: number,
  p3: number,
  t0: number,
  t1: number,
  t2: number,
  t3: number,
  t: number,
): number {
  const a1 = ((t1 - t) / (t1 - t0)) * p0 + ((t - t0) / (t1 - t0)) * p1;
  const a2 = ((t2 - t) / (t2 - t1)) * p1 + ((t - t1) / (t2 - t1)) * p2;
  const a3 = ((t3 - t) / (t3 - t2)) * p2 + ((t - t2) / (t3 - t2)) * p3;
  const b1 = ((t2 - t) / (t2 - t0)) * a1 + ((t - t0) / (t2 - t0)) * a2;
  const b2 = ((t3 - t) / (t3 - t1)) * a2 + ((t - t1) / (t3 - t1)) * a3;
  return ((t2 - t) / (t2 - t1)) * b1 + ((t - t1) / (t2 - t1)) * b2;
}
