using System.Globalization;
using System.Text;
using MiniSql.Core;

namespace MiniSql.Functions.Scalar;

internal sealed class AbsFunction : IScalarFunction
{
    public string Name => "abs";
    public FunctionArity Arity => FunctionArity.Unary;
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        var a = args[0];
        if (a.IsNull) return SqlValue.Null;
        return a.Type switch
        {
            SqlType.Integer => a.AsInteger == long.MinValue ? SqlValue.FromReal(Math.Abs((double)long.MinValue)) : SqlValue.FromInteger(Math.Abs(a.AsInteger)),
            SqlType.Real => SqlValue.FromReal(Math.Abs(a.AsReal)),
            _ => SqlValue.FromReal(Math.Abs(a.AsReal)),
        };
    }
}

internal sealed class CoalesceFunction : IScalarFunction
{
    public string Name => "coalesce";
    public FunctionArity Arity => FunctionArity.AtLeast(2);
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        foreach (var a in args)
        {
            if (!a.IsNull) return a;
        }
        return SqlValue.Null;
    }
}

internal sealed class IfNullFunction : IScalarFunction
{
    public string Name => "ifnull";
    public FunctionArity Arity => FunctionArity.Binary;
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        return args[0].IsNull ? args[1] : args[0];
    }
}

internal sealed class NullIfFunction : IScalarFunction
{
    public string Name => "nullif";
    public FunctionArity Arity => FunctionArity.Binary;
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        return args[0].Equals(args[1]) ? SqlValue.Null : args[0];
    }
}

internal sealed class IifFunction : IScalarFunction
{
    public string Name => "iif";
    public FunctionArity Arity => FunctionArity.Ternary;
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        var cond = args[0];
        if (cond.IsNull) return args[2];
        var truth = cond.AsTruth;
        return truth == true ? args[1] : args[2];
    }
}

internal sealed class TypeOfFunction : IScalarFunction
{
    public string Name => "typeof";
    public FunctionArity Arity => FunctionArity.Unary;
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        return SqlValue.FromText(ScalarHelpers.TypeOf(args[0]));
    }
}

internal sealed class LengthFunction : IScalarFunction
{
    public string Name => "length";
    public FunctionArity Arity => FunctionArity.Unary;
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        var a = args[0];
        if (a.IsNull) return SqlValue.Null;
        return a.Type switch
        {
            SqlType.Blob => SqlValue.FromInteger(a.AsBlob.Length),
            _ => SqlValue.FromInteger(a.AsText.Length),
        };
    }
}

internal sealed class LowerFunction : IScalarFunction
{
    public string Name => "lower";
    public FunctionArity Arity => FunctionArity.Unary;
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        var a = args[0];
        if (a.IsNull) return SqlValue.Null;
        return SqlValue.FromText(a.AsText.ToLowerInvariant());
    }
}

internal sealed class UpperFunction : IScalarFunction
{
    public string Name => "upper";
    public FunctionArity Arity => FunctionArity.Unary;
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        var a = args[0];
        if (a.IsNull) return SqlValue.Null;
        return SqlValue.FromText(a.AsText.ToUpperInvariant());
    }
}

internal sealed class HexFunction : IScalarFunction
{
    public string Name => "hex";
    public FunctionArity Arity => FunctionArity.Unary;
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        var a = args[0];
        if (a.IsNull) return SqlValue.Null;
        byte[] bytes = a.Type == SqlType.Blob ? a.AsBlob.ToArray() : Encoding.UTF8.GetBytes(a.AsText);
        return SqlValue.FromText(Convert.ToHexString(bytes));
    }
}

internal sealed class UnhexFunction : IScalarFunction
{
    public string Name => "unhex";
    public FunctionArity Arity => FunctionArity.Range(1, 2);
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        var a = args[0];
        if (a.IsNull) return SqlValue.Null;
        string hex = a.AsText;
        string? ignore = null;
        if (args.Count > 1)
        {
            if (args[1].IsNull) return SqlValue.Null;
            ignore = args[1].AsText;
        }

        if (!string.IsNullOrEmpty(ignore))
        {
            var sb = new StringBuilder(hex.Length);
            foreach (char c in hex)
            {
                if (ignore.IndexOf(c) < 0) sb.Append(c);
            }
            hex = sb.ToString();
        }

        // Remove whitespace commonly tolerated? SQLite unhex ignores chars in second arg only; invalid -> NULL.
        var bytes = ScalarHelpers.ParseHex(hex);
        return bytes is null ? SqlValue.Null : SqlValue.FromBlob(bytes);
    }
}

internal sealed class QuoteFunction : IScalarFunction
{
    public string Name => "quote";
    public FunctionArity Arity => FunctionArity.Unary;
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        return SqlValue.FromText(ScalarHelpers.Quote(args[0]));
    }
}

internal sealed class RandomFunction : IScalarFunction
{
    public string Name => "random";
    public FunctionArity Arity => FunctionArity.Nullary;
    public bool IsDeterministic => false;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        var src = context.Random ?? throw new DbException(DbErrorCode.Misuse, "random() requires a seeded IRandomSource in FunctionEvaluationContext");
        return SqlValue.FromInteger(src.NextInt64());
    }
}

internal sealed class ZeroBlobFunction : IScalarFunction
{
    public string Name => "zeroblob";
    public FunctionArity Arity => FunctionArity.Unary;
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        var a = args[0];
        if (a.IsNull) return SqlValue.Null;
        long n = a.AsInteger;
        if (n < 0) n = 0;
        if (n > int.MaxValue) throw new DbException(DbErrorCode.TooBig, "zeroblob size too large");
        return SqlValue.FromBlob(new byte[(int)n]);
    }
}

internal sealed class CharFunction : IScalarFunction
{
    public string Name => "char";
    public FunctionArity Arity => FunctionArity.AtLeast(0);
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args.Count == 0) return SqlValue.FromText(string.Empty);
        var sb = new StringBuilder(args.Count);
        foreach (var a in args)
        {
            if (a.IsNull) continue;
            long code = a.AsInteger;
            if (code < 0 || code > 0x10FFFF) continue;
            try
            {
                sb.Append(char.ConvertFromUtf32((int)code));
            }
            catch
            {
                // skip invalid code points
            }
        }
        return SqlValue.FromText(sb.ToString());
    }
}

internal sealed class UnicodeFunction : IScalarFunction
{
    public string Name => "unicode";
    public FunctionArity Arity => FunctionArity.Unary;
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        var a = args[0];
        if (a.IsNull) return SqlValue.Null;
        string s = a.AsText;
        if (string.IsNullOrEmpty(s)) return SqlValue.Null;
        // Return Unicode code point of first character
        int codePoint = char.ConvertToUtf32(s, 0);
        return SqlValue.FromInteger(codePoint);
    }
}
