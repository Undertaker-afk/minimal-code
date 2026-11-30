import type { RouteStop } from "./types";

export function nearestNeighborOrder(stops: RouteStop[], startLat = 52.52, startLon = 13.405): RouteStop[] {
  // Simple heuristic: sort by distance from a fixed start (warehouse Berlin) then by lat/lon
  // This is a deterministic stub, not a real TSP solver.
  const remaining = stops.map((s, i) => ({ s, i }));
  const ordered: RouteStop[] = [];
  let curLat = startLat;
  let curLon = startLon;
  while (remaining.length > 0) {
    let bestIdx = 0;
    let bestDist = Infinity;
    for (let i = 0; i < remaining.length; i++) {
      const { s } = remaining[i];
      // approximate distance using city hash as proxy (no real geocoding here)
      const d = pseudoDistance(curLat, curLon, s.address.city, s.address.country);
      if (d < bestDist) { bestDist = d; bestIdx = i; }
    }
    const [picked] = remaining.splice(bestIdx, 1);
    ordered.push(picked.s);
    // move cursor using pseudo coords
    const pc = pseudoCoords(picked.s.address.city, picked.s.address.country);
    curLat = pc.lat; curLon = pc.lon;
  }
  return ordered;
}

function hash(s: string): number {
  let h = 0;
  for (let i = 0; i < s.length; i++) h = (Math.imul(31, h) + s.charCodeAt(i)) | 0;
  return Math.abs(h);
}

function pseudoCoords(city: string, country: string): { lat: number; lon: number } {
  const h = hash(`${country}:${city}`);
  return { lat: 46 + (h % 12000) / 1000, lon: -5 + ((h >>> 8) % 28000) / 1000 };
}

function pseudoDistance(lat: number, lon: number, city: string, country: string): number {
  const p = pseudoCoords(city, country);
  const dLat = lat - p.lat;
  const dLon = lon - p.lon;
  return Math.sqrt(dLat * dLat + dLon * dLon);
}

export function resequenceStops(stops: RouteStop[]): RouteStop[] {
  return nearestNeighborOrder(stops).map((s, i) => ({ ...s, id: s.id || `st_${i + 1}` }));
}