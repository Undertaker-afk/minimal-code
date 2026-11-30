import type { Cents } from "../money";

/** Facts published on the platform event bus. Timestamps are ISO strings. */
export type ShopEvents = {
  "customer.registered": { customerId: string; email: string; name: string; at: string };
  "customer.updated": { customerId: string; at: string };
  "customer.erased": { customerId: string; email: string; at: string };
  "auth.login": { userId: string; email: string; role: string; at: string };
  "auth.login_failed": { email: string; at: string };
  "order.placed": {
    orderId: string;
    customerId?: string;
    email: string;
    name: string;
    country: string;
    lines: { sku: string; category: string; unitPrice: Cents; qty: number }[];
    /** Goods total after discounts (the core order's `totals.total`). */
    goodsTotal: Cents;
    shipping: Cents;
    grandTotal: Cents;
    couponCodes: string[];
    at: string;
  };
  "order.status_changed": { orderId: string; from: string; to: string; at: string };
  "payment.succeeded": { paymentId: string; orderId: string; amount: Cents; method: string; at: string };
  "payment.failed": { paymentId: string; orderId: string; reason: string; at: string };
  "payment.refunded": { paymentId: string; refundId: string; orderId: string; amount: Cents; at: string };
  "shipment.created": { shipmentId: string; orderId: string; carrier: string; trackingNumber: string; at: string };
  "shipment.updated": { shipmentId: string; orderId: string; status: string; at: string };
  "flag.changed": { key: string; enabled: boolean; actor: string; at: string };
  "settings.changed": { key: string; actor: string; at: string };
  "catalog.imported": { created: number; updated: number; actor: string; at: string };
};

export type ShopEventName = keyof ShopEvents & string;
