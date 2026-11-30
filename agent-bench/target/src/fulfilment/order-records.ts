import { nowIso, type Platform } from "../platform/platform";
import { DomainError } from "../util/result";
import { assertTransition } from "./status-machine";
import type { OrderRecord, OrderStatus } from "./types";

/** In-memory repository of fulfilment records, keyed by core order id, in registration order. */
export class OrderRecords {
  private byId = new Map<string, OrderRecord>();

  constructor(private readonly p: Platform) {}

  add(record: OrderRecord): void {
    if (this.byId.has(record.orderId)) throw DomainError.conflict(`order ${record.orderId} is already registered`);
    this.byId.set(record.orderId, record);
  }

  get(orderId: string): OrderRecord | undefined {
    return this.byId.get(orderId);
  }

  require(orderId: string): OrderRecord {
    const r = this.byId.get(orderId);
    if (!r) throw DomainError.notFound("order", orderId);
    return r;
  }

  /** Newest first. */
  all(): OrderRecord[] {
    return [...this.byId.values()].reverse();
  }

  forCustomer(customerId: string): OrderRecord[] {
    return this.all().filter((r) => r.customerId === customerId);
  }

  /** Moves an order along the status machine, records history and publishes the change. */
  transition(orderId: string, to: OrderStatus): OrderRecord {
    const r = this.require(orderId);
    const from = r.status;
    assertTransition(from, to);
    const at = nowIso(this.p);
    r.status = to;
    r.history.push({ at, from, to });
    this.p.bus.emit("order.status_changed", { orderId, from, to, at });
    return r;
  }

  /** GDPR erasure: personal data goes, the country stays for tax and reporting. */
  anonymize(customerId: string, email: string): number {
    let count = 0;
    for (const r of this.byId.values()) {
      if (r.customerId !== customerId && r.email.toLowerCase() !== email.toLowerCase()) continue;
      r.customerId = undefined;
      r.email = `erased-${r.orderId}@invalid`;
      r.name = "Erased customer";
      r.address = { line1: "", city: "", postalCode: "", country: r.address.country };
      count++;
    }
    return count;
  }
}
