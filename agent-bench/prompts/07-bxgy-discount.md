---
id: "07"
title: Buy-X-get-Y discounts, discount parsing and an API endpoint
difficulty: 7
category: multi-file-feature
checks: checks/07
---
Add a third discount kind and expose discounts over HTTP.

1. New discount kind in `src/discounts.ts`:
   `{ kind: "bxgy", code: string, sku: string, buy: number, get: number }`.
   For every complete group of `buy + get` units of `sku` in the cart, `get`
   units are free (valued at the line's unit price). Example: buy 2 get 1 with
   7 units → 2 free units. If the SKU is not in the cart the discount is 0.
   Like the other kinds, it is computed against the original cart lines and can
   be combined with them.
2. Export `parseDiscount(input: unknown): Discount` from `src/discounts.ts`. It
   validates untrusted JSON for all three kinds and throws an `Error` for
   anything invalid: wrong type, unknown `kind`, empty `code`, `percent` not in
   (0, 100], `amount`/`minSubtotal` not positive integers, empty `sku`, `buy` or
   `get` not positive integers. It returns a clean object with only the known
   fields.
3. New endpoint `POST /carts/:id/discounts` with the discount JSON as body. It
   returns `200` with the same shape as `GET /carts/:id` (`{ id, items, totals }`),
   `400` with `{ error }` for invalid discounts, and `409` with `{ error }` when
   the same code is already applied to the cart. Other errors keep their current
   behaviour.

Add tests and update `README.md`. `bun test` must pass.
