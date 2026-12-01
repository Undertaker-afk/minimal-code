using MiniSql.Core;

namespace MiniSql.Functions.Aggregate;

public static class AggregateFunctionModule
{
    public static void Register(FunctionRegistry registry)
    {
        registry.RegisterAggregate(new CountFunction());
        registry.RegisterAggregate(new CountStarFunction());
        registry.RegisterAggregate(new SumFunction());
        registry.RegisterAggregate(new TotalFunction());
        registry.RegisterAggregate(new AvgFunction());
        registry.RegisterAggregate(new MinFunction());
        registry.RegisterAggregate(new MaxFunction());
        registry.RegisterAggregate(new GroupConcatFunction());
        registry.RegisterAggregate(new StringAggAliasFunction());
    }
}

internal sealed class CountFunction : IAggregateFunction
{
    public string Name => "count";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public IAggregateAccumulator CreateAccumulator() => new CountAcc();
    private sealed class CountAcc : IAggregateAccumulator
    {
        private long _count;
        public void Step(IReadOnlyList<SqlValue> args) { if (args.Count > 0 && !args[0].IsNull) _count++; }
        public SqlValue Finalize() => SqlValue.FromInteger(_count);
    }
}

/// <summary>COUNT(*) - represented as count with zero args in some systems; we expose as count_star name too, but registry expects argCount. We also register as variadic count?</summary>
/// <remarks>
/// Many SQL engines represent COUNT(*) as count() with 0 args or a special form. We register a 0-arg overload.
/// </remarks>
internal sealed class CountStarFunction : IAggregateFunction
{
    public string Name => "count";
    public FunctionArity Arity => FunctionArity.Exactly(0);
    public bool IsDeterministic => true;
    public IAggregateAccumulator CreateAccumulator() => new CountStarAcc();
    private sealed class CountStarAcc : IAggregateAccumulator
    {
        private long _count;
        public void Step(IReadOnlyList<SqlValue> args) { _count++; }
        public SqlValue Finalize() => SqlValue.FromInteger(_count);
    }
}

internal sealed class SumFunction : IAggregateFunction
{
    public string Name => "sum";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public IAggregateAccumulator CreateAccumulator() => new SumAcc();
    private sealed class SumAcc : IAggregateAccumulator
    {
        private bool _hasNonNull;
        private bool _allInteger = true;
        private long _intSum;
        private double _realSum;
        private bool _overflow;

        public void Step(IReadOnlyList<SqlValue> args)
        {
            var value = args.Count > 0 ? args[0] : SqlValue.Null;
            if (value.IsNull) return;
            _hasNonNull = true;
            if (value.Type == SqlType.Integer)
            {
                if (_allInteger && !_overflow)
                {
                    try { checked { _intSum += value.AsInteger; } }
                    catch (OverflowException)
                    {
                        _overflow = true;
                        _realSum = (double)_intSum + value.AsReal;
                        _allInteger = false;
                    }
                }
                else
                {
                    _realSum += value.AsReal;
                }
            }
            else if (value.Type == SqlType.Real)
            {
                if (_allInteger)
                {
                    _realSum = _overflow ? _realSum + value.AsReal : (double)_intSum + value.AsReal;
                    _allInteger = false;
                }
                else
                {
                    _realSum += value.AsReal;
                }
            }
            else
            {
                // SQLite applies numeric affinity; for non-numeric, treat as 0.0 in sum? SQLite: sum() throws? No, sum ignores non-numeric as 0.0 in some cases? Actually SQLite sum adds numeric value, non-numeric text that doesn't look like number becomes 0.0.
                double d = CoerceToDouble(value);
                if (_allInteger)
                {
                    _realSum = (_overflow ? _realSum : (double)_intSum) + d;
                    _allInteger = false;
                }
                else
                {
                    _realSum += d;
                }
            }
        }

        public SqlValue Finalize()
        {
            if (!_hasNonNull) return SqlValue.Null;
            if (_allInteger && !_overflow) return SqlValue.FromInteger(_intSum);
            return SqlValue.FromReal(_realSum);
        }
    }

    internal static double CoerceToDouble(SqlValue value)
    {
        return value.Type switch
        {
            SqlType.Integer => value.AsInteger,
            SqlType.Real => value.AsReal,
            SqlType.Text => double.TryParse(value.AsText, System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out var d) ? d : 0.0,
            SqlType.Blob => 0.0,
            _ => 0.0,
        };
    }
}

internal sealed class TotalFunction : IAggregateFunction
{
    public string Name => "total";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public IAggregateAccumulator CreateAccumulator() => new TotalAcc();
    private sealed class TotalAcc : IAggregateAccumulator
    {
        private double _sum;
        public void Step(IReadOnlyList<SqlValue> args)
        {
            var value = args.Count > 0 ? args[0] : SqlValue.Null;
            if (value.IsNull) return;
            _sum += value.Type switch
            {
                SqlType.Integer => value.AsInteger,
                SqlType.Real => value.AsReal,
                SqlType.Text => double.TryParse(value.AsText, System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out var d) ? d : 0.0,
                _ => 0.0,
            };
        }
        public SqlValue Finalize() => SqlValue.FromReal(_sum);
    }
}

internal sealed class AvgFunction : IAggregateFunction
{
    public string Name => "avg";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public IAggregateAccumulator CreateAccumulator() => new AvgAcc();
    private sealed class AvgAcc : IAggregateAccumulator
    {
        private double _sum;
        private long _count;
        public void Step(IReadOnlyList<SqlValue> args)
        {
            var value = args.Count > 0 ? args[0] : SqlValue.Null;
            if (value.IsNull) return;
            _count++;
            _sum += value.Type switch
            {
                SqlType.Integer => value.AsInteger,
                SqlType.Real => value.AsReal,
                SqlType.Text => double.TryParse(value.AsText, System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out var d) ? d : 0.0,
                _ => 0.0,
            };
        }
        public SqlValue Finalize() => _count == 0 ? SqlValue.Null : SqlValue.FromReal(_sum / _count);
    }
}

internal sealed class MinFunction : IAggregateFunction
{
    public string Name => "min";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public IAggregateAccumulator CreateAccumulator() => new MinAcc();
    private sealed class MinAcc : IAggregateAccumulator
    {
        private SqlValue _min = SqlValue.Null;
        private bool _has;
        public void Step(IReadOnlyList<SqlValue> args)
        {
            var value = args.Count > 0 ? args[0] : SqlValue.Null;
            if (value.IsNull) return;
            if (!_has || value.CompareTo(_min) < 0) { _min = value; _has = true; }
        }
        public SqlValue Finalize() => _has ? _min : SqlValue.Null;
    }
}

internal sealed class MaxFunction : IAggregateFunction
{
    public string Name => "max";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public IAggregateAccumulator CreateAccumulator() => new MaxAcc();
    private sealed class MaxAcc : IAggregateAccumulator
    {
        private SqlValue _max = SqlValue.Null;
        private bool _has;
        public void Step(IReadOnlyList<SqlValue> args)
        {
            var value = args.Count > 0 ? args[0] : SqlValue.Null;
            if (value.IsNull) return;
            if (!_has || value.CompareTo(_max) > 0) { _max = value; _has = true; }
        }
        public SqlValue Finalize() => _has ? _max : SqlValue.Null;
    }
}

internal sealed class GroupConcatFunction : IAggregateFunction
{
    public string Name => "group_concat";
    public FunctionArity Arity => FunctionArity.Range(1, 2);
    public bool IsDeterministic => true;
    public IAggregateAccumulator CreateAccumulator() => new GroupConcatAcc();
    private sealed class GroupConcatAcc : IAggregateAccumulator
    {
        private readonly System.Text.StringBuilder _sb = new();
        private bool _has;

        public void Step(IReadOnlyList<SqlValue> args)
        {
            var value = args.Count > 0 ? args[0] : SqlValue.Null;
            if (value.IsNull) return;
            string sep = ",";
            if (args.Count > 1 && !args[1].IsNull) sep = args[1].AsText;
            if (_has) _sb.Append(sep);
            _sb.Append(value.AsText);
            _has = true;
        }

        public SqlValue Finalize() => _has ? SqlValue.FromText(_sb.ToString()) : SqlValue.Null;
    }
}

internal sealed class StringAggAliasFunction : IAggregateFunction
{
    public string Name => "string_agg";
    public FunctionArity Arity => FunctionArity.Range(1, 2);
    public bool IsDeterministic => true;
    public IAggregateAccumulator CreateAccumulator() => new GroupConcatFunction().CreateAccumulator();
}
