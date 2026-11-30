import type { App, PageContext } from "../app";
import { h } from "../core/dom";
import { subnav } from "../components/subnav";
import { emptyState } from "../components/states";
import { paths } from "../paths";
import { adminAnalytics } from "./admin-analytics";
import { adminAudit } from "./admin-audit";
import { adminCustomers } from "./admin-customers";
import { adminFlags } from "./admin-flags";
import { adminOrders } from "./admin-orders";

const SECTIONS: Record<string, { label: string; render: (app: App) => Node }> = {
  orders: { label: "Orders", render: adminOrders },
  customers: { label: "Customers", render: adminCustomers },
  analytics: { label: "Analytics", render: adminAnalytics },
  flags: { label: "Feature flags", render: adminFlags },
  audit: { label: "Audit log", render: adminAudit },
};

/** Staff back office. Each section loads its own data and handles its own states. */
export function adminPage({ app, params }: PageContext): Node {
  const key = params.section ?? "orders";
  const section = SECTIONS[key];
  const items = Object.entries(SECTIONS).map(([k, s]) => ({ href: paths.admin(k), label: s.label }));
  return h(
    "section",
    { class: "page admin" },
    h("header", { class: "page__head" }, h("p", { class: "eyebrow" }, "Back office"), h("h1", null, section ? section.label : "Admin")),
    h(
      "div",
      { class: "sidebar-layout" },
      subnav("Admin sections", items, paths.admin(key)),
      h("div", { class: "admin__body" }, section ? section.render(app) : emptyState("Unknown section", undefined, h("a", { href: paths.admin("orders"), class: "btn btn--ghost" }, "Go to orders"))),
    ),
  );
}
