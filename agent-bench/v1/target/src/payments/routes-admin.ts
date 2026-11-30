import { requireRole } from "../http/guards";
import { readBody } from "../http/body";
import { created, json } from "../http/respond";
import type { Router } from "../http/router";
import { pageRequest, paginate } from "../util/pagination";
import { DomainError } from "../util/result";
import { int, object, optional, string } from "../util/schema";
import type { PaymentService } from "./payment-service";

const refundSchema = object({ amount: optional(int({ min: 1 })), reason: optional(string({ max: 200 })) });

export function registerPaymentAdminRoutes(router: Router, payments: PaymentService): void {
  router.get("/api/admin/payments", (ctx) => {
    requireRole(ctx, "staff");
    return json(paginate(payments.all(), pageRequest(ctx.query)));
  });

  router.get("/api/admin/payments/:id/refunds", (ctx) => {
    requireRole(ctx, "staff");
    if (!payments.get(ctx.params.id)) throw DomainError.notFound("payment", ctx.params.id);
    return json(payments.refundsFor(ctx.params.id));
  });

  router.post("/api/admin/payments/:id/refunds", async (ctx) => {
    requireRole(ctx, "staff");
    const body = await readBody(ctx, refundSchema);
    return created(await payments.refund(ctx.params.id, body.amount, body.reason));
  });

  router.get("/api/admin/payments/:id/invoice", (ctx) => {
    requireRole(ctx, "staff");
    const invoice = payments.invoiceFor(ctx.params.id);
    if (!invoice) throw DomainError.notFound("invoice for payment", ctx.params.id);
    return json(invoice);
  });
}
