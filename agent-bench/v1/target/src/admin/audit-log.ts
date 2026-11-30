import type { ShopEvents } from "../platform/events";
import type { Platform } from "../platform/platform";
import { IdSequence } from "../util/ids";

export interface AuditEntry {
  id: string;
  at: string;
  actor: string;
  action: string;
  target: string;
  details: Record<string, unknown>;
}

export interface AuditQuery {
  actor?: string;
  action?: string;
  from?: Date;
  to?: Date;
}

type Describe<K extends keyof ShopEvents> = (e: ShopEvents[K]) => { actor: string; target: string; details?: Record<string, unknown> };

/** How each audited bus event maps onto an entry. Actions are the event names. */
const AUDITED: { [K in keyof ShopEvents]?: Describe<K> } = {
  "customer.registered": (e) => ({ actor: e.email, target: e.customerId }),
  "customer.erased": (e) => ({ actor: "system", target: e.customerId }),
  "auth.login": (e) => ({ actor: e.email, target: e.userId, details: { role: e.role } }),
  "auth.login_failed": (e) => ({ actor: e.email, target: e.email }),
  "order.placed": (e) => ({ actor: e.customerId ?? e.email, target: e.orderId, details: { grandTotal: e.grandTotal } }),
  "order.status_changed": (e) => ({ actor: "system", target: e.orderId, details: { from: e.from, to: e.to } }),
  "payment.succeeded": (e) => ({ actor: "system", target: e.orderId, details: { paymentId: e.paymentId, amount: e.amount } }),
  "payment.failed": (e) => ({ actor: "system", target: e.orderId, details: { paymentId: e.paymentId, reason: e.reason } }),
  "payment.refunded": (e) => ({ actor: "system", target: e.orderId, details: { refundId: e.refundId, amount: e.amount } }),
  "shipment.created": (e) => ({ actor: "system", target: e.orderId, details: { carrier: e.carrier, trackingNumber: e.trackingNumber } }),
  "flag.changed": (e) => ({ actor: e.actor, target: e.key, details: { enabled: e.enabled } }),
  "settings.changed": (e) => ({ actor: e.actor, target: e.key }),
  "catalog.imported": (e) => ({ actor: e.actor, target: "catalog", details: { created: e.created, updated: e.updated } }),
};

/** In-memory append-only audit trail, capped to the most recent `capacity` entries. */
export class AuditLog {
  private entries: AuditEntry[] = [];
  private ids = new IdSequence("aud");

  constructor(private readonly p: Platform, private readonly capacity = 10_000) {
    for (const [event, describe] of Object.entries(AUDITED) as [keyof ShopEvents, Describe<keyof ShopEvents>][]) {
      p.bus.on(event, (payload) => {
        const d = describe(payload);
        this.record({ ...d, action: event, at: (payload as { at?: string }).at });
      });
    }
  }

  record(input: { actor: string; action: string; target: string; details?: Record<string, unknown>; at?: string }): AuditEntry {
    const entry: AuditEntry = {
      id: this.ids.take(),
      at: input.at ?? this.p.clock.now().toISOString(),
      actor: input.actor,
      action: input.action,
      target: input.target,
      details: input.details ?? {},
    };
    this.entries.push(entry);
    if (this.entries.length > this.capacity) this.entries.splice(0, this.entries.length - this.capacity);
    return entry;
  }

  /** Newest first. `action` matches exactly or as a prefix ending in "." (e.g. "payment."). */
  query(q: AuditQuery = {}): AuditEntry[] {
    return this.entries
      .filter((e) => {
        if (q.actor && e.actor !== q.actor) return false;
        if (q.action && e.action !== q.action && !(q.action.endsWith(".") && e.action.startsWith(q.action))) return false;
        const t = Date.parse(e.at);
        return (!q.from || t >= q.from.getTime()) && (!q.to || t < q.to.getTime());
      })
      .reverse();
  }
}
