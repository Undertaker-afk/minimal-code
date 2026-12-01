using MiniSql.Core;
using MiniSql.Execution.Tables;

namespace MiniSql.Execution.Plan;

/// <summary>
/// Sequential table scan over an in-memory table.
/// Emits rows in rowid order. Output schema is [rowid, ...table columns] when includeRowId is true.
/// </summary>
public sealed class TableScanNode : PlanNode
{
    private readonly string _tableName;
    private readonly bool _includeRowId;
    private InMemoryTable? _table;
    private IEnumerator<TableRow>? _enumerator;
    private IReadOnlyList<PlanColumn>? _outputColumns;

    /// <summary>Creates a table scan.</summary>
    public TableScanNode(string tableName, bool includeRowId = true)
    {
        _tableName = tableName ?? throw new ArgumentNullException(nameof(tableName));
        _includeRowId = includeRowId;
    }

    /// <summary>The table name.</summary>
    public string TableName => _tableName;

    /// <inheritdoc />
    public override IReadOnlyList<PlanColumn> OutputColumns =>
        _outputColumns ?? throw new InvalidOperationException("TableScanNode not opened.");

    /// <inheritdoc />
    public override void Open(ExecutionContext context)
    {
        _table = context.Store.GetTable(_tableName);
        _outputColumns = BuildColumns(_table, _includeRowId);
        _enumerator = _table.ScanAll().GetEnumerator();
    }

    /// <inheritdoc />
    public override Row? Next(ExecutionContext context)
    {
        if (_enumerator is null) throw new InvalidOperationException("TableScanNode not opened.");
        context.ThrowIfCancelled();
        if (!_enumerator.MoveNext()) return null;
        context.Step();
        return BuildRow(_enumerator.Current, _includeRowId);
    }

    /// <inheritdoc />
    public override void Close(ExecutionContext context)
    {
        _enumerator?.Dispose();
        _enumerator = null;
    }

    internal static IReadOnlyList<PlanColumn> BuildColumns(InMemoryTable table, bool includeRowId)
    {
        var cols = new List<PlanColumn>(table.Columns.Count + (includeRowId ? 1 : 0));
        if (includeRowId) cols.Add(new PlanColumn("rowid", SqlType.Integer));
        foreach (var c in table.Columns) cols.Add(new PlanColumn(c.Name, c.DeclaredType));
        return cols;
    }

    internal static Row BuildRow(TableRow tr, bool includeRowId)
    {
        if (!includeRowId) return tr.ToRow();
        var vals = new SqlValue[tr.Values.Length + 1];
        vals[0] = SqlValue.FromInteger(tr.RowId);
        Array.Copy(tr.Values, 0, vals, 1, tr.Values.Length);
        return new Row(vals);
    }
}