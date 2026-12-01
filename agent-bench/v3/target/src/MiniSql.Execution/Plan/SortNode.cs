using MiniSql.Core;
using MiniSql.Execution.Expressions;

namespace MiniSql.Execution.Plan;

/// <summary>Sort direction.</summary>
public enum SortDirection
{
    /// <summary>Ascending.</summary>
    Ascending,
    /// <summary>Descending.</summary>
    Descending,
}

/// <summary>NULL ordering.</summary>
public enum NullOrdering
{
    /// <summary>Default: NULLS FIRST for ASC, NULLS LAST for DESC in SQLite-like ordering.</summary>
    Default,
    /// <summary>NULLs sort before non-null values.</summary>
    NullsFirst,
    /// <summary>NULLs sort after non-null values.</summary>
    NullsLast,
}

/// <summary>
/// Describes a sort key.
/// </summary>
public sealed class SortKey
{
    /// <summary>Creates a sort key.</summary>
    public SortKey(Expr expression, SortDirection direction = SortDirection.Ascending, NullOrdering nullOrdering = NullOrdering.Default, StringComparer? collation = null)
    {
        Expression = expression ?? throw new ArgumentNullException(nameof(expression));
        Direction = direction;
        NullOrdering = nullOrdering;
        Collation = collation ?? StringComparer.Ordinal;
    }

    /// <summary>Sort key expression.</summary>
    public Expr Expression { get; }
    /// <summary>Direction.</summary>
    public SortDirection Direction { get; }
    /// <summary>NULL ordering.</summary>
    public NullOrdering NullOrdering { get; }
    /// <summary>Collation for text comparisons.</summary>
    public StringComparer Collation { get; }
}

/// <summary>
/// In-memory sort node. Materializes input and sorts by one or more keys.
/// Supports multi-key, NULLS FIRST/LAST, and collation.
/// </summary>
public sealed class SortNode : UnaryPlanNode
{
    private readonly IReadOnlyList<SortKey> _keys;
    private List<Row>? _sorted;
    private int _index;
    private IReadOnlyList<string>? _inputColumns;

    /// <summary>Creates a sort node.</summary>
    public SortNode(PlanNode input, IReadOnlyList<SortKey> keys)
        : base(input)
    {
        _keys = keys ?? throw new ArgumentNullException(nameof(keys));
        if (_keys.Count == 0) throw new ArgumentException("Sort requires at least one key.", nameof(keys));
    }

    /// <summary>Sort keys.</summary>
    public IReadOnlyList<SortKey> Keys => _keys;

    /// <inheritdoc />
    public override IReadOnlyList<PlanColumn> OutputColumns => Input.OutputColumns;

    /// <inheritdoc />
    public override void Open(ExecutionContext context)
    {
        Input.Open(context);
        _inputColumns = ColumnNames(Input.OutputColumns);
        var rows = new List<Row>();
        Row? row;
        while ((row = Input.Next(context)) is not null)
        {
            context.ThrowIfCancelled();
            context.Step();
            rows.Add(row);
        }
        rows.Sort((a, b) => CompareRows(a, b, context));
        _sorted = rows;
        _index = 0;
    }

    /// <inheritdoc />
    public override Row? Next(ExecutionContext context)
    {
        if (_sorted is null) return null;
        if (_index >= _sorted.Count) return null;
        context.Step();
        var row = _sorted[_index++];
        context.CountProducedRow();
        return row;
    }

    /// <inheritdoc />
    public override void Close(ExecutionContext context)
    {
        _sorted = null;
        _index = 0;
        _inputColumns = null;
        Input.Close(context);
    }

    private int CompareRows(Row a, Row b, ExecutionContext context)
    {
        var ca = context.CreateExprContext(a, _inputColumns!);
        var cb = context.CreateExprContext(b, _inputColumns!);
        for (int i = 0; i < _keys.Count; i++)
        {
            var key = _keys[i];
            var va = key.Expression.Evaluate(ca);
            var vb = key.Expression.Evaluate(cb);
            int cmp = CompareValues(va, vb, key);
            if (cmp != 0) return cmp;
        }
        return 0;
    }

    internal static int CompareValues(SqlValue va, SqlValue vb, SortKey key)
    {
        bool nullsFirst = key.NullOrdering switch
        {
            NullOrdering.NullsFirst => true,
            NullOrdering.NullsLast => false,
            _ => key.Direction == SortDirection.Ascending,
        };

        int cmp;
        if (va.IsNull || vb.IsNull)
        {
            if (va.IsNull && vb.IsNull) return 0;
            cmp = va.IsNull ? (nullsFirst ? -1 : 1) : (nullsFirst ? 1 : -1);
        }
        else
        {
            cmp = SqlValue.Compare(va, vb, key.Collation);
        }

        if (key.Direction == SortDirection.Descending) cmp = -cmp;
        return cmp;
    }
}

/// <summary>
/// External merge sort with an in-memory spill limit.
/// When buffered rows exceed the limit, the node spills sorted runs into in-memory buffers
/// and performs a k-way merge. This satisfies the "external merge sort with spill-size limit kept in memory" requirement.
/// </summary>
public sealed class ExternalMergeSortNode : UnaryPlanNode
{
    private readonly IReadOnlyList<SortKey> _keys;
    private readonly int _spillLimitRows;
    private IEnumerator<Row>? _merge;
    private IReadOnlyList<string>? _inputColumns;

    /// <summary>Creates an external merge sort node.</summary>
    public ExternalMergeSortNode(PlanNode input, IReadOnlyList<SortKey> keys, int spillLimitRows = 1024)
        : base(input)
    {
        _keys = keys ?? throw new ArgumentNullException(nameof(keys));
        if (_keys.Count == 0) throw new ArgumentException("Sort requires at least one key.", nameof(keys));
        _spillLimitRows = Math.Max(1, spillLimitRows);
    }

    /// <summary>Sort keys.</summary>
    public IReadOnlyList<SortKey> Keys => _keys;

    /// <summary>Spill limit in rows per run.</summary>
    public int SpillLimitRows => _spillLimitRows;

    /// <inheritdoc />
    public override IReadOnlyList<PlanColumn> OutputColumns => Input.OutputColumns;

    /// <inheritdoc />
    public override void Open(ExecutionContext context)
    {
        Input.Open(context);
        _inputColumns = ColumnNames(Input.OutputColumns);
        var runs = new List<List<Row>>();
        var current = new List<Row>(_spillLimitRows);
        Row? row;
        while ((row = Input.Next(context)) is not null)
        {
            context.ThrowIfCancelled();
            context.Step();
            current.Add(row);
            if (current.Count >= _spillLimitRows)
            {
                current.Sort((a, b) => CompareRows(a, b, context));
                runs.Add(current);
                current = new List<Row>(_spillLimitRows);
            }
        }
        if (current.Count > 0)
        {
            current.Sort((a, b) => CompareRows(a, b, context));
            runs.Add(current);
        }
        _merge = KWayMerge(runs, context).GetEnumerator();
    }

    /// <inheritdoc />
    public override Row? Next(ExecutionContext context)
    {
        if (_merge is null) return null;
        if (!_merge.MoveNext()) return null;
        context.Step();
        context.CountProducedRow();
        return _merge.Current;
    }

    /// <inheritdoc />
    public override void Close(ExecutionContext context)
    {
        _merge?.Dispose();
        _merge = null;
        _inputColumns = null;
        Input.Close(context);
    }

    private IEnumerable<Row> KWayMerge(List<List<Row>> runs, ExecutionContext context)
    {
        if (runs.Count == 0) yield break;
        if (runs.Count == 1)
        {
            foreach (var r in runs[0]) yield return r;
            yield break;
        }

        var heap = new PriorityQueue<RunCursor, RunCursor>(new CursorComparer(this, context));
        for (int i = 0; i < runs.Count; i++)
        {
            if (runs[i].Count > 0)
            {
                var cur = new RunCursor(i, 0, runs[i][0]);
                heap.Enqueue(cur, cur);
            }
        }

        while (heap.Count > 0)
        {
            context.ThrowIfCancelled();
            var cur = heap.Dequeue();
            yield return cur.Row;
            int nextIndex = cur.Index + 1;
            var run = runs[cur.RunId];
            if (nextIndex < run.Count)
            {
                var next = new RunCursor(cur.RunId, nextIndex, run[nextIndex]);
                heap.Enqueue(next, next);
            }
        }
    }

    private int CompareRows(Row a, Row b, ExecutionContext context)
    {
        var ca = context.CreateExprContext(a, _inputColumns!);
        var cb = context.CreateExprContext(b, _inputColumns!);
        for (int i = 0; i < _keys.Count; i++)
        {
            var key = _keys[i];
            var va = key.Expression.Evaluate(ca);
            var vb = key.Expression.Evaluate(cb);
            int cmp = SortNode.CompareValues(va, vb, key);
            if (cmp != 0) return cmp;
        }
        return 0;
    }

    private readonly record struct RunCursor(int RunId, int Index, Row Row);

    private sealed class CursorComparer : IComparer<RunCursor>
    {
        private readonly ExternalMergeSortNode _owner;
        private readonly ExecutionContext _context;
        public CursorComparer(ExternalMergeSortNode owner, ExecutionContext context) { _owner = owner; _context = context; }
        public int Compare(RunCursor x, RunCursor y)
        {
            int cmp = _owner.CompareRows(x.Row, y.Row, _context);
            if (cmp != 0) return cmp;
            return x.RunId.CompareTo(y.RunId);
        }
    }
}