---
id: "06"
title: Filtering, sorting and pagination for GET /products
difficulty: 6
category: api-feature
checks: checks/06
---
`GET /products` currently returns every product as a plain array. Change it to
support query parameters and return a page object:

Response: `{ "items": Product[], "total": number, "limit": number, "offset": number }`
where `total` is the number of matches before pagination.

Query parameters (all optional):

| Param | Meaning |
|---|---|
| `category` | exact category match |
| `minPrice`, `maxPrice` | inclusive bounds in integer cents |
| `q` | search using `Catalog.search()` (name substring or exact tag, case-insensitive) |
| `sort` | `price_asc`, `price_desc` or `name` (A→Z). Without `sort`, keep catalog insertion order. |
| `limit` | integer 1–100, default 20 |
| `offset` | integer ≥ 0, default 0 |

Invalid values (non-integer or out-of-range `limit`/`offset`/prices,
`minPrice > maxPrice`, unknown `sort`) return HTTP 400 with a JSON body that
has an `error` field. `GET /products/:sku` must keep working.
Update the existing server test that expects an array, add tests for the new
behaviour, and document the parameters in `README.md`. `bun test` must pass.
