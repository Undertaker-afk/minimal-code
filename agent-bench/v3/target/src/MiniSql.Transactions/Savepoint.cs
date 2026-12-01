namespace MiniSql.Transactions;

/// <summary>
/// A named savepoint marker in a transaction's undo log.
/// Supports nested savepoints (RELEASE / ROLLBACK TO).
/// </summary>
public sealed class Savepoint
{
    /// <summary>The savepoint name as specified in the SAVEPOINT statement.</summary>
    public string Name { get; }

    /// <summary>The index into the undo log at the time the savepoint was created.</summary>
    public int UndoLogIndex { get; }

    /// <summary>The timestamp when the savepoint was created.</summary>
    public long CreatedAt { get; }

    /// <summary>Savepoint state.</summary>
    public SavepointState State { get; private set; }

    /// <summary>Create a new savepoint.</summary>
    /// <param name="name">The savepoint name.</param>
    /// <param name="undoLogIndex">The undo log index at creation time.</param>
    /// <param name="createdAt">The creation timestamp.</param>
    public Savepoint(string name, int undoLogIndex, long createdAt)
    {
        if (string.IsNullOrWhiteSpace(name)) throw new ArgumentException("savepoint name must not be empty", nameof(name));
        Name = name;
        UndoLogIndex = undoLogIndex;
        CreatedAt = createdAt;
        State = SavepointState.Active;
    }

    /// <summary>Mark the savepoint as released.</summary>
    public void Release() => State = SavepointState.Released;

    /// <summary>Mark the savepoint as rolled back to.</summary>
    public void RollbackTo() => State = SavepointState.RolledBack;

    /// <summary>Reactivate after ROLLBACK TO so the savepoint remains addressable.</summary>
    internal void Reactivate() => State = SavepointState.Active;

    /// <inheritdoc />
    public override string ToString() => $"Savepoint({Name}, index={UndoLogIndex}, state={State})";
}