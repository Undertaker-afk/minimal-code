import { h } from "../core/dom";
import { formatDateTime, humanize } from "../core/format";

export const ORDER_STEPS = ["pending_payment", "paid", "packed", "shipped", "delivered"] as const;

/** Progress through the happy path; cancelled/refunded orders show as a single terminal state. */
export function statusSteps(status: string): HTMLElement {
  const index = ORDER_STEPS.indexOf(status as (typeof ORDER_STEPS)[number]);
  if (index < 0) return h("p", { class: "status-terminal" }, `This order is ${humanize(status).toLowerCase()}.`);
  return h(
    "ol",
    { class: "steps", "aria-label": "Order progress" },
    ORDER_STEPS.map((step, i) =>
      h(
        "li",
        { class: i < index ? "steps__item steps__item--done" : i === index ? "steps__item steps__item--current" : "steps__item", "aria-current": i === index ? "step" : undefined },
        humanize(step),
      ),
    ),
  );
}

export interface TimelineEntry {
  at: string;
  title: string;
  detail?: string;
}

/** Newest-first event list (status history and carrier scans). */
export function timeline(entries: TimelineEntry[]): HTMLElement {
  const sorted = [...entries].sort((a, b) => b.at.localeCompare(a.at));
  return h(
    "ol",
    { class: "timeline" },
    sorted.map((e) =>
      h(
        "li",
        { class: "timeline__item" },
        h("time", { datetime: e.at, class: "timeline__time" }, formatDateTime(e.at)),
        h("p", { class: "timeline__title" }, e.title),
        e.detail && h("p", { class: "muted" }, e.detail),
      ),
    ),
  );
}
