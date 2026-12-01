using MiniSql.Core;

namespace MiniSql.Transactions;

/// <summary>
/// Thread-safe facade coordinating transactions, database locks, row locks, MVCC versions, and undo logging.
/// </summary>
public sealed class TransactionManager : IDisposable
{
    private readonly IClock _clock;
    private readonly DatabaseLockManager _dbLocks;
    private readonly RowLockManager _rowLocks;
    private readonly MvccVersionStore _mvcc;
    private readonly UndoLog _undoLog;
    private readonly Dictionary<int, Transaction> _transactions = new();
    private readonly Dictionary<int, List<Transaction.WriteStateSnapshot>> _savepointSnapshots = new();
    private readonly object _sync = new();
    private int _nextTxId;
    private long _logicalTs;
    private bool _disposed;

    /// <summary>Busy timeout in milliseconds for lock acquisition.</summary>
    public int BusyTimeoutMs { get; set; } = 5000;

    /// <summary>Create a transaction manager.</summary>
    public TransactionManager(IClock clock)
    {
        _clock = clock ?? throw new ArgumentNullException(nameof(clock));
        _dbLocks = new DatabaseLockManager(clock);
        _rowLocks = new RowLockManager(clock);
        _mvcc = new MvccVersionStore();
        _undoLog = new UndoLog();
        _logicalTs = clock.NowMillis - 1;
    }

    /// <summary>Database lock manager (SQLite-style lock state).</summary>
    public DatabaseLockManager DatabaseLocks => _dbLocks;

    /// <summary>Row lock manager (shared/exclusive with deadlock detection).</summary>
    public RowLockManager RowLocks => _rowLocks;

    /// <summary>MVCC version store.</summary>
    public MvccVersionStore VersionStore => _mvcc;

    /// <summary>Undo log.</summary>
    public UndoLog UndoLog => _undoLog;

    /// <summary>Active and retained transaction count.</summary>
    public int TransactionCount
    {
        get { lock (_sync) return _transactions.Count; }
    }

    /// <summary>Oldest active snapshot timestamp, or null if none.</summary>
    public long? OldestActiveSnapshot
    {
        get
        {
            lock (_sync)
            {
                long? min = null;
                foreach (var tx in _transactions.Values)
                {
                    if (!tx.IsActive) continue;
                    if (min == null || tx.SnapshotTimestamp < min.Value) min = tx.SnapshotTimestamp;
                }
                return min;
            }
        }
    }

    private long NextTimestamp()
    {
        lock (_sync)
        {
            long now = _clock.NowMillis;
            if (now <= _logicalTs) _logicalTs++;
            else _logicalTs = now;
            return _logicalTs;
        }
    }

    private Transaction GetTx(int txId)
    {
        lock (_sync)
        {
            if (!_transactions.TryGetValue(txId, out var tx))
                throw new DbException(DbErrorCode.NotFound, $"transaction {txId} not found");
            return tx;
        }
    }

    private void ThrowIfDisposed()
    {
        if (_disposed) throw new ObjectDisposedException(nameof(TransactionManager));
    }

    private static void EnsureActive(Transaction tx)
    {
        if (!tx.IsActive)
            throw new DbException(DbErrorCode.Busy, $"transaction {tx.Id} is not active (state={tx.State})");
    }

    /// <summary>Begin a transaction.</summary>
    public Transaction Begin(TransactionType type = TransactionType.Deferred, IsolationLevel isolation = IsolationLevel.Snapshot)
    {
        ThrowIfDisposed();
        long snapshotTs = NextTimestamp();
        Transaction tx;
        lock (_sync)
        {
            int id = ++_nextTxId;
            tx = new Transaction(id, type, isolation, snapshotTs);
            _transactions[id] = tx;
            _savepointSnapshots[id] = new List<Transaction.WriteStateSnapshot>();
        }

        // Acquire DB locks outside TM sync to avoid blocking other TM operations.
        try
        {
            if (type == TransactionType.Immediate)
            {
                _dbLocks.AcquireReserved(tx.Id, BusyTimeoutMs);
            }
            else if (type == TransactionType.Exclusive)
            {
                _dbLocks.AcquireExclusive(tx.Id, BusyTimeoutMs);
            }
            // Deferred: lock acquired on first read/write.
        }
        catch
        {
            lock (_sync)
            {
                tx.State = TransactionState.RolledBack;
                _transactions.Remove(tx.Id);
                _savepointSnapshots.Remove(tx.Id);
            }
            _dbLocks.Release(tx.Id);
            throw;
        }

        return tx;
    }

    /// <summary>Read a key under the transaction's isolation rules. Returns null if not found/deleted.</summary>
    public byte[]? Read(Transaction tx, string key)
    {
        ArgumentNullException.ThrowIfNull(tx);
        ArgumentNullException.ThrowIfNull(key);
        ThrowIfDisposed();

        lock (tx.SyncRoot)
        {
            EnsureActive(tx);

            // Own staged write/delete wins.
            if (tx.IsStagedDelete(key)) { tx.AddRead(key); return null; }
            if (tx.TryGetStagedWrite(key, out var staged))
            {
                tx.AddRead(key);
                return (byte[])staged!.Clone();
            }
        }

        // Deferred: ensure shared db lock for reads. Acquired outside any tx/TM lock.
        if (tx.Type == TransactionType.Deferred)
        {
            _dbLocks.AcquireShared(tx.Id, BusyTimeoutMs);
        }

        lock (tx.SyncRoot)
        {
            EnsureActive(tx);
            tx.AddRead(key);
            long readSnapshot = tx.Isolation switch
            {
                IsolationLevel.ReadCommitted => _clock.NowMillis,
                IsolationLevel.ReadUncommitted => _clock.NowMillis,
                _ => tx.SnapshotTimestamp
            };
            var visible = _mvcc.Read(key, readSnapshot, tx.Id, tx.Isolation);
            if (visible == null) return null;
            return (byte[])visible.Value.Clone();
        }
    }

    /// <summary>Stage a write in the transaction's write buffer.</summary>
    public void Write(Transaction tx, string key, byte[] value)
    {
        ArgumentNullException.ThrowIfNull(tx);
        ArgumentNullException.ThrowIfNull(key);
        ArgumentNullException.ThrowIfNull(value);
        ThrowIfDisposed();

        lock (tx.SyncRoot) EnsureActive(tx);
        PromoteForWrite(tx);
        _rowLocks.AcquireExclusive(tx.Id, key, BusyTimeoutMs);

        lock (tx.SyncRoot)
        {
            EnsureActive(tx);
            _undoLog.RecordModification(StableHash(key), value, Array.Empty<byte>(), _clock.NowMillis);
            tx.StageWrite(key, value);
        }
    }

    /// <summary>Stage a delete (tombstone) in the transaction.</summary>
    public void Delete(Transaction tx, string key)
    {
        ArgumentNullException.ThrowIfNull(tx);
        ArgumentNullException.ThrowIfNull(key);
        ThrowIfDisposed();

        lock (tx.SyncRoot) EnsureActive(tx);
        PromoteForWrite(tx);
        _rowLocks.AcquireExclusive(tx.Id, key, BusyTimeoutMs);

        lock (tx.SyncRoot)
        {
            EnsureActive(tx);
            _undoLog.RecordModification(StableHash(key), Array.Empty<byte>(), Array.Empty<byte>(), _clock.NowMillis);
            tx.StageDelete(key);
        }
    }

    private void PromoteForWrite(Transaction tx)
    {
        bool needPromote = false;
        lock (tx.SyncRoot)
        {
            if (tx.Type == TransactionType.Deferred)
            {
                needPromote = true;
            }
        }
        if (needPromote)
        {
            _dbLocks.AcquireReserved(tx.Id, BusyTimeoutMs);
            lock (tx.SyncRoot)
            {
                if (tx.Type == TransactionType.Deferred)
                {
                    tx.Type = TransactionType.Immediate;
                    tx.State = TransactionState.ActiveImmediate;
                }
            }
        }
        else
        {
            // Ensure at least reserved for immediate; exclusive already ok.
            if (tx.Type == TransactionType.Immediate)
                _dbLocks.AcquireReserved(tx.Id, BusyTimeoutMs);
            else if (tx.Type == TransactionType.Exclusive)
                _dbLocks.AcquireExclusive(tx.Id, BusyTimeoutMs);
        }
    }

    /// <summary>Create a named savepoint.</summary>
    public Savepoint CreateSavepoint(Transaction tx, string name)
    {
        ArgumentNullException.ThrowIfNull(tx);
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        ThrowIfDisposed();
        lock (tx.SyncRoot)
        {
            EnsureActive(tx);
            var sp = tx.PushSavepoint(name, _undoLog.RecordCount);
            _savepointSnapshots[tx.Id].Add(tx.CaptureWriteState());
            _undoLog.RecordSavepoint(name, _clock.NowMillis);
            return sp;
        }
    }

    /// <summary>Release a savepoint and all savepoints after it.</summary>
    public void ReleaseSavepoint(Transaction tx, string name)
    {
        ArgumentNullException.ThrowIfNull(tx);
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        ThrowIfDisposed();
        lock (tx.SyncRoot)
        {
            EnsureActive(tx);
            int idx = tx.IndexOfSavepoint(name);
            if (idx < 0)
                throw new DbException(DbErrorCode.NotFound, $"savepoint '{name}' not found in transaction {tx.Id}");

            var snaps = _savepointSnapshots[tx.Id];
            int removeCount = snaps.Count - idx;
            if (removeCount > 0) snaps.RemoveRange(idx, removeCount);
            for (int i = tx.Savepoints.Count - 1; i >= idx; i--)
            {
                var sp = tx.Savepoints[i];
                sp.Release();
                tx.RemoveSavepointAt(i);
            }
        }
    }

    /// <summary>Rollback transaction state to a named savepoint. The savepoint remains active.</summary>
    public void RollbackToSavepoint(Transaction tx, string name)
    {
        ArgumentNullException.ThrowIfNull(tx);
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        ThrowIfDisposed();
        lock (tx.SyncRoot)
        {
            EnsureActive(tx);
            int idx = tx.IndexOfSavepoint(name);
            if (idx < 0)
                throw new DbException(DbErrorCode.NotFound, $"savepoint '{name}' not found in transaction {tx.Id}");

            var snaps = _savepointSnapshots[tx.Id];
            var snapshot = snaps[idx];
            tx.RestoreWriteState(snapshot);

            int removeCount = snaps.Count - (idx + 1);
            if (removeCount > 0) snaps.RemoveRange(idx + 1, removeCount);
            for (int i = tx.Savepoints.Count - 1; i > idx; i--)
            {
                tx.Savepoints[i].RollbackTo();
                tx.RemoveSavepointAt(i);
            }
            tx.Savepoints[idx].RollbackTo();
            SetSavepointActive(tx.Savepoints[idx]);
            _undoLog.RollbackToSavepoint(name, _clock.NowMillis);
        }
    }

    /// <summary>
    /// Commit the transaction. Applies staged writes to MVCC with first-committer-wins validation.
    /// </summary>
    public void Commit(Transaction tx)
    {
        ArgumentNullException.ThrowIfNull(tx);
        ThrowIfDisposed();
        lock (tx.SyncRoot) EnsureActive(tx);

        // Acquire exclusive db lock for commit protocol (outside tx lock is fine, db lock is independent).
        _dbLocks.AcquirePending(tx.Id, BusyTimeoutMs);
        _dbLocks.AcquireExclusive(tx.Id, BusyTimeoutMs);

        try
        {
            lock (tx.SyncRoot)
            {
                EnsureActive(tx);
                long commitTs = NextTimestamp();

                // First-committer-wins: check all staged keys for conflicts.
                foreach (var key in tx.WriteSet.Keys)
                {
                    if (_mvcc.HasWriteConflict(key, tx.SnapshotTimestamp, tx.Id))
                    {
                        AbortInternal(tx, releaseLocks: false);
                        throw new DbException(DbErrorCode.Constraint,
                            $"write-write conflict on key '{key}' (first-committer-wins)");
                    }
                }
                foreach (var key in tx.DeleteSet)
                {
                    if (_mvcc.HasWriteConflict(key, tx.SnapshotTimestamp, tx.Id))
                    {
                        AbortInternal(tx, releaseLocks: false);
                        throw new DbException(DbErrorCode.Constraint,
                            $"write-write conflict on key '{key}' (first-committer-wins)");
                    }
                }

                // Serializable validation: ensure no key we read was overwritten by a committed tx after our snapshot.
                if (tx.Isolation == IsolationLevel.Serializable)
                {
                    foreach (var key in tx.ReadSet)
                    {
                        if (_mvcc.HasWriteConflict(key, tx.SnapshotTimestamp, tx.Id))
                        {
                            AbortInternal(tx, releaseLocks: false);
                            throw new DbException(DbErrorCode.Constraint,
                                $"serializable validation failed: read key '{key}' was modified by a concurrent transaction");
                        }
                    }
                }

                // Apply staged writes and deletes.
                foreach (var kv in tx.WriteSet)
                {
                    _mvcc.CommitWrite(kv.Key, kv.Value, tx.Id, commitTs, tx.SnapshotTimestamp);
                }
                foreach (var key in tx.DeleteSet)
                {
                    _mvcc.CommitDelete(key, tx.Id, commitTs, tx.SnapshotTimestamp);
                }

                tx.CommitTimestamp = commitTs;
                tx.State = TransactionState.Committed;
                _undoLog.RecordCommit(commitTs);
                CleanupTransaction(tx);
            }
        }
        finally
        {
            _rowLocks.ReleaseAll(tx.Id);
            _dbLocks.Release(tx.Id);
        }
    }

    /// <summary>Rollback a transaction, discarding staged writes.</summary>
    public void Rollback(Transaction tx)
    {
        ArgumentNullException.ThrowIfNull(tx);
        ThrowIfDisposed();
        lock (tx.SyncRoot)
        {
            if (!tx.IsActive) return;
            AbortInternal(tx, releaseLocks: true);
        }
    }

    private void AbortInternal(Transaction tx, bool releaseLocks)
    {
        tx.State = TransactionState.RolledBack;
        _undoLog.Rollback(_clock.NowMillis);
        CleanupTransaction(tx);
        if (releaseLocks)
        {
            _rowLocks.ReleaseAll(tx.Id);
            _dbLocks.Release(tx.Id);
        }
    }

    private void CleanupTransaction(Transaction tx)
    {
        lock (_sync)
        {
            _savepointSnapshots.Remove(tx.Id);
            // Keep committed/rolled-back tx record? remove to avoid unbounded growth; GC uses OldestActiveSnapshot.
            _transactions.Remove(tx.Id);
        }
    }

    /// <summary>Garbage collect MVCC versions older than the oldest active snapshot.</summary>
    public int GarbageCollect()
    {
        long? oldest = OldestActiveSnapshot;
        if (oldest == null)
        {
            // No active tx: safe to collect everything older than current logical ts.
            return _mvcc.GarbageCollect(long.MaxValue);
        }
        return _mvcc.GarbageCollect(oldest.Value);
    }

    private static int StableHash(string key)
    {
        unchecked
        {
            int hash = 17;
            foreach (char c in key) hash = hash * 31 + c;
            return hash;
        }
    }

    private static void SetSavepointActive(Savepoint sp) => sp.Reactivate();

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed) return;
        List<Transaction> active;
        lock (_sync)
        {
            if (_disposed) return;
            _disposed = true;
            active = _transactions.Values.Where(t => t.IsActive).ToList();
        }
        foreach (var tx in active)
        {
            try { lock (tx.SyncRoot) { if (tx.IsActive) AbortInternal(tx, releaseLocks: true); } } catch { /* best effort */ }
        }
        lock (_sync)
        {
            _transactions.Clear();
            _savepointSnapshots.Clear();
        }
        _rowLocks.Dispose();
        _dbLocks.Dispose();
        _mvcc.Dispose();
        _undoLog.Dispose();
    }
}
