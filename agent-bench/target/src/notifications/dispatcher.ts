import type { Platform } from "../platform/platform";
import type { Outbox } from "./outbox";
import type { PreferenceStore } from "./preferences";
import { renderTemplate, type TemplateName } from "./templates";

export interface Recipient {
  email: string;
  name: string;
  customerId?: string;
}

export interface NotificationPorts {
  /** Phone number of a customer, for SMS (sent only when the customer opted in). */
  contact?: (customerId: string) => { phone?: string } | undefined;
  /** Recipient of an order the dispatcher has not seen an `order.placed` for (e.g. seeded orders). */
  orderContact?: (orderId: string) => Recipient | undefined;
}

/** Turns bus events into rendered outbox messages, respecting preferences. */
export function startDispatcher(p: Platform, outbox: Outbox, prefs: PreferenceStore, ports: NotificationPorts = {}): void {
  const orders = new Map<string, Recipient>();
  /** Every address used per customer, so erasure can purge them all. */
  const addresses = new Map<string, Set<string>>();

  const remember = (customerId: string | undefined, to: string) => {
    if (!customerId) return;
    const set = addresses.get(customerId) ?? new Set<string>();
    addresses.set(customerId, set.add(to));
  };

  function send(template: TemplateName, to: Recipient, data: object, kind: "account" | "order"): void {
    const pref = prefs.get(to.email);
    if (kind === "order" && !pref.orderUpdates) return;
    const now = p.clock.now();
    const msg = renderTemplate(template, { ...data, name: to.name, email: to.email });
    outbox.enqueue({ channel: "email", to: to.email, subject: msg.subject, body: msg.body, template }, now);
    remember(to.customerId, to.email);
    const phone = to.customerId ? ports.contact?.(to.customerId)?.phone : undefined;
    if (msg.sms && pref.sms && phone) {
      outbox.enqueue({ channel: "sms", to: phone, subject: msg.subject, body: msg.sms, template }, now);
      remember(to.customerId, phone);
    }
  }

  const recipientOf = (orderId: string) => orders.get(orderId) ?? ports.orderContact?.(orderId);

  p.bus.on("customer.registered", (e) => send("welcome", { email: e.email, name: e.name, customerId: e.customerId }, e, "account"));

  p.bus.on("order.placed", (e) => {
    const to = { email: e.email, name: e.name, customerId: e.customerId };
    orders.set(e.orderId, to);
    send("order_confirmation", to, e, "order");
  });

  p.bus.on("payment.succeeded", (e) => {
    const to = recipientOf(e.orderId);
    if (to) send("payment_receipt", to, e, "order");
  });

  p.bus.on("shipment.created", (e) => {
    const to = recipientOf(e.orderId);
    if (to) send("shipment_sent", to, e, "order");
  });

  p.bus.on("customer.erased", (e) => {
    outbox.purge([e.email, ...(addresses.get(e.customerId) ?? [])]);
    addresses.delete(e.customerId);
    prefs.delete(e.email);
    for (const [id, r] of orders) if (r.customerId === e.customerId || r.email.toLowerCase() === e.email.toLowerCase()) orders.delete(id);
    send("account_erased", { email: e.email, name: "" }, e, "account");
  });
}
