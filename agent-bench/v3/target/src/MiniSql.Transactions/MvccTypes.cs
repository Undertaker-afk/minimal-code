namespace MiniSql.Transactions;

/// <summary>
/// Metadata for a single MVCC version of a key.
/// </summary>
public readonly struct VersionMeta
{
    /// <summary>Begin timestamp (commit timestamp of the transaction that created this version).</summary>
    public long BeginTimestamp { get; }

    /// <summary>End timestamp; null means still current/visible to newer snapshots.</summary>
    public long? EndTimestamp { get; }

    /// <summary>Transaction ID that committed this version.</summary>
    public int CommitTx { get; }

    /// <summary>True when this version has been superseded or logically deleted.</summary>
    public bool IsDeleted { get; }

    /// <summary>Create version metadata.</summary>
    public VersionMeta(long beginTimestamp, int commitTx, long? endTimestamp = null, bool isDeleted = false)
    {
        BeginTimestamp = beginTimestamp;
        CommitTx = commitTx;
        EndTimestamp = endTimestamp;
        IsDeleted = isDeleted;
    }

    /// <summary>A sentinel null/empty version.</summary>
    public static VersionMeta None => new(0, 0, 0, false);

    /// <summary>Whether this is a real version (not the None sentinel).</summary>
    public bool IsValid => CommitTx > 0 || BeginTimestamp > 0;

    /// <inheritdoc />
    public override string ToString() =>
        $"Version(begin={BeginTimestamp}, end={EndTimestamp?.ToString() ?? "inf"}, tx={CommitTx}, deleted={IsDeleted})";
}

/// <summary>
/// A versioned value stored in the MVCC version chain.
/// </summary>
public sealed class VersionedValue
{
    /// <summary>The stored value payload (opaque bytes; interpretation is up to the caller).</summary>
    public byte[] Value { get; }

    /// <summary>Version metadata.</summary>
    public VersionMeta Meta { get; }

    /// <summary>Create a versioned value.</summary>
    public VersionedValue(byte[] value, VersionMeta meta)
    {
        Value = value ?? throw new ArgumentNullException(nameof(value));
        Meta = meta;
    }
}

/// <summary>
/// Snapshot visibility rules for MVCC.
/// </summary>
public static class MvccVisibility
{
    /// <summary>
    /// Determines whether a version is visible to a transaction snapshot.
    /// </summary>
    /// <param name="meta">Version metadata.</param>
    /// <param name="snapshotTimestamp">The reading transaction's snapshot/start timestamp.</param>
    /// <param name="readingTxId">The reading transaction ID.</param>
    /// <param name="isolation">Isolation level.</param>
    /// <returns>True if visible.</returns>
    public static bool IsVisible(VersionMeta meta, long snapshotTimestamp, int readingTxId, IsolationLevel isolation)
    {
        if (!meta.IsValid) return false;
        if (meta.IsDeleted && meta.BeginTimestamp <= snapshotTimestamp) return false;

        // A transaction can always see its own writes.
        if (meta.CommitTx == readingTxId) return true;

        switch (isolation)
        {
            case IsolationLevel.ReadUncommitted:
                // Dirty reads allowed: see any version whose begin is set, even uncommitted in effect.
                // We model committed versions by CommitTx > 0; ReadUncommitted sees latest committed-or-not.
                return meta.BeginTimestamp <= snapshotTimestamp || meta.CommitTx == readingTxId;

            case IsolationLevel.ReadCommitted:
            case IsolationLevel.Snapshot:
            case IsolationLevel.Serializable:
                // Visible if committed at/before snapshot and not ended before/at snapshot.
                if (meta.BeginTimestamp > snapshotTimestamp) return false;
                if (meta.EndTimestamp.HasValue && meta.EndTimestamp.Value <= snapshotTimestamp) return false;
                return true;

            default:
                return false;
        }
    }
}