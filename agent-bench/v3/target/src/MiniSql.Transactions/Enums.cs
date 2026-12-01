namespace MiniSql.Transactions;

/// <summary>Transaction mode as specified in BEGIN statement.</summary>
public enum TransactionType
{
    /// <summary>Deferred: lock acquisition is postponed until first read/write.</summary>
    Deferred = 0,
    /// <summary>Immediate: acquires a RESERVED lock up front; blocks other writers.</summary>
    Immediate = 1,
    /// <summary>Exclusive: acquires an EXCLUSIVE lock up front; blocks all other access.</summary>
    Exclusive = 2,
}

/// <summary>Lifecycle state of a transaction.</summary>
public enum TransactionState
{
    /// <summary>No active transaction.</summary>
    Idle = 0,
    /// <summary>Active deferred transaction.</summary>
    ActiveDeferred = 1,
    /// <summary>Active immediate transaction.</summary>
    ActiveImmediate = 2,
    /// <summary>Active exclusive transaction.</summary>
    ActiveExclusive = 3,
    /// <summary>Transaction committed.</summary>
    Committed = 4,
    /// <summary>Transaction rolled back.</summary>
    RolledBack = 5,
}

/// <summary>Isolation levels supported by the transaction subsystem.</summary>
public enum IsolationLevel
{
    /// <summary>Dirty reads allowed.</summary>
    ReadUncommitted = 0,
    /// <summary>Reads only committed data; non-repeatable reads possible.</summary>
    ReadCommitted = 1,
    /// <summary>Snapshot isolation: reads see a stable snapshot at transaction start.</summary>
    Snapshot = 2,
    /// <summary>Serializable via read-set validation at commit (first-committer-wins for writes).</summary>
    Serializable = 3,
}

/// <summary>SQLite-style database/file lock states.</summary>
public enum LockState
{
    /// <summary>No lock held.</summary>
    Unlocked = 0,
    /// <summary>Shared lock: readers allowed, writers blocked from EXCLUSIVE.</summary>
    Shared = 1,
    /// <summary>Reserved: writer intending to write; blocks new SHARED acquisitions.</summary>
    Reserved = 2,
    /// <summary>Pending: writer waiting for readers to drain; blocks new SHARED.</summary>
    Pending = 3,
    /// <summary>Exclusive: sole holder; blocks all other access.</summary>
    Exclusive = 4,
}

/// <summary>Undo log record operation type.</summary>
public enum UndoOp
{
    /// <summary>Page/data modification that can be undone.</summary>
    Modification = 0,
    /// <summary>Commit marker.</summary>
    Commit = 1,
    /// <summary>Savepoint marker.</summary>
    Savepoint = 2,
}

/// <summary>Savepoint lifecycle state.</summary>
public enum SavepointState
{
    /// <summary>Savepoint is active.</summary>
    Active = 0,
    /// <summary>Savepoint has been released.</summary>
    Released = 1,
    /// <summary>Savepoint has been rolled back to.</summary>
    RolledBack = 2,
}