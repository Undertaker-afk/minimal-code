import { describe, expect, test } from "bun:test";
import { signPayload } from "../../src/payments";
import type { PaymentIntent, Refund } from "../../src/payments";
import { VISA, customer, setup, staff } from "./helpers";

async function paidIntent(env: ReturnType<typeof setup>, card = VISA) {
  const res = await env.call("POST", "/api/payments/intents", { orderId: "ord_1", method: "card" });
  const intent = (await res.json()) as PaymentIntent;
  const confirmed = await env.call("POST", `/api/payments/intents/${intent.id}/confirm`, { card });
  return (await confirmed.json()) as PaymentIntent;
}

describe("intents", () => {
  test("create takes the amount from amountDue", async () => {
    const env = setup();
    const res = await env.call("POST", "/api/payments/intents", { orderId: "ord_1", method: "card" });
    expect(res.status).toBe(201);
    expect(await res.json()).toMatchObject({ id: "pi_1", amount: 5000, currency: "EUR", status: "requires_confirmation", refunded: 0 });
  });

  test("unknown order is 404, bad method is 400", async () => {
    const env = setup();
    expect((await env.call("POST", "/api/payments/intents", { orderId: "nope", method: "card" })).status).toBe(404);
    expect((await env.call("POST", "/api/payments/intents", { orderId: "ord_1", method: "cash" })).status).toBe(400);
  });

  test("successful card payment emits payment.succeeded and blocks a second intent", async () => {
    const env = setup();
    const intent = await paidIntent(env);
    expect(intent).toMatchObject({ status: "succeeded", card: { brand: "visa", last4: "4242" } });
    expect(env.events.map((e) => e.name)).toEqual(["payment.succeeded"]);
    expect(env.payments.forOrder("ord_1")?.status).toBe("succeeded");
    expect((await env.call("POST", "/api/payments/intents", { orderId: "ord_1", method: "card" })).status).toBe(409);
  });

  test("declines return 200 with failed status and allow a retry", async () => {
    const env = setup();
    const declined = await paidIntent(env, { ...VISA, number: "4000000000000002" });
    expect(declined).toMatchObject({ status: "failed", failureReason: "card_declined" });
    const poor = await paidIntent(env, { ...VISA, number: "4000000000009995" });
    expect(poor.failureReason).toBe("insufficient_funds");
    expect(env.events.filter((e) => e.name === "payment.failed")).toHaveLength(2);
    expect(env.payments.forOrder("ord_1")?.id).toBe(poor.id);
  });

  test("expired card fails, invalid number is 400", async () => {
    const env = setup();
    expect((await paidIntent(env, { ...VISA, expYear: 2025 })).failureReason).toBe("expired_card");
    const res = await env.call("POST", "/api/payments/intents", { orderId: "ord_1", method: "card" });
    const { id } = (await res.json()) as PaymentIntent;
    const bad = await env.call("POST", `/api/payments/intents/${id}/confirm`, { card: { ...VISA, number: "4242424242424241" } });
    expect(bad.status).toBe(400);
    expect(env.payments.get(id)?.status).toBe("requires_confirmation");
  });

  test("confirming twice is a conflict", async () => {
    const env = setup();
    const intent = await paidIntent(env);
    expect((await env.call("POST", `/api/payments/intents/${intent.id}/confirm`, { card: VISA })).status).toBe(409);
  });

  test("concurrent confirms are serialized per intent", async () => {
    const env = setup();
    const intent = env.payments.create("ord_1", "card");
    const results = await Promise.allSettled([env.payments.confirm(intent.id, VISA), env.payments.confirm(intent.id, VISA)]);
    expect(results.map((r) => r.status).sort()).toEqual(["fulfilled", "rejected"]);
    expect(env.events.filter((e) => e.name === "payment.succeeded")).toHaveLength(1);
  });

  test("invoice payments succeed with number and due date", async () => {
    const env = setup();
    const res = await env.call("POST", "/api/payments/intents", { orderId: "ord_2", method: "invoice" });
    const { id } = (await res.json()) as PaymentIntent;
    const intent = (await (await env.call("POST", `/api/payments/intents/${id}/confirm`, {})).json()) as PaymentIntent;
    expect(intent).toMatchObject({ status: "succeeded", method: "invoice", invoice: { number: "INV-2026-000001", dueDate: "2026-03-24" } });
    const inv = await env.call("GET", `/api/admin/payments/${id}/invoice`, undefined, { principal: staff });
    expect(await inv.json()).toMatchObject({ total: 1234, orderId: "ord_2" });
  });

  test("cancel only from requires_confirmation; GET unknown is 404", async () => {
    const env = setup();
    const intent = env.payments.create("ord_1", "card");
    expect(((await (await env.call("POST", `/api/payments/intents/${intent.id}/cancel`)).json()) as PaymentIntent).status).toBe("canceled");
    expect((await env.call("POST", `/api/payments/intents/${intent.id}/cancel`)).status).toBe(409);
    expect((await env.call("GET", "/api/payments/intents/pi_99")).status).toBe(404);
  });
});

describe("refunds", () => {
  test("partial then full refund updates status and ledger", async () => {
    const env = setup();
    const intent = await paidIntent(env);
    const r1 = await env.call("POST", `/api/admin/payments/${intent.id}/refunds`, { amount: 1500, reason: "damaged" }, { principal: staff });
    expect(r1.status).toBe(201);
    expect(await r1.json()).toMatchObject({ id: "re_1", amount: 1500, orderId: "ord_1", reason: "damaged", at: "2026-03-10T10:00:00.000Z" });
    expect(env.payments.get(intent.id)).toMatchObject({ status: "partially_refunded", refunded: 1500 });
    env.clock.advance(86_400_000);
    const r2 = (await (await env.call("POST", `/api/admin/payments/${intent.id}/refunds`, {}, { principal: staff })).json()) as Refund;
    expect(r2.amount).toBe(3500);
    expect(env.payments.get(intent.id)?.status).toBe("refunded");
    expect(env.events.filter((e) => e.name === "payment.refunded")).toHaveLength(2);
    const day2 = env.payments.refundsBetween({ from: new Date("2026-03-11T00:00:00Z"), to: new Date("2026-03-12T00:00:00Z") });
    expect(day2.map((r) => r.id)).toEqual(["re_2"]);
    expect(env.payments.listRefunds()).toHaveLength(2);
    expect((await env.call("POST", `/api/admin/payments/${intent.id}/refunds`, {}, { principal: staff })).status).toBe(409);
  });

  test("refund routes require staff", async () => {
    const env = setup();
    const intent = await paidIntent(env);
    expect((await env.call("POST", `/api/admin/payments/${intent.id}/refunds`, {})).status).toBe(401);
    expect((await env.call("POST", `/api/admin/payments/${intent.id}/refunds`, {}, { principal: customer })).status).toBe(403);
  });

  test("admin list is paginated, newest first", async () => {
    const env = setup();
    env.payments.create("ord_1", "card");
    env.payments.create("ord_2", "invoice");
    const page = (await (await env.call("GET", "/api/admin/payments?limit=1", undefined, { principal: staff })).json()) as { items: PaymentIntent[]; total: number };
    expect(page.total).toBe(2);
    expect(page.items.map((i) => i.id)).toEqual(["pi_2"]);
  });
});

describe("webhooks", () => {
  const send = (env: ReturnType<typeof setup>, event: unknown, secret = env.p.config.webhookSecret) => {
    const raw = JSON.stringify(event);
    const header = signPayload(secret, raw, Math.floor(env.clock.now().getTime() / 1000));
    return env.call("POST", "/api/payments/webhooks/card", undefined, { raw, headers: { "x-shopkeep-signature": header } });
  };

  test("settles a processing intent once; replays are ignored", async () => {
    const env = setup();
    const pending = await paidIntent(env, { ...VISA, number: "4000000000003220" });
    expect(pending.status).toBe("processing");
    const event = { id: "evt_1", type: "payment_intent.succeeded", data: { intentId: pending.id } };
    expect(await (await send(env, event)).json()).toEqual({ received: true, status: "succeeded" });
    expect(await (await send(env, event)).json()).toEqual({ received: true, duplicate: true });
    expect(env.events.filter((e) => e.name === "payment.succeeded")).toHaveLength(1);
  });

  test("failure event and bad signatures", async () => {
    const env = setup();
    const pending = await paidIntent(env, { ...VISA, number: "4000000000003220" });
    expect((await send(env, { id: "evt_2", type: "payment_intent.succeeded", data: { intentId: pending.id } }, "wrong")).status).toBe(401);
    await send(env, { id: "evt_3", type: "payment_intent.payment_failed", data: { intentId: pending.id, reason: "3ds_failed" } });
    expect(env.payments.get(pending.id)).toMatchObject({ status: "failed", failureReason: "3ds_failed" });
    expect((await send(env, { id: "evt_4", type: "payment_intent.succeeded", data: { intentId: pending.id } })).status).toBe(409);
    expect((await env.call("POST", "/api/payments/webhooks/paypal", {})).status).toBe(404);
  });
});
