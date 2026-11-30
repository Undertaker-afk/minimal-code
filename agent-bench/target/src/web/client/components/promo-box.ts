import type { App } from "../app";
import { h, mount } from "../core/dom";
import { toast, toastError } from "../core/toast";

/** Promo code entry plus the list of applied codes. `onChange` re-renders totals. */
export function promoBox(app: App, onChange: () => void): HTMLElement {
  const input = h("input", { id: "promo-code", name: "code", autocomplete: "off", spellcheck: "false", class: "input" });
  const message = h("p", { class: "promo__message", role: "status", "aria-live": "polite" });
  const applied = h("ul", { class: "chips", "aria-label": "Applied codes" });
  const submit = h("button", { type: "submit", class: "btn btn--ghost" }, "Apply");

  const renderApplied = () =>
    mount(
      applied,
      app.cart.state.codes.map((c) =>
        h(
          "li",
          { class: "chip" },
          h("span", null, c.code, c.freeShipping ? " · free shipping" : c.title ? ` · ${c.title}` : ""),
          h(
            "button",
            {
              type: "button",
              class: "chip__remove",
              "aria-label": `Remove code ${c.code}`,
              onClick: async () => {
                try {
                  await app.cart.removeCode(c.code);
                  renderApplied();
                  onChange();
                } catch (err) {
                  toastError(err);
                }
              },
            },
            "×",
          ),
        ),
      ),
    );

  const form = h(
    "form",
    {
      class: "promo",
      onSubmit: async (e: SubmitEvent) => {
        e.preventDefault();
        submit.disabled = true;
        message.textContent = "";
        try {
          const result = await app.cart.applyCode(input.value);
          if (result.ok) {
            input.value = "";
            toast(`Code ${result.applied.code} applied`, "success");
            renderApplied();
            onChange();
          } else {
            message.textContent = result.message;
            message.classList.toggle("promo__message--muted", !!result.unavailable);
          }
        } catch (err) {
          toastError(err);
        } finally {
          submit.disabled = false;
        }
      },
    },
    h("label", { for: "promo-code", class: "label" }, "Promo code"),
    h("div", { class: "input-group" }, input, submit),
    message,
    applied,
  );
  renderApplied();
  return form;
}
