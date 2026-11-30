import type { App } from "../app";
import { h, mount } from "../core/dom";
import { skeletonLines } from "../core/skeleton";
import { toast, toastError } from "../core/toast";
import { emptyState, errorState } from "../components/states";

interface FlagDef {
  key: string;
  enabled: boolean;
  rollout?: number;
  roles?: string[];
  description?: string;
}

/** Accepts either `FlagDef[]` or `{ flags: FlagDef[] }`. */
function flagList(res: FlagDef[] | { flags: FlagDef[] }): FlagDef[] {
  return Array.isArray(res) ? res : res.flags ?? [];
}

function flagRow(app: App, flag: FlagDef): HTMLElement {
  const id = `flag-${flag.key}`;
  const toggle = h("input", { type: "checkbox", role: "switch", id, class: "switch", checked: flag.enabled });
  toggle.addEventListener("change", async () => {
    toggle.disabled = true;
    try {
      await app.api.put(`/api/admin/flags/${encodeURIComponent(flag.key)}`, { enabled: toggle.checked, rollout: flag.rollout, roles: flag.roles });
      flag.enabled = toggle.checked;
      toast(`${flag.key} ${flag.enabled ? "enabled" : "disabled"}`, "success");
    } catch (err) {
      toggle.checked = flag.enabled;
      toastError(err);
    } finally {
      toggle.disabled = false;
    }
  });
  const meta = [flag.rollout !== undefined && flag.rollout < 100 ? `${flag.rollout}% rollout` : "", flag.roles?.length ? `roles: ${flag.roles.join(", ")}` : ""].filter(Boolean).join(" · ");
  return h(
    "li",
    { class: "flag" },
    h("div", null, h("label", { for: id, class: "flag__key" }, flag.key), flag.description && h("p", { class: "muted small" }, flag.description), meta && h("p", { class: "muted small" }, meta)),
    toggle,
  );
}

export function adminFlags(app: App): Node {
  const body = h("div", null, skeletonLines(4));
  const load = async () => {
    try {
      const flags = flagList(await app.api.get<FlagDef[] | { flags: FlagDef[] }>("/api/admin/flags"));
      mount(body, flags.length ? h("ul", { class: "card flags" }, flags.map((f) => flagRow(app, f))) : emptyState("No feature flags defined"));
    } catch (err) {
      mount(body, errorState(err, () => void load()));
    }
  };
  void load();
  return h("div", { class: "stack" }, h("p", { class: "muted" }, "Changes apply to new page loads. Only admins can change flags."), body);
}
