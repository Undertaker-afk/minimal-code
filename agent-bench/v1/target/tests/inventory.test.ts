import { expect, test } from "bun:test";
import { Inventory } from "../src/inventory";

test("reserve and release", async () => {
  const inv = new Inventory();
  inv.setStock("A", 3);
  expect(await inv.reserve("A", 2)).toBe(true);
  expect(inv.available("A")).toBe(1);
  expect(await inv.reserve("A", 2)).toBe(false);
  await inv.release("A", 2);
  expect(inv.available("A")).toBe(3);
});
