import type { Cents } from "../money";
import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { InvoiceBook } from "./invoice";
import { PaymentService } from "./payment-service";
import { CardProvider } from "./providers/card-provider";
import { InvoiceProvider } from "./providers/invoice-provider";
import { registerPaymentAdminRoutes } from "./routes-admin";
import { registerPaymentRoutes } from "./routes";

export type { CardInput, IntentStatus, PaymentIntent, PaymentMethod, Refund } from "./types";
export { PaymentService } from "./payment-service";
export { signPayload, SIGNATURE_HEADER } from "./webhooks";

export interface PaymentsPorts {
  /** Amount still to pay for an order, or undefined when the order is unknown. */
  amountDue: (orderId: string) => Cents | undefined;
}

export interface PaymentsModule {
  payments: PaymentService;
  register(router: Router): void;
}

export function createPaymentsModule(p: Platform, ports: PaymentsPorts): PaymentsModule {
  const invoices = new InvoiceBook();
  const payments = new PaymentService({
    platform: p,
    amountDue: ports.amountDue,
    invoices,
    providers: { card: new CardProvider(), invoice: new InvoiceProvider(invoices) },
  });
  return {
    payments,
    register(router) {
      registerPaymentRoutes(router, p, payments);
      registerPaymentAdminRoutes(router, payments);
    },
  };
}
