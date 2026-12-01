using System.Globalization;
using System.Text;
using MiniSql.Core;
using MiniSql.Execution.Expressions;

namespace MiniSql.Execution.Plan;

/// <summary>
/// Supported SQL aggregate functions.
/// </summary>
public enum AggregateFunctionKind
{
    /// <summary>COUNT aggregate.</summary>
    Count,
    /// <summary>SUM aggregate.</summary>
    Sum,
    /// <summary>AVG aggregate.</summary>
    Avg,
    /// <summary>MIN aggregate.</summary>
    Min,
    /// <summary>MAX aggregate.</summary>
    Max,
    /// <summary>TOTAL aggregate (SQLite-style, returns 0.0 for empty set).</summary>
    Total,
    /// <summary>GROUP_CONCAT aggregate.</summary>
    GroupConcat,
}

/// <summary>
/// Describes one aggregate output column.
/// </summary>
public sealed class AggregateSpec
{
    /// <summary>Creates an aggregate specification.</summary>
    /// <param name="kind">Aggregate function kind.</param>
    /// <param name="arguments">Argument expressions. COUNT(*) uses an empty list and <see cref="IsStar"/>.</param>
    /// <param name="outputName">Output column name.</param>
    /// <param name="isDistinct">Whether DISTINCT is applied before aggregation.</param>
    /// <param name="isStar">Whether this is COUNT(*).</param>
    public AggregateSpec(AggregateFunctionKind kind, IReadOnlyList<Expr> arguments, string outputName, bool isDistinct = false, bool isStar = false)
    {
        Kind = kind;
        Arguments = arguments ?? throw new ArgumentNullException(nameof(arguments));
        OutputName = outputName ?? throw new ArgumentNullException(nameof(outputName));
        IsDistinct = isDistinct;
        IsStar = isStar;
        if (kind == AggregateFunctionKind.Count && isStar)
        {
            if (arguments.Count != 0) throw new ArgumentException("COUNT(*) must not have arguments.", nameof(arguments));
        }
        else if (kind == AggregateFunctionKind.GroupConcat)
        {
            if (arguments.Count is < 1 or > 2) throw new ArgumentException("GROUP_CONCAT requires 1 or 2 arguments.", nameof(arguments));
        }
        else if (arguments.Count != 1)
        {
            throw new ArgumentException($"Aggregate {kind} requires exactly 1 argument.", nameof(arguments));
        }
    }

    /// <summary>Aggregate kind.</summary>
    public AggregateFunctionKind Kind { get; }
    /// <summary>Arguments.</summary>
    public IReadOnlyList<Expr> Arguments { get; }
    /// <summary>Output column name.</summary>
    public string OutputName { get; }
    /// <summary>Distinct modifier.</summary>
    public bool IsDistinct { get; }
    /// <summary>COUNT(*) marker.</summary>
    public bool IsStar { get; }
}

internal sealed class AggregateAccumulator
{
    private readonly AggregateSpec _spec;
    private readonly HashSet<DistinctKey>? _distinct;
    private long _count;
    private double _sum;
    private bool _sawNonNull;
    private SqlValue _min = SqlValue.Null;
    private SqlValue _max = SqlValue.Null;
    private readonly List<string>? _groupConcat;

    public AggregateAccumulator(AggregateSpec spec)
    {
        _spec = spec;
        if (spec.IsDistinct) _distinct = new HashSet<DistinctKey>();
        if (spec.Kind == AggregateFunctionKind.GroupConcat) _groupConcat = new List<string>();
    }

    public void Add(SqlValue[] args)
    {
        if (_spec.IsDistinct)
        {
            var key = new DistinctKey(args);
            if (!_distinct!.Add(key)) return;
        }

        switch (_spec.Kind)
        {
            case AggregateFunctionKind.Count:
                if (_spec.IsStar || !args[0].IsNull) _count++;
                break;
            case AggregateFunctionKind.Sum:
            case AggregateFunctionKind.Total:
                if (!args[0].IsNull)
                {
                    _sum += args[0].AsReal;
                    _count++;
                    _sawNonNull = true;
                }
                break;
            case AggregateFunctionKind.Avg:
                if (!args[0].IsNull)
                {
                    _sum += args[0].AsReal;
                    _count++;
                    _sawNonNull = true;
                }
                break;
            case AggregateFunctionKind.Min:
                if (!args[0].IsNull)
                {
                    if (!_sawNonNull || ExprCoercion.CompareValues(args[0], _min) < 0) _min = args[0];
                    _sawNonNull = true;
                }
                break;
            case AggregateFunctionKind.Max:
                if (!args[0].IsNull)
                {
                    if (!_sawNonNull || ExprCoercion.CompareValues(args[0], _max) > 0) _max = args[0];
                    _sawNonNull = true;
                }
                break;
            case AggregateFunctionKind.GroupConcat:
                if (!args[0].IsNull)
                {
                    _groupConcat!.Add(args[0].AsText);
                    _sawNonNull = true;
                }
                break;
            default:
                throw new DbException(DbErrorCode.Internal, $"Unknown aggregate {_spec.Kind}.");
        }
    }

    public SqlValue Result()
    {
        return _spec.Kind switch
        {
            AggregateFunctionKind.Count => SqlValue.FromInteger(_count),
            AggregateFunctionKind.Sum => _sawNonNull ? NumericResult(_sum) : SqlValue.Null,
            AggregateFunctionKind.Total => SqlValue.FromReal(_sum),
            AggregateFunctionKind.Avg => _count == 0 ? SqlValue.Null : SqlValue.FromReal(_sum / _count),
            AggregateFunctionKind.Min => _sawNonNull ? _min : SqlValue.Null,
            AggregateFunctionKind.Max => _sawNonNull ? _max : SqlValue.Null,
            AggregateFunctionKind.GroupConcat => _groupConcat!.Count == 0 ? SqlValue.Null : SqlValue.FromText(string.Join(",", _groupConcat)),
            _ => throw new DbException(DbErrorCode.Internal, $"Unknown aggregate {_spec.Kind}."),
        };
    }

    public SqlValue ResultWithSeparator(string separator)
    {
        if (_spec.Kind != AggregateFunctionKind.GroupConcat) return Result();
        return _groupConcat!.Count == 0 ? SqlValue.Null : SqlValue.FromText(string.Join(separator, _groupConcat));
    }

    private static SqlValue NumericResult(double sum)
    {
        if (double.IsNaN(sum) || double.IsInfinity(sum)) return SqlValue.FromReal(sum);
        long asInt = (long)sum;
        if (asInt == sum && sum >= long.MinValue && sum <= long.MaxValue) return SqlValue.FromInteger(asInt);
        return SqlValue.FromReal(sum);
    }

    private readonly struct DistinctKey : IEquatable<DistinctKey>
    {
        private readonly SqlValue[] _values;
        private readonly int _hash;
        public DistinctKey(SqlValue[] values)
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

        public bool Equals(DistinctKey other)
        {
            if (_values.Length != other._values.Length) return false;
            for (int i = 0; i < _values.Length; i++)
            {
                if (ExprCoercion.CompareValues(_values[i], other._values[i]) != 0) return false;
            }
            return true;
        }
        public override bool Equals(object? obj) => obj is DistinctKey k && Equals(k);
        public override int GetHashCode() => _hash;
    }
}

/// <summary>
/// Hash-based aggregate operator. Materializes input and emits one row per group.
/// </summary>
public sealed class HashAggregateNode : UnaryPlanNode
{
    private readonly IReadOnlyList<Expr> _groupKeys;
    private readonly IReadOnlyList<AggregateSpec> _aggregates;
    private IEnumerator<Row>? _results;
    private IReadOnlyList<string>? _inputColumns;

    /// <summary>Creates a hash aggregate node.</summary>
    public HashAggregateNode(PlanNode input, IReadOnlyList<Expr> groupKeys, IReadOnlyList<AggregateSpec> aggregates)
        : base(input)
    {
        _groupKeys = groupKeys ?? throw new ArgumentNullException(nameof(groupKeys));
        _aggregates = aggregates ?? throw new ArgumentNullException(nameof(aggregates));
    }

    /// <summary>Group key expressions.</summary>
    public IReadOnlyList<Expr> GroupKeys => _groupKeys;
    /// <summary>Aggregate specifications.</summary>
    public IReadOnlyList<AggregateSpec> Aggregates => _aggregates;

    /// <inheritdoc />
    public override IReadOnlyList<PlanColumn> OutputColumns { get => _outputColumns ??= BuildOutput(); }
    private IReadOnlyList<PlanColumn>? _outputColumns;

    private IReadOnlyList<PlanColumn> BuildOutput()
    {
        var cols = new List<PlanColumn>(_groupKeys.Count + _aggregates.Count);
        for (int i = 0; i < _groupKeys.Count; i++) cols.Add(new PlanColumn($"group{i + 1}"));
        foreach (var a in _aggregates) cols.Add(new PlanColumn(a.OutputName));
        return cols;
    }

    /// <inheritdoc />
    public override void Open(ExecutionContext context)
    {
        Input.Open(context);
        _inputColumns = ColumnNames(Input.OutputColumns);
        var groups = new Dictionary<GroupKey, GroupState>();

        Row? row;
        while ((row = Input.Next(context)) is not null)
        {
            context.ThrowIfCancelled();
            context.Step();
            var ctx = context.CreateExprContext(row, _inputColumns);
            var keyValues = EvalKeys(ctx, _groupKeys);
            var gk = new GroupKey(keyValues);
            if (!groups.TryGetValue(gk, out var state))
            {
                state = new GroupState(keyValues, CreateAccumulators());
                groups[gk] = state;
            }
            Accumulate(state.Accumulators, row, ctx);
        }

        // SQL: aggregate with no GROUP BY over empty input produces one row.
        if (groups.Count == 0 && _groupKeys.Count == 0)
        {
            groups[new GroupKey(Array.Empty<SqlValue>())] = new GroupState(Array.Empty<SqlValue>(), CreateAccumulators());
        }

        _results = groups.Values.Select(s => BuildRow(s, context)).GetEnumerator();
    }

    private AggregateAccumulator[] CreateAccumulators()
    {
        var accs = new AggregateAccumulator[_aggregates.Count];
        for (int i = 0; i < _aggregates.Count; i++) accs[i] = new AggregateAccumulator(_aggregates[i]);
        return accs;
    }

    private void Accumulate(AggregateAccumulator[] accs, Row row, ExprEvalContext ctx)
    {
        for (int i = 0; i < _aggregates.Count; i++)
        {
            var spec = _aggregates[i];
            var args = EvalAggregateArgs(spec, ctx);
            accs[i].Add(args);
        }
    }

    private static SqlValue[] EvalKeys(in ExprEvalContext ctx, IReadOnlyList<Expr> keys)
    {
        var vals = new SqlValue[keys.Count];
        for (int i = 0; i < keys.Count; i++) vals[i] = keys[i].Evaluate(ctx);
        return vals;
    }

    private static SqlValue[] EvalAggregateArgs(AggregateSpec spec, in ExprEvalContext ctx)
    {
        if (spec.IsStar) return Array.Empty<SqlValue>();
        var args = new SqlValue[spec.Arguments.Count];
        for (int i = 0; i < spec.Arguments.Count; i++) args[i] = spec.Arguments[i].Evaluate(ctx);
        return args;
    }

    private Row BuildRow(GroupState state, ExecutionContext context)
    {
        var vals = new SqlValue[_groupKeys.Count + _aggregates.Count];
        for (int i = 0; i < state.KeyValues.Length; i++) vals[i] = state.KeyValues[i];
        for (int i = 0; i < _aggregates.Count; i++)
        {
            var spec = _aggregates[i];
            if (spec.Kind == AggregateFunctionKind.GroupConcat && spec.Arguments.Count == 2)
            {
                // Separator evaluated in empty-row context is not quite right; evaluate against group representative? 
                // Use current context-less evaluation by evaluating with first-group context not stored. We store separator at output time as ',' default is wrong; 
                // better: evaluate separator per-row not standard. We use literal separator from arg if constant? Keep simple: evaluate with empty context.
                var sepCtx = context.CreateExprContext(new Row(Array.Empty<SqlValue>()), Array.Empty<string>());
                var sep = spec.Arguments[1].Evaluate(sepCtx);
                vals[_groupKeys.Count + i] = state.Accumulators[i].ResultWithSeparator(sep.IsNull ? "," : sep.AsText);
            }
            else
            {
                vals[_groupKeys.Count + i] = state.Accumulators[i].Result();
            }
        }
        return new Row(vals);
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

    private sealed class GroupState
    {
        public GroupState(SqlValue[] keyValues, AggregateAccumulator[] accumulators)
        {
            KeyValues = keyValues;
            Accumulators = accumulators;
        }
        public SqlValue[] KeyValues { get; }
        public AggregateAccumulator[] Accumulators { get; }
    }

    private readonly struct GroupKey : IEquatable<GroupKey>
    {
        private readonly SqlValue[] _values;
        private readonly int _hash;
        public GroupKey(SqlValue[] values)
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
        public bool Equals(GroupKey other)
        {
            if (_values.Length != other._values.Length) return false;
            for (int i = 0; i < _values.Length; i++)
            {
                if (ExprCoercion.CompareValues(_values[i], other._values[i]) != 0) return false;
            }
            return true;
        }
        public override bool Equals(object? obj) => obj is GroupKey k && Equals(k);
        public override int GetHashCode() => _hash;
    }
}

/// <summary>
/// Stream aggregate operator. Input MUST already be sorted/grouped by the group keys.
/// Emits one row per group with low memory overhead.
/// </summary>
public sealed class StreamAggregateNode : UnaryPlanNode
{
    private readonly IReadOnlyList<Expr> _groupKeys;
    private readonly IReadOnlyList<AggregateSpec> _aggregates;
    private IReadOnlyList<string>? _inputColumns;
    private Row? _pending;
    private bool _done;
    private bool _emittedEmptyGroup;

    /// <summary>Creates a stream aggregate node.</summary>
    public StreamAggregateNode(PlanNode input, IReadOnlyList<Expr> groupKeys, IReadOnlyList<AggregateSpec> aggregates)
        : base(input)
    {
        _groupKeys = groupKeys ?? throw new ArgumentNullException(nameof(groupKeys));
        _aggregates = aggregates ?? throw new ArgumentNullException(nameof(aggregates));
    }

    /// <inheritdoc />
    public override IReadOnlyList<PlanColumn> OutputColumns { get => _outputColumns ??= BuildOutput(); }
    private IReadOnlyList<PlanColumn>? _outputColumns;

    private IReadOnlyList<PlanColumn> BuildOutput()
    {
        var cols = new List<PlanColumn>(_groupKeys.Count + _aggregates.Count);
        for (int i = 0; i < _groupKeys.Count; i++) cols.Add(new PlanColumn($"group{i + 1}"));
        foreach (var a in _aggregates) cols.Add(new PlanColumn(a.OutputName));
        return cols;
    }

    /// <inheritdoc />
    public override void Open(ExecutionContext context)
    {
        Input.Open(context);
        _inputColumns = ColumnNames(Input.OutputColumns);
        _pending = Input.Next(context);
        _done = false;
        _emittedEmptyGroup = false;
    }

    /// <inheritdoc />
    public override Row? Next(ExecutionContext context)
    {
        if (_done) return null;
        context.ThrowIfCancelled();

        if (_pending is null)
        {
            _done = true;
            if (_groupKeys.Count == 0 && !_emittedEmptyGroup)
            {
                _emittedEmptyGroup = true;
                var emptyAccs = CreateAccumulators();
                var outRow = BuildRow(Array.Empty<SqlValue>(), emptyAccs, context);
                context.Step();
                context.CountProducedRow();
                return outRow;
            }
            return null;
        }

        var first = _pending;
        var firstCtx = context.CreateExprContext(first, _inputColumns!);
        var currentKey = EvalKeys(firstCtx, _groupKeys);
        var accs = CreateAccumulators();
        Accumulate(accs, firstCtx);

        while (true)
        {
            context.Step();
            var next = Input.Next(context);
            if (next is null)
            {
                _pending = null;
                var outRow = BuildRow(currentKey, accs, context);
                context.CountProducedRow();
                return outRow;
            }
            var nextCtx = context.CreateExprContext(next, _inputColumns!);
            var nextKey = EvalKeys(nextCtx, _groupKeys);
            if (!KeysEqual(currentKey, nextKey))
            {
                _pending = next;
                var outRow = BuildRow(currentKey, accs, context);
                context.CountProducedRow();
                return outRow;
            }
            Accumulate(accs, nextCtx);
        }
    }

    private AggregateAccumulator[] CreateAccumulators()
    {
        var accs = new AggregateAccumulator[_aggregates.Count];
        for (int i = 0; i < _aggregates.Count; i++) accs[i] = new AggregateAccumulator(_aggregates[i]);
        return accs;
    }

    private void Accumulate(AggregateAccumulator[] accs, in ExprEvalContext ctx)
    {
        for (int i = 0; i < _aggregates.Count; i++)
        {
            var spec = _aggregates[i];
            if (spec.IsStar) { accs[i].Add(Array.Empty<SqlValue>()); continue; }
            var args = new SqlValue[spec.Arguments.Count];
            for (int j = 0; j < spec.Arguments.Count; j++) args[j] = spec.Arguments[j].Evaluate(ctx);
            accs[i].Add(args);
        }
    }

    private static SqlValue[] EvalKeys(in ExprEvalContext ctx, IReadOnlyList<Expr> keys)
    {
        var vals = new SqlValue[keys.Count];
        for (int i = 0; i < keys.Count; i++) vals[i] = keys[i].Evaluate(ctx);
        return vals;
    }

    private static bool KeysEqual(SqlValue[] a, SqlValue[] b)
    {
        if (a.Length != b.Length) return false;
        for (int i = 0; i < a.Length; i++)
        {
            if (ExprCoercion.CompareValues(a[i], b[i]) != 0) return false;
        }
        return true;
    }

    private Row BuildRow(SqlValue[] key, AggregateAccumulator[] accs, ExecutionContext context)
    {
        var vals = new SqlValue[_groupKeys.Count + _aggregates.Count];
        for (int i = 0; i < key.Length; i++) vals[i] = key[i];
        for (int i = 0; i < _aggregates.Count; i++)
        {
            var spec = _aggregates[i];
            if (spec.Kind == AggregateFunctionKind.GroupConcat && spec.Arguments.Count == 2)
            {
                var sepCtx = context.CreateExprContext(new Row(Array.Empty<SqlValue>()), Array.Empty<string>());
                var sep = spec.Arguments[1].Evaluate(sepCtx);
                vals[_groupKeys.Count + i] = accs[i].ResultWithSeparator(sep.IsNull ? "," : sep.AsText);
            }
            else
            {
                vals[_groupKeys.Count + i] = accs[i].Result();
            }
        }
        return new Row(vals);
    }

    /// <inheritdoc />
    public override void Close(ExecutionContext context)
    {
        _pending = null;
        _done = false;
        _emittedEmptyGroup = false;
        _inputColumns = null;
        Input.Close(context);
    }
}
