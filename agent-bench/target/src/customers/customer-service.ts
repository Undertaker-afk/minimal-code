import { nowIso, type Platform } from "../platform/platform";
import { IdSequence } from "../util/ids";
import { DomainError } from "../util/result";
import { fold } from "../util/text";
import { AddressBook } from "./addresses";
import { anonymize, buildExport, type CustomerExport } from "./gdpr";
import { NO_ORDERS, SegmentEngine } from "./segments";
import type { Address, AddressInput, Customer, CustomerPatch, CustomersPorts, NewCustomer, OrderStats, Segment } from "./types";
import { normalizeEmail, normalizeName, normalizePhone } from "./validation";

export interface CustomerFilter {
  q?: string;
  segment?: Segment;
}

export class CustomerService {
  private byId = new Map<string, Customer>();
  private byEmail = new Map<string, string>();
  private ids = new IdSequence("cus");

  constructor(
    private readonly p: Platform,
    private readonly ports: CustomersPorts = {},
    readonly addresses: AddressBook = new AddressBook(),
    private readonly segments: SegmentEngine = new SegmentEngine(),
  ) {}

  create(input: NewCustomer): Customer {
    const email = normalizeEmail(input.email);
    if (this.byEmail.has(email)) throw DomainError.conflict(`a customer with email ${email} already exists`);
    const customer: Customer = {
      id: this.ids.take(),
      email,
      name: normalizeName(input.name),
      marketingOptIn: input.marketingOptIn ?? false,
      createdAt: nowIso(this.p),
    };
    if (input.phone) customer.phone = normalizePhone(input.phone, this.p.config.homeCountry);
    this.byId.set(customer.id, customer);
    this.byEmail.set(email, customer.id);
    this.p.bus.emit("customer.registered", { customerId: customer.id, email, name: customer.name, at: customer.createdAt });
    return { ...customer };
  }

  get(id: string): Customer | undefined {
    const c = this.byId.get(id);
    return c && { ...c };
  }

  require(id: string): Customer {
    const c = this.get(id);
    if (!c || c.erasedAt) throw DomainError.notFound("customer", id);
    return c;
  }

  findByEmail(email: string): Customer | undefined {
    const id = this.byEmail.get(email.trim().toLowerCase());
    return id ? this.get(id) : undefined;
  }

  /** Active (not erased) customers in creation order. */
  list(filter: CustomerFilter = {}): Customer[] {
    const q = filter.q ? fold(filter.q.trim()) : "";
    const out: Customer[] = [];
    for (const c of this.byId.values()) {
      if (c.erasedAt) continue;
      if (q && !fold(c.email).includes(q) && !fold(c.name).includes(q)) continue;
      const segment = this.segmentOf(c.id);
      if (filter.segment && segment !== filter.segment) continue;
      out.push({ ...c, segment });
    }
    return out;
  }

  update(id: string, patch: CustomerPatch): Customer {
    const current = this.require(id);
    const next: Customer = { ...current };
    if (patch.name !== undefined) next.name = normalizeName(patch.name);
    if (patch.marketingOptIn !== undefined) next.marketingOptIn = patch.marketingOptIn;
    if (patch.phone !== undefined) {
      if (patch.phone.trim() === "") delete next.phone;
      else next.phone = normalizePhone(patch.phone, this.p.config.homeCountry);
    }
    this.byId.set(id, next);
    this.p.bus.emit("customer.updated", { customerId: id, at: nowIso(this.p) });
    return { ...next };
  }

  stats(id: string): OrderStats {
    return this.ports.orderStats?.(id) ?? NO_ORDERS;
  }

  segmentOf(id: string): Segment {
    return this.segments.classify(this.stats(id), this.p.clock.now());
  }

  listAddresses(customerId: string): Address[] {
    this.require(customerId);
    return this.addresses.list(customerId);
  }

  addAddress(customerId: string, input: AddressInput): Address {
    this.require(customerId);
    return this.addresses.add(customerId, input);
  }

  updateAddress(customerId: string, addressId: string, input: AddressInput): Address {
    this.require(customerId);
    return this.addresses.update(customerId, addressId, input);
  }

  removeAddress(customerId: string, addressId: string): void {
    this.require(customerId);
    this.addresses.remove(customerId, addressId);
  }

  export(id: string): CustomerExport {
    const customer = this.require(id);
    return buildExport(customer, this.addresses.list(id), this.segmentOf(id), this.ports.exportExtras?.(id) ?? {}, nowIso(this.p));
  }

  /**
   * Anonymizes the customer and deletes their addresses. Users and sessions are removed by the
   * auth module, other domains purge their data, all reacting to `customer.erased`.
   */
  erase(id: string): void {
    const customer = this.require(id);
    const at = nowIso(this.p);
    this.byId.set(id, anonymize(customer, at));
    this.byEmail.delete(customer.email);
    this.addresses.removeAll(id);
    this.p.bus.emit("customer.erased", { customerId: id, email: customer.email, at });
  }
}
