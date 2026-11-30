import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { CustomerService } from "./customer-service";
import { registerAccountRoutes } from "./routes-account";
import { registerAdminRoutes } from "./routes-admin";
import type { CustomersPorts } from "./types";

export type { Address, AddressInput, Customer, CustomerPatch, CustomersPorts, NewCustomer, OrderStats, Segment } from "./types";
export type { CustomerExport } from "./gdpr";
export { CustomerService } from "./customer-service";

export interface CustomersModule {
  customers: CustomerService;
  register(router: Router): void;
}

export function createCustomersModule(p: Platform, ports: CustomersPorts = {}): CustomersModule {
  const customers = new CustomerService(p, ports);
  return {
    customers,
    register(router) {
      registerAccountRoutes(router, customers);
      registerAdminRoutes(router, customers);
    },
  };
}
