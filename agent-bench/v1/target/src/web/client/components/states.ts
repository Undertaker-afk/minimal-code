import { h, type Child } from "../core/dom";

/** Friendly "nothing here" block with an optional call to action. */
export function emptyState(title: string, body?: string, action?: Child): HTMLElement {
  return h(
    "div",
    { class: "state" },
    h("img", { src: "/assets/img/generic.svg", alt: "", class: "state__art", width: 96, height: 72 }),
    h("h2", { class: "state__title" }, title),
    body && h("p", { class: "muted" }, body),
    action,
  );
}

/** Error block with a retry button; used for failed loads. */
export function errorState(err: unknown, retry?: () => void): HTMLElement {
  const message = err instanceof Error && err.message ? err.message : "Something went wrong.";
  return h(
    "div",
    { class: "state state--error", role: "alert" },
    h("h2", { class: "state__title" }, "We could not load this"),
    h("p", { class: "muted" }, message),
    retry && h("button", { type: "button", class: "btn btn--ghost", onClick: retry }, "Try again"),
  );
}
