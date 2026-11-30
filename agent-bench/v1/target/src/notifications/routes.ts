import { readBody } from "../http/body";
import { requireRole, requireUser } from "../http/guards";
import { json } from "../http/respond";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { paginate, pageRequest } from "../util/pagination";
import { DomainError } from "../util/result";
import { boolean, object, optional } from "../util/schema";
import type { MessageStatus, Outbox } from "./outbox";
import type { PreferenceStore } from "./preferences";

const preferencesSchema = object({ orderUpdates: optional(boolean()), marketing: optional(boolean()), sms: optional(boolean()) });
const STATUSES: MessageStatus[] = ["queued", "sent", "failed", "dead"];

export function registerNotificationRoutes(router: Router, p: Platform, outbox: Outbox, prefs: PreferenceStore): void {
  router.get("/api/account/notifications/preferences", (ctx) => json(prefs.get(requireUser(ctx).email)));

  router.put("/api/account/notifications/preferences", async (ctx) => {
    const user = requireUser(ctx);
    const patch = await readBody(ctx, preferencesSchema);
    return json(prefs.set(user.email, patch));
  });

  router.get("/api/admin/notifications/outbox", (ctx) => {
    requireRole(ctx, "staff");
    const status = ctx.query.get("status") || undefined;
    if (status && !STATUSES.includes(status as MessageStatus)) throw DomainError.invalid(`status must be one of ${STATUSES.join(", ")}`);
    const items = outbox.list(status as MessageStatus | undefined).reverse();
    return json(paginate(items, pageRequest(ctx.query)));
  });

  router.post("/api/admin/notifications/process", async (ctx) => {
    requireRole(ctx, "staff");
    return json(await outbox.process(p.clock.now()));
  });
}
