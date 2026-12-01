using MiniSql.Core;
using MiniSql.Execution.Expressions;
using MiniSql.Execution.Plan;
using MiniSql.Execution.Tables;
using ExecutionContext = MiniSql.Execution.Plan.ExecutionContext;

namespace MiniSql.Execution.Dml;

/// <summary>
/// Result of a DML execution.
/// </summary>
public sealed class DmlResult
{
    /// <summary>Creates a DML result.</summary>
    public DmlResult(long rowsAffected, long lastInsertRowId = 0, IReadOnlyList<Row>? returningRows = null, IReadOnlyList<PlanColumn>? returningColumns = null)
    {
        RowsAffected = rowsAffected;
        LastInsertRowId = lastInsertRowId;
        ReturningRows = returningRows ?? Array.Empty<Row>();
        ReturningColumns = returningColumns ?? Array.Empty<PlanColumn>();
    }

    /// <summary>Number of rows affected.</summary>
    public long RowsAffected { get; }
    /// <summary>Last inserted rowid, if any.</summary>
    public long LastInsertRowId { get; }
    /// <summary>Rows produced by RETURNING.</summary>
    public IReadOnlyList<Row> ReturningRows { get; }
    /// <summary>Columns for RETURNING rows.</summary>
    public IReadOnlyList<PlanColumn> ReturningColumns { get; }
}

/// <summary>
/// Represents an INSERT value source: either explicit rows/expressions or a query plan.
/// </summary>
public sealed class InsertSource
{
    private InsertSource(IReadOnlyList<IReadOnlyList<Expr>>? rows, PlanNode? query)
    {
        Rows = rows;
        Query = query;
    }

    /// <summary>Row-expression source.</summary>
    public IReadOnlyList<IReadOnlyList<Expr>>? Rows { get; }
    /// <summary>Query plan source.</summary>
    public PlanNode? Query { get; }

    /// <summary>Creates a VALUES source.</summary>
    public static InsertSource Values(IReadOnlyList<IReadOnlyList<Expr>> rows)
        => new(rows ?? throw new ArgumentNullException(nameof(rows)), null);

    /// <summary>Creates a query source.</summary>
    public static InsertSource FromQuery(PlanNode query)
        => new(null, query ?? throw new ArgumentNullException(nameof(query)));
}

/// <summary>
/// Executes INSERT statements against an in-memory table store.
/// </summary>
public sealed class InsertExecutor
{
    /// <summary>Target table name.</summary>
    public string TableName { get; }
    /// <summary>Optional target column names. When null, all table columns in definition order are used.</summary>
    public IReadOnlyList<string>? TargetColumns { get; }
    /// <summary>Source rows/query.</summary>
    public InsertSource Source { get; }
    /// <summary>Optional RETURNING projection items.</summary>
    public IReadOnlyList<ProjectItem>? Returning { get; }

    /// <summary>Creates an INSERT executor.</summary>
    public InsertExecutor(string tableName, InsertSource source, IReadOnlyList<string>? targetColumns = null, IReadOnlyList<ProjectItem>? returning = null)
    {
        TableName = tableName ?? throw new ArgumentNullException(nameof(tableName));
        Source = source ?? throw new ArgumentNullException(nameof(source));
        TargetColumns = targetColumns;
        Returning = returning;
    }

    /// <summary>Executes the insert.</summary>
    public DmlResult Execute(ExecutionContext context)
    {
        ArgumentNullException.ThrowIfNull(context);
        var table = context.Store.GetTable(TableName);
        var targetIndexes = ResolveTargetColumnIndexes(table);
        var returningCols = BuildReturningColumns(table);
        var returningRows = Returning is { Count: > 0 } ? new List<Row>() : null;
        long affected = 0;
        long lastRowId = 0;

        IEnumerable<Row> sourceRows = Source.Rows is not null
            ? EvaluateValueRows(context, table, Source.Rows)
            : EvaluateQueryRows(context, Source.Query!);

        foreach (var src in sourceRows)
        {
            context.ThrowIfCancelled();
            context.Step();
            var tableRow = MaterializeInsertRow(table, targetIndexes, src);
            var inserted = table.Insert(tableRow);
            lastRowId = inserted.RowId;
            affected++;
            context.RowsAffected++;
            context.LastInsertRowId = lastRowId;

            if (returningRows is not null)
            {
                returningRows.Add(EvaluateReturning(context, table, inserted, Returning!));
            }
        }

        return new DmlResult(affected, lastRowId, returningRows, returningCols);
    }

    private int[] ResolveTargetColumnIndexes(InMemoryTable table)
    {
        if (TargetColumns is null)
        {
            var all = new int[table.Columns.Count];
            for (int i = 0; i < all.Length; i++) all[i] = i;
            return all;
        }

        var indexes = new int[TargetColumns.Count];
        for (int i = 0; i < TargetColumns.Count; i++)
        {
            indexes[i] = table.GetColumnIndex(TargetColumns[i]);
        }
        return indexes;
    }

    private IEnumerable<Row> EvaluateValueRows(ExecutionContext context, InMemoryTable table, IReadOnlyList<IReadOnlyList<Expr>> rows)
    {
        var emptyCols = Array.Empty<string>();
        var emptyRow = new Row(Array.Empty<SqlValue>());
        foreach (var exprRow in rows)
        {
            var ctx = context.CreateExprContext(emptyRow, emptyCols);
            var vals = new SqlValue[exprRow.Count];
            for (int i = 0; i < exprRow.Count; i++) vals[i] = exprRow[i].Evaluate(ctx);
            yield return new Row(vals);
        }
    }

    private static IEnumerable<Row> EvaluateQueryRows(ExecutionContext context, PlanNode query)
    {
        query.Open(context);
        try
        {
            Row? r;
            while ((r = query.Next(context)) is not null)
            {
                yield return r;
            }
        }
        finally
        {
            query.Close(context);
        }
    }

    private static SqlValue[] MaterializeInsertRow(InMemoryTable table, int[] targetIndexes, Row source)
    {
        if (source.Count != targetIndexes.Length)
            throw new DbException(DbErrorCode.Error, $"INSERT source column count ({source.Count}) does not match target column count ({targetIndexes.Length}).");

        var values = new SqlValue[table.Columns.Count];
        for (int i = 0; i < values.Length; i++) values[i] = SqlValue.Null;
        for (int i = 0; i < targetIndexes.Length; i++)
        {
            int colIdx = targetIndexes[i];
            var col = table.Columns[colIdx];
            var v = source[i];
            values[colIdx] = ExprCoercion.ApplyAffinity(v, col.Affinity);
        }

        for (int i = 0; i < table.Columns.Count; i++)
        {
            var col = table.Columns[i];
            if (col.IsPrimaryKey && col.IsRowIdAlias && values[i].IsNull)
            {
                // Will be assigned by table; keep null placeholder.
            }
        }

        return values;
    }

    private static IReadOnlyList<PlanColumn> BuildReturningColumns(InMemoryTable table)
    {
        var cols = new List<PlanColumn>(table.Columns.Count + 1) { new("rowid", SqlType.Integer) };
        foreach (var c in table.Columns) cols.Add(new PlanColumn(c.Name, c.DeclaredType));
        return cols;
    }

    private static Row EvaluateReturning(ExecutionContext context, InMemoryTable table, TableRow row, IReadOnlyList<ProjectItem> returning)
    {
        var cols = BuildReturningColumns(table).Select(c => c.Name).ToList();
        var evalRow = TableScanNode.BuildRow(row, true);
        var ctx = context.CreateExprContext(evalRow, cols);
        var output = new List<SqlValue>(returning.Count);
        foreach (var item in returning)
        {
            if (item.IsWildcard)
            {
                for (int i = 0; i < evalRow.Count; i++) output.Add(evalRow[i]);
            }
            else
            {
                output.Add(item.Expression.Evaluate(ctx));
            }
        }
        return new Row(output.ToArray());
    }
}

/// <summary>
/// Executes UPDATE statements.
/// </summary>
public sealed class UpdateExecutor
{
    /// <summary>Target table name.</summary>
    public string TableName { get; }
    /// <summary>Assignments to apply.</summary>
    public IReadOnlyList<UpdateAssignment> Assignments { get; }
    /// <summary>Optional WHERE predicate.</summary>
    public Expr? Where { get; }
    /// <summary>Optional RETURNING projection items.</summary>
    public IReadOnlyList<ProjectItem>? Returning { get; }

    /// <summary>Creates an UPDATE executor.</summary>
    public UpdateExecutor(string tableName, IReadOnlyList<UpdateAssignment> assignments, Expr? where = null, IReadOnlyList<ProjectItem>? returning = null)
    {
        TableName = tableName ?? throw new ArgumentNullException(nameof(tableName));
        Assignments = assignments ?? throw new ArgumentNullException(nameof(assignments));
        Where = where;
        Returning = returning;
    }

    /// <summary>Executes the update.</summary>
    public DmlResult Execute(ExecutionContext context)
    {
        ArgumentNullException.ThrowIfNull(context);
        var table = context.Store.GetTable(TableName);
        var columns = BuildReturningColumns(table).Select(c => c.Name).ToList();
        var returningRows = Returning is { Count: > 0 } ? new List<Row>() : null;
        long affected = 0;

        // Snapshot rowids to avoid mutating during enumeration.
        var targets = new List<long>();
        foreach (var row in table.Scan())
        {
            context.ThrowIfCancelled();
            context.Step();
            var evalRow = TableScanNode.BuildRow(row, true);
            if (Where is null || Where.Evaluate(context.CreateExprContext(evalRow, columns)).AsTruth == true)
            {
                targets.Add(row.RowId);
            }
        }

        foreach (var rowId in targets)
        {
            context.ThrowIfCancelled();
            context.Step();
            var current = table.GetRow(rowId);
            if (current is null) continue;
            var evalRow = TableScanNode.BuildRow(current, true);
            var ctx = context.CreateExprContext(evalRow, columns);
            var newValues = (SqlValue[])current.Values.Clone();
            foreach (var a in Assignments)
            {
                int idx = table.GetRequiredColumnIndex(a.ColumnName);
                var v = a.Value.Evaluate(ctx);
                newValues[idx] = ExprCoercion.ApplyAffinity(v, table.Columns[idx].Affinity);
            }
            var updated = table.UpdateRow(rowId, newValues);
            if (updated is null) continue;
            affected++;
            context.RowsAffected++;
            if (returningRows is not null)
            {
                returningRows.Add(EvaluateReturning(context, table, updated, Returning!));
            }
        }

        return new DmlResult(affected, 0, returningRows, BuildReturningColumns(table));
    }

    private static IReadOnlyList<PlanColumn> BuildReturningColumns(InMemoryTable table)
    {
        var cols = new List<PlanColumn>(table.Columns.Count + 1) { new("rowid", SqlType.Integer) };
        foreach (var c in table.Columns) cols.Add(new PlanColumn(c.Name, c.DeclaredType));
        return cols;
    }

    private static Row EvaluateReturning(ExecutionContext context, InMemoryTable table, TableRow row, IReadOnlyList<ProjectItem> returning)
    {
        var cols = BuildReturningColumns(table).Select(c => c.Name).ToList();
        var evalRow = TableScanNode.BuildRow(row, true);
        var ctx = context.CreateExprContext(evalRow, cols);
        var output = new List<SqlValue>(returning.Count);
        foreach (var item in returning)
        {
            if (item.IsWildcard)
            {
                for (int i = 0; i < evalRow.Count; i++) output.Add(evalRow[i]);
            }
            else
            {
                output.Add(item.Expression.Evaluate(ctx));
            }
        }
        return new Row(output.ToArray());
    }
}

/// <summary>
/// A column assignment in UPDATE.
/// </summary>
public sealed class UpdateAssignment
{
    /// <summary>Creates an assignment.</summary>
    public UpdateAssignment(string columnName, Expr value)
    {
        ColumnName = columnName ?? throw new ArgumentNullException(nameof(columnName));
        Value = value ?? throw new ArgumentNullException(nameof(value));
    }

    /// <summary>Target column name.</summary>
    public string ColumnName { get; }
    /// <summary>Value expression.</summary>
    public Expr Value { get; }
}

/// <summary>
/// Executes DELETE statements.
/// </summary>
public sealed class DeleteExecutor
{
    /// <summary>Target table name.</summary>
    public string TableName { get; }
    /// <summary>Optional WHERE predicate.</summary>
    public Expr? Where { get; }
    /// <summary>Optional RETURNING projection items.</summary>
    public IReadOnlyList<ProjectItem>? Returning { get; }

    /// <summary>Creates a DELETE executor.</summary>
    public DeleteExecutor(string tableName, Expr? where = null, IReadOnlyList<ProjectItem>? returning = null)
    {
        TableName = tableName ?? throw new ArgumentNullException(nameof(tableName));
        Where = where;
        Returning = returning;
    }

    /// <summary>Executes the delete.</summary>
    public DmlResult Execute(ExecutionContext context)
    {
        ArgumentNullException.ThrowIfNull(context);
        var table = context.Store.GetTable(TableName);
        var columns = BuildReturningColumns(table).Select(c => c.Name).ToList();
        var returningRows = Returning is { Count: > 0 } ? new List<Row>() : null;
        long affected = 0;

        var targets = new List<TableRow>();
        foreach (var row in table.Scan())
        {
            context.ThrowIfCancelled();
            context.Step();
            var evalRow = TableScanNode.BuildRow(row, true);
            if (Where is null || Where.Evaluate(context.CreateExprContext(evalRow, columns)).AsTruth == true)
            {
                targets.Add(row.Clone());
            }
        }

        foreach (var row in targets)
        {
            context.ThrowIfCancelled();
            context.Step();
            if (table.Delete(row.RowId))
            {
                affected++;
                context.RowsAffected++;
                if (returningRows is not null)
                {
                    returningRows.Add(EvaluateReturning(context, table, row, Returning!));
                }
            }
        }

        return new DmlResult(affected, 0, returningRows, BuildReturningColumns(table));
    }

    private static IReadOnlyList<PlanColumn> BuildReturningColumns(InMemoryTable table)
    {
        var cols = new List<PlanColumn>(table.Columns.Count + 1) { new("rowid", SqlType.Integer) };
        foreach (var c in table.Columns) cols.Add(new PlanColumn(c.Name, c.DeclaredType));
        return cols;
    }

    private static Row EvaluateReturning(ExecutionContext context, InMemoryTable table, TableRow row, IReadOnlyList<ProjectItem> returning)
    {
        var cols = BuildReturningColumns(table).Select(c => c.Name).ToList();
        var evalRow = TableScanNode.BuildRow(row, true);
        var ctx = context.CreateExprContext(evalRow, cols);
        var output = new List<SqlValue>(returning.Count);
        foreach (var item in returning)
        {
            if (item.IsWildcard)
            {
                for (int i = 0; i < evalRow.Count; i++) output.Add(evalRow[i]);
            }
            else
            {
                output.Add(item.Expression.Evaluate(ctx));
            }
        }
        return new Row(output.ToArray());
    }
}
