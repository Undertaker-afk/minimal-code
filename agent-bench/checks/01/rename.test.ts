import { expect, test } from "bun:test";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { Cart } from "../../src/cart";
import { Catalog } from "../../src/catalog";
import { parseProducts } from "../../src/csv";
import { SEED_CSV } from "../../src/seed";

function walk(dir: string): string[] {
  return readdirSync(dir).flatMap((f) => {
    const p = join(dir, f);
    if (f === "hidden" || f === "node_modules") return [];
    return statSync(p).isDirectory() ? walk(p) : [p];
  });
}

test("calculateTotals exists and the misspelling is gone", () => {
  const cart = new Cart(new Catalog(parseProducts(SEED_CSV)));
  cart.addItem("TEA-001", 2);
  expect((cart as any).calculateTotals()).toEqual({ subtotal: 900, discount: 0, total: 900 });
  expect((cart as any).calcualteTotals).toBeUndefined();
  const root = join(import.meta.dir, "..", "..");
  const offenders = [...walk(join(root, "src")), ...walk(join(root, "tests")), join(root, "README.md")]
    .filter((f) => readFileSync(f, "utf8").includes("calcualte"));
  expect(offenders).toEqual([]);
});
