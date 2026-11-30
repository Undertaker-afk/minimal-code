import { DomainError } from "../util/result";

export interface PickupPoint {
  id: string;
  name: string;
  address: { line1: string; city: string; postalCode: string; country: string };
  carrier: string;
  capacityPerSlot: number;
  active: boolean;
}

export class PickupPointStore {
  private readonly byId = new Map<string, PickupPoint>();

  register(point: PickupPoint): PickupPoint {
    if (this.byId.has(point.id)) throw DomainError.conflict(`pickup point ${point.id} exists`);
    this.byId.set(point.id, { ...point, address: { ...point.address } });
    return this.get(point.id);
  }

  get(id: string): PickupPoint {
    const p = this.byId.get(id);
    if (!p) throw DomainError.notFound("pickup_point", id);
    return { ...p, address: { ...p.address } };
  }

  list(activeOnly = false): PickupPoint[] {
    const all = [...this.byId.values()].map((p) => ({ ...p, address: { ...p.address } }));
    return activeOnly ? all.filter((p) => p.active) : all;
  }

  deactivate(id: string): PickupPoint {
    const p = this.byId.get(id);
    if (!p) throw DomainError.notFound("pickup_point", id);
    p.active = false;
    return this.get(id);
  }
}