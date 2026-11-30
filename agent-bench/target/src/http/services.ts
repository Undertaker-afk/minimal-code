import { createAdminModule, type AdminModule } from "../admin";
import { createAnalyticsModule, type AnalyticsModule } from "../analytics";
import { createAuthModule, type AuthModule } from "../auth";
import { createCheckoutModule, type CheckoutModule } from "../checkout";
import { createCustomersModule, type CustomersModule } from "../customers";
import { createFulfilmentModule, type FulfilmentModule } from "../fulfilment";
import { createImportExportModule, type ImportExportModule } from "../import";
import { createNotificationsModule, type NotificationsModule } from "../notifications";
import { createPaymentsModule, type PaymentsModule } from "../payments";
import { createPlatform, type Platform } from "../platform/platform";
import { createPromotionsModule, type PromotionsModule } from "../promotions";
import { createReportingModule, type ReportingModule } from "../reporting";
import { createSearchModule, type SearchModule } from "../search";
import { productDescription } from "../seed/content";
import type { AppDeps } from "../server";
import { createShippingModule, type ShippingModule } from "../shipping";
import { createTaxModule, type TaxModule } from "../tax";

/** Every extension module for one AppDeps instance. */
export interface Services {
  platform: Platform;
  customers: CustomersModule;
  auth: AuthModule;
  tax: TaxModule;
  shipping: ShippingModule;
  promotions: PromotionsModule;
  fulfilment: FulfilmentModule;
  payments: PaymentsModule;
  checkout: CheckoutModule;
  notifications: NotificationsModule;
  analytics: AnalyticsModule;
  reporting: ReportingModule;
  search: SearchModule;
  importExport: ImportExportModule;
  admin: AdminModule;
}

/**
 * Composition root. Domains never import each other; they talk through the event bus and
 * through the ports wired here. Ports are closures, so a module may point at one that is
 * created further down (they are only called at request time).
 */
export function createServices(deps: AppDeps, platformOverrides: Parameters<typeof createPlatform>[1] = {}): Services {
  const platform = createPlatform(deps, platformOverrides);

  const customers = createCustomersModule(platform, {
    orderStats: (id) => fulfilment.statsForCustomer(id),
    exportExtras: (id) => ({ orders: fulfilment.listByCustomer(id) }),
  });
  const auth = createAuthModule(platform, { customers: customers.customers });
  const tax = createTaxModule(platform);
  const shipping = createShippingModule(platform);
  const promotions = createPromotionsModule(platform, {
    customerContext: (id) => ({ segment: customers.customers.segmentOf(id), orderCount: fulfilment.statsForCustomer(id).count }),
  });
  const fulfilment = createFulfilmentModule(platform, {
    shipping,
    taxBreakdown: (lines, country, discount) => tax.breakdown(lines, country, discount),
    isFreeShipping: (input) => promotions.isFreeShipping(input),
    paymentFor: (orderId) => payments.payments.forOrder(orderId),
  });
  const payments = createPaymentsModule(platform, { amountDue: (orderId) => fulfilment.amountDue(orderId) });
  const checkout = createCheckoutModule({
    catalog: deps.catalog,
    rates: (country, lines) => shipping.quoteRates({ country, lines }),
    taxBreakdown: (lines, country, discount) => tax.breakdown(lines, country, discount),
    isFreeShipping: (input) => promotions.isFreeShipping(input),
  });
  const notifications = createNotificationsModule(platform, {
    contact: (id) => customers.customers.get(id),
    orderContact: (orderId) => fulfilment.records.get(orderId),
  });
  const analytics = createAnalyticsModule(platform);
  const reporting = createReportingModule(platform, {
    orderMeta: (orderId) => {
      const r = fulfilment.records.get(orderId);
      return r && { status: r.status, country: r.address.country, grandTotal: r.grandTotal, shipping: r.shipping.price, customerId: r.customerId };
    },
    refunds: () => payments.payments.listRefunds(),
  });
  const search = createSearchModule(platform, { description: productDescription });
  const importExport = createImportExportModule(platform, {
    customers: {
      create: (input) => customers.customers.create(input),
      findByEmail: (email) => customers.customers.findByEmail(email),
      list: () => customers.customers.list().map((c) => ({ ...c })),
    },
    orders: () =>
      deps.orders.all().map((o) => {
        const r = fulfilment.records.get(o.id);
        return r ? { ...o, status: r.status, email: r.email, country: r.address.country, grandTotal: r.grandTotal } : o;
      }),
  });
  const admin = createAdminModule(platform);

  return { platform, customers, auth, tax, shipping, promotions, fulfilment, payments, checkout, notifications, analytics, reporting, search, importExport, admin };
}
