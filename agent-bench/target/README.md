# shopkeep

A small online shop written in TypeScript for Bun: a core shop backend (catalog, carts,
discounts, inventory, orders), extension domains around it (customers, auth, payments,
shipping, promotions, tax, notifications, analytics, reporting, search, import/export,
admin) and a dependency-free single-page storefront with an admin area. There are no runtime
dependencies; everything uses Bun built-ins.

## Develop

```sh
bun test          # run the test suite
bun run start     # seed a demo shop and serve storefront + API on :3000 ($PORT)
```

`bun run start` seeds 50 products, six demo customers (`lena.hoffmann@example.com` …,
password `demo-password`), promotions (codes `WELCOME10`, `TEA15`, `SAVE5`, `FREESHIP`), a
few orders and two weeks of browsing analytics. The admin account is
`admin@shopkeep.local` / `admin-password` (override with `ADMIN_EMAIL` / `ADMIN_PASSWORD`).
Test cards: `4242 4242 4242 4242` succeeds, `4000 0000 0000 0002` is declined.

## Architecture

```
            ┌──────────── src/main.ts ────────────┐
request ──▶ │ web handler (src/web/serve.ts)      │ HTML, /assets/*  (SPA, CSP)
            │   └─ otherwise createServer(deps)   │
            └─────────────────┬───────────────────┘
                              ▼
   src/server.ts — core routes: /health, /products, /carts, /orders
                              │ unmatched paths
                              ▼
   src/http/extensions.ts — /api/* router, one set of services per AppDeps
       src/http/services.ts — composition root (wires domain "ports")
       customers · auth · tax · shipping · checkout · fulfilment · payments ·
       promotions · notifications · analytics · reporting · search ·
       import/export · admin
```

- **Core** (`src/*.ts`) knows nothing about the extensions. `createServer()` hands every
  request it does not route itself to `handleExtensions()`, which only answers `/api/...`.
- **Domains never import each other.** They communicate through the typed event bus
  (`src/platform/events.ts`, e.g. `order.placed`, `payment.succeeded`) and through small
  callback "ports" that `src/http/services.ts` wires together (e.g. payments asks
  fulfilment for the amount due of an order).
- Extension code throws `DomainError` (`src/util/result.ts`); the `/api` router turns it
  into `{ "error": message, "code": kind }` with the matching status.
- Extension state is in memory and created lazily per `AppDeps`, so every test server is
  isolated.

## Module map

| Path | Responsibility |
|---|---|
| `src/money.ts` | integer-cent money helpers and formatting |
| `src/csv.ts` | product CSV import for the core seed |
| `src/catalog.ts` | product catalog with search (LRU-cached) |
| `src/discounts.ts` | cart discount rules (percentage, fixed amount) |
| `src/cart.ts` | shopping cart and totals |
| `src/inventory.ts` | stock levels and reservations |
| `src/orders.ts` | checkout flow (reserve stock, create order) |
| `src/cache.ts` | small LRU cache used by the catalog |
| `src/server.ts` | core HTTP API (`createServer()` returns a fetch handler) |
| `src/main.ts` | seeds the demo shop and serves storefront + API |
| `src/seed.ts`, `src/seed/` | core seed CSV; demo catalog, customers, promotions, seeding via the API |
| `src/util/` | result/`DomainError`, validation schemas, dates, ids, event bus, mutex, retry, pagination, TTL map |
| `src/platform/` | `Platform` (deps, clock, bus, config) and the bus event types |
| `src/http/` | `/api` router, middleware, guards, body parsing, composition root |
| `src/customers/` | accounts, addresses, postal codes, segments, GDPR export/erase |
| `src/auth/` | password hashing (`Bun.password`), sessions, roles/permissions, login rate limit |
| `src/tax/` | EU VAT rates, gross→net line totals, reverse charge |
| `src/shipping/` | zones, carriers, rate tables, parcels, delivery estimates, tracking |
| `src/checkout/` | checkout quote (goods, discount, shipping, VAT) |
| `src/fulfilment/` | order records, status machine, shipments, customer order history |
| `src/payments/` | payment intents, fake card/invoice providers, refunds, signed webhooks |
| `src/promotions/` | promotion rule engine, schedules, coupons, usage limits |
| `src/notifications/` | templates, e-mail/SMS outbox with retry, preferences |
| `src/analytics/` | event ingestion, sessions, funnels, cohorts, top products |
| `src/reporting/` | sales reports by period/category/country, CSV export |
| `src/search/` | tokenizer, inverted index, BM25 ranking, typo tolerance, facets |
| `src/import/`, `src/export/` | CSV/NDJSON import with validation reports; exports |
| `src/admin/` | audit log, feature flags, settings |
| `src/web/` | storefront SPA (vanilla TS, bundled with `Bun.build` at startup) |

## API

| Method | Path | Description |
|---|---|---|
| GET | `/health` | liveness |
| GET | `/products` | list all products |
| GET | `/products/:sku` | one product |
| POST | `/carts` | create cart, returns `{ id }` |
| POST | `/carts/:id/items` | body `{ sku, qty }` |
| GET | `/carts/:id` | cart with totals |
| POST | `/carts/:id/checkout` | reserve stock and create order |
| GET | `/orders/:id` | one order |

All money values are integer cents. Currency is EUR.

### Extension API (`/api`)

Authenticated routes take `Authorization: Bearer <token>` from `/api/auth/login`.
Routes under `/api/admin` require the `staff` or `admin` role.

| Method | Path | Description |
|---|---|---|
| POST | `/api/auth/register`, `/api/auth/login`, `/api/auth/logout` | sessions; `GET /api/auth/me` |
| GET/PATCH/DELETE | `/api/account` | profile; DELETE erases the account (GDPR) |
| GET | `/api/account/export` | GDPR data export |
| GET/POST/PUT/DELETE | `/api/account/addresses[/:id]` | address book |
| GET | `/api/account/orders` | order history |
| GET/PUT | `/api/account/notifications/preferences` | notification preferences |
| GET | `/api/search`, `/api/search/suggest` | full-text search with facets, suggestions |
| GET | `/api/products/:sku/info` | description, stock, related products |
| GET | `/api/shipping/countries`; POST `/api/shipping/rates` | destinations and rates |
| GET | `/api/tax/rates`; POST `/api/tax/quote` | VAT rates and breakdowns |
| POST | `/api/checkout/quote` | goods, discount, shipping, VAT and grand total |
| POST | `/api/orders/:id/fulfilment` | attach contact, address and shipping to an order |
| GET | `/api/orders/:id/details` | status, payment, shipment and tracking |
| POST | `/api/payments/intents`, `/api/payments/intents/:id/confirm` | pay an order by card or invoice |
| POST | `/api/payments/webhooks/:provider` | provider callbacks (HMAC-signed) |
| GET | `/api/promotions/codes/:code`; POST `/api/promotions/offers` | coupon lookup, applicable offers |
| POST | `/api/analytics/events` | storefront events (batched) |
| GET | `/api/flags`, `/api/settings/public` | feature flags and public settings |
| GET | `/api/admin/orders`, `/api/admin/customers`, `/api/admin/payments` | back office lists |
| GET | `/api/admin/analytics/summary`, `/api/admin/analytics/cohorts` | dashboard data |
| GET | `/api/admin/reports/sales` | sales report (`format=csv` for a download) |
| GET/PUT | `/api/admin/flags[/:key]`; GET/PATCH `/api/admin/settings` | flags and settings |
| GET | `/api/admin/audit`, `/api/admin/notifications/outbox` | audit log, message outbox |
| POST | `/api/admin/import/products`, `/api/admin/import/customers` | CSV imports (`?dryRun=1`) |
| GET | `/api/admin/export/{products.csv,customers.ndjson,orders.ndjson,orders.csv}` | exports |

## Storefront

`src/web/serve.ts` bundles `src/web/client/main.ts` in memory with `Bun.build` and serves
`index.html` for the client routes (`/`, `/shop`, `/shop/p/:sku`, `/cart`, `/checkout`,
`/order/:id`, `/account`, `/login`, `/admin/...`) with a strict Content-Security-Policy
(no inline scripts or styles). Product illustrations are local SVGs in `src/web/assets/img/`.
The cart lives in the browser (localStorage) and is mirrored to a server cart.
