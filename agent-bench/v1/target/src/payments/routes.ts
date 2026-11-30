import { readBody, readText } from "../http/body";
import { created, json } from "../http/respond";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { DomainError } from "../util/result";
import { int, literal, object, optional, string, validate } from "../util/schema";
import type { PaymentService } from "./payment-service";
import { ReplayGuard, SIGNATURE_HEADER, verifySignature, webhookEventSchema } from "./webhooks";

const createSchema = object({ orderId: string({ min: 1, max: 64 }), method: literal("card", "invoice") });

const confirmSchema = object({
  card: optional(
    object({
      number: string({ min: 12, max: 23 }),
      expMonth: int({ min: 1, max: 12 }),
      expYear: int({ min: 0, max: 2100 }),
      cvc: string({ min: 3, max: 4 }),
      name: string({ min: 1, max: 120 }),
    }),
  ),
});

const PROVIDERS = new Set(["card"]);

export function registerPaymentRoutes(router: Router, p: Platform, payments: PaymentService): void {
  const replay = new ReplayGuard(p.clock);

  router.post("/api/payments/intents", async (ctx) => {
    const body = await readBody(ctx, createSchema);
    const intent = payments.create(body.orderId, body.method);
    return created(intent, `/api/payments/intents/${intent.id}`);
  });

  router.get("/api/payments/intents/:id", (ctx) => {
    const intent = payments.get(ctx.params.id);
    if (!intent) throw DomainError.notFound("payment", ctx.params.id);
    return json(intent);
  });

  router.post("/api/payments/intents/:id/confirm", async (ctx) => {
    const body = await readBody(ctx, confirmSchema);
    return json(await payments.confirm(ctx.params.id, body.card));
  });

  router.post("/api/payments/intents/:id/cancel", async (ctx) => json(await payments.cancel(ctx.params.id)));

  router.post("/api/payments/webhooks/:provider", async (ctx) => {
    if (!PROVIDERS.has(ctx.params.provider)) throw DomainError.notFound("payment provider", ctx.params.provider);
    const raw = await readText(ctx.req);
    verifySignature(ctx.req.headers.get(SIGNATURE_HEADER), raw, p.config.webhookSecret, p.clock.now());
    let parsed: unknown;
    try {
      parsed = JSON.parse(raw);
    } catch {
      throw DomainError.invalid("webhook body must be valid JSON");
    }
    const event = validate(webhookEventSchema, parsed, "webhook event");
    if (!replay.firstDelivery(event.id)) return json({ received: true, duplicate: true });
    const outcome =
      event.type === "payment_intent.succeeded"
        ? ({ status: "succeeded" } as const)
        : ({ status: "failed", reason: event.data.reason ?? "authentication_failed" } as const);
    const intent = await payments.completeFromProvider(event.data.intentId, outcome);
    return json({ received: true, status: intent.status });
  });
}
