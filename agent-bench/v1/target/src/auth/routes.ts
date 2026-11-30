import { readBody } from "../http/body";
import { requireUser } from "../http/guards";
import { created, json, noContent } from "../http/respond";
import type { Router } from "../http/router";
import { DomainError } from "../util/result";
import { object, string } from "../util/schema";
import type { AuthService } from "./auth-service";
import { permissionsOf } from "./permissions";
import { clientIp } from "./tokens";
import type { UserService } from "./users";

const registerBody = object({
  email: string({ min: 3, max: 254 }),
  password: string({ min: 1, max: 128, trim: false }),
  name: string({ min: 1, max: 120 }),
});

const loginBody = object({
  email: string({ min: 1, max: 254 }),
  password: string({ min: 1, max: 128, trim: false }),
});

export function registerAuthRoutes(router: Router, auth: AuthService, users: UserService): void {
  router.post("/api/auth/register", async (ctx) => created(await auth.register(await readBody(ctx, registerBody))));

  router.post("/api/auth/login", async (ctx) => {
    const body = await readBody(ctx, loginBody);
    return json(await auth.login(body.email, body.password, clientIp(ctx.req)));
  });

  router.post("/api/auth/logout", (ctx) => {
    if (ctx.principal) auth.logout(ctx.principal.sessionId);
    return noContent();
  });

  router.get("/api/auth/me", (ctx) => {
    const principal = requireUser(ctx);
    const user = users.get(principal.userId);
    if (!user) throw new DomainError("unauthorized", "sign in required");
    return json({ user: users.toPublic(user), permissions: permissionsOf(user.role) });
  });
}
