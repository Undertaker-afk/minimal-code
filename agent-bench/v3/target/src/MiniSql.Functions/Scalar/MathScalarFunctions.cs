using MiniSql.Core;

namespace MiniSql.Functions.Scalar;

internal sealed class RoundFunction : IScalarFunction
{
    public string Name => "round";
    public FunctionArity Arity => FunctionArity.Range(1, 2);
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        int digits = 0;
        if (args.Count == 2)
        {
            if (args[1].IsNull) return SqlValue.Null;
            digits = (int)args[1].AsInteger;
        }

        if (args[0].Type == SqlType.Integer && digits >= 0)
        {
            return args[0];
        }

        double value = args[0].AsReal;
        if (double.IsNaN(value) || double.IsInfinity(value)) return SqlValue.FromReal(value);
        return SqlValue.FromReal(RoundHalfAwayFromZero(value, digits));
    }

    internal static double RoundHalfAwayFromZero(double value, int digits)
    {
        if (digits >= 0)
        {
            double factor = Math.Pow(10, digits);
            return Math.Truncate(value * factor + Math.Sign(value) * 0.5) / factor;
        }
        else
        {
            double factor = Math.Pow(10, -digits);
            return Math.Truncate(value / factor + Math.Sign(value) * 0.5) * factor;
        }
    }
}

internal sealed class SqrtFunction : IScalarFunction
{
    public string Name => "sqrt";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        double v = args[0].AsReal;
        if (v < 0) return SqlValue.Null;
        return SqlValue.FromReal(Math.Sqrt(v));
    }
}

internal sealed class PowFunction : IScalarFunction
{
    public string Name => "pow";
    public FunctionArity Arity => FunctionArity.Exactly(2);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull || args[1].IsNull) return SqlValue.Null;
        return SqlValue.FromReal(Math.Pow(args[0].AsReal, args[1].AsReal));
    }
}

internal sealed class PowerAliasFunction : IScalarFunction
{
    public string Name => "power";
    public FunctionArity Arity => FunctionArity.Exactly(2);
    public bool IsDeterministic => true;
    private readonly PowFunction _inner = new();
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context) => _inner.Invoke(args, context);
}

internal sealed class LogFunction : IScalarFunction
{
    public string Name => "log";
    public FunctionArity Arity => FunctionArity.Range(1, 2);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args.Count == 1)
        {
            if (args[0].IsNull) return SqlValue.Null;
            double v = args[0].AsReal;
            if (v <= 0) return SqlValue.Null;
            return SqlValue.FromReal(Math.Log10(v));
        }
        if (args[0].IsNull || args[1].IsNull) return SqlValue.Null;
        double b = args[0].AsReal;
        double x = args[1].AsReal;
        if (b <= 0 || b == 1 || x <= 0) return SqlValue.Null;
        return SqlValue.FromReal(Math.Log(x, b));
    }
}

internal sealed class LnFunction : IScalarFunction
{
    public string Name => "ln";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        double v = args[0].AsReal;
        if (v <= 0) return SqlValue.Null;
        return SqlValue.FromReal(Math.Log(v));
    }
}

internal sealed class Log10Function : IScalarFunction
{
    public string Name => "log10";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        double v = args[0].AsReal;
        if (v <= 0) return SqlValue.Null;
        return SqlValue.FromReal(Math.Log10(v));
    }
}

internal sealed class Log2Function : IScalarFunction
{
    public string Name => "log2";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        double v = args[0].AsReal;
        if (v <= 0) return SqlValue.Null;
        return SqlValue.FromReal(Math.Log2(v));
    }
}

internal sealed class TruncFunction : IScalarFunction
{
    public string Name => "trunc";
    public FunctionArity Arity => FunctionArity.Range(1, 2);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        int digits = 0;
        if (args.Count == 2)
        {
            if (args[1].IsNull) return SqlValue.Null;
            digits = (int)args[1].AsInteger;
        }
        if (args[0].Type == SqlType.Integer && digits >= 0) return args[0];
        double v = args[0].AsReal;
        if (double.IsNaN(v) || double.IsInfinity(v)) return SqlValue.FromReal(v);
        if (digits >= 0)
        {
            double factor = Math.Pow(10, digits);
            return SqlValue.FromReal(Math.Truncate(v * factor) / factor);
        }
        else
        {
            double factor = Math.Pow(10, -digits);
            return SqlValue.FromReal(Math.Truncate(v / factor) * factor);
        }
    }
}

internal sealed class ExpFunction : IScalarFunction
{
    public string Name => "exp";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        return SqlValue.FromReal(Math.Exp(args[0].AsReal));
    }
}

internal sealed class FloorFunction : IScalarFunction
{
    public string Name => "floor";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        if (args[0].Type == SqlType.Integer) return args[0];
        return SqlValue.FromReal(Math.Floor(args[0].AsReal));
    }
}

internal sealed class CeilFunction : IScalarFunction
{
    public string Name => "ceil";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        if (args[0].Type == SqlType.Integer) return args[0];
        return SqlValue.FromReal(Math.Ceiling(args[0].AsReal));
    }
}

internal sealed class CeilingAliasFunction : IScalarFunction
{
    public string Name => "ceiling";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    private readonly CeilFunction _inner = new();
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context) => _inner.Invoke(args, context);
}

internal sealed class SinFunction : IScalarFunction
{
    public string Name => "sin";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
        => args[0].IsNull ? SqlValue.Null : SqlValue.FromReal(Math.Sin(args[0].AsReal));
}

internal sealed class CosFunction : IScalarFunction
{
    public string Name => "cos";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
        => args[0].IsNull ? SqlValue.Null : SqlValue.FromReal(Math.Cos(args[0].AsReal));
}

internal sealed class TanFunction : IScalarFunction
{
    public string Name => "tan";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
        => args[0].IsNull ? SqlValue.Null : SqlValue.FromReal(Math.Tan(args[0].AsReal));
}

internal sealed class AsinFunction : IScalarFunction
{
    public string Name => "asin";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
        => args[0].IsNull ? SqlValue.Null : SqlValue.FromReal(Math.Asin(args[0].AsReal));
}

internal sealed class AcosFunction : IScalarFunction
{
    public string Name => "acos";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
        => args[0].IsNull ? SqlValue.Null : SqlValue.FromReal(Math.Acos(args[0].AsReal));
}

internal sealed class AtanFunction : IScalarFunction
{
    public string Name => "atan";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
        => args[0].IsNull ? SqlValue.Null : SqlValue.FromReal(Math.Atan(args[0].AsReal));
}

internal sealed class Atan2Function : IScalarFunction
{
    public string Name => "atan2";
    public FunctionArity Arity => FunctionArity.Exactly(2);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull || args[1].IsNull) return SqlValue.Null;
        return SqlValue.FromReal(Math.Atan2(args[0].AsReal, args[1].AsReal));
    }
}

internal sealed class DegreesFunction : IScalarFunction
{
    public string Name => "degrees";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
        => args[0].IsNull ? SqlValue.Null : SqlValue.FromReal(args[0].AsReal * (180.0 / Math.PI));
}

internal sealed class RadiansFunction : IScalarFunction
{
    public string Name => "radians";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
        => args[0].IsNull ? SqlValue.Null : SqlValue.FromReal(args[0].AsReal * (Math.PI / 180.0));
}

internal sealed class SignFunction : IScalarFunction
{
    public string Name => "sign";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        if (args[0].Type == SqlType.Integer)
        {
            long v = args[0].AsInteger;
            return SqlValue.FromInteger(v == 0 ? 0 : v < 0 ? -1 : 1);
        }
        double d = args[0].AsReal;
        if (double.IsNaN(d)) return SqlValue.Null;
        return SqlValue.FromInteger(d == 0 ? 0 : d < 0 ? -1 : 1);
    }
}

internal sealed class ModFunction : IScalarFunction
{
    public string Name => "mod";
    public FunctionArity Arity => FunctionArity.Exactly(2);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull || args[1].IsNull) return SqlValue.Null;
        long b = args[1].AsInteger;
        if (b == 0) return SqlValue.Null;
        return SqlValue.FromInteger(args[0].AsInteger % b);
    }
}

internal sealed class PiFunction : IScalarFunction
{
    public string Name => "pi";
    public FunctionArity Arity => FunctionArity.Exactly(0);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
        => SqlValue.FromReal(Math.PI);
}
