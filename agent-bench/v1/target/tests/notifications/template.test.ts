import { describe, expect, test } from "bun:test";
import { render } from "../../src/notifications/template";
import { filters, renderTemplate } from "../../src/notifications/templates";

describe("template engine", () => {
  test("variables, dotted paths and escaping", () => {
    expect(render("Hi {{user.name}}!", { user: { name: "<Ann & Bo>" } })).toBe("Hi &lt;Ann &amp; Bo&gt;!");
    expect(render("{{{raw}}}|{{missing}}", { raw: "<b>" })).toBe("<b>|");
  });

  test("each with this, @index and outer scope", () => {
    const out = render("{{#each items}}{{@index}}:{{this.sku}}x{{qty}}@{{shop}} {{/each}}", { shop: "S", items: [{ sku: "A", qty: 1 }, { sku: "B", qty: 2 }] });
    expect(out).toBe("0:Ax1@S 1:Bx2@S ");
  });

  test("if / else and filters", () => {
    const t = "{{#if paid}}{{total|money}}{{else}}due {{day|date}}{{/if}} {{code|upper}}";
    expect(render(t, { paid: true, total: 123456, code: "ab" }, filters)).toBe("€1,234.56 AB");
    expect(render(t, { paid: false, day: "2026-03-01T10:00:00Z" }, filters)).toBe("due 2026-03-01 ");
  });

  test("malformed templates and unknown filters throw", () => {
    expect(() => render("{{#if x}}open", {})).toThrow("unclosed");
    expect(() => render("{{/each}}", {})).toThrow("unexpected");
    expect(() => render("{{x|nope}}", { x: 1 })).toThrow("unknown template filter");
  });

  test("order confirmation template", () => {
    const r = renderTemplate("order_confirmation", {
      orderId: "o_1", name: "Ann", at: "2026-01-05T09:00:00Z", shipping: 0, grandTotal: 2400,
      lines: [{ sku: "MUG-1", qty: 2, unitPrice: 1200 }],
    });
    expect(r.subject).toBe("Order O_1 confirmed");
    expect(r.body).toContain("<li>2 × MUG-1 — €12.00</li>");
    expect(r.body).toContain("Free shipping");
    expect(r.sms).toBe("shopkeep: order o_1 confirmed, total €24.00.");
  });
});
