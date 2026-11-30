import { DomainError } from "../util/result";
import type { DeliveryRoute, RouteStop } from "./types";

export interface PlanInput {
  orderId: string;
  country: string;
  city: string;
  postalCode?: string;
  line1?: string;
}

const ZONES: Record<string, string> = {
  DE: "domestic", AT: "eu1", BE: "eu1", CZ: "eu1", DK: "eu1", FR: "eu1", LU: "eu1", NL: "eu1", PL: "eu1",
  BG: "eu2", CY: "eu2", EE: "eu2", ES: "eu2", FI: "eu2", GR: "eu2", HR: "eu2", HU: "eu2",
  IE: "eu2", IT: "eu2", LT: "eu2", LV: "eu2", MT: "eu2", PT: "eu2", RO: "eu2", SE: "eu2", SI: "eu2", SK: "eu2",
  CH: "non_eu", GB: "non_eu", NO: "non_eu",
};

export function zoneForCountry(country: string): string {
  return ZONES[country.trim().toUpperCase()] ?? "unknown";
}

export function transitDays(zone: string): number {
  if (zone === "domestic") return 1;
  if (zone === "eu1") return 3;
  if (zone === "eu2") return 5;
  return 7;
}

export function estimateArrival(base: Date, zone: string, stopIndex: number): string {
  const days = transitDays(zone) + Math.floor(stopIndex / 10); // small grouping delay
  const d = new Date(base.getTime() + days * 86_400_000);
  // skip Sunday
  if (d.getUTCDay() === 0) d.setUTCDate(d.getUTCDate() + 1);
  return d.toISOString().slice(0, 10);
}

export function groupByZone(orders: PlanInput[]): Map<string, PlanInput[]> {
  const m = new Map<string, PlanInput[]>();
  for (const o of orders) {
    const z = zoneForCountry(o.country);
    const arr = m.get(z);
    if (arr) arr.push(o);
    else m.set(z, [o]);
  }
  return m;
}

export class RoutePlanner {
  private readonly routes = new Map<string, DeliveryRoute>();
  private seq = 1;

  constructor(private readonly now: () => Date) {}

  plan(orders: PlanInput[], promisedDate?: string): DeliveryRoute {
    if (orders.length === 0) throw DomainError.invalid("at least one order required");
    if (orders.length > 200) throw DomainError.invalid("too many orders for a single route");
    const zone = zoneForCountry(orders[0].country);
    // validate all same zone for a single route
    for (const o of orders) {
      const z = zoneForCountry(o.country);
      if (z !== zone) throw DomainError.invalid(`mixed zones in one route: ${zone} vs ${z}`);
    }
    const now = this.now();
    const stops: RouteStop[] = orders.map((o, i) => ({
      id: `st_${this.seq}_${i + 1}`,
      address: { line1: o.line1 ?? "", city: o.city, postalCode: o.postalCode ?? "", country: o.country },
      zone,
      estimatedArrival: estimateArrival(now, zone, i),
    }));
    const lastArrival = stops[stops.length - 1].estimatedArrival;
    const route: DeliveryRoute = {
      id: `rt_${this.seq++}`,
      name: `Route ${zone.toUpperCase()}-${String(this.seq - 1).padStart(2, "0")}`,
      zone,
      stops,
      promisedDate: promisedDate ?? lastArrival,
      cutoff: new Date(now.getTime() + 12 * 3600_000).toISOString(),
      carrier: zone === "domestic" ? "DHL" : zone === "non_eu" ? "UPS" : "DPD",
      status: "planned",
    };
    // promised date cannot be before last arrival
    if (route.promisedDate < lastArrival) {
      throw DomainError.invalid("promisedDate is before last estimated arrival", [
        { path: "promisedDate", message: `must be >= ${lastArrival}` },
      ]);
    }
    this.routes.set(route.id, route);
    return { ...route, stops: route.stops.map((s) => ({ ...s, address: { ...s.address } })) };
  }

  get(id: string): DeliveryRoute {
    const r = this.routes.get(id);
    if (!r) throw DomainError.notFound("route", id);
    return { ...r, stops: r.stops.map((s) => ({ ...s, address: { ...s.address } })) };
  }

  start(id: string): DeliveryRoute {
    const r = this.require(id);
    if (r.status !== "planned") throw DomainError.conflict(`route ${id} is ${r.status}`);
    r.status = "in_progress";
    return this.get(id);
  }

  complete(id: string): DeliveryRoute {
    const r = this.require(id);
    if (r.status !== "in_progress") throw DomainError.conflict(`route ${id} is ${r.status}`);
    r.status = "completed";
    return this.get(id);
  }

  list(): DeliveryRoute[] {
    return [...this.routes.values()].map((r) => this.get(r.id));
  }

  private require(id: string): DeliveryRoute {
    const r = this.routes.get(id);
    if (!r) throw DomainError.notFound("route", id);
    return r;
  }
}