using MiniSql.Core;

namespace MiniSql.Execution.Expressions;

/// <summary>
/// Base type for expression nodes evaluated by the execution engine.
/// Expressions are self-contained (no dependency on parser/planner projects).
/// </summary>
public abstract class Expr
{
    /// <summary>Evaluates the expression against a row in the given context.</summary>
    public abstract SqlValue Evaluate(in ExprEvalContext ctx);

    /// <summary>Returns a human-readable representation for debugging.</summary>
    public virtual string ToDebugString() => GetType().Name;
}

/// <summary>
/// Evaluation context passed to expression evaluation.
/// </summary>
public readonly struct ExprEvalContext
{
    /// <summary>Creates a new evaluation context.</summary>
    public ExprEvalContext(Row row, IReadOnlyList<string>? columns = null, IReadOnlyDictionary<string, SqlValue>? parameters = null, IClock? clock = null)
    {
        Row = row;
        Columns = columns ?? Array.Empty<string>();
        Parameters = parameters ?? EmptyParameters;
        Clock = clock ?? SystemClock.Instance;
        OuterRow = null;
        OuterColumns = null;
    }

    /// <summary>Creates a context with an outer row for correlated evaluation.</summary>
    public ExprEvalContext(Row row, IReadOnlyList<string>? columns, IReadOnlyDictionary<string, SqlValue>? parameters, IClock? clock, Row? outerRow, IReadOnlyList<string>? outerColumns)
    {
        Row = row;
        Columns = columns ?? Array.Empty<string>();
        Parameters = parameters ?? EmptyParameters;
        Clock = clock ?? SystemClock.Instance;
        OuterRow = outerRow;
        OuterColumns = outerColumns;
    }

    private static readonly IReadOnlyDictionary<string, SqlValue> EmptyParameters = new Dictionary<string, SqlValue>(StringComparer.OrdinalIgnoreCase);

    /// <summary>The current row.</summary>
    public Row Row { get; }

    /// <summary>Column names aligned with the current row.</summary>
    public IReadOnlyList<string> Columns { get; }

    /// <summary>Bound parameters.</summary>
    public IReadOnlyDictionary<string, SqlValue> Parameters { get; }

    /// <summary>Clock used for time-dependent expressions.</summary>
    public IClock Clock { get; }

    /// <summary>Optional outer row for correlated subexpressions.</summary>
    public Row? OuterRow { get; }

    /// <summary>Optional outer column names.</summary>
    public IReadOnlyList<string>? OuterColumns { get; }

    /// <summary>Resolves a column by name, searching current row then outer row.</summary>
    public SqlValue ResolveColumn(string name, string? table = null)
    {
        if (TryResolveIn(Row, Columns, name, table, out var value)) return value;
        if (OuterRow is not null && OuterColumns is not null && TryResolveIn(OuterRow, OuterColumns, name, table, out value)) return value;
        throw DbException.NotFound("column", table is null ? name : $"{table}.{name}");
    }

    private static bool TryResolveIn(Row row, IReadOnlyList<string> columns, string name, string? table, out SqlValue value)
    {
        for (int i = 0; i < columns.Count && i < row.Count; i++)
        {
            var col = columns[i];
            if (ColumnMatches(col, name, table))
            {
                value = row[i];
                return true;
            }
        }
        value = SqlValue.Null;
        return false;
    }

    private static bool ColumnMatches(string column, string name, string? table)
    {
        if (table is null)
        {
            if (string.Equals(column, name, StringComparison.OrdinalIgnoreCase)) return true;
            var dot = column.LastIndexOf('.');
            return dot >= 0 && string.Equals(column[(dot + 1)..], name, StringComparison.OrdinalIgnoreCase);
        }

        if (string.Equals(column, $"{table}.{name}", StringComparison.OrdinalIgnoreCase)) return true;
        if (string.Equals(column, name, StringComparison.OrdinalIgnoreCase)) return true;
        var dot2 = column.LastIndexOf('.');
        return dot2 >= 0
            && string.Equals(column[..dot2], table, StringComparison.OrdinalIgnoreCase)
            && string.Equals(column[(dot2 + 1)..], name, StringComparison.OrdinalIgnoreCase);
    }
}

/// <summary>A literal SQL value.</summary>
public sealed class LiteralExpr : Expr
{
    /// <summary>Creates a literal expression.</summary>
    public LiteralExpr(SqlValue value) { Value = value; }

    /// <summary>The literal value.</summary>
    public SqlValue Value { get; }

    /// <inheritdoc />
    public override SqlValue Evaluate(in ExprEvalContext ctx) => Value;

    /// <inheritdoc />
    public override string ToDebugString() => Value.ToSqlLiteral();
}

/// <summary>References a column by name and optional table qualifier.</summary>
public sealed class ColumnExpr : Expr
{
    /// <summary>Creates a column reference.</summary>
    public ColumnExpr(string name, string? table = null)
    {
        Name = name ?? throw new ArgumentNullException(nameof(name));
        Table = table;
    }

    /// <summary>The column name.</summary>
    public string Name { get; }

    /// <summary>Optional table qualifier.</summary>
    public string? Table { get; }

    /// <inheritdoc />
    public override SqlValue Evaluate(in ExprEvalContext ctx) => ctx.ResolveColumn(Name, Table);

    /// <inheritdoc />
    public override string ToDebugString() => Table is null ? Name : $"{Table}.{Name}";
}

/// <summary>References a bound parameter by name.</summary>
public sealed class ParameterExpr : Expr
{
    /// <summary>Creates a parameter reference.</summary>
    public ParameterExpr(string name)
    {
        Name = name ?? throw new ArgumentNullException(nameof(name));
    }

    /// <summary>The parameter name (without leading prefix normalization requirement).</summary>
    public string Name { get; }

    /// <inheritdoc />
    public override SqlValue Evaluate(in ExprEvalContext ctx)
    {
        if (ctx.Parameters.TryGetValue(Name, out var v)) return v;
        if (Name.Length > 0 && (Name[0] == '@' || Name[0] == ':' || Name[0] == '$'))
        {
            if (ctx.Parameters.TryGetValue(Name[1..], out v)) return v;
        }
        throw DbException.NotFound("parameter", Name);
    }

    /// <inheritdoc />
    public override string ToDebugString() => "@" + Name;
}

/// <summary>References a rowid pseudo-column.</summary>
public sealed class RowIdExpr : Expr
{
    /// <summary>The singleton rowid expression.</summary>
    public static readonly RowIdExpr Instance = new();

    private RowIdExpr() { }

    /// <inheritdoc />
    public override SqlValue Evaluate(in ExprEvalContext ctx)
    {
        // Convention: if a column named "rowid" or "_rowid_" exists, use it.
        for (int i = 0; i < ctx.Columns.Count && i < ctx.Row.Count; i++)
        {
            var c = ctx.Columns[i];
            if (string.Equals(c, "rowid", StringComparison.OrdinalIgnoreCase)
                || string.Equals(c, "_rowid_", StringComparison.OrdinalIgnoreCase)
                || string.Equals(c, "oid", StringComparison.OrdinalIgnoreCase))
            {
                return ctx.Row[i];
            }
        }
        return SqlValue.Null;
    }
}

/// <summary>Represents a wildcard <c>*</c> in projection contexts.</summary>
public sealed class WildcardExpr : Expr
{
    /// <summary>Singleton wildcard.</summary>
    public static readonly WildcardExpr Instance = new();
    private WildcardExpr() { }

    /// <inheritdoc />
    public override SqlValue Evaluate(in ExprEvalContext ctx) => SqlValue.Null;

    /// <inheritdoc />
    public override string ToDebugString() => "*";
}