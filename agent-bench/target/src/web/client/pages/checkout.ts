import type { App, PageContext } from "../app";
import { busy, formValues, h, mount } from "../core/dom";
import { formatDate, formatPrice } from "../core/format";
import { skeletonLines } from "../core/skeleton";
import { toast } from "../core/toast";
import { addressFields, loadCountries } from "../components/address-form";
import { field, formError } from "../components/field";
import { amountRow } from "../components/price";
import { emptyState, errorState } from "../components/states";
import { paths } from "../paths";
import { digits, groupCardNumber, luhnValid, parseExpiry } from "../services/card";
import { productBySku } from "../services/catalog";
import { describeCheckoutError, fetchQuote, payOrder, placeOrder, type PaymentInput, type QuoteView } from "../services/checkout";
import type { Address, ServerCart } from "../types";

function rateOptions(quote: QuoteView, onSelect: (id: string) => void): HTMLElement {
  if (!quote.rates.length) return h("p", { class: "muted" }, "No shipping options for this country.");
  return h(
    "div",
    { class: "options", role: "radiogroup", "aria-label": "Shipping method" },
    quote.rates.map((r) =>
      h(
        "label",
        { class: "option" },
        h("input", { type: "radio", name: "shippingRateId", value: r.id, checked: r.id === quote.rateId, required: true, onChange: () => onSelect(r.id) }),
        h("span", { class: "option__main" }, h("strong", null, `${r.carrier} ${r.service}`), h("span", { class: "muted small" }, `Arrives ${formatDate(r.earliest)} – ${formatDate(r.latest)}`)),
        h("span", { class: "option__price" }, quote.freeShipping ? "Free" : formatPrice(r.price)),
      ),
    ),
  );
}

function quoteSummary(quote: QuoteView): HTMLElement {
  return h(
    "dl",
    { class: "amounts" },
    amountRow("Subtotal", quote.subtotal),
    quote.discount > 0 && amountRow("Discount", quote.discount, { negative: true }),
    amountRow("Shipping", quote.freeShipping ? "Free" : formatPrice(quote.shippingPrice)),
    quote.vat !== undefined && amountRow("Incl. VAT", quote.vat),
    amountRow("Total", quote.grandTotal, { strong: true }),
  );
}

function paymentFields(): HTMLElement {
  const card = h(
    "div",
    { class: "stack" },
    field({ label: "Name on card", name: "cardName", autocomplete: "cc-name" }),
    field({ label: "Card number", name: "cardNumber", inputmode: "numeric", autocomplete: "cc-number", hint: "Test card: 4242 4242 4242 4242 succeeds.", onInput: (e: Event) => {
      const el = e.target as HTMLInputElement;
      el.value = groupCardNumber(el.value);
    } }),
    h("div", { class: "field-row" }, field({ label: "Expiry (MM/YY)", name: "cardExpiry", autocomplete: "cc-exp", placeholder: "MM/YY" }), field({ label: "CVC", name: "cardCvc", inputmode: "numeric", autocomplete: "cc-csc" })),
  );
  const toggle = (method: string) => (card.hidden = method !== "card");
  return h(
    "fieldset",
    { class: "fieldset" },
    h("legend", null, "Payment"),
    h(
      "div",
      { class: "options" },
      h("label", { class: "option" }, h("input", { type: "radio", name: "method", value: "card", checked: true, onChange: () => toggle("card") }), h("span", { class: "option__main" }, h("strong", null, "Card"))),
      h("label", { class: "option" }, h("input", { type: "radio", name: "method", value: "invoice", onChange: () => toggle("invoice") }), h("span", { class: "option__main" }, h("strong", null, "Invoice"), h("span", { class: "muted small" }, "Pay within 14 days"))),
    ),
    card,
  );
}

function readPayment(v: Record<string, string>): PaymentInput | string {
  if (v.method === "invoice") return { method: "invoice" };
  if (!luhnValid(v.cardNumber ?? "")) return "Check the card number.";
  const exp = parseExpiry(v.cardExpiry ?? "");
  if (!exp) return "Enter a valid expiry date (MM/YY).";
  if (!/^\d{3,4}$/.test(v.cardCvc ?? "")) return "Enter the 3 or 4 digit CVC.";
  return { method: "card", card: { number: digits(v.cardNumber), ...exp, cvc: v.cardCvc, name: v.cardName || v.name } };
}

async function defaultAddress(app: App): Promise<Partial<Address>> {
  if (!app.session.user) return {};
  const list = await app.api.get<Address[]>("/api/account/addresses").catch(() => []);
  return list.find((a) => a.isDefault) ?? list[0] ?? { name: app.session.user.name };
}

export async function checkoutPage({ app, signal }: PageContext): Promise<Node> {
  let cart: ServerCart | undefined;
  try {
    cart = await app.cart.load();
  } catch (err) {
    return errorState(err, () => app.nav.reload());
  }
  if (!cart?.items.length) return h("section", { class: "page" }, h("h1", null, "Checkout"), emptyState("Your cart is empty", undefined, h("a", { href: "/shop", class: "btn btn--ghost" }, "Browse products")));
  const serverCart = cart;
  const [countries, address] = await Promise.all([loadCountries((p) => app.api.get(p, signal)), defaultAddress(app)]);
  app.tracker.track("checkout_start");

  let country = address.country ?? (countries.some((c) => c.code === "DE") ? "DE" : countries[0]?.code ?? "DE");
  let rateId: string | undefined;
  let placedOrderId: string | undefined;
  const shippingBox = h("div", null, skeletonLines(2));
  const totalsBox = h("div", null, skeletonLines(4));
  const error = formError();
  const submit = h("button", { type: "submit", class: "btn btn--primary btn--block" }, "Place order");

  const requote = async () => {
    try {
      const quote = await fetchQuote(app.api, { lines: app.cart.state.lines, discount: serverCart.totals.discount, country, shippingRateId: rateId, couponCodes: app.cart.couponCodes() }, serverCart.totals);
      rateId = quote.rateId;
      mount(shippingBox, rateOptions(quote, (id) => ((rateId = id), void requote())));
      mount(totalsBox, quoteSummary(quote));
    } catch (err) {
      mount(shippingBox, errorState(err, () => void requote()));
      mount(totalsBox);
    }
  };

  const onSubmit = async (e: SubmitEvent) => {
    e.preventDefault();
    error.show();
    const v = formValues(form);
    const payment = readPayment(v);
    if (typeof payment === "string") return error.show(payment);
    if (!rateId) return error.show("Choose a shipping method.");
    await busy(form, async () => {
      try {
        if (!placedOrderId) {
          const placed = await placeOrder(app.api, app.cart, {
            email: v.email,
            name: v.name,
            address: { line1: v.line1, line2: v.line2 || undefined, city: v.city, postalCode: v.postalCode, country: v.country },
            shippingRateId: rateId!,
          });
          placedOrderId = placed.order.id;
          if (placed.fulfilmentError) toast(`Order placed, but shipping details need attention: ${placed.fulfilmentError}`, "error");
        }
        const intent = await payOrder(app.api, placedOrderId, payment);
        if (intent.status === "failed") {
          submit.textContent = "Retry payment";
          return error.show(`Payment failed (${intent.failureReason ?? "declined"}). Your order is saved; try another card or choose invoice.`);
        }
        toast("Thank you! Your order is confirmed.", "success");
        app.nav.navigate(paths.order(placedOrderId));
      } catch (err) {
        if (placedOrderId) {
          toast(`Order ${placedOrderId} was placed but payment could not be completed: ${(err as Error).message}`, "error");
          return app.nav.navigate(paths.order(placedOrderId));
        }
        const names = new Map(await Promise.all(serverCart.items.map(async (l) => [l.sku, (await productBySku(app.api, l.sku))?.name] as const)));
        error.show(describeCheckoutError(err, (sku) => names.get(sku)));
      }
    });
  };

  const form = h(
    "form",
    { class: "checkout__layout", onSubmit },
    h(
      "div",
      { class: "stack" },
      h("fieldset", { class: "fieldset" }, h("legend", null, "Contact"), field({ label: "Email", name: "email", type: "email", autocomplete: "email", required: true, value: app.session.user?.email })),
      addressFields(countries, { ...address, country }, (code) => ((country = code), (rateId = undefined), void requote())),
      h("fieldset", { class: "fieldset" }, h("legend", null, "Shipping"), shippingBox),
      paymentFields(),
    ),
    h("aside", { class: "summary card checkout__summary" }, h("h2", { class: "summary__title" }, "Order summary"), totalsBox, error.el, submit, h("a", { href: "/cart", class: "btn btn--text btn--block" }, "Back to cart")),
  );

  void requote();
  return h("section", { class: "page checkout" }, h("h1", null, "Checkout"), form);
}
