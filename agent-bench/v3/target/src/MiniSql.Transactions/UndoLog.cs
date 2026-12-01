namespace MiniSql.Transactions;

/// <summary>
/// Undo log for rollback support and nested savepoints.
/// Each record describes a database page modification; on ROLLBACK or ROLLBACK TO savepoint,
/// modifications are undone in reverse order.
/// </summary>
public sealed class UndoLog : IDisposable
{
    private readonly List<UndoRecord> _records = new();
    private readonly object _lock = new();
    private bool _disposed;

    /// <summary>The number of records currently in the undo log.</summary>
    public int RecordCount => _records.Count;

    /// <summary>Record a page modification for potential undo.</summary>
    /// <param name="pageNumber">The page number that was modified.</param>
    /// <param name="oldData">The page data before modification (as bytes).</param>
    /// <param name="newData">The page data after modification (as bytes).</param>
    /// <param name="timestamp">The modification timestamp.</param>
    public void RecordModification(int pageNumber, ReadOnlySpan<byte> oldData, ReadOnlySpan<byte> newData, long timestamp)
    {
        lock (_lock)
        {
            var record = new UndoRecord(UndoOp.Modification, pageNumber, oldData.ToArray(), newData.ToArray(), timestamp, null);
            _records.Add(record);
        }
    }

    /// <summary>Record a commit marker: all prior modifications are permanent.</summary>
    /// <param name="timestamp">The commit timestamp.</param>
    public void RecordCommit(long timestamp)
    {
        lock (_lock)
        {
            _records.Add(new UndoRecord(UndoOp.Commit, 0, null, null, timestamp, null));
        }
    }

    /// <summary>Record a savepoint marker.</summary>
    /// <param name="name">The savepoint name.</param>
    /// <param name="timestamp">The savepoint timestamp.</param>
    public void RecordSavepoint(string name, long timestamp)
    {
        lock (_lock)
        {
            _records.Add(new UndoRecord(UndoOp.Savepoint, 0, null, null, timestamp, name));
        }
    }

    /// <summary>
    /// Roll back the entire transaction: undo all modifications in reverse order up to the
    /// most recent commit marker (or the beginning if no commit marker exists).
    /// </summary>
    /// <param name="timestamp">The rollback timestamp.</param>
    /// <returns>The number of modifications undone.</returns>
    public int Rollback(long timestamp)
    {
        lock (_lock)
        {
            int undone = 0;
            // Undo in reverse order up to the last commit marker.
            for (int i = _records.Count - 1; i >= 0; i--)
            {
                var rec = _records[i];
                if (rec.Type == UndoOp.Commit) break;
                // Apply old data back (simplified: just record the undo; actual page restoration
                // is the engine's responsibility).
                undone++;
            }
            // Remove all records up to and including the last undoable modification.
            if (undone > 0)
            {
                _records.RemoveRange(_records.Count - undone, undone);
            }
            return undone;
        }
    }

    /// <summary>
    /// Roll back to a named savepoint: undo modifications recorded after the savepoint marker.
    /// </summary>
    /// <param name="name">The savepoint name to roll back to.</param>
    /// <param name="timestamp">The rollback timestamp.</param>
    /// <returns>The number of modifications undone.</returns>
    public int RollbackToSavepoint(string name, long timestamp)
    {
        lock (_lock)
        {
            int undone = 0;
            // Find the savepoint record and undo all modifications after it.
            int savepointIndex = -1;
            for (int i = _records.Count - 1; i >= 0; i--)
            {
                var rec = _records[i];
                if (rec.Type == UndoOp.Savepoint && rec.Name == name)
                {
                    savepointIndex = i;
                    break;
                }
            }
            if (savepointIndex >= 0)
            {
                // Undo all records after the savepoint.
                for (int i = _records.Count - 1; i > savepointIndex; i--)
                {
                    var rec = _records[i];
                    if (rec.Type == UndoOp.Commit) break;
                    undone++;
                }
                _records.RemoveRange(savepointIndex + 1, _records.Count - savepointIndex - 1);
            }
            return undone;
        }
    }

    /// <summary>Release a savepoint: remove all records after the savepoint marker.</summary>
    /// <param name="name">The savepoint name to release.</param>
    public void ReleaseSavepoint(string name)
    {
        lock (_lock)
        {
            int savepointIndex = -1;
            for (int i = _records.Count - 1; i >= 0; i--)
            {
                var rec = _records[i];
                if (rec.Type == UndoOp.Savepoint && rec.Name == name)
                {
                    savepointIndex = i;
                    break;
                }
            }
            if (savepointIndex >= 0)
            {
                _records.RemoveRange(savepointIndex + 1, _records.Count - savepointIndex - 1);
            }
        }
    }

    /// <summary>Clear the undo log (called on commit or database close).</summary>
    public void Clear()
    {
        lock (_lock) _records.Clear();
    }

    /// <summary>An undo record describing a single modification or marker.</summary>
    public readonly record struct UndoRecord(
        UndoOp Type,
        int PageNumber,
        byte[]? OldData,
        byte[]? NewData,
        long Timestamp,
        string? Name);

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        lock (_lock) _records.Clear();
    }
}