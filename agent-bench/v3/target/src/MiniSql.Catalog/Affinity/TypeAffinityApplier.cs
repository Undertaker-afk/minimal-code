using System.Globalization;
using MiniSql.Core;

namespace MiniSql.Catalog.Affinity;

/// <summary>
/// Applies SQLite type affinity rules to values during INSERT/UPDATE coercion.
/// </summary>
public static class TypeAffinityApplier
{
    /// <summary>Applies affinity coercion to a value for a column with the given declared affinity.</summary>
    public static SqlValue Apply(SqlValue value, TypeAffinity affinity)
    {
        if (value.IsNull) return SqlValue.Null;
        return affinity switch
        {
            TypeAffinity.Integer => ApplyInteger(value),
            TypeAffinity.Real => ApplyReal(value),
            TypeAffinity.Numeric => ApplyNumeric(value),
            TypeAffinity.Text => ApplyText(value),
            TypeAffinity.Blob => value,
            _ => value,
        };
    }

    /// <summary>INTEGER affinity: convert numeric text/blob to integer/real as SQLite does, integer-valued real to integer.</summary>
    private static SqlValue ApplyInteger(SqlValue value)
    {
        switch (value.Type)
        {
            case SqlType.Integer:
                return value;
            case SqlType.Real:
            {
                double d = value.AsReal;
                long i = (long)d;
                if (d == i && !double.IsNaN(d) && !double.IsInfinity(d))
                    return SqlValue.FromInteger(i);
                return value;
            }
            case SqlType.Text:
                return TryCoerceTextToNumeric(value.AsText, preferInteger: true);
            case SqlType.Blob:
                return value;
            default:
                return value;
        }
    }

    /// <summary>REAL affinity: convert integers and numeric text to REAL.</summary>
    private static SqlValue ApplyReal(SqlValue value)
    {
        switch (value.Type)
        {
            case SqlType.Real:
                return value;
            case SqlType.Integer:
                return SqlValue.FromReal(value.AsInteger);
            case SqlType.Text:
                return TryCoerceTextToReal(value.AsText);
            case SqlType.Blob:
                return value;
            default:
                return value;
        }
    }

    /// <summary>NUMERIC affinity: convert text that looks like a number; convert integer-valued reals to integer.</summary>
    private static SqlValue ApplyNumeric(SqlValue value)
    {
        switch (value.Type)
        {
            case SqlType.Integer:
                return value;
            case SqlType.Real:
            {
                double d = value.AsReal;
                long i = (long)d;
                if (d == i && !double.IsNaN(d) && !double.IsInfinity(d))
                    return SqlValue.FromInteger(i);
                return value;
            }
            case SqlType.Text:
                return TryCoerceTextToNumeric(value.AsText, preferInteger: false);
            case SqlType.Blob:
                return value;
            default:
                return value;
        }
    }

    /// <summary>TEXT affinity: convert numbers to text representation.</summary>
    private static SqlValue ApplyText(SqlValue value)
    {
        switch (value.Type)
        {
            case SqlType.Text:
                return value;
            case SqlType.Integer:
                return SqlValue.FromText(value.AsInteger.ToString(CultureInfo.InvariantCulture));
            case SqlType.Real:
                return SqlValue.FromText(FormatReal(value.AsReal));
            case SqlType.Blob:
                return value;
            default:
                return value;
        }
    }

    private static SqlValue TryCoerceTextToNumeric(string text, bool preferInteger)
    {
        if (!LooksLikeNumber(text)) return SqlValue.FromText(text);
        var trimmed = text.Trim();
        if (TryParseInteger(trimmed, out var i))
        {
            return SqlValue.FromInteger(i);
        }
        if (TryParseReal(trimmed, out var d))
        {
            if (preferInteger)
            {
                long li = (long)d;
                if (d == li && !double.IsNaN(d) && !double.IsInfinity(d))
                    return SqlValue.FromInteger(li);
            }
            else
            {
                if (IsIntegerFormatted(trimmed) && long.TryParse(trimmed, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out var exact))
                    return SqlValue.FromInteger(exact);
            }
            return SqlValue.FromReal(d);
        }
        return SqlValue.FromText(text);
    }

    private static SqlValue TryCoerceTextToReal(string text)
    {
        if (!LooksLikeNumber(text)) return SqlValue.FromText(text);
        var trimmed = text.Trim();
        if (TryParseReal(trimmed, out var d))
            return SqlValue.FromReal(d);
        return SqlValue.FromText(text);
    }

    private static bool LooksLikeNumber(string text)
    {
        if (string.IsNullOrWhiteSpace(text)) return false;
        var s = text.Trim();
        if (s.Length == 0) return false;
        int i = 0;
        if (s[i] == '+' || s[i] == '-') i++;
        if (i >= s.Length) return false;
        bool hasDigit = false;
        bool hasDot = false;
        bool hasExp = false;
        while (i < s.Length)
        {
            char c = s[i];
            if (char.IsDigit(c)) { hasDigit = true; i++; continue; }
            if (c == '.' && !hasDot && !hasExp) { hasDot = true; i++; continue; }
            if ((c == 'e' || c == 'E') && !hasExp && hasDigit)
            {
                hasExp = true; i++;
                if (i < s.Length && (s[i] == '+' || s[i] == '-')) i++;
                if (i >= s.Length || !char.IsDigit(s[i])) return false;
                continue;
            }
            return false;
        }
        return hasDigit;
    }

    private static bool IsIntegerFormatted(string trimmed)
    {
        int i = 0;
        if (trimmed.Length > 0 && (trimmed[i] == '+' || trimmed[i] == '-')) i++;
        if (i >= trimmed.Length) return false;
        for (; i < trimmed.Length; i++) if (!char.IsDigit(trimmed[i])) return false;
        return true;
    }

    private static bool TryParseInteger(string trimmed, out long value)
    {
        if (IsIntegerFormatted(trimmed))
            return long.TryParse(trimmed, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out value);
        value = 0;
        return false;
    }

    private static bool TryParseReal(string trimmed, out double value)
    {
        return double.TryParse(trimmed, NumberStyles.Float, CultureInfo.InvariantCulture, out value);
    }

    private static string FormatReal(double d)
    {
        if (double.IsNaN(d) || double.IsInfinity(d)) return "0.0";
        var text = d.ToString("G15", CultureInfo.InvariantCulture);
        if (text.IndexOfAny(['.', 'E', 'e']) < 0)
        {
            if (long.TryParse(text, NumberStyles.Integer, CultureInfo.InvariantCulture, out _))
                return text + ".0";
        }
        return text;
    }
}
