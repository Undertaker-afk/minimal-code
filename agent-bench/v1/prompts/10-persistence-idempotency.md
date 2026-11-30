---
id: "10"
title: Pluggable persistence, restart safety and idempotent checkout
difficulty: 10
category: architecture
checks: checks/10
---
Everything lives in memory and is lost on restart. Add a persistence layer and
make checkout safe to retry.

1. `src/store.ts` exports
   ```ts
   export interface Store {
     get<T>(collection: string, id: string): Promise<T | undefined>;
     put<T>(collection: string, id: string, value: T): Promise<void>;
     list<T>(collection: string): Promise<T[]>;
   }
   export class MemoryStore implements Store {}
   export class FileStore implements Store { constructor(path: string) }
   ```
   `FileStore` keeps all collections in one JSON file. Writes must be atomic
   (write a temp file in the same directory, then rename; no temp files left
   behind), concurrent `put` calls must not lose updates, and a new `FileStore`
   on the same path sees all earlier data.
2. `src/app.ts` exports
   `openApp(opts: { dataFile?: string }): Promise<{ handle, deps, close }>`
   where `handle` is the fetch handler from `createServer`, `deps` are its
   `AppDeps`, and `close(): Promise<void>` waits for pending writes. With
   `dataFile` it uses a `FileStore`, otherwise a `MemoryStore`. The catalog
   stays in memory (callers add products after `openApp`).
3. Persist stock levels and orders through the store. After a restart
   (`close()`, then `openApp` again on the same file) `inventory.available()`
   returns the persisted stock, `GET /orders/:id` returns the same order, and
   new order ids never collide with old ones. `inventory.setStock` may become
   async (callers will `await` it).
4. `POST /carts/:id/checkout` honours an `Idempotency-Key` header. A repeated
   request with a key that already produced an order returns that same order
   (status 200 or 201) without reserving stock again, even after the cart is
   gone and even after a restart. Concurrent requests with the same key create
   exactly one order. Requests without the header behave as before.
5. `createDeps()` and `createServer()` keep working for the existing tests.

Add tests and document the design in `README.md`. `bun test` must pass.
