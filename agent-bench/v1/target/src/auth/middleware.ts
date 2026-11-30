import type { Middleware } from "../http/context";
import type { SessionStore } from "./sessions";
import { bearerToken } from "./tokens";
import type { UserService } from "./users";

/**
 * Resolves `Authorization: Bearer` into `ctx.principal`. Missing, unknown or expired tokens
 * simply leave the request anonymous; routes decide whether that is acceptable.
 */
export function createAuthMiddleware(sessions: SessionStore, users: UserService): Middleware {
  return async (ctx, next) => {
    const token = bearerToken(ctx.req.headers.get("authorization"));
    const session = token ? sessions.touch(token) : undefined;
    const user = session && users.get(session.userId);
    if (session && user) {
      ctx.principal = { userId: user.id, email: user.email, role: user.role, sessionId: session.id };
      if (user.customerId) ctx.principal.customerId = user.customerId;
    }
    return next();
  };
}
