import type { CustomerService } from "../customers/customer-service";
import type { Middleware } from "../http/context";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { AuthService } from "./auth-service";
import { createAuthMiddleware } from "./middleware";
import { defaultHasher, type PasswordHasher } from "./password";
import { SlidingWindowLimiter } from "./rate-limit";
import { registerAuthRoutes } from "./routes";
import { DEFAULT_SESSION_POLICY, SessionStore, type SessionPolicy } from "./sessions";
import { UserService } from "./users";

export { can, permissionsOf, requirePermission, type Permission } from "./permissions";
export type { PublicUser, User, UserService } from "./users";
export type { PasswordHasher } from "./password";

export interface AuthPorts {
  customers: CustomerService;
}

export interface AuthOptions {
  hasher?: PasswordHasher;
  session?: SessionPolicy;
  /** Failed logins allowed per email + ip within `loginWindowMs`. */
  maxLoginFailures?: number;
  loginWindowMs?: number;
}

export interface AuthModule {
  middleware: Middleware;
  users: UserService;
  sessions: SessionStore;
  register(router: Router): void;
}

export function createAuthModule(p: Platform, ports: AuthPorts, options: AuthOptions = {}): AuthModule {
  const users = new UserService(p, ports.customers, options.hasher ?? defaultHasher());
  const sessions = new SessionStore(p.clock, options.session ?? DEFAULT_SESSION_POLICY);
  const limiter = new SlidingWindowLimiter(p.clock, options.maxLoginFailures ?? 5, options.loginWindowMs ?? 15 * 60_000);
  const auth = new AuthService(p, ports.customers, users, sessions, limiter);
  p.bus.on("customer.erased", ({ customerId }) => auth.forgetCustomer(customerId));
  return {
    middleware: createAuthMiddleware(sessions, users),
    users,
    sessions,
    register: (router) => registerAuthRoutes(router, auth, users),
  };
}
