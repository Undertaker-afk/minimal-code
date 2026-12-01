using MiniSql.Core;
using MiniSql.Execution.Tables;

namespace MiniSql.Execution.Plan;

/// <summary>
/// Execution context holding runtime state for a query: table store, cancellation,
/// row/step counters, and parameters.
/// </summary>
public sealed class ExecutionContext
{
    private int _steps;
    private int _rowsProduced;
    private int _rowsAffected;

    /// <summary>Creates a new execution context.</summary>
    public ExecutionContext(TableStore store, IReadOnlyDictionary<string, SqlValue>? parameters = null, IClock? clock = null, CancellationToken cancellationToken = default)
    {
        Store = store ?? throw new ArgumentNullException(nameof(store));
        Parameters = parameters ?? new Dictionary<string, SqlValue>(StringComparer.OrdinalIgnoreCase);
        Clock = clock ?? SystemClock.Instance;
        CancellationToken = cancellationToken;
    }

    /// <summary>The in-memory table store.</summary>
    public TableStore Store { get; }

    /// <summary>Bound parameters.</summary>
    public IReadOnlyDictionary<string, SqlValue> Parameters { get; }

    /// <summary>Clock for deterministic time-dependent behavior.</summary>
    public IClock Clock { get; }

    /// <summary>Cancellation token.</summary>
    public CancellationToken CancellationToken { get; }

    /// <summary>Number of operator steps/rows processed.</summary>
    public int Steps => _steps;

    /// <summary>Number of rows produced to the client/result.</summary>
    public int RowsProduced => _rowsProduced;

    /// <summary>Number of rows affected by DML.</summary>
    public int RowsAffected
    {
        get => _rowsAffected;
        set => _rowsAffected = value;
    }

    /// <summary>Last inserted rowid, if any.</summary>
    public long? LastInsertRowId { get; set; }

    /// <summary>Optional step limit; 0 means unlimited.</summary>
    public int StepLimit { get; set; }

    /// <summary>Increments the step counter and checks cancellation/limits.</summary>
    public void Step()
    {
        _steps++;
        if ((_steps & 255) == 0) CancellationToken.ThrowIfCancellationRequested();
        if (StepLimit > 0 && _steps > StepLimit)
            throw new DbException(DbErrorCode.Interrupted, "execution step limit exceeded.");
    }

    /// <summary>Records a row produced by the top-level executor.</summary>
    public void CountProducedRow()
    {
        _rowsProduced++;
    }

    /// <summary>Throws if cancellation was requested.</summary>
    public void ThrowIfCancelled()
    {
        CancellationToken.ThrowIfCancellationRequested();
    }

    /// <summary>Creates an expression evaluation context for a row.</summary>
    public Expressions.ExprEvalContext CreateExprContext(Row row, IReadOnlyList<string> columns)
    {
        return new Expressions.ExprEvalContext(row, columns, Parameters, Clock);
    }
}