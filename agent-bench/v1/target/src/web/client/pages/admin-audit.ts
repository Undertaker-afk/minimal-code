import type { App } from "../app";
import { h } from "../core/dom";
import { formatDateTime } from "../core/format";
import { dataTable } from "../components/data-table";
import type { PageOf } from "../types";
import { pagedList, query } from "./admin-list";

interface AuditEntry {
  id: string;
  at: string;
  actor: string;
  action: string;
  target?: string;
  details?: Record<string, unknown>;
}

export function adminAudit(app: App): Node {
  let action = "";
  const list = pagedList<AuditEntry>({
    emptyTitle: "No audit entries",
    load: (limit, offset) => app.api.get<PageOf<AuditEntry>>(`/api/admin/audit?${query({ action, limit, offset })}`),
    render: (rows) =>
      dataTable("Audit log", [
        { header: "When", cell: (e) => h("time", { datetime: e.at }, formatDateTime(e.at)) },
        { header: "Actor", cell: (e) => e.actor },
        { header: "Action", cell: (e) => h("code", null, e.action) },
        { header: "Target", cell: (e) => e.target ?? "" },
      ], rows),
  });
  const input = h("input", { type: "search", class: "input", "aria-label": "Filter by action", placeholder: "Filter by action, e.g. order.placed" });
  const toolbar = h(
    "form",
    { class: "toolbar", role: "search", onSubmit: (e: SubmitEvent) => (e.preventDefault(), (action = input.value.trim()), void list.reload(true)) },
    input,
    h("button", { type: "submit", class: "btn btn--ghost" }, "Filter"),
  );
  void list.reload();
  return h("div", { class: "stack" }, toolbar, list.el);
}
