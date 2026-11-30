import { readBody } from "../http/body";
import { json, created } from "../http/respond";
import type { Router } from "../http/router";
import { DomainError } from "../util/result";
import { array, boolean, int, object, optional, string } from "../util/schema";
import type { GiftCardService } from "./service";
import { toPublicCard } from "./service";

const issueSchema = object({
  amount: int({ min: 1 }),
  purchaserEmail: optional(string()),
  recipientEmail: optional(string()),
  note: optional(string()),
  expiresAt: optional(string()),
});

const redeemSchema = object({
  code: string(),
  amount: int({ min: 1 }),
  reference: optional(string()),
  note: optional(string()),
});

const adjustSchema = object({
  amount: int(),
  reference: optional(string()),
  note: optional(string()),
});

const lookupSchema = object({
  code: string(),
});

const voidSchema = object({
  reason: optional(string()),
});

const transferSchema = object({
  fromCardId: string(),
  toCode: string(),
  amount: int({ min: 1 }),
  reference: optional(string()),
});

const batchIssueSchema = object({
  count: int({ min: 1, max: 100 }),
  amount: int({ min: 1 }),
  purchaserEmail: optional(string()),
  recipientEmail: optional(string()),
  note: optional(string()),
  expiresAt: optional(string()),
});

const reconcileSchema = object({
  adjustments: array(object({
    kind: string(),
    amount: int(),
    reference: optional(string()),
    note: optional(string()),
  })),
});

export function registerGiftCardRoutes(router: Router, service: GiftCardService): void {
  router.post("/api/giftcards", async (ctx) => {
    const body = await readBody(ctx, issueSchema);
    const card = service.issue(body);
    return created({ giftCard: toPublicCard(card) });
  });

  router.get("/api/giftcards", (ctx) => {
    const status = ctx.query.get("status") as any;
    const purchaserEmail = ctx.query.get("purchaserEmail") ?? undefined;
    const recipientEmail = ctx.query.get("recipientEmail") ?? undefined;
    const search = ctx.query.get("search") ?? undefined;
    const minBalance = ctx.query.get("minBalance");
    const maxBalance = ctx.query.get("maxBalance");
    const limit = ctx.query.get("limit");
    const offset = ctx.query.get("offset");
    const page = service.query({
      status: status || undefined,
      purchaserEmail,
      recipientEmail,
      search,
      minBalance: minBalance ? Number(minBalance) : undefined,
      maxBalance: maxBalance ? Number(maxBalance) : undefined,
      limit: limit ? Number(limit) : undefined,
      offset: offset ? Number(offset) : undefined,
    });
    return json({ ...page, items: page.items.map(toPublicCard) });
  });

  router.get("/api/giftcards/expiring", (ctx) => {
    const days = Number(ctx.query.get("days") ?? "30");
    const cards = service.expiringWithin(Number.isFinite(days) ? days : 30);
    return json({ items: cards.map(toPublicCard) });
  });

  router.post("/api/giftcards/expire-sweep", () => {
    const result = service.expireSweep();
    return json({ count: result.count, items: result.expired.map(toPublicCard) });
  });

  router.post("/api/giftcards/batch", async (ctx) => {
    const body = await readBody(ctx, batchIssueSchema);
    const result = service.batchIssue(body);
    return created({
      totalIssued: result.totalIssued,
      count: result.cards.length,
      items: result.cards.map(toPublicCard),
    });
  });

  router.get("/api/giftcards/:id", (ctx) => {
    const card = service.get(ctx.params.id);
    const days = service.daysUntilExpiry(card.id);
    return json({ giftCard: toPublicCard(card), daysUntilExpiry: days });
  });

  router.get("/api/giftcards/:id/summary", (ctx) => {
    const summary = service.getSummary(ctx.params.id);
    return json({ ...summary, card: toPublicCard(summary.card) });
  });

  router.get("/api/giftcards/:id/reconcile", (ctx) => {
    return json(service.reconcileSummary(ctx.params.id));
  });

  router.post("/api/giftcards/:id/reconcile", async (ctx) => {
    const body = await readBody(ctx, reconcileSchema);
    const adjustments = (body.adjustments as any[]).map((a) => ({
      kind: a.kind,
      amount: a.amount,
      reference: a.reference,
      note: a.note,
    }));
    for (const a of adjustments) {
      if (!["issued", "redeemed", "adjusted", "voided", "expired"].includes(a.kind)) {
        throw DomainError.invalid(`invalid ledger kind: ${a.kind}`);
      }
    }
    const result = service.reconcile({ cardId: ctx.params.id, adjustments });
    return json({ ...result, card: toPublicCard(result.card) });
  });

  router.post("/api/giftcards/redeem", async (ctx) => {
    const body = await readBody(ctx, redeemSchema);
    const result = service.redeem(body);
    return json({
      giftCard: toPublicCard(result.card),
      redeemed: result.redeemed,
      remaining: result.remaining,
      entry: result.entry,
    });
  });

  router.post("/api/giftcards/:id/adjust", async (ctx) => {
    const body = await readBody(ctx, adjustSchema);
    const result = service.adjust(ctx.params.id, body);
    return json({ giftCard: toPublicCard(result.card), entry: result.entry });
  });

  router.post("/api/giftcards/:id/void", async (ctx) => {
    const body = await readBody(ctx, voidSchema);
    const card = service.void(ctx.params.id, body.reason);
    return json({ giftCard: toPublicCard(card) });
  });

  router.post("/api/giftcards/transfer", async (ctx) => {
    const body = await readBody(ctx, transferSchema);
    const result = service.transfer(body);
    return json({
      from: toPublicCard(result.fromCard),
      to: toPublicCard(result.toCard),
      redeemed: result.redeemed,
      remainingFrom: result.remainingFrom,
      remainingTo: result.remainingTo,
      entry: result.entry,
    });
  });

  router.post("/api/giftcards/lookup", async (ctx) => {
    const body = await readBody(ctx, lookupSchema);
    const card = service.getByCode(body.code);
    return json({ giftCard: toPublicCard(card) });
  });

  router.post("/api/giftcards/balance", async (ctx) => {
    const body = await readBody(ctx, lookupSchema);
    return json(service.balance(body.code));
  });

  router.post("/api/giftcards/validate-code", async (ctx) => {
    const body = await readBody(ctx, lookupSchema);
    return json(service.validateCode(body.code));
  });
}