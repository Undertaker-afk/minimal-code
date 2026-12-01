using MiniSql.Core;

namespace MiniSql.Cli;

/// <summary>
/// Mutable session state for the CLI shell. Holds the active database connection,
/// output preferences, history, and IO redirection state.
/// </summary>
public sealed class ShellState : IDisposable
{
    private bool _disposed;

    /// <summary>Creates state with the given database.</summary>
    public ShellState(IDatabase database)
    {
        Database = database ?? throw new ArgumentNullException(nameof(database));
    }

    /// <summary>The active database.</summary>
    public IDatabase Database { get; private set; }

    /// <summary>Replaces the active database, disposing the previous one.</summary>
    public void ReplaceDatabase(IDatabase database)
    {
        ArgumentNullException.ThrowIfNull(database);
        var old = Database;
        Database = database;
        if (!ReferenceEquals(old, database))
        {
            old.Dispose();
        }
    }

    /// <summary>Current result rendering mode.</summary>
    public OutputMode Mode { get; set; } = OutputMode.List;

    /// <summary>Whether to print column headers for modes that support them.</summary>
    public bool HeadersOn { get; set; }

    /// <summary>The canonical console/default output writer.</summary>
    public TextWriter ConsoleOutput { get; set; } = TextWriter.Null;

    /// <summary>Current output destination; defaults to the console writer supplied by the engine.</summary>
    public TextWriter Output { get; set; } = TextWriter.Null;

    /// <summary>When output is redirected to a file, this holds the writer to close on change/exit.</summary>
    public TextWriter? RedirectedOutput { get; set; }

    /// <summary>Path of the redirected output file, or null for stdout.</summary>
    public string? OutputPath { get; set; }

    /// <summary>String rendered for SQL NULL values.</summary>
    public string NullDisplay { get; set; } = string.Empty;

    /// <summary>Field separator for list mode.</summary>
    public string ListSeparator { get; set; } = "|";

    /// <summary>Field separator for column mode (between columns, not used in box).</summary>
    public string ColumnSeparator { get; set; } = "  ";

    /// <summary>Explicit column widths for column mode; 0 means auto.</summary>
    public List<int> ColumnWidths { get; } = new();

    /// <summary>Whether to print elapsed time after each statement.</summary>
    public bool TimerOn { get; set; }

    /// <summary>Clock used for timer measurements.</summary>
    public IClock Clock { get; set; } = SystemClock.Instance;

    /// <summary>Command history.</summary>
    public CommandHistory History { get; } = new();

    /// <summary>When true, the REPL should exit.</summary>
    public bool QuitRequested { get; set; }

    /// <summary>Last error message, if any.</summary>
    public string? LastError { get; set; }

    /// <summary>Table name used by INSERT output mode.</summary>
    public string InsertTableName { get; set; } = "table";

    /// <summary>Resets output to the canonical console writer and closes any redirected file.</summary>
    public void ResetOutput()
    {
        CloseRedirectedOutput();
        Output = ConsoleOutput;
        OutputPath = null;
    }

    /// <summary>Resets output to the provided writer and closes any redirected file.</summary>
    public void ResetOutput(TextWriter defaultOutput)
    {
        ArgumentNullException.ThrowIfNull(defaultOutput);
        CloseRedirectedOutput();
        Output = defaultOutput;
        OutputPath = null;
    }

    /// <summary>Redirects output to a file path, closing any previous redirection.</summary>
    public void RedirectOutput(string path, TextWriter writer)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(path);
        ArgumentNullException.ThrowIfNull(writer);
        CloseRedirectedOutput();
        RedirectedOutput = writer;
        Output = writer;
        OutputPath = path;
    }

    private void CloseRedirectedOutput()
    {
        if (RedirectedOutput is not null)
        {
            try
            {
                RedirectedOutput.Flush();
                RedirectedOutput.Dispose();
            }
            catch
            {
                // Best-effort close on redirection changes/exit.
            }

            RedirectedOutput = null;
        }
    }

    /// <summary>Disposes the redirected output and the database.</summary>
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;
        CloseRedirectedOutput();
        Database.Dispose();
    }
}
