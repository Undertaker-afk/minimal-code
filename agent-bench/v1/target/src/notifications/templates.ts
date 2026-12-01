import { formatMoney } from "../money";
import { compile, render, type Filter } from "./template";

export const filters: Record<string, Filter> = {
  money: (v) => (typeof v === "number" ? formatMoney(v) : ""),
  date: (v) => (typeof v === "string" || v instanceof Date ? new Date(v).toISOString().slice(0, 10) : ""),
  upper: (v) => String(v ?? "").toUpperCase(),
};

export type TemplateName = "welcome" | "order_confirmation" | "payment_receipt" | "shipment_sent" | "account_erased";

interface TemplateSource {
  subject: string;
  html: string;
  sms?: string;
}

const SOURCES: Record<TemplateName, TemplateSource> = {
  welcome: {
    subject: "Welcome to shopkeep, {{name}}",
    html: "<p>Hi {{name}},</p><p>your account is ready. Happy brewing!</p>",
  },
  order_confirmation: {
    subject: "Order {{orderId|upper}} confirmed",
    html:
      "<p>Hi {{name}}, thanks for your order of {{at|date}}.</p><ul>{{#each lines}}<li>{{qty}} × {{sku}} — {{unitPrice|money}}</li>{{/each}}</ul>" +
      "{{#if shipping}}<p>Shipping: {{shipping|money}}</p>{{else}}<p>Free shipping</p>{{/if}}<p><b>Total: {{grandTotal|money}}</b></p>",
    sms: "shopkeep: order {{orderId}} confirmed, total {{grandTotal|money}}.",
  },
  payment_receipt: {
    subject: "Payment received for order {{orderId}}",
    html: "<p>Hi {{name}}, we received {{amount|money}} by {{method}} on {{at|date}}.</p>",
  },
  shipment_sent: {
    subject: "Your order {{orderId}} is on its way",
    html: "<p>Hi {{name}}, your parcel left with {{carrier}}. Tracking number: {{trackingNumber}}.</p>",
    sms: "shopkeep: order {{orderId}} shipped with {{carrier}}, tracking {{trackingNumber}}.",
  },
  account_erased: {
    subject: "Your shopkeep account was deleted",
    html: "<p>As requested, we deleted the account and personal data for {{email}}.</p>",
  },
};

const compiled = Object.fromEntries(
  Object.entries(SOURCES).map(([name, s]) => [name, { subject: compile(s.subject), html: compile(s.html), sms: s.sms ? compile(s.sms) : undefined }]),
) as Record<TemplateName, { subject: ReturnType<typeof compile>; html: ReturnType<typeof compile>; sms?: ReturnType<typeof compile> }>;

export interface Rendered {
  subject: string;
  body: string;
  sms?: string;
}

export function renderTemplate(name: TemplateName, data: unknown): Rendered {
  const t = compiled[name];
  const subject = render(t.subject, data, filters, { escape: false });
  const body = render(t.html, data, filters);
  return t.sms ? { subject, body, sms: render(t.sms, data, filters, { escape: false }) } : { subject, body };
}
