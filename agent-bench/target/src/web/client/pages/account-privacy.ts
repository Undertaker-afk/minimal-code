import type { App } from "../app";
import { h } from "../core/dom";
import { toast, toastError } from "../core/toast";
import { confirmDialog } from "../components/confirm-dialog";
import { saveBlob } from "../services/download";

/** GDPR self-service: data export and account erasure. */
export async function privacySection(app: App): Promise<Node> {
  const exportData = async (button: HTMLButtonElement) => {
    button.disabled = true;
    try {
      saveBlob(await app.api.blob("/api/account/export"), "shopkeep-account-export.json");
    } catch (err) {
      toastError(err, "Export failed.");
    } finally {
      button.disabled = false;
    }
  };

  const deleteAccount = async () => {
    const ok = await confirmDialog({
      title: "Delete your account?",
      body: "Your profile, addresses and sign-in are erased. Past orders are kept anonymised for accounting. This cannot be undone.",
      confirmLabel: "Delete account",
      danger: true,
    });
    if (!ok) return;
    try {
      await app.api.del("/api/account");
      app.session.forget();
      toast("Your account was deleted.", "success");
      app.nav.navigate("/", { replace: true });
    } catch (err) {
      toastError(err);
    }
  };

  const exportButton = h("button", { type: "button", class: "btn btn--ghost" }, "Download my data");
  exportButton.addEventListener("click", () => void exportData(exportButton));
  return h(
    "div",
    { class: "stack" },
    h("section", { class: "card pad stack" }, h("h2", null, "Your data"), h("p", { class: "muted" }, "Download everything we store about you as JSON."), exportButton),
    h(
      "section",
      { class: "card pad stack danger-zone" },
      h("h2", null, "Delete account"),
      h("p", { class: "muted" }, "Permanently remove your account and personal data."),
      h("button", { type: "button", class: "btn btn--danger", onClick: () => void deleteAccount() }, "Delete account"),
    ),
  );
}
