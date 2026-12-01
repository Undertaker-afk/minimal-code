# Worker w6 — project `MiniSql.Transactions`

Your directories: `target/src/MiniSql.Transactions/` and `target/tests/MiniSql.Transactions.Tests/` (currently stubs). You own them completely; write nothing else.

## Scope
Transactions, locking and MVCC. Modules: transaction manager (BEGIN DEFERRED/IMMEDIATE/EXCLUSIVE, COMMIT, ROLLBACK, nested SAVEPOINT/RELEASE/ROLLBACK TO), a lock manager with SQLite-style file lock states (UNLOCKED/SHARED/RESERVED/PENDING/EXCLUSIVE) and busy timeouts driven by an IClock, a row-level lock table with deadlock detection on a wait-for graph, an MVCC version store (version chains per key, begin/end timestamps, snapshot isolation visibility, write-write conflict detection = first-committer-wins, garbage collection of versions older than the oldest active snapshot), an undo log for rollback, isolation levels (read uncommitted/committed, snapshot, serializable via read-set validation), and a thread-safe facade with real concurrency tests using threads.

Design the namespace/module structure first (write it as an overview XML doc comment on a public static
class `MiniSql.Transactions.ComponentInfo` in ComponentInfo.cs), then implement module by module with tests.
Aim for ~3,500-4,200 lines total.
