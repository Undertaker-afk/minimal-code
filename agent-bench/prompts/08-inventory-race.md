---
id: "08"
title: Fix overselling under concurrent checkouts
difficulty: 8
category: concurrency-bug
checks: checks/08
---
In production we sold more units than we had in stock when many customers
checked out at the same moment. The stock writer (`StockWriter`, a slow
database) is awaited inside `Inventory.reserve()` / `release()` in
`src/inventory.ts`.

Fix the race. Requirements:

- Concurrent `reserve()` and `release()` calls for the same SKU must behave as
  if they ran one after another, in call order. No overselling; the values
  passed to `writer.write()` must be the successive stock levels in that same
  order.
- If `writer.write()` rejects, that call rejects with the same error, the
  in-memory stock stays unchanged, and later calls for that SKU still run
  (no deadlock, no poisoned queue).
- Operations on *different* SKUs must not wait for each other.
- Keep the public API (`setStock`, `available`, `reserve`, `release`) and the
  existing behaviour otherwise. Do not add dependencies.

Write a test that fails before your fix and passes after it (use a writer that
awaits a random short delay). `bun test` must pass.
