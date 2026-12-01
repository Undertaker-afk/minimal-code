import type { Router } from "../http/router";
import type { QuotePorts } from "./quote";
import { registerCheckoutRoutes } from "./routes";

export type { CheckoutQuote, QuoteInput, QuotePorts } from "./quote";
export { quoteCheckout } from "./quote";

export interface CheckoutModule {
  register(router: Router): void;
}

export function createCheckoutModule(ports: QuotePorts): CheckoutModule {
  return { register: (router) => registerCheckoutRoutes(router, ports) };
}
