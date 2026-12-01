namespace MiniSql.Transactions;

/// <summary>
/// Design overview for MiniSql.Transactions.
///
/// Modules:
/// - <see cref="TransactionType"/> / <see cref="TransactionState"/> / <see cref="IsolationLevel"/>:
///   core enums describing transaction mode, lifecycle, and isolation semantics.
/// - <see cref="LockState"/> / <see cref="DatabaseLockManager"/>: SQLite-style file/database lock
///   progression (UNLOCKED/SHARED/RESERVED/PENDING/EXCLUSIVE) with busy-timeout waiting driven by
///   an <see cref="MiniSql.Core.IClock"/>.
/// - <see cref="RowLockManager"/>: row-level lock table keyed by resource id, with wait-for graph
///   deadlock detection and victim selection.
/// - <see cref="VersionedValue"/> / <see cref="MvccVersionStore"/>: per-key version chains,
///   snapshot visibility, write-write conflict detection (first-committer-wins), and garbage
///   collection of versions older than the oldest active snapshot.
/// - <see cref="UndoLog"/>: in-transaction undo records supporting rollback and nested
///   savepoints (RELEASE / ROLLBACK TO).
/// - <see cref="Savepoint"/>: named savepoint markers in the undo log.
/// - <see cref="Transaction"/>: per-transaction state, snapshot timestamp, read/write sets,
///   savepoint stack, and undo log.
/// - <see cref="TransactionManager"/>: thread-safe facade coordinating transactions, locks, MVCC,
///   isolation, commit validation, and rollback.
///
/// Concurrency model: public facade methods are synchronized with <c>lock</c>; blocking waits
/// release the monitor and use <see cref="System.Threading.Monitor.Wait"/> / <c>PulseAll</c>
/// with clock-based busy timeouts. No real time is read except through injected
/// <see cref="MiniSql.Core.IClock"/>.
/// </summary>
public static class ComponentInfo
{
    /// <summary>Returns a short human-readable component summary.</summary>
    public static string Describe() =>
        "MiniSql.Transactions: transaction manager, SQLite-style db locks, row locks with deadlock detection, MVCC snapshots, undo log/savepoints, isolation levels.";
}