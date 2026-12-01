import { expect, test } from "bun:test";
import { Router } from "../../src/http/router";
import { createShippingModule } from "../../src/shipping";
import { caller, seededPlatform } from "./helpers";

function setup() {
  const p = seededPlatform();
  const router = new Router();
  createShippingModule(p).register(router);
  return caller(router, p);
}

test("GET /api/shipping/countries lists destinations with zones", async () => {
  const res = await setup()("GET", "/api/shipping/countries");
  expect(res.status).toBe(200);
  expect(res.body).toContainEqual({ code: "DE", name: "Germany", zone: "domestic" });
});

test("POST /api/shipping/rates prices catalog lines", async () => {
  const res = await setup()("POST", "/api/shipping/rates", { country: "fr", lines: [{ sku: "KET-001", qty: 1 }, { sku: "TEA-001", qty: 3 }] });
  expect(res.status).toBe(200);
  expect(res.body.weightGrams).toBe(600 + 3 * 120 + 280);
  expect(res.body.rates.map((r: { carrier: string }) => r.carrier).sort()).toEqual(["DHL", "DPD", "GLS", "UPS"]);
});

test("POST /api/shipping/rates rejects unknown products and destinations", async () => {
  const call = setup();
  const unknown = await call("POST", "/api/shipping/rates", { country: "DE", lines: [{ sku: "NOPE", qty: 1 }] });
  expect(unknown.status).toBe(400);
  expect(unknown.body.issues[0].path).toBe("lines[0].sku");
  expect((await call("POST", "/api/shipping/rates", { country: "US", lines: [{ sku: "TEA-001", qty: 1 }] })).status).toBe(400);
  expect((await call("POST", "/api/shipping/rates", { country: "DE", lines: [] })).status).toBe(400);
});

test("module estimates and issues tracking numbers per carrier", () => {
  const shipping = createShippingModule(seededPlatform(), { random: () => 0.5 });
  expect(shipping.estimate("UPS", "DE")).toEqual({ earliest: "2026-01-06", latest: "2026-01-06" });
  expect(shipping.estimate("GLS", "NO")).toBeUndefined();
  expect(shipping.issueTrackingNumber("UPS")).toStartWith("1Z");
});
