import type { CustomerService } from "../customers/customer-service";
import { normalizeEmail } from "../customers/validation";
import type { Role } from "../http/context";
import { nowIso, type Platform } from "../platform/platform";
import { IdSequence } from "../util/ids";
import { DomainError } from "../util/result";
import { assertPasswordPolicy, type PasswordHasher } from "./password";

export interface User {
  id: string;
  email: string;
  role: Role;
  customerId?: string;
  passwordHash: string;
  createdAt: string;
}

/** What clients get to see of a user. */
export interface PublicUser {
  id: string;
  email: string;
  role: Role;
  customerId?: string;
  name: string;
}

export interface NewUser {
  email: string;
  password: string;
  role: Role;
  customerId?: string;
}

export class UserService {
  private byId = new Map<string, User>();
  private byEmail = new Map<string, string>();
  private ids = new IdSequence("usr");
  private dummyHash?: Promise<string>;

  constructor(
    private readonly p: Platform,
    private readonly customers: Pick<CustomerService, "get">,
    private readonly hasher: PasswordHasher,
  ) {}

  async createUser(input: NewUser): Promise<User> {
    const email = normalizeEmail(input.email);
    assertPasswordPolicy(input.password, email);
    if (this.byEmail.has(email)) throw DomainError.conflict(`a user with email ${email} already exists`);
    const passwordHash = await this.hasher.hash(input.password);
    // Re-check after the await: a concurrent registration may have won the race.
    if (this.byEmail.has(email)) throw DomainError.conflict(`a user with email ${email} already exists`);
    const user: User = { id: this.ids.take(), email, role: input.role, passwordHash, createdAt: nowIso(this.p) };
    if (input.customerId) user.customerId = input.customerId;
    this.byId.set(user.id, user);
    this.byEmail.set(email, user.id);
    return user;
  }

  /** Creates the admin account if missing; an existing user with that email is returned unchanged. */
  async ensureAdmin(email: string, password: string): Promise<User> {
    return this.findByEmail(email) ?? this.createUser({ email, password, role: "admin" });
  }

  /** Returns the user for valid credentials. Unknown emails still cost one hash verification. */
  async authenticate(email: string, password: string): Promise<User | undefined> {
    const user = this.findByEmail(email);
    if (!user) {
      this.dummyHash ??= this.hasher.hash("timing-equalizer-password");
      await this.hasher.verify(password, await this.dummyHash);
      return undefined;
    }
    return (await this.hasher.verify(password, user.passwordHash)) ? user : undefined;
  }

  get(id: string): User | undefined {
    return this.byId.get(id);
  }

  findByEmail(email: string): User | undefined {
    const id = this.byEmail.get(email.trim().toLowerCase());
    return id ? this.byId.get(id) : undefined;
  }

  findByCustomer(customerId: string): User | undefined {
    for (const u of this.byId.values()) if (u.customerId === customerId) return u;
    return undefined;
  }

  remove(id: string): void {
    const user = this.byId.get(id);
    if (!user) return;
    this.byId.delete(id);
    this.byEmail.delete(user.email);
  }

  toPublic(user: User): PublicUser {
    const name = (user.customerId && this.customers.get(user.customerId)?.name) || user.email.split("@")[0];
    const out: PublicUser = { id: user.id, email: user.email, role: user.role, name };
    if (user.customerId) out.customerId = user.customerId;
    return out;
  }
}
