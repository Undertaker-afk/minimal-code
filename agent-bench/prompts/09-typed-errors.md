---
id: "09"
title: Typed error hierarchy and consistent HTTP error responses
difficulty: 9
category: cross-cutting-refactor
checks: checks/09
---
Today every failure is a plain `Error` and the HTTP server answers most of them
with status 500. Introduce typed errors and map them to proper responses.

1. Create `src/errors.ts` exporting:
   - `AppError extends Error` with readonly `code: string` and `status: number`.
   - `NotFoundError` (404, code `"not_found"`), `ValidationError` (400,
     `"validation_error"`), `ConflictError` (409, `"conflict"`): each takes a
     message.
   - `OutOfStockError` (409, `"out_of_stock"`): constructor takes the SKU,
     exposes it as `sku`, message is `out of stock: <sku>`.
2. Use them in the core modules (`src/catalog.ts`, `src/cart.ts`, `src/discounts.ts`, `src/csv.ts`,
   `src/inventory.ts`, `src/orders.ts`, `src/money.ts`, `src/server.ts`). The extension modules
   (`src/http/`, `src/customers/`, ...) keep their own `DomainError`. Keep the existing messages unchanged.
   - unknown product, SKU not in cart → `NotFoundError`
   - invalid quantities, invalid discounts, invalid CSV data, empty cart at
     checkout → `ValidationError`
   - duplicate SKU in the catalog, discount code applied twice → `ConflictError`
   - not enough stock at checkout → `OutOfStockError`
3. In `src/server.ts`, every error response uses the body
   `{ "error": { "code": string, "message": string } }` with the matching status:
   `AppError` → its `status`/`code`/`message`; unknown routes, carts, products and
   orders → 404 `not_found`; a request body that is not valid JSON or a missing
   `sku` → 400 `validation_error`; any other unexpected error → 500 with
   `{ "code": "internal", "message": "internal error" }` (never leak the real
   message; log it with `console.error` instead).

Update the tests and add new ones for the error mapping. `bun test` must pass.
