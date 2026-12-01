using MiniSql.Core;

namespace MiniSql.Transactions;

/// <summary>
/// Per-transaction runtime state: identity, type, isolation, timestamps, read/write sets,
/// savepoints, and undo log.
/// </summary>
public sealed class Transaction
{
    private readonly List<Savepoint> _savepoints = new();
    private readonly HashSet<string> _readSet = new(StringComparer.Ordinal);
    private readonly Dictionary<string, byte[]> _writeSet = new(StringComparer.Ordinal);
    private readonly HashSet<string> _deleteSet = new(StringComparer.Ordinal);

    /// <summary>Per-transaction synchronization object for state mutated under TransactionManager coordination.</summary>
    internal object SyncRoot { get; } = new();

    internal Transaction(int id, TransactionType type, IsolationLevel isolation, long snapshotTimestamp)
    {
        if (id <= 0) throw new ArgumentOutOfRangeException(nameof(id));
        Id = id;
        Type = type;
        Isolation = isolation;
        SnapshotTimestamp = snapshotTimestamp;
        StartTimestamp = snapshotTimestamp;
        State = type switch
        {
            TransactionType.Deferred => TransactionState.ActiveDeferred,
            TransactionType.Immediate => TransactionState.ActiveImmediate,
            TransactionType.Exclusive => TransactionState.ActiveExclusive,
            _ => TransactionState.ActiveDeferred
        };
    }

    /// <summary>Monotonic transaction identifier.</summary>
    public int Id { get; }

    /// <summary>Transaction type (DEFERRED/IMMEDIATE/EXCLUSIVE).</summary>
    public TransactionType Type { get; internal set; }

    /// <summary>Isolation level.</summary>
    public IsolationLevel Isolation { get; }

    /// <summary>Snapshot/start timestamp assigned at begin.</summary>
    public long SnapshotTimestamp { get; internal set; }

    /// <summary>Alias for snapshot timestamp.</summary>
    public long StartTimestamp { get; }

    /// <summary>Commit timestamp, set on successful commit.</summary>
    public long? CommitTimestamp { get; internal set; }

    /// <summary>Current transaction state.</summary>
    public TransactionState State { get; internal set; }

    /// <summary>Named savepoints in creation order.</summary>
    public IReadOnlyList<Savepoint> Savepoints => _savepoints;

    /// <summary>Keys read by this transaction (for serializable validation).</summary>
    public IReadOnlyCollection<string> ReadSet => _readSet;

    /// <summary>Keys written by this transaction mapped to staged bytes.</summary>
    public IReadOnlyDictionary<string, byte[]> WriteSet => _writeSet;

    /// <summary>Keys deleted by this transaction.</summary>
    public IReadOnlyCollection<string> DeleteSet => _deleteSet;

    /// <summary>True when the transaction can still perform operations.</summary>
    public bool IsActive => State is TransactionState.ActiveDeferred or TransactionState.ActiveImmediate or TransactionState.ActiveExclusive;

    internal void AddRead(string key)
    {
        ArgumentNullException.ThrowIfNull(key);
        _readSet.Add(key);
    }

    internal void StageWrite(string key, byte[] value)
    {
        ArgumentNullException.ThrowIfNull(key);
        ArgumentNullException.ThrowIfNull(value);
        _deleteSet.Remove(key);
        _writeSet[key] = (byte[])value.Clone();
    }

    internal void StageDelete(string key)
    {
        ArgumentNullException.ThrowIfNull(key);
        _writeSet.Remove(key);
        _deleteSet.Add(key);
    }

    internal bool TryGetStagedWrite(string key, out byte[]? value)
    {
        if (_writeSet.TryGetValue(key, out var v))
        {
            value = v;
            return true;
        }
        value = null;
        return false;
    }

    internal bool IsStagedDelete(string key) => _deleteSet.Contains(key);

    internal Savepoint PushSavepoint(string name, int undoMark)
    {
        var sp = new Savepoint(name, undoMark, StartTimestamp);
        _savepoints.Add(sp);
        return sp;
    }

    internal Savepoint? FindSavepoint(string name)
    {
        for (int i = _savepoints.Count - 1; i >= 0; i--)
        {
            if (string.Equals(_savepoints[i].Name, name, StringComparison.Ordinal))
                return _savepoints[i];
        }
        return null;
    }

    internal int IndexOfSavepoint(string name)
    {
        for (int i = _savepoints.Count - 1; i >= 0; i--)
        {
            if (string.Equals(_savepoints[i].Name, name, StringComparison.Ordinal))
                return i;
        }
        return -1;
    }

    internal void TruncateSavepointsAfter(int indexInclusive)
    {
        if (indexInclusive < 0) { _savepoints.Clear(); return; }
        int removeFrom = indexInclusive + 1;
        if (removeFrom < _savepoints.Count)
            _savepoints.RemoveRange(removeFrom, _savepoints.Count - removeFrom);
    }

    internal void RemoveSavepointAt(int index)
    {
        if (index >= 0 && index < _savepoints.Count) _savepoints.RemoveAt(index);
    }

    /// <summary>Capture staged write/delete state for savepoint rollback.</summary>
    internal WriteStateSnapshot CaptureWriteState()
    {
        var writes = new Dictionary<string, byte[]>(_writeSet.Count, StringComparer.Ordinal);
        foreach (var kv in _writeSet) writes[kv.Key] = (byte[])kv.Value.Clone();
        return new WriteStateSnapshot(writes, new HashSet<string>(_deleteSet, StringComparer.Ordinal));
    }

    /// <summary>Restore staged write/delete state.</summary>
    internal void RestoreWriteState(WriteStateSnapshot snapshot)
    {
        _writeSet.Clear();
        foreach (var kv in snapshot.Writes) _writeSet[kv.Key] = (byte[])kv.Value.Clone();
        _deleteSet.Clear();
        foreach (var k in snapshot.Deletes) _deleteSet.Add(k);
    }

    internal readonly struct WriteStateSnapshot
    {
        public WriteStateSnapshot(Dictionary<string, byte[]> writes, HashSet<string> deletes)
        {
            Writes = writes;
            Deletes = deletes;
        }
        public Dictionary<string, byte[]> Writes { get; }
        public HashSet<string> Deletes { get; }
    }
}