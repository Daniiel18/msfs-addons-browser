/**
 * Generates a polyline of N segments that approximates the great-circle
 * arc between two points on the Earth. Using this in MapLibre makes
 * the SimBrief/SimConnect lines look curved as in a globe
 * projection (instead of straight Mercator lines
 * that are visually "shorter" but geographically wrong).
 *
 * Algorithm: SLERP (spherical linear interpolation) over the unit Cartesian
 * vectors of each endpoint. For each fraction `t` of the
 * angular distance `δ`, we compute the intermediate point on the sphere
 * and project it back to (lon, lat).
 *
 * Antimeridian: if the line crosses the date-change meridian
 * (Pacific, e.g. NRT → LAX), the result oscillates between +180 and -180
 * and MapLibre draws it "jumping" across the map. To avoid it,
 * we detect jumps > 180° between consecutive points and split the
 * polyline into a MultiLineString. The function returns `[][]` — a
 * list of polylines, each continuous in longitude.
 */
export function greatCircleLine(
  lon1: number,
  lat1: number,
  lon2: number,
  lat2: number,
  segments = 96,
): [number, number][][] {
  const φ1 = (lat1 * Math.PI) / 180;
  const φ2 = (lat2 * Math.PI) / 180;
  const λ1 = (lon1 * Math.PI) / 180;
  const λ2 = (lon2 * Math.PI) / 180;

  const Δφ = φ2 - φ1;
  const Δλ = λ2 - λ1;
  const a =
    Math.sin(Δφ / 2) ** 2 +
    Math.cos(φ1) * Math.cos(φ2) * Math.sin(Δλ / 2) ** 2;
  const δ = 2 * Math.atan2(Math.sqrt(a), Math.sqrt(1 - a));

  // Single point — there is no arc to draw.
  if (δ === 0 || !isFinite(δ)) {
    return [[[lon1, lat1], [lon2, lat2]]];
  }

  const points: [number, number][] = [];
  for (let i = 0; i <= segments; i++) {
    const f = i / segments;
    const A = Math.sin((1 - f) * δ) / Math.sin(δ);
    const B = Math.sin(f * δ) / Math.sin(δ);
    const x = A * Math.cos(φ1) * Math.cos(λ1) + B * Math.cos(φ2) * Math.cos(λ2);
    const y = A * Math.cos(φ1) * Math.sin(λ1) + B * Math.cos(φ2) * Math.sin(λ2);
    const z = A * Math.sin(φ1) + B * Math.sin(φ2);
    const lat = Math.atan2(z, Math.sqrt(x * x + y * y));
    let lon = Math.atan2(y, x);
    points.push([(lon * 180) / Math.PI, (lat * 180) / Math.PI]);
  }

  // Detect jumps > 180° and split the polyline there.
  const segments_out: [number, number][][] = [];
  let current: [number, number][] = [points[0]];
  for (let i = 1; i < points.length; i++) {
    const dlon = Math.abs(points[i][0] - points[i - 1][0]);
    if (dlon > 180) {
      // (04/12) Close the arc ON the 180° meridian and reopen it on the
      // other side, so no gap is left where it crosses.
      const [aLon, aLat] = points[i - 1];
      const [bLon0, bLat] = points[i];
      const edge = aLon > 0 ? 180 : -180;
      const bLon = aLon > 0 ? bLon0 + 360 : bLon0 - 360;
      const t = bLon === aLon ? 0 : (edge - aLon) / (bLon - aLon);
      const lat = aLat + (bLat - aLat) * Math.max(0, Math.min(1, t));
      current.push([edge, lat]);
      segments_out.push(current);
      current = [[-edge, lat], points[i]];
    } else {
      current.push(points[i]);
    }
  }
  if (current.length > 0) segments_out.push(current);
  return segments_out;
}
