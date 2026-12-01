namespace MiniSql.Cli;

/// <summary>
/// Bounded in-memory command history with search helpers.
/// </summary>
public sealed class CommandHistory
{
    private readonly List<string> _entries = new();

    /// <summary>Maximum number of retained history entries.</summary>
    public int MaxEntries { get; }

    /// <summary>Creates a history with an optional maximum size.</summary>
    public CommandHistory(int maxEntries = 500)
    {
        if (maxEntries <= 0)
        {
            throw new ArgumentOutOfRangeException(nameof(maxEntries), "History size must be positive.");
        }

        MaxEntries = maxEntries;
    }

    /// <summary>Number of entries currently stored.</summary>
    public int Count => _entries.Count;

    /// <summary>All stored entries in chronological order.</summary>
    public IReadOnlyList<string> Entries => _entries;

    /// <summary>Adds a command to history, ignoring empty/whitespace and consecutive duplicates.</summary>
    public void Add(string? command)
    {
        if (string.IsNullOrWhiteSpace(command))
        {
            return;
        }

        var normalized = command.Replace("\r\n", "\n").Trim();
        if (normalized.Length == 0)
        {
            return;
        }

        if (_entries.Count > 0 && string.Equals(_entries[^1], normalized, StringComparison.OrdinalIgnoreCase))
        {
            return;
        }

        _entries.Add(normalized);
        if (_entries.Count > MaxEntries)
        {
            int remove = _entries.Count - MaxEntries;
            _entries.RemoveRange(0, remove);
        }
    }

    /// <summary>Clears all entries.</summary>
    public void Clear() => _entries.Clear();

    /// <summary>Gets the most recent entry or null.</summary>
    public string? MostRecent() => _entries.Count == 0 ? null : _entries[^1];

    /// <summary>
    /// Searches backward for an entry containing <paramref name="query"/> (case-insensitive).
    /// Returns null when no match is found.
    /// </summary>
    public string? SearchBackward(string query, int startIndexExclusive = -1)
    {
        if (string.IsNullOrEmpty(query))
        {
            return null;
        }

        int start = startIndexExclusive < 0 ? _entries.Count : Math.Min(startIndexExclusive, _entries.Count);
        for (int i = start - 1; i >= 0; i--)
        {
            if (_entries[i].Contains(query, StringComparison.OrdinalIgnoreCase))
            {
                return _entries[i];
            }
        }

        return null;
    }

    /// <summary>Returns all entries containing the query in chronological order.</summary>
    public IReadOnlyList<string> FindMatches(string query)
    {
        if (string.IsNullOrEmpty(query))
        {
            return Array.Empty<string>();
        }

        var matches = new List<string>();
        foreach (var entry in _entries)
        {
            if (entry.Contains(query, StringComparison.OrdinalIgnoreCase))
            {
                matches.Add(entry);
            }
        }

        return matches;
    }
}
