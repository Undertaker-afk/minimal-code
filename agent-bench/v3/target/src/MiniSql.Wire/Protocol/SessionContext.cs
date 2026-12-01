using MiniSql.Core;

namespace MiniSql.Wire.Protocol;

/// <summary>
/// Mutable session context shared between protocol handling and server execution.
/// </summary>
public sealed class SessionContext
{
    public SessionContext(IClock? clock = null)
    {
        Clock = clock ?? SystemClock.Instance;
    }

    /// <summary>Clock used for timestamps/diagnostics.</summary>
    public IClock Clock { get; }

    /// <summary>Authenticated user name, if known.</summary>
    public string? User { get; set; }

    /// <summary>Database name requested at startup.</summary>
    public string? Database { get; set; }

    /// <summary>Last successful query result, useful for diagnostics/testing.</summary>
    public QueryResult? LastResult { get; set; }

    /// <summary>Number of commands executed in this session.</summary>
    public long CommandsExecuted { get; set; }

    /// <summary>Arbitrary session-scoped properties.</summary>
    public Dictionary<string, string> Properties { get; } = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>Transaction snapshot capturing the transaction state at a point in time.</summary>
    public string? TransactionSnapshot { get; set; }

    /// <summary>Resets the session context state (clears user, database, result, command count, properties, and transaction snapshot).</summary>
    public void Reset()
    {
        User = string.Empty;
        Database = string.Empty;
        CommandsExecuted = 0;
        LastResult = null;
        Properties.Clear();
        TransactionSnapshot = null;
    }

    /// <summary>Sets the transaction snapshot to the given value.</summary>
    public void SetTransactionSnapshot(string snapshot)
    {
        TransactionSnapshot = snapshot;
    }

    /// <summary>Gets a session property by key, or null if not found.</summary>
    public string? GetProperty(string key)
    {
        return Properties.TryGetValue(key, out var value) ? value : null;
    }
}
