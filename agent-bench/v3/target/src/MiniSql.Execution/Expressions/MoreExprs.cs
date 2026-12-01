using System.Globalization;
using System.Text;
using System.Text.RegularExpressions;
using MiniSql.Core;

namespace MiniSql.Execution.Expressions;

/// <summary>SQL BETWEEN expression.</summary>
public sealed class BetweenExpr : Expr
{
    /// <summary>Creates a BETWEEN expression.</summary>
    public BetweenExpr(Expr value, Expr low, Expr high, bool negated = false)
    {
        Value = value ?? throw new ArgumentNullException(nameof(value));
        Low = low ?? throw new ArgumentNullException(nameof(low));
        High = high ?? throw new ArgumentNullException(nameof(high));
        Negated = negated;
    }

    /// <summary>The tested value.</summary>
    public Expr Value { get; }
    /// <summary>Lower bound.</summary>
    public Expr Low { get; }
    /// <summary>Upper bound.</summary>
    public Expr High { get; }
    /// <summary>Whether this is NOT BETWEEN.</summary>
    public bool Negated { get; }

    /// <inheritdoc />
    public override SqlValue Evaluate(in ExprEvalContext ctx)
    {
        var v = Value.Evaluate(ctx);
        var lo = Low.Evaluate(ctx);
        var hi = High.Evaluate(ctx);
        if (v.IsNull || lo.IsNull || hi.IsNull)
        {
            // SQL three-valued: if value is NULL => NULL; if bounds make it definitely outside/inside depending on nulls.
            if (v.IsNull) return SqlValue.Null;
            // v not null, some bound null: can still be determined in some cases.
            var geLo = lo.IsNull ? (bool?)null : ExprCoercion.CompareValues(v, lo) >= 0;
            var leHi = hi.IsNull ? (bool?)null : ExprCoercion.CompareValues(v, hi) <= 0;
            bool? inside = (geLo, leHi) switch
            {
                (false, _) => false,
                (_, false) => false,
                (true, true) => true,
                _ => null,
            };
            if (inside is null) return SqlValue.Null;
            bool result = Negated ? !inside.Value : inside.Value;
            return SqlValue.FromBool(result);
        }
        bool between = ExprCoercion.CompareValues(v, lo) >= 0 && ExprCoercion.CompareValues(v, hi) <= 0;
        return SqlValue.FromBool(Negated ? !between : between);
    }
}

/// <summary>SQL IN expression with a value list.</summary>
public sealed class InListExpr : Expr
{
    /// <summary>Creates an IN list expression.</summary>
    public InListExpr(Expr value, IReadOnlyList<Expr> items, bool negated = false)
    {
        Value = value ?? throw new ArgumentNullException(nameof(value));
        Items = items ?? throw new ArgumentNullException(nameof(items));
        Negated = negated;
    }

    /// <summary>The tested value.</summary>
    public Expr Value { get; }
    /// <summary>List items.</summary>
    public IReadOnlyList<Expr> Items { get; }
    /// <summary>Whether this is NOT IN.</summary>
    public bool Negated { get; }

    /// <inheritdoc />
    public override SqlValue Evaluate(in ExprEvalContext ctx)
    {
        var v = Value.Evaluate(ctx);
        if (v.IsNull) return SqlValue.Null;
        bool sawNull = false;
        foreach (var item in Items)
        {
            var iv = item.Evaluate(ctx);
            if (iv.IsNull) { sawNull = true; continue; }
            if (ExprCoercion.CompareValues(v, iv) == 0)
                return SqlValue.FromBool(!Negated);
        }
        if (sawNull) return SqlValue.Null;
        return SqlValue.FromBool(Negated);
    }
}

/// <summary>SQL LIKE expression.</summary>
public sealed class LikeExpr : Expr
{
    /// <summary>Creates a LIKE expression.</summary>
    public LikeExpr(Expr value, Expr pattern, Expr? escape = null, bool negated = false)
    {
        Value = value ?? throw new ArgumentNullException(nameof(value));
        Pattern = pattern ?? throw new ArgumentNullException(nameof(pattern));
        Escape = escape;
        Negated = negated;
    }

    /// <summary>Value.</summary>
    public Expr Value { get; }
    /// <summary>Pattern.</summary>
    public Expr Pattern { get; }
    /// <summary>Optional escape.</summary>
    public Expr? Escape { get; }
    /// <summary>Negated.</summary>
    public bool Negated { get; }

    /// <inheritdoc />
    public override SqlValue Evaluate(in ExprEvalContext ctx)
    {
        var v = Value.Evaluate(ctx);
        var p = Pattern.Evaluate(ctx);
        var e = Escape?.Evaluate(ctx) ?? SqlValue.Null;
        if (v.IsNull || p.IsNull) return SqlValue.Null;
        char? escape = null;
        if (!e.IsNull)
        {
            var es = e.AsText;
            if (es.Length != 1) throw new DbException(DbErrorCode.Error, "ESCAPE expression must be a single character.");
            escape = es[0];
        }
        var regex = LikeToRegex(p.AsText, escape);
        bool match = Regex.IsMatch(v.AsText, regex, RegexOptions.CultureInvariant | RegexOptions.Singleline);
        return SqlValue.FromBool(Negated ? !match : match);
    }

    internal static string LikeToRegex(string pattern, char? escape)
    {
        var sb = new StringBuilder();
        sb.Append('^');
        for (int i = 0; i < pattern.Length; i++)
        {
            char c = pattern[i];
            if (escape.HasValue && c == escape.Value)
            {
                if (i + 1 < pattern.Length)
                {
                    i++;
                    sb.Append(Regex.Escape(pattern[i].ToString()));
                }
                else
                {
                    sb.Append(Regex.Escape(c.ToString()));
                }
                continue;
            }
            if (c == '%') { sb.Append(".*"); continue; }
            if (c == '_') { sb.Append('.'); continue; }
            sb.Append(Regex.Escape(c.ToString()));
        }
        sb.Append('$');
        return sb.ToString();
    }
}

/// <summary>SQL CASE expression.</summary>
public sealed class CaseExpr : Expr
{
    /// <summary>A WHEN/THEN branch.</summary>
    public sealed record WhenBranch(Expr When, Expr Then);

    /// <summary>Creates a CASE expression.</summary>
    public CaseExpr(Expr? operand, IReadOnlyList<WhenBranch> branches, Expr? elseExpr)
    {
        Operand = operand;
        Branches = branches ?? throw new ArgumentNullException(nameof(branches));
        ElseExpr = elseExpr;
    }

    /// <summary>Optional simple-CASE operand.</summary>
    public Expr? Operand { get; }
    /// <summary>WHEN branches.</summary>
    public IReadOnlyList<WhenBranch> Branches { get; }
    /// <summary>ELSE expression.</summary>
    public Expr? ElseExpr { get; }

    /// <inheritdoc />
    public override SqlValue Evaluate(in ExprEvalContext ctx)
    {
        if (Operand is null)
        {
            foreach (var b in Branches)
            {
                var cond = b.When.Evaluate(ctx);
                if (cond.AsTruth == true) return b.Then.Evaluate(ctx);
            }
        }
        else
        {
            var op = Operand.Evaluate(ctx);
            foreach (var b in Branches)
            {
                var whenVal = b.When.Evaluate(ctx);
                var eq = ExprCoercion.SqlEquals(op, whenVal);
                if (eq == true) return b.Then.Evaluate(ctx);
            }
        }
        return ElseExpr?.Evaluate(ctx) ?? SqlValue.Null;
    }
}

/// <summary>CAST expression.</summary>
public sealed class CastExpr : Expr
{
    /// <summary>Creates a CAST expression.</summary>
    public CastExpr(Expr operand, string targetType)
    {
        Operand = operand ?? throw new ArgumentNullException(nameof(operand));
        TargetType = targetType ?? throw new ArgumentNullException(nameof(targetType));
        TargetAffinity = TypeAffinityRules.FromDeclaredType(targetType);
        TargetSqlType = AffinityToSqlType(TargetAffinity, targetType);
    }

    /// <summary>Operand.</summary>
    public Expr Operand { get; }
    /// <summary>Declared target type name.</summary>
    public string TargetType { get; }
    /// <summary>Target affinity.</summary>
    public TypeAffinity TargetAffinity { get; }
    /// <summary>Target storage type.</summary>
    public SqlType TargetSqlType { get; }

    /// <inheritdoc />
    public override SqlValue Evaluate(in ExprEvalContext ctx)
    {
        var v = Operand.Evaluate(ctx);
        if (v.IsNull) return SqlValue.Null;
        return TargetSqlType switch
        {
            SqlType.Integer => SqlValue.FromInteger(v.AsInteger),
            SqlType.Real => SqlValue.FromReal(v.AsReal),
            SqlType.Text => SqlValue.FromText(v.AsText),
            SqlType.Blob => v.Type == SqlType.Blob ? v : SqlValue.FromBlob(System.Text.Encoding.UTF8.GetBytes(v.AsText)),
            _ => SqlValue.Null,
        };
    }

    private static SqlType AffinityToSqlType(TypeAffinity affinity, string targetType)
    {
        var t = targetType.ToUpperInvariant();
        if (t.Contains("BLOB")) return SqlType.Blob;
        return affinity switch
        {
            TypeAffinity.Integer => SqlType.Integer,
            TypeAffinity.Real => SqlType.Real,
            TypeAffinity.Text => SqlType.Text,
            TypeAffinity.Numeric => SqlType.Real,
            _ => SqlType.Blob,
        };
    }
}

/// <summary>COALESCE/NULLIF/IFNULL-like function call expression.</summary>
public sealed class FunctionCallExpr : Expr
{
    /// <summary>Creates a function call expression.</summary>
    public FunctionCallExpr(string name, IReadOnlyList<Expr> args)
    {
        Name = name ?? throw new ArgumentNullException(nameof(name));
        Args = args ?? throw new ArgumentNullException(nameof(args));
    }

    /// <summary>Function name (case-insensitive).</summary>
    public string Name { get; }
    /// <summary>Arguments.</summary>
    public IReadOnlyList<Expr> Args { get; }

    /// <inheritdoc />
    public override SqlValue Evaluate(in ExprEvalContext ctx)
    {
        var fn = Name.ToUpperInvariant();
        return fn switch
        {
            "COALESCE" => EvalCoalesce(ctx),
            "NULLIF" => EvalNullIf(ctx),
            "IFNULL" => EvalIfNull(ctx),
            "IIF" => EvalIif(ctx),
            "ABS" => EvalUnaryMath(ctx, Math.Abs, Math.Abs),
            "LOWER" => EvalString(ctx, static s => s.ToLowerInvariant()),
            "UPPER" => EvalString(ctx, static s => s.ToUpperInvariant()),
            "LENGTH" => EvalLength(ctx),
            "TYPEOF" => EvalTypeOf(ctx),
            "SUBSTR" or "SUBSTRING" => EvalSubstr(ctx),
            "TRIM" => EvalTrim(ctx),
            "LTRIM" => EvalLTrim(ctx),
            "RTRIM" => EvalRTrim(ctx),
            "REPLACE" => EvalReplace(ctx),
            "ROUND" => EvalRound(ctx),
            "INSTR" => EvalInstr(ctx),
            "HEX" => EvalHex(ctx),
            "QUOTE" => EvalQuote(ctx),
            "ZEROBLOB" => EvalZeroBlob(ctx),
            "RANDOM" => SqlValue.FromInteger(unchecked((long)Random.Shared.NextInt64())),
            "SIGN" => EvalSign(ctx),
            "OCTET_LENGTH" => EvalOctetLength(ctx),
            "CONCAT_WS" => EvalConcatWs(ctx),
            "PRINTF" => EvalPrintf(ctx),
            _ => throw DbException.NotFound("function", Name),
        };
    }

    private SqlValue EvalCoalesce(in ExprEvalContext ctx)
    {
        foreach (var a in Args)
        {
            var v = a.Evaluate(ctx);
            if (!v.IsNull) return v;
        }
        return SqlValue.Null;
    }

    private SqlValue EvalNullIf(in ExprEvalContext ctx)
    {
        if (Args.Count != 2) throw new DbException(DbErrorCode.Error, "NULLIF requires 2 arguments.");
        var l = Args[0].Evaluate(ctx);
        var r = Args[1].Evaluate(ctx);
        var eq = ExprCoercion.SqlEquals(l, r);
        return eq == true ? SqlValue.Null : l;
    }

    private SqlValue EvalIfNull(in ExprEvalContext ctx)
    {
        if (Args.Count != 2) throw new DbException(DbErrorCode.Error, "IFNULL requires 2 arguments.");
        var l = Args[0].Evaluate(ctx);
        return l.IsNull ? Args[1].Evaluate(ctx) : l;
    }

    private SqlValue EvalIif(in ExprEvalContext ctx)
    {
        if (Args.Count != 3) throw new DbException(DbErrorCode.Error, "IIF requires 3 arguments.");
        var cond = Args[0].Evaluate(ctx);
        return cond.AsTruth == true ? Args[1].Evaluate(ctx) : Args[2].Evaluate(ctx);
    }

    private SqlValue EvalUnaryMath(in ExprEvalContext ctx, Func<long, long> intOp, Func<double, double> realOp)
    {
        if (Args.Count != 1) throw new DbException(DbErrorCode.Error, $"{Name} requires 1 argument.");
        var v = Args[0].Evaluate(ctx);
        if (v.IsNull) return SqlValue.Null;
        var n = ExprCoercion.ToNumeric(v);
        if (n.IsNull) return SqlValue.Null;
        if (n.Type == SqlType.Integer) return SqlValue.FromInteger(intOp(n.AsInteger));
        return SqlValue.FromReal(realOp(n.AsReal));
    }

    private SqlValue EvalString(in ExprEvalContext ctx, Func<string, string> op)
    {
        if (Args.Count != 1) throw new DbException(DbErrorCode.Error, $"{Name} requires 1 argument.");
        var v = Args[0].Evaluate(ctx);
        if (v.IsNull) return SqlValue.Null;
        return SqlValue.FromText(op(v.AsText));
    }

    private SqlValue EvalLength(in ExprEvalContext ctx)
    {
        if (Args.Count != 1) throw new DbException(DbErrorCode.Error, "LENGTH requires 1 argument.");
        var v = Args[0].Evaluate(ctx);
        if (v.IsNull) return SqlValue.Null;
        if (v.Type == SqlType.Blob) return SqlValue.FromInteger(v.AsBlob.Length);
        return SqlValue.FromInteger(v.AsText.Length);
    }

    private SqlValue EvalTypeOf(in ExprEvalContext ctx)
    {
        if (Args.Count != 1) throw new DbException(DbErrorCode.Error, "TYPEOF requires 1 argument.");
        var v = Args[0].Evaluate(ctx);
        return SqlValue.FromText(v.Type switch
        {
            SqlType.Null => "null",
            SqlType.Integer => "integer",
            SqlType.Real => "real",
            SqlType.Text => "text",
            SqlType.Blob => "blob",
            _ => "null",
        });
    }

    private SqlValue EvalSubstr(in ExprEvalContext ctx)
    {
        if (Args.Count < 2 || Args.Count > 3) throw new DbException(DbErrorCode.Error, "SUBSTR requires 2 or 3 arguments.");
        var v = Args[0].Evaluate(ctx);
        if (v.IsNull) return SqlValue.Null;
        var s = v.AsText;
        int start1 = (int)Args[1].Evaluate(ctx).AsInteger;
        int? len = Args.Count == 3 ? (int)Args[2].Evaluate(ctx).AsInteger : null;
        int start0 = start1 > 0 ? start1 - 1 : s.Length + start1;
        if (start0 < 0) { if (len.HasValue) { len = len.Value + start0; } start0 = 0; }
        if (start0 >= s.Length) return SqlValue.FromText(string.Empty);
        int take = len.HasValue ? Math.Max(0, len.Value) : s.Length - start0;
        if (start0 + take > s.Length) take = s.Length - start0;
        return SqlValue.FromText(s.Substring(start0, take));
    }

    private SqlValue EvalTrim(in ExprEvalContext ctx)
    {
        if (Args.Count == 1)
        {
            var v = Args[0].Evaluate(ctx);
            return v.IsNull ? SqlValue.Null : SqlValue.FromText(v.AsText.Trim());
        }
        if (Args.Count == 2)
        {
            var v = Args[0].Evaluate(ctx);
            var chars = Args[1].Evaluate(ctx);
            if (v.IsNull || chars.IsNull) return SqlValue.Null;
            return SqlValue.FromText(v.AsText.Trim(chars.AsText.ToCharArray()));
        }
        throw new DbException(DbErrorCode.Error, "TRIM requires 1 or 2 arguments.");
    }

    private SqlValue EvalLTrim(in ExprEvalContext ctx)
    {
        if (Args.Count == 1)
        {
            var v = Args[0].Evaluate(ctx);
            return v.IsNull ? SqlValue.Null : SqlValue.FromText(v.AsText.TrimStart());
        }
        if (Args.Count == 2)
        {
            var v = Args[0].Evaluate(ctx); var c = Args[1].Evaluate(ctx);
            if (v.IsNull || c.IsNull) return SqlValue.Null;
            return SqlValue.FromText(v.AsText.TrimStart(c.AsText.ToCharArray()));
        }
        throw new DbException(DbErrorCode.Error, "LTRIM requires 1 or 2 arguments.");
    }

    private SqlValue EvalRTrim(in ExprEvalContext ctx)
    {
        if (Args.Count == 1)
        {
            var v = Args[0].Evaluate(ctx);
            return v.IsNull ? SqlValue.Null : SqlValue.FromText(v.AsText.TrimEnd());
        }
        if (Args.Count == 2)
        {
            var v = Args[0].Evaluate(ctx); var c = Args[1].Evaluate(ctx);
            if (v.IsNull || c.IsNull) return SqlValue.Null;
            return SqlValue.FromText(v.AsText.TrimEnd(c.AsText.ToCharArray()));
        }
        throw new DbException(DbErrorCode.Error, "RTRIM requires 1 or 2 arguments.");
    }

    private SqlValue EvalReplace(in ExprEvalContext ctx)
    {
        if (Args.Count != 3) throw new DbException(DbErrorCode.Error, "REPLACE requires 3 arguments.");
        var s = Args[0].Evaluate(ctx); var old = Args[1].Evaluate(ctx); var nw = Args[2].Evaluate(ctx);
        if (s.IsNull || old.IsNull || nw.IsNull) return SqlValue.Null;
        var oldS = old.AsText;
        if (oldS.Length == 0) return SqlValue.FromText(s.AsText);
        return SqlValue.FromText(s.AsText.Replace(oldS, nw.AsText, StringComparison.Ordinal));
    }

    private SqlValue EvalRound(in ExprEvalContext ctx)
    {
        if (Args.Count < 1 || Args.Count > 2) throw new DbException(DbErrorCode.Error, "ROUND requires 1 or 2 arguments.");
        var v = Args[0].Evaluate(ctx);
        if (v.IsNull) return SqlValue.Null;
        int digits = Args.Count == 2 ? (int)Args[1].Evaluate(ctx).AsInteger : 0;
        return SqlValue.FromReal(Math.Round(v.AsReal, digits, MidpointRounding.AwayFromZero));
    }

    private SqlValue EvalInstr(in ExprEvalContext ctx)
    {
        if (Args.Count != 2) throw new DbException(DbErrorCode.Error, "INSTR requires 2 arguments.");
        var hay = Args[0].Evaluate(ctx); var needle = Args[1].Evaluate(ctx);
        if (hay.IsNull || needle.IsNull) return SqlValue.Null;
        if (hay.Type == SqlType.Blob || needle.Type == SqlType.Blob)
        {
            var h = hay.AsBlob.ToArray();
            var n = needle.AsBlob.ToArray();
            int idx = IndexOfBytes(h, n);
            return SqlValue.FromInteger(idx < 0 ? 0 : idx + 1);
        }
        var hs = hay.AsText; var ns = needle.AsText;
        int i = hs.IndexOf(ns, StringComparison.Ordinal);
        return SqlValue.FromInteger(i < 0 ? 0 : i + 1);
    }

    private static int IndexOfBytes(byte[] hay, byte[] needle)
    {
        if (needle.Length == 0) return 0;
        for (int i = 0; i <= hay.Length - needle.Length; i++)
        {
            bool ok = true;
            for (int j = 0; j < needle.Length; j++) { if (hay[i + j] != needle[j]) { ok = false; break; } }
            if (ok) return i;
        }
        return -1;
    }

    private SqlValue EvalHex(in ExprEvalContext ctx)
    {
        if (Args.Count != 1) throw new DbException(DbErrorCode.Error, "HEX requires 1 argument.");
        var v = Args[0].Evaluate(ctx);
        if (v.IsNull) return SqlValue.Null;
        byte[] bytes = v.Type == SqlType.Blob ? v.AsBlob.ToArray() : Encoding.UTF8.GetBytes(v.AsText);
        return SqlValue.FromText(Convert.ToHexString(bytes));
    }

    private SqlValue EvalQuote(in ExprEvalContext ctx)
    {
        if (Args.Count != 1) throw new DbException(DbErrorCode.Error, "QUOTE requires 1 argument.");
        var v = Args[0].Evaluate(ctx);
        return SqlValue.FromText(v.ToSqlLiteral());
    }

    private SqlValue EvalZeroBlob(in ExprEvalContext ctx)
    {
        if (Args.Count != 1) throw new DbException(DbErrorCode.Error, "ZEROBLOB requires 1 argument.");
        int n = (int)Args[0].Evaluate(ctx).AsInteger;
        if (n < 0) n = 0;
        return SqlValue.FromBlob(new byte[n]);
    }

    private SqlValue EvalSign(in ExprEvalContext ctx)
    {
        if (Args.Count != 1) throw new DbException(DbErrorCode.Error, "SIGN requires 1 argument.");
        var v = Args[0].Evaluate(ctx);
        if (v.IsNull) return SqlValue.Null;
        var n = ExprCoercion.ToNumeric(v);
        if (n.IsNull) return SqlValue.Null;
        double d = n.AsReal;
        return SqlValue.FromInteger(d == 0 ? 0 : (d < 0 ? -1 : 1));
    }

    private SqlValue EvalOctetLength(in ExprEvalContext ctx)
    {
        if (Args.Count != 1) throw new DbException(DbErrorCode.Error, "OCTET_LENGTH requires 1 argument.");
        var v = Args[0].Evaluate(ctx);
        if (v.IsNull) return SqlValue.Null;
        if (v.Type == SqlType.Blob) return SqlValue.FromInteger(v.AsBlob.Length);
        return SqlValue.FromInteger(Encoding.UTF8.GetByteCount(v.AsText));
    }

    private SqlValue EvalConcatWs(in ExprEvalContext ctx)
    {
        if (Args.Count < 1) throw new DbException(DbErrorCode.Error, "CONCAT_WS requires at least 1 argument.");
        var sep = Args[0].Evaluate(ctx);
        if (sep.IsNull) return SqlValue.Null;
        var parts = new List<string>();
        for (int i = 1; i < Args.Count; i++)
        {
            var v = Args[i].Evaluate(ctx);
            if (!v.IsNull) parts.Add(v.AsText);
        }
        return SqlValue.FromText(string.Join(sep.AsText, parts));
    }

    private SqlValue EvalPrintf(in ExprEvalContext ctx)
    {
        if (Args.Count < 1) throw new DbException(DbErrorCode.Error, "PRINTF requires at least 1 argument.");
        var fmt = Args[0].Evaluate(ctx);
        if (fmt.IsNull) return SqlValue.Null;
        // Minimal printf: support %s %d %i %f %g %%.
        var format = fmt.AsText;
        var sb = new StringBuilder();
        int argIdx = 1;
        for (int i = 0; i < format.Length; i++)
        {
            char c = format[i];
            if (c != '%') { sb.Append(c); continue; }
            if (i + 1 >= format.Length) { sb.Append('%'); break; }
            i++;
            char spec = format[i];
            if (spec == '%') { sb.Append('%'); continue; }
            // skip simple flags/width/precision
            while (i < format.Length && "-+ #0".Contains(format[i])) i++;
            while (i < format.Length && char.IsDigit(format[i])) i++;
            if (i < format.Length && format[i] == '.') { i++; while (i < format.Length && char.IsDigit(format[i])) i++; }
            if (i < format.Length) spec = format[i];
            var arg = argIdx < Args.Count ? Args[argIdx++].Evaluate(ctx) : SqlValue.Null;
            switch (spec)
            {
                case 's': sb.Append(arg.IsNull ? string.Empty : arg.AsText); break;
                case 'd': case 'i': sb.Append(arg.IsNull ? "0" : arg.AsInteger.ToString(CultureInfo.InvariantCulture)); break;
                case 'f': sb.Append(arg.IsNull ? "0" : arg.AsReal.ToString("F6", CultureInfo.InvariantCulture)); break;
                case 'g': case 'G': sb.Append(arg.IsNull ? "0" : arg.AsReal.ToString("G", CultureInfo.InvariantCulture)); break;
                case 'x': sb.Append(arg.IsNull ? "0" : arg.AsInteger.ToString("x", CultureInfo.InvariantCulture)); break;
                case 'X': sb.Append(arg.IsNull ? "0" : arg.AsInteger.ToString("X", CultureInfo.InvariantCulture)); break;
                default: sb.Append('%').Append(spec); break;
            }
        }
        return SqlValue.FromText(sb.ToString());
    }
}

/// <summary>COLLATE expression wrapper (minimal support).</summary>
public sealed class CollateExpr : Expr
{
    /// <summary>Creates a collate expression.</summary>
    public CollateExpr(Expr operand, string collation)
    {
        Operand = operand ?? throw new ArgumentNullException(nameof(operand));
        Collation = collation ?? throw new ArgumentNullException(nameof(collation));
    }

    /// <summary>Operand.</summary>
    public Expr Operand { get; }
    /// <summary>Collation name.</summary>
    public string Collation { get; }

    /// <inheritdoc />
    public override SqlValue Evaluate(in ExprEvalContext ctx) => Operand.Evaluate(ctx);
}