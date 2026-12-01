using MiniSql.Core;
using MiniSql.Execution.Expressions;

namespace MiniSql.Execution.Plan;

/// <summary>
/// Supported window function kinds.
/// </summary>
public enum WindowFunctionKind
{
    /// <summary>ROW_NUMBER().</summary>
    RowNumber,
    /// <summary>RANK().</summary>
    Rank,
    /// <summary>DENSE_RANK().</summary>
    DenseRank,
    /// <summary>LAG(expr, offset?, default?).</summary>
    Lag,
    /// <summary>LEAD(expr, offset?, default?).</summary>
    Lead,
    /// <summary>Running SUM(expr) over the window frame.</summary>
    RunningSum,
}

/// <summary>
/// Describes a single window function computation.
/// </summary>
public sealed class WindowFunctionSpec
{
    /// <summary>Creates a window function specification.</summary>
    public WindowFunctionSpec(
        WindowFunctionKind kind,
        string outputName,
        IReadOnlyList<Expr>? arguments = null,
        IReadOnlyList<Expr>? partitionBy = null,
        IReadOnlyList<SortKey>? orderBy = null)
    {
        Kind = kind;
        OutputName = outputName ?? throw new ArgumentNullException(nameof(outputName));
        Arguments = arguments ?? Array.Empty<Expr>();
        PartitionBy = partitionBy ?? Array.Empty<Expr>();
        OrderBy = orderBy ?? Array.Empty<SortKey>();
        Validate();
    }

    /// <summary>Window function kind.</summary>
    public WindowFunctionKind Kind { get; }
    /// <summary>Output column name.</summary>
    public string OutputName { get; }
    /// <summary>Arguments to the window function.</summary>
    public IReadOnlyList<Expr> Arguments { get; }
    /// <summary>PARTITION BY expressions.</summary>
    public IReadOnlyList<Expr> PartitionBy { get; }
    /// <summary>ORDER BY keys.</summary>
    public IReadOnlyList<SortKey> OrderBy { get; }

    private void Validate()
    {
        switch (Kind)
        {
            case WindowFunctionKind.RowNumber:
            case WindowFunctionKind.Rank:
            case WindowFunctionKind.DenseRank:
                if (Arguments.Count != 0) throw new ArgumentException($"{Kind} takes no arguments.", nameof(Arguments));
                break;
            case WindowFunctionKind.RunningSum:
                if (Arguments.Count != 1) throw new ArgumentException("RunningSum requires exactly 1 argument.", nameof(Arguments));
                break;
            case WindowFunctionKind.Lag:
            case WindowFunctionKind.Lead:
                if (Arguments.Count is < 1 or > 3) throw new ArgumentException($"{Kind} requires 1 to 3 arguments.", nameof(Arguments));
                break;
            default:
                throw new ArgumentOutOfRangeException(nameof(Kind));
        }
    }
}

/// <summary>
/// Window function plan node. Materializes input, computes window functions, and emits rows
/// with appended window output columns.
/// </summary>
public sealed class WindowNode : UnaryPlanNode
{
    private readonly IReadOnlyList<WindowFunctionSpec> _specs;
    private IReadOnlyList<PlanColumn>? _outputColumns;
    private IEnumerator<Row>? _results;
    private IReadOnlyList<string>? _inputColumns;

    /// <summary>Creates a window node.</summary>
    public WindowNode(PlanNode input, IReadOnlyList<WindowFunctionSpec> specs)
        : base(input)
    {
        _specs = specs ?? throw new ArgumentNullException(nameof(specs));
        if (specs.Count == 0) throw new ArgumentException("At least one window function is required.", nameof(specs));
    }

    /// <summary>Window function specifications.</summary>
    public IReadOnlyList<WindowFunctionSpec> Specs => _specs;

    /// <inheritdoc />
    public override IReadOnlyList<PlanColumn> OutputColumns => _outputColumns ??= BuildOutputColumns();

    private IReadOnlyList<PlanColumn> BuildOutputColumns()
    {
        var cols = new List<PlanColumn>(Input.OutputColumns.Count + _specs.Count);
        cols.AddRange(Input.OutputColumns);
        foreach (var s in _specs) cols.Add(new PlanColumn(s.OutputName));
        return cols;
    }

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

        var output = new SqlValue[rows.Count][];
        for (int i = 0; i < rows.Count; i++)
        {
            output[i] = new SqlValue[_specs.Count];
        }

        for (int s = 0; s < _specs.Count; s++)
        {
            ComputeSpec(context, rows, _specs[s], s, output);
        }

        var materialized = new List<Row>(rows.Count);
        for (int i = 0; i < rows.Count; i++)
        {
            var src = rows[i];
            var vals = new SqlValue[src.Count + _specs.Count];
            for (int c = 0; c < src.Count; c++) vals[c] = src[c];
            for (int s = 0; s < _specs.Count; s++) vals[src.Count + s] = output[i][s];
            materialized.Add(new Row(vals));
        }
        _results = materialized.GetEnumerator();
    }

    private void ComputeSpec(ExecutionContext context, List<Row> rows, WindowFunctionSpec spec, int specIndex, SqlValue[][] output)
    {
        var partitions = PartitionRows(context, rows, spec.PartitionBy);
        foreach (var partition in partitions)
        {
            ComputePartition(context, rows, partition, spec, specIndex, output);
        }
    }

    private List<List<int>> PartitionRows(ExecutionContext context, List<Row> rows, IReadOnlyList<Expr> partitionBy)
    {
        if (partitionBy.Count == 0)
        {
            var all = new List<int>(rows.Count);
            for (int i = 0; i < rows.Count; i++) all.Add(i);
            return new List<List<int>> { all };
        }

        var map = new Dictionary<PartitionKey, List<int>>();
        for (int i = 0; i < rows.Count; i++)
        {
            context.ThrowIfCancelled();
            var ctx = context.CreateExprContext(rows[i], _inputColumns!);
            var keyVals = new SqlValue[partitionBy.Count];
            for (int k = 0; k < partitionBy.Count; k++) keyVals[k] = partitionBy[k].Evaluate(ctx);
            var key = new PartitionKey(keyVals);
            if (!map.TryGetValue(key, out var list))
            {
                list = new List<int>();
                map[key] = list;
            }
            list.Add(i);
        }
        return map.Values.ToList();
    }

    private void ComputePartition(ExecutionContext context, List<Row> rows, List<int> partition, WindowFunctionSpec spec, int specIndex, SqlValue[][] output)
    {
        var ordered = partition.ToList();
        if (spec.OrderBy.Count > 0)
        {
            ordered.Sort((ia, ib) => CompareByOrder(context, rows[ia], rows[ib], spec.OrderBy));
        }

        switch (spec.Kind)
        {
            case WindowFunctionKind.RowNumber:
                for (int i = 0; i < ordered.Count; i++) output[ordered[i]][specIndex] = SqlValue.FromInteger(i + 1);
                break;
            case WindowFunctionKind.Rank:
                ComputeRank(context, rows, ordered, spec.OrderBy, specIndex, output, dense: false);
                break;
            case WindowFunctionKind.DenseRank:
                ComputeRank(context, rows, ordered, spec.OrderBy, specIndex, output, dense: true);
                break;
            case WindowFunctionKind.Lag:
            case WindowFunctionKind.Lead:
                ComputeLeadLag(context, rows, ordered, spec, specIndex, output);
                break;
            case WindowFunctionKind.RunningSum:
                ComputeRunningSum(context, rows, ordered, spec, specIndex, output);
                break;
            default:
                throw new DbException(DbErrorCode.Internal, $"Unsupported window function {spec.Kind}.");
        }
    }

    private void ComputeRank(ExecutionContext context, List<Row> rows, List<int> ordered, IReadOnlyList<SortKey> orderBy, int specIndex, SqlValue[][] output, bool dense)
    {
        if (ordered.Count == 0) return;
        long rank = 1;
        long denseRank = 1;
        output[ordered[0]][specIndex] = SqlValue.FromInteger(1);
        for (int i = 1; i < ordered.Count; i++)
        {
            bool same = orderBy.Count == 0 || CompareByOrder(context, rows[ordered[i - 1]], rows[ordered[i]], orderBy) == 0;
            if (!same)
            {
                rank = i + 1;
                denseRank++;
            }
            output[ordered[i]][specIndex] = SqlValue.FromInteger(dense ? denseRank : rank);
        }
    }

    private void ComputeLeadLag(ExecutionContext context, List<Row> rows, List<int> ordered, WindowFunctionSpec spec, int specIndex, SqlValue[][] output)
    {
        int offset = 1;
        SqlValue defaultValue = SqlValue.Null;
        if (spec.Arguments.Count >= 2)
        {
            var offCtx = context.CreateExprContext(rows[ordered[0]], _inputColumns!);
            var offVal = spec.Arguments[1].Evaluate(offCtx);
            offset = offVal.IsNull ? 0 : (int)offVal.AsInteger;
            if (offset < 0) offset = 0;
        }
        if (spec.Arguments.Count >= 3)
        {
            var defCtx = context.CreateExprContext(rows[ordered[0]], _inputColumns!);
            defaultValue = spec.Arguments[2].Evaluate(defCtx);
        }

        for (int i = 0; i < ordered.Count; i++)
        {
            int j = spec.Kind == WindowFunctionKind.Lag ? i - offset : i + offset;
            if (j < 0 || j >= ordered.Count)
            {
                output[ordered[i]][specIndex] = defaultValue;
            }
            else
            {
                var ctx = context.CreateExprContext(rows[ordered[j]], _inputColumns!);
                output[ordered[i]][specIndex] = spec.Arguments[0].Evaluate(ctx);
            }
        }
    }

    private void ComputeRunningSum(ExecutionContext context, List<Row> rows, List<int> ordered, WindowFunctionSpec spec, int specIndex, SqlValue[][] output)
    {
        double sum = 0;
        bool sawNonNull = false;
        SqlValue[]? lastPeerValues = null;
        SqlValue lastResult = SqlValue.Null;
        for (int i = 0; i < ordered.Count; i++)
        {
            bool sameAsPrev = i > 0 && (spec.OrderBy.Count == 0 || CompareByOrder(context, rows[ordered[i - 1]], rows[ordered[i]], spec.OrderBy) == 0);
            if (i == 0 || !sameAsPrev)
            {
                // Add all peers in this rank group to the running frame (default frame: RANGE UNBOUNDED PRECEDING with peer grouping by ORDER BY).
                int j = i;
                while (j < ordered.Count)
                {
                    if (j > i && CompareByOrder(context, rows[ordered[i]], rows[ordered[j]], spec.OrderBy) != 0) break;
                    var ctx = context.CreateExprContext(rows[ordered[j]], _inputColumns!);
                    var v = spec.Arguments[0].Evaluate(ctx);
                    if (!v.IsNull) { sum += v.AsReal; sawNonNull = true; }
                    j++;
                }
                lastResult = sawNonNull ? Numeric(sum) : SqlValue.Null;
                _ = lastPeerValues;
            }
            output[ordered[i]][specIndex] = lastResult;
        }
    }

    private static SqlValue Numeric(double d)
    {
        if (double.IsNaN(d) || double.IsInfinity(d)) return SqlValue.FromReal(d);
        long asInt = (long)d;
        if (asInt == d && d >= long.MinValue && d <= long.MaxValue) return SqlValue.FromInteger(asInt);
        return SqlValue.FromReal(d);
    }

    private int CompareByOrder(ExecutionContext context, Row a, Row b, IReadOnlyList<SortKey> orderBy)
    {
        var ca = context.CreateExprContext(a, _inputColumns!);
        var cb = context.CreateExprContext(b, _inputColumns!);
        for (int i = 0; i < orderBy.Count; i++)
        {
            var k = orderBy[i];
            var va = k.Expression.Evaluate(ca);
            var vb = k.Expression.Evaluate(cb);
            int cmp = SortNode.CompareValues(va, vb, k);
            if (cmp != 0) return cmp;
        }
        return 0;
    }

    /// <inheritdoc />
    public override Row? Next(ExecutionContext context)
    {
        if (_results is null) return null;
        if (!_results.MoveNext()) return null;
        context.Step();
        context.CountProducedRow();
        return _results.Current;
    }

    /// <inheritdoc />
    public override void Close(ExecutionContext context)
    {
        _results?.Dispose();
        _results = null;
        _inputColumns = null;
        Input.Close(context);
    }

    private readonly struct PartitionKey : IEquatable<PartitionKey>
    {
        private readonly SqlValue[] _values;
        private readonly int _hash;
        public PartitionKey(SqlValue[] values)
        {
            _values = values;
            var hc = new HashCode();
            for (int i = 0; i < values.Length; i++)
            {
                var v = values[i];
                hc.Add(v.Type);
                switch (v.Type)
                {
                    case SqlType.Integer: hc.Add(v.AsInteger); break;
                    case SqlType.Real: hc.Add(v.AsReal); break;
                    case SqlType.Text: hc.Add(v.AsText, StringComparer.Ordinal); break;
                    case SqlType.Blob:
                        var b = v.AsBlob;
                        hc.Add(b.Length);
                        for (int j = 0; j < b.Length; j++) hc.Add(b[j]);
                        break;
                }
            }
            _hash = hc.ToHashCode();
        }

        public bool Equals(PartitionKey other)
        {
            if (_values.Length != other._values.Length) return false;
            for (int i = 0; i < _values.Length; i++)
            {
                if (ExprCoercion.CompareValues(_values[i], other._values[i]) != 0) return false;
            }
            return true;
        }
        public override bool Equals(object? obj) => obj is PartitionKey k && Equals(k);
        public override int GetHashCode() => _hash;
    }
}
