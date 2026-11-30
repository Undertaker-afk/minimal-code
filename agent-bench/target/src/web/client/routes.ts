import { requireStaff, requireUser, type Page } from "./app";
import { ROUTES } from "./paths";
import { accountPage } from "./pages/account";
import { adminPage } from "./pages/admin";
import { cartPage } from "./pages/cart";
import { catalogPage } from "./pages/catalog";
import { checkoutPage } from "./pages/checkout";
import { loginPage } from "./pages/login";
import { orderPage } from "./pages/order";
import { productPage } from "./pages/product";

export interface RouteDef {
  pattern: string;
  page: Page;
}

export const ROUTE_TABLE: RouteDef[] = [
  { pattern: ROUTES.home, page: catalogPage },
  { pattern: ROUTES.shop, page: catalogPage },
  { pattern: ROUTES.product, page: productPage },
  { pattern: ROUTES.cart, page: cartPage },
  { pattern: ROUTES.checkout, page: checkoutPage },
  { pattern: ROUTES.order, page: orderPage },
  { pattern: ROUTES.login, page: loginPage },
  { pattern: ROUTES.account, page: requireUser(accountPage) },
  { pattern: ROUTES.accountTab, page: requireUser(accountPage) },
  { pattern: ROUTES.admin, page: requireStaff(adminPage) },
  { pattern: ROUTES.adminSection, page: requireStaff(adminPage) },
];
