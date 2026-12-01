import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { serviceOfCarrier, type CarrierId } from "./carriers";
import { COUNTRIES, type Country } from "./countries";
import { estimateDelivery, type DeliveryWindow } from "./delivery-estimate";
import { quoteRates, type ShippingInput, type ShippingRate } from "./quote";
import { registerShippingRoutes } from "./routes";
import { TrackingNumberIssuer } from "./tracking-number";
import { zoneOf } from "./zones";

export type { CarrierId } from "./carriers";
export type { Country } from "./countries";
export type { DeliveryWindow } from "./delivery-estimate";
export type { ShippingInput, ShippingLine, ShippingRate } from "./quote";
export type { TrackingEvent, TrackingStatus } from "./tracking";

export interface ShippingModule {
  countries(): readonly Country[];
  /** Rates for the order at the current platform time, cheapest first. */
  quoteRates(input: ShippingInput): ShippingRate[];
  rate(id: string, input: ShippingInput): ShippingRate | undefined;
  /** Delivery window for a parcel handed to `carrier` now; undefined if it does not serve the country. */
  estimate(carrier: CarrierId, country: string): DeliveryWindow | undefined;
  issueTrackingNumber(carrier: CarrierId): string;
  register(router: Router): void;
}

export interface ShippingOptions {
  /** Randomness for tracking numbers; inject for deterministic tests. */
  random?: () => number;
}

export function createShippingModule(p: Platform, opts: ShippingOptions = {}): ShippingModule {
  const issuer = new TrackingNumberIssuer(opts.random);
  const quote = (input: ShippingInput) => quoteRates(input, p.clock.now());
  return {
    countries: () => COUNTRIES,
    quoteRates: quote,
    rate: (id, input) => quote(input).find((r) => r.id === id),
    estimate(carrier, country) {
      const zone = zoneOf(country);
      const transit = zone && serviceOfCarrier(carrier).transit[zone];
      return transit ? estimateDelivery(p.clock.now(), transit) : undefined;
    },
    issueTrackingNumber: (carrier) => issuer.issue(carrier),
    register: (router) => registerShippingRoutes(router, quote),
  };
}
