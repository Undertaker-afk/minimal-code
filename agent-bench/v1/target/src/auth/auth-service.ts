import type { CustomerService } from "../customers/customer-service";
import { nowIso, type Platform } from "../platform/platform";
import { DomainError } from "../util/result";
import { assertPasswordPolicy } from "./password";
import type { SlidingWindowLimiter } from "./rate-limit";
import type { SessionStore } from "./sessions";
import type { PublicUser, UserService } from "./users";

export interface SignedIn {
  token: string;
  user: PublicUser;
}

/** Registration, login and logout flows on top of users, sessions and the login throttle. */
export class AuthService {
  constructor(
    private readonly p: Platform,
    private readonly customers: CustomerService,
    private readonly users: UserService,
    private readonly sessions: SessionStore,
    private readonly loginLimiter: SlidingWindowLimiter,
  ) {}

  /** Creates customer + user; a customer that exists without a login (e.g. imported) is linked. */
  async register(input: { email: string; password: string; name: string }): Promise<SignedIn> {
    assertPasswordPolicy(input.password, input.email);
    if (this.users.findByEmail(input.email)) throw DomainError.conflict("an account with this email already exists");
    const customer = this.customers.findByEmail(input.email) ?? this.customers.create({ email: input.email, name: input.name });
    const user = await this.users.createUser({ email: customer.email, password: input.password, role: "customer", customerId: customer.id });
    return this.signIn(user.id);
  }

  async login(email: string, password: string, ip: string): Promise<SignedIn> {
    const key = `${email.trim().toLowerCase()}|${ip}`;
    const gate = this.loginLimiter.check(key);
    if (!gate.allowed) {
      const minutes = Math.max(1, Math.ceil(gate.retryAfterMs / 60_000));
      throw new DomainError("rate_limited", `too many failed sign-in attempts, try again in ${minutes} minute(s)`);
    }
    const user = await this.users.authenticate(email, password);
    if (!user) {
      this.loginLimiter.record(key);
      this.p.bus.emit("auth.login_failed", { email: email.trim().toLowerCase(), at: nowIso(this.p) });
      throw new DomainError("unauthorized", "invalid email or password");
    }
    this.loginLimiter.reset(key);
    this.p.bus.emit("auth.login", { userId: user.id, email: user.email, role: user.role, at: nowIso(this.p) });
    return this.signIn(user.id);
  }

  logout(sessionId: string): void {
    this.sessions.revoke(sessionId);
  }

  /** Erasure removes the login and ends every session of that customer. */
  forgetCustomer(customerId: string): void {
    const user = this.users.findByCustomer(customerId);
    if (!user) return;
    this.sessions.revokeAllForUser(user.id);
    this.users.remove(user.id);
  }

  private signIn(userId: string): SignedIn {
    const user = this.users.get(userId)!;
    const { token } = this.sessions.create(user.id);
    return { token, user: this.users.toPublic(user) };
  }
}
