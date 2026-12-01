import type { App, PageContext } from "../app";
import { busy, formValues, h } from "../core/dom";
import { toast, toastError } from "../core/toast";
import { checkboxField, field, formError } from "../components/field";
import { errorState } from "../components/states";
import { subnav } from "../components/subnav";
import { paths } from "../paths";
import type { Customer } from "../types";
import { addressesSection } from "./account-addresses";
import { ordersSection } from "./account-orders";
import { privacySection } from "./account-privacy";

type Section = (app: App, signal: AbortSignal) => Promise<Node>;

async function profileSection(app: App, signal: AbortSignal): Promise<Node> {
  const customer = await app.api.get<Customer>("/api/account", signal);
  const error = formError();
  const form = h(
    "form",
    {
      class: "card pad stack",
      onSubmit: (e: SubmitEvent) => {
        e.preventDefault();
        const v = formValues(form);
        const marketingOptIn = (form.elements.namedItem("marketingOptIn") as HTMLInputElement).checked;
        void busy(form, async () => {
          try {
            const updated = await app.api.patch<Customer>("/api/account", { name: v.name, phone: v.phone || undefined, marketingOptIn });
            app.session.updateName(updated.name);
            error.show();
            toast("Profile saved", "success");
          } catch (err) {
            error.show((err as Error).message);
          }
        });
      },
    },
    h("h2", null, "Profile"),
    field({ label: "Email", name: "email", value: customer.email, readonly: true }),
    field({ label: "Name", name: "name", value: customer.name, autocomplete: "name", required: true }),
    field({ label: "Phone (optional)", name: "phone", type: "tel", value: customer.phone, autocomplete: "tel" }),
    checkboxField({ label: "Send me news and offers", name: "marketingOptIn", checked: customer.marketingOptIn }),
    error.el,
    h("button", { type: "submit", class: "btn btn--ghost" }, "Save profile"),
  );
  return form;
}

interface Prefs {
  orderUpdates: boolean;
  marketing: boolean;
  sms: boolean;
}

async function notificationsSection(app: App, signal: AbortSignal): Promise<Node> {
  const prefs = await app.api.get<Prefs>("/api/account/notifications/preferences", signal);
  const save = async (patch: Partial<Prefs>) => {
    try {
      Object.assign(prefs, await app.api.put<Prefs>("/api/account/notifications/preferences", { ...prefs, ...patch }));
      toast("Preferences saved", "success");
    } catch (err) {
      toastError(err);
    }
  };
  const toggle = (key: keyof Prefs, label: string) =>
    checkboxField({ label, name: key, checked: prefs[key], onChange: (e) => void save({ [key]: (e.target as HTMLInputElement).checked }) });
  return h(
    "fieldset",
    { class: "card pad stack" },
    h("legend", { class: "h2" }, "Notifications"),
    toggle("orderUpdates", "Order and shipping updates by email"),
    toggle("marketing", "Newsletters and offers"),
    toggle("sms", "Text messages for deliveries (needs a phone number)"),
  );
}

const SECTIONS: Record<string, { label: string; render: Section }> = {
  profile: { label: "Profile", render: profileSection },
  orders: { label: "Orders", render: ordersSection },
  addresses: { label: "Addresses", render: addressesSection },
  notifications: { label: "Notifications", render: notificationsSection },
  privacy: { label: "Privacy", render: privacySection },
};

export async function accountPage({ app, params, signal }: PageContext): Promise<Node> {
  const key = params.tab && params.tab in SECTIONS ? params.tab : "profile";
  const current = key === "profile" ? "/account" : paths.accountTab(key);
  let body: Node;
  try {
    body = await SECTIONS[key].render(app, signal);
  } catch (err) {
    body = errorState(err, () => app.nav.reload());
  }
  const items = Object.entries(SECTIONS).map(([k, s]) => ({ href: k === "profile" ? "/account" : paths.accountTab(k), label: s.label }));
  return h(
    "section",
    { class: "page account" },
    h(
      "header",
      { class: "page__head page__head--row" },
      h("h1", null, "Account"),
      h("button", { type: "button", class: "btn btn--text", onClick: async () => (await app.session.logout(), app.nav.navigate("/")) }, "Sign out"),
    ),
    h("div", { class: "sidebar-layout" }, subnav("Account sections", items, current), h("div", { class: "stack" }, body)),
  );
}
