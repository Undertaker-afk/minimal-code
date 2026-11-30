import { h } from "../core/dom";

export interface StepperOptions {
  value: number;
  label: string;
  min?: number;
  max?: number;
  onChange(next: number): void | Promise<void>;
}

/** Compact -/+ control around a numeric input; ignores input while a change is in flight. */
export function qtyStepper(opts: StepperOptions): HTMLElement {
  const min = opts.min ?? 1;
  const max = opts.max ?? 99;
  const input = h("input", { type: "number", inputmode: "numeric", min, max, value: String(opts.value), "aria-label": opts.label, class: "stepper__input" });
  const dec = h("button", { type: "button", class: "stepper__btn", "aria-label": `Decrease ${opts.label}` }, "−");
  const inc = h("button", { type: "button", class: "stepper__btn", "aria-label": `Increase ${opts.label}` }, "+");
  let current = opts.value;
  let inFlight = false;

  const sync = () => {
    input.value = String(current);
    dec.disabled = current <= min;
    inc.disabled = current >= max;
  };
  const commit = async (next: number) => {
    const clamped = Math.min(max, Math.max(min, Math.round(next)));
    if (inFlight || !Number.isFinite(clamped) || clamped === current) return sync();
    const prev = current;
    current = clamped;
    sync();
    // Buttons stay enabled (disabling would drop keyboard focus); extra clicks are ignored instead.
    inFlight = true;
    group.setAttribute("aria-busy", "true");
    try {
      await opts.onChange(clamped);
    } catch {
      current = prev;
    } finally {
      inFlight = false;
      group.removeAttribute("aria-busy");
      sync();
    }
  };

  dec.addEventListener("click", () => void commit(current - 1));
  inc.addEventListener("click", () => void commit(current + 1));
  input.addEventListener("change", () => void commit(Number(input.value)));
  const group = h("div", { class: "stepper", role: "group", "aria-label": opts.label }, dec, input, inc);
  sync();
  return group;
}
