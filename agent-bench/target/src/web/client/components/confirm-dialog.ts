import { h } from "../core/dom";

/** Modal confirmation built on <dialog> (focus trap and Escape handling come from the platform). */
export function confirmDialog(opts: { title: string; body: string; confirmLabel: string; danger?: boolean }): Promise<boolean> {
  return new Promise((resolve) => {
    const dialog = h(
      "dialog",
      { class: "dialog", "aria-labelledby": "dialog-title" },
      h(
        "form",
        { method: "dialog", class: "stack" },
        h("h2", { id: "dialog-title" }, opts.title),
        h("p", { class: "muted" }, opts.body),
        h(
          "div",
          { class: "dialog__actions" },
          h("button", { value: "cancel", class: "btn btn--ghost", autofocus: true }, "Cancel"),
          h("button", { value: "confirm", class: opts.danger ? "btn btn--danger" : "btn btn--ghost" }, opts.confirmLabel),
        ),
      ),
    );
    dialog.addEventListener("close", () => {
      resolve(dialog.returnValue === "confirm");
      dialog.remove();
    });
    document.body.appendChild(dialog);
    dialog.showModal();
  });
}
