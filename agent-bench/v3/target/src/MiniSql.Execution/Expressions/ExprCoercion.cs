using System.Globalization;
using MiniSql.Core;

namespace MiniSql.Execution.Expressions;

/// <summary>
/// SQL type affinity conversions and comparison rules used by the expression evaluator.
/// </summary>
public static class ExprCoercion
{
    /// <summary>
    /// Applies SQLite-like affinity to a value for a column comparison/storage context.
    /// </summary>
    public static SqlValue ApplyAffinity(SqlValue value, TypeAffinity affinity)
    {
        if (value.IsNull) return SqlValue.Null;
        return affinity switch
        {
            TypeAffinity.Integer => ApplyIntegerAffinity(value),
            TypeAffinity.Real => ApplyRealAffinity(value),
            TypeAffinity.Numeric => ApplyNumericAffinity(value),
            TypeAffinity.Text => ApplyTextAffinity(value),
            _ => value,
        };
    }

    /// <summary>Converts a value to numeric form where possible; returns NULL for non-numeric text/blob.</summary>
    public static SqlValue ToNumeric(SqlValue value)
    {
        if (value.IsNull) return SqlValue.Null;
        if (value.IsNumeric) return value;
        if (value.Type == SqlType.Text)
        {
            var s = value.AsText.Trim();
            if (long.TryParse(s, NumberStyles.Integer, CultureInfo.InvariantCulture, out var i)) return SqlValue.FromInteger(i);
            if (double.TryParse(s, NumberStyles.Float | NumberStyles.AllowThousands, CultureInfo.InvariantCulture, out var d))
                return LooksLikeIntegerText(s) ? SqlValueFromDoubleAsIntegerIfExact(d) : SqlValue.FromReal(d);
        }
        if (value.Type == SqlType.Blob)
        {
            // blobs have no numeric meaning in arithmetic; callers decide
            return SqlValue.Null;
        }
        return SqlValue.Null;
    }

    /// <summary>Compares two SQL values with SQL comparison semantics (numeric affinity when appropriate).</summary>
    public static int CompareValues(SqlValue left, SqlValue right, StringComparer? textComparer = null)
    {
        textComparer ??= StringComparer.Ordinal;
        // NULL comparisons are handled by caller for three-valued logic.
        if (left.IsNull || right.IsNull)
        {
            if (left.IsNull && right.IsNull) return 0;
            return left.IsNull ? -1 : 1;
        }

        if ((left.IsNumeric && right.IsNumeric) || (left.IsNumeric && right.Type == SqlType.Text) || (left.Type == SqlType.Text && right.IsNumeric))
        {
            if (TryNumericCompare(left, right, out var c)) return c;
        }

        return SqlValue.Compare(left, right, textComparer);
    }

    /// <summary>SQL equality with numeric coercion rules; NULL yields null (unknown).</summary>
    public static bool? SqlEquals(SqlValue left, SqlValue right)
    {
        if (left.IsNull || right.IsNull) return null;
        return CompareValues(left, right) == 0;
    }

    private static bool TryNumericCompare(SqlValue left, SqlValue right, out int cmp)
    {
        cmp = 0;
        bool lNum = left.IsNumeric;
        bool rNum = right.IsNumeric;
        bool lTextNum = left.Type == SqlType.Text && TryParseNumericText(left.AsText, out var lParsed);
        bool rTextNum = right.Type == SqlType.Text && TryParseNumericText(right.AsText, out var rParsed);

        if (!((lNum || lTextNum) && (rNum || rTextNum)))
        {
            return false;
        }

        var ln = lNum ? left : (TryParseNumericText(left.AsText, out lParsed) ? lParsed : SqlValue.Null);
        var rn = rNum ? right : (TryParseNumericText(right.AsText, out rParsed) ? rParsed : SqlValue.Null);
        if (ln.IsNull || rn.IsNull) return false;
        cmp = CompareNumeric(ln, rn);
        return true;
    }

    private static int CompareNumeric(SqlValue a, SqlValue b)
    {
        if (a.Type == SqlType.Integer && b.Type == SqlType.Integer) return a.AsInteger.CompareTo(b.AsInteger);
        // Compare as double when possible; handle integer/real precision carefully.
        if (a.Type == SqlType.Integer && b.Type == SqlType.Real) return CompareIntegerToReal(a.AsInteger, b.AsReal);
        if (a.Type == SqlType.Real && b.Type == SqlType.Integer) return -CompareIntegerToReal(b.AsInteger, a.AsReal);
        return a.AsReal.CompareTo(b.AsReal);
    }

    private static int CompareIntegerToReal(long i, double r)
    {
        if (double.IsNaN(r)) return 1;
        if (double.IsPositiveInfinity(r)) return -1;
        if (double.IsNegativeInfinity(r)) return 1;
        // r is finite
        if (r > long.MaxValue) return -1;
        if (r < long.MinValue) return 1;
        // Compare via double when within safe integer range for exactness check.
        double di = i;
        if (di < r) return -1;
        if (di > r) return 1;
        // di == r but integer may be outside exact double range; check exact
        if (r == Math.Floor(r))
        {
            var rl = (long)r;
            if (i == rl) return 0;
            return i < rl ? -1 : 1;
        }
        return i < r ? -1 : 1;
    }

    private static SqlValue ApplyIntegerAffinity(SqlValue value)
    {
        if (value.Type == SqlType.Integer) return value;
        if (value.Type == SqlType.Real)
        {
            var d = value.AsReal;
            if (d == Math.Floor(d) && d >= long.MinValue && d <= long.MaxValue)
                return SqlValue.FromInteger((long)d);
            return value;
        }
        if (value.Type == SqlType.Text && TryParseNumericText(value.AsText, out var n))
        {
            if (n.Type == SqlType.Integer) return n;
            if (n.Type == SqlType.Real)
            {
                var d = n.AsReal;
                if (d == Math.Floor(d) && d >= long.MinValue && d <= long.MaxValue)
                    return SqlValue.FromInteger((long)d);
            }
        }
        return value;
    }

    private static SqlValue ApplyRealAffinity(SqlValue value)
    {
        if (value.Type == SqlType.Real) return value;
        if (value.Type == SqlType.Integer) return SqlValue.FromReal(value.AsInteger);
        if (value.Type == SqlType.Text && TryParseNumericText(value.AsText, out var n))
        {
            return SqlValue.FromReal(n.AsReal);
        }
        return value;
    }

    private static SqlValue ApplyNumericAffinity(SqlValue value)
    {
        if (value.IsNumeric) return ApplyIntegerAffinity(value);
        if (value.Type == SqlType.Text && TryParseNumericText(value.AsText, out var n))
        {
            return ApplyIntegerAffinity(n);
        }
        return value;
    }

    private static SqlValue ApplyTextAffinity(SqlValue value)
    {
        if (value.Type == SqlType.Text) return value;
        if (value.IsNumeric || value.Type == SqlType.Blob) return SqlValue.FromText(value.AsText);
        return value;
    }

    private static bool TryParseNumericText(string text, out SqlValue value)
    {
        value = SqlValue.Null;
        var s = text.Trim();
        if (s.Length == 0) return false;
        // Reject hex blob literal-like text, but allow normal numeric forms.
        if (long.TryParse(s, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out var i))
        {
            value = SqlValue.FromInteger(i);
            return true;
        }
        if (double.TryParse(s, NumberStyles.Float | NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out var d))
        {
            value = SqlValue.FromReal(d);
            return true;
        }
        return false;
    }

    private static bool LooksLikeIntegerText(string s)
    {
        for (int i = 0; i < s.Length; i++)
        {
            char c = s[i];
            if (c == '.' || c == 'e' || c == 'E') return false;
        }
        return true;
    }

    private static SqlValue SqlValueFromDoubleAsIntegerIfExact(double d)
    {
        if (d == Math.Floor(d) && d >= long.MinValue && d <= long.MaxValue)
            return SqlValue.FromInteger((long)d);
        return SqlValue.FromReal(d);
    }
}