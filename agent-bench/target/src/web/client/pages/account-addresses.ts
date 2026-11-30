import type { App } from "../app";
import { busy, formValues, h, mount } from "../core/dom";
import { toast, toastError } from "../core/toast";
import { addressFields, addressFromForm, formatAddress, loadCountries } from "../components/address-form";
import { checkboxField, field, formError } from "../components/field";
import { confirmDialog } from "../components/confirm-dialog";
import { emptyState } from "../components/states";
import type { Address, Country } from "../types";

/** Address book: list with edit/delete, plus a create/edit form. */
export async function addressesSection(app: App, signal: AbortSignal): Promise<Node> {
  const [countries, initial] = await Promise.all([loadCountries((p) => app.api.get(p, signal)), app.api.get<Address[]>("/api/account/addresses", signal)]);
  let addresses = initial;
  const root = h("div", { class: "stack" });

  const reload = async () => {
    addresses = await app.api.get<Address[]>("/api/account/addresses");
    renderList();
  };

  const remove = async (a: Address) => {
    if (!(await confirmDialog({ title: "Delete address?", body: `${a.line1}, ${a.city} will be removed.`, confirmLabel: "Delete", danger: true }))) return;
    try {
      await app.api.del(`/api/account/addresses/${encodeURIComponent(a.id)}`);
      toast("Address deleted", "success");
      await reload();
    } catch (err) {
      toastError(err);
    }
  };

  const renderList = () =>
    mount(
      root,
      h("h2", null, "Addresses"),
      addresses.length
        ? h(
            "ul",
            { class: "address-list" },
            addresses.map((a) =>
              h(
                "li",
                { class: "card pad address-card" },
                a.isDefault && h("span", { class: "pill" }, "Default"),
                a.label && h("p", { class: "eyebrow" }, a.label),
                formatAddress(a),
                h(
                  "div",
                  { class: "row" },
                  h("button", { type: "button", class: "btn btn--text", onClick: () => renderForm(a) }, "Edit"),
                  h("button", { type: "button", class: "btn btn--text", onClick: () => void remove(a) }, "Delete"),
                ),
              ),
            ),
          )
        : emptyState("No saved addresses", "Save an address to check out faster."),
      h("button", { type: "button", class: "btn btn--ghost", onClick: () => renderForm() }, "Add address"),
    );

  const renderForm = (existing?: Address) => {
    const error = formError();
    const form = addressForm(countries, existing, error.el, async (body) => {
      try {
        if (existing) await app.api.put(`/api/account/addresses/${encodeURIComponent(existing.id)}`, body);
        else await app.api.post("/api/account/addresses", body);
        toast("Address saved", "success");
        await reload();
      } catch (err) {
        error.show((err as Error).message);
      }
    });
    mount(root, h("h2", null, existing ? "Edit address" : "New address"), form, h("button", { type: "button", class: "btn btn--text", onClick: renderList }, "Cancel"));
    form.querySelector("input")?.focus();
  };

  renderList();
  return root;
}

function addressForm(countries: Country[], existing: Address | undefined, errorEl: HTMLElement, save: (body: object) => Promise<void>): HTMLFormElement {
  const form = h(
    "form",
    {
      class: "card pad stack",
      onSubmit: (e: SubmitEvent) => {
        e.preventDefault();
        const isDefault = (form.elements.namedItem("isDefault") as HTMLInputElement).checked;
        void busy(form, () => save({ ...addressFromForm(formValues(form)), isDefault }));
      },
    },
    field({ label: "Label (optional)", name: "label", value: existing?.label, placeholder: "Home, Office" }),
    addressFields(countries, existing),
    checkboxField({ label: "Use as default address", name: "isDefault", checked: existing?.isDefault }),
    errorEl,
    h("button", { type: "submit", class: "btn btn--ghost" }, "Save address"),
  );
  return form;
}
