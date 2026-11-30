import { TtlMap } from "../util/ttl-map";
import type { NormalizedAddress } from "./types";

export interface GeoPoint {
  lat: number;
  lon: number;
}

export interface GeoResult {
  point: GeoPoint;
  source: "cache" | "stub";
  confidence: number;
}

function hash(s: string): number {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

function stubPoint(addr: Pick<NormalizedAddress, "country" | "postalCode" | "city" | "line1">): GeoPoint {
  const key = `${addr.country}|${addr.postalCode}|${addr.city}|${addr.line1}`;
  const h1 = hash(key);
  const h2 = hash(key + ":lon");
  const lat = 46 + (h1 % 12000) / 1000; // 46..58
  const lon = -5 + (h2 % 28000) / 1000; // -5..23
  return { lat: Math.round(lat * 1e6) / 1e6, lon: Math.round(lon * 1e6) / 1e6 };
}

export class StubGeocoder {
  private cache: TtlMap<string, GeoResult>;

  constructor(now: () => number = () => Date.now()) {
    this.cache = new TtlMap<string, GeoResult>(24 * 60 * 60 * 1000, now);
  }

  async geocode(addr: Pick<NormalizedAddress, "country" | "postalCode" | "city" | "line1">): Promise<GeoResult> {
    const key = `${addr.country}:${addr.postalCode}:${addr.city}:${addr.line1}`.toLowerCase();
    const cached = this.cache.get(key);
    if (cached) return { ...cached, source: "cache" };
    const result: GeoResult = { point: stubPoint(addr), source: "stub", confidence: 0.8 };
    this.cache.set(key, result);
    return result;
  }

  get size(): number {
    return this.cache.size;
  }
}

export function haversineKm(a: GeoPoint, b: GeoPoint): number {
  const R = 6371;
  const toRad = (d: number) => (d * Math.PI) / 180;
  const dLat = toRad(b.lat - a.lat);
  const dLon = toRad(b.lon - a.lon);
  const lat1 = toRad(a.lat);
  const lat2 = toRad(b.lat);
  const x = Math.sin(dLat / 2) ** 2 + Math.cos(lat1) * Math.cos(lat2) * Math.sin(dLon / 2) ** 2;
  return R * 2 * Math.atan2(Math.sqrt(x), Math.sqrt(1 - x));
}