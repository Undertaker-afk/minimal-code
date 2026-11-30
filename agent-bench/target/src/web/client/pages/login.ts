import type { App, PageContext } from "../app";
import { busy, formValues, h } from "../core/dom";
import { toast } from "../core/toast";
import { field, formError } from "../components/field";

/** Only same-site relative paths are accepted as a post-login destination. */
export function safeNext(next: string | null): string {
  return next && next.startsWith("/") && !next.startsWith("//") ? next : "/account";
}

function authForm(app: App, mode: "login" | "register", next: string): HTMLElement {
  const error = formError();
  const titleId = `${mode}-title`;
  const form = h(
    "form",
    {
      class: "card pad stack",
      "aria-labelledby": titleId,
      onSubmit: (e: SubmitEvent) => {
        e.preventDefault();
        error.show();
        const v = formValues(form);
        void busy(form, async () => {
          try {
            const user = mode === "login" ? await app.session.login(v.email, v.password) : await app.session.register(v.name, v.email, v.password);
            toast(`Signed in as ${user.name || user.email}`, "success");
            app.nav.navigate(next, { replace: true });
          } catch (err) {
            error.show((err as Error).message);
          }
        });
      },
    },
    h("h2", { id: titleId }, mode === "login" ? "Sign in" : "Create an account"),
    mode === "register" && field({ label: "Name", name: "name", autocomplete: "name", required: true }),
    field({ label: "Email", name: "email", type: "email", autocomplete: "email", required: true }),
    field({
      label: "Password",
      name: "password",
      type: "password",
      required: true,
      minlength: mode === "register" ? 8 : undefined,
      autocomplete: mode === "login" ? "current-password" : "new-password",
      hint: mode === "register" ? "At least 8 characters." : undefined,
    }),
    error.el,
    h("button", { type: "submit", class: "btn btn--ghost btn--block" }, mode === "login" ? "Sign in" : "Create account"),
  );
  return form;
}

export function loginPage({ app, query }: PageContext): Node {
  const next = safeNext(query.get("next"));
  const user = app.session.user;
  const notice =
    user &&
    h(
      "div",
      { class: "notice" },
      h("p", null, `You are signed in as ${user.email}.`, next.startsWith("/admin") && !app.session.isStaff() ? " That page needs a staff account." : ""),
      h("button", { type: "button", class: "btn btn--text", onClick: async () => (await app.session.logout(), app.nav.reload()) }, "Sign out"),
    );
  return h(
    "section",
    { class: "page auth" },
    h("h1", null, "Your account"),
    notice,
    h("div", { class: "auth__grid" }, authForm(app, "login", next), authForm(app, "register", next)),
  );
}
