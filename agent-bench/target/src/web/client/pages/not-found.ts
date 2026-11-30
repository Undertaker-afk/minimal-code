import { h } from "../core/dom";

export function notFoundPage(): Node {
  return h(
    "section",
    { class: "page" },
    h("h1", null, "Page not found"),
    h("p", { class: "muted" }, "The page you are looking for does not exist or has moved."),
    h("a", { href: "/shop", class: "btn btn--ghost" }, "Go to the shop"),
  );
}
