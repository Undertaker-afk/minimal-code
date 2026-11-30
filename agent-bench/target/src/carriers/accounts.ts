import { DomainError } from "../util/result";
import type { CarrierAccount, CarrierId } from "./types";

export class CarrierAccountStore {
  private readonly byCarrier = new Map<CarrierId, CarrierAccount>();

  register(account: CarrierAccount): CarrierAccount {
    if (this.byCarrier.has(account.carrier)) {
      throw DomainError.conflict(`carrier account already exists for ${account.carrier}`);
    }
    this.byCarrier.set(account.carrier, { ...account });
    return { ...account };
  }

  get(carrier: CarrierId): CarrierAccount {
    const a = this.byCarrier.get(carrier);
    if (!a) throw DomainError.notFound("carrier_account", carrier);
    return { ...a };
  }

  update(carrier: CarrierId, patch: Partial<Pick<CarrierAccount, "active" | "contractRates" | "labelFormat" | "accountNumber">>): CarrierAccount {
    const cur = this.get(carrier);
    const next: CarrierAccount = { ...cur, ...patch };
    this.byCarrier.set(carrier, next);
    return { ...next };
  }

  list(): CarrierAccount[] {
    return [...this.byCarrier.values()].map((a) => ({ ...a }));
  }

  activeCarriers(): CarrierId[] {
    return [...this.byCarrier.values()].filter((a) => a.active).map((a) => a.carrier);
  }
}