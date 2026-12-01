import { h } from "./dom";

export type ToastKind = "info" | "success" | "error";

const DURATION_MS = 4500;

/** Shows a transient message. Errors go to the assertive region so screen readers announce them at once. */
export function toast(message: string, kind: ToastKind = "info"): void {
  const region = document.getElementById(kind === "error" ? "alerts" : "toasts");
  if (!region) return;
  const close = () => {
    item.classList.add("toast--leaving");
    setTimeout(() => item.remove(), 200);
  };
  const item = h(
    "div",
    { class: `toast toast--${kind}` },
    h("span", { class: "toast__text" }, message),
    h("button", { class: "toast__close", type: "button", "aria-label": "Dismiss", onClick: close }, "×"),
  );
  region.appendChild(item);
  setTimeout(close, kind === "error" ? DURATION_MS * 2 : DURATION_MS);
}

export function toastError(err: unknown, fallback = "Something went wrong."): void {
  toast(err instanceof Error && err.message ? err.message : fallback, "error");
}
