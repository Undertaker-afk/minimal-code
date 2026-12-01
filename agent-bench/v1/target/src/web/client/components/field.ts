import { h, uid, type Attrs } from "../core/dom";

export interface FieldOptions extends Attrs {
  label: string;
  name: string;
  hint?: string;
}

/** Labelled input with an optional hint wired up through aria-describedby. */
export function field({ label, hint, ...input }: FieldOptions): HTMLElement {
  const id = uid(input.name);
  const hintId = hint ? `${id}-hint` : undefined;
  return h(
    "div",
    { class: "field" },
    h("label", { for: id }, label),
    h("input", { id, type: "text", "aria-describedby": hintId, ...input }),
    hint && h("p", { class: "field__hint", id: hintId }, hint),
  );
}

export function selectField(opts: { label: string; name: string; value?: string; options: { value: string; label: string }[]; onChange?: (e: Event) => void; required?: boolean }): HTMLElement {
  const id = uid(opts.name);
  return h(
    "div",
    { class: "field" },
    h("label", { for: id }, opts.label),
    h(
      "select",
      { id, name: opts.name, required: opts.required, onChange: opts.onChange },
      opts.options.map((o) => h("option", { value: o.value, selected: o.value === opts.value }, o.label)),
    ),
  );
}

export function checkboxField(opts: { label: string; name: string; checked?: boolean; onChange?: (e: Event) => void }): HTMLElement {
  return h(
    "label",
    { class: "check" },
    h("input", { type: "checkbox", name: opts.name, checked: opts.checked, onChange: opts.onChange }),
    h("span", null, opts.label),
  );
}

/** Inline form error region; screen readers announce changes. */
export function formError(): { el: HTMLElement; show(message?: string): void } {
  const el = h("p", { class: "form-error", role: "alert", hidden: true });
  return {
    el,
    show(message) {
      el.textContent = message ?? "";
      el.hidden = !message;
    },
  };
}
