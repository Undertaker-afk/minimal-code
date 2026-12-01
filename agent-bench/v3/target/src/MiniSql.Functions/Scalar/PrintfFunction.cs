using System.Globalization;
using System.Text;
using MiniSql.Core;

namespace MiniSql.Functions.Scalar;

/// <summary>
/// Implements SQLite-style printf/format with %d, %i, %s, %f, %e, %g, %x, %X, %q, %w, %%
/// and width/precision flags.
/// </summary>
internal sealed class PrintfFunction : IScalarFunction
{
    public string Name => "printf";
    public FunctionArity Arity => FunctionArity.AtLeast(1);
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        string format = args[0].AsText;
        var result = Format(format, args, 1);
        return SqlValue.FromText(result);
    }

    internal static string Format(string format, IReadOnlyList<SqlValue> args, int argOffset)
    {
        var sb = new StringBuilder(format.Length + 16);
        int argIndex = argOffset;
        for (int i = 0; i < format.Length; i++)
        {
            char c = format[i];
            if (c != '%')
            {
                sb.Append(c);
                continue;
            }

            i++;
            if (i >= format.Length) { sb.Append('%'); break; }

            // Flags
            bool leftAlign = false;
            bool plus = false;
            bool space = false;
            bool zeroPad = false;
            bool alt = false;
            bool flagsDone = false;
            while (!flagsDone && i < format.Length)
            {
                switch (format[i])
                {
                    case '-': leftAlign = true; i++; break;
                    case '+': plus = true; i++; break;
                    case ' ': space = true; i++; break;
                    case '0': zeroPad = true; i++; break;
                    case '#': alt = true; i++; break;
                    default: flagsDone = true; break;
                }
            }
            if (i >= format.Length) { sb.Append('%'); break; }

            // Width
            int width = 0;
            if (format[i] == '*')
            {
                width = argIndex < args.Count ? (int)args[argIndex++].AsInteger : 0;
                if (width < 0) { leftAlign = true; width = -width; }
                i++;
            }
            else
            {
                while (i < format.Length && char.IsDigit(format[i]))
                {
                    width = width * 10 + (format[i] - '0');
                    i++;
                }
            }
            if (i >= format.Length) { sb.Append('%'); break; }

            // Precision
            int precision = -1;
            if (format[i] == '.')
            {
                precision = 0;
                i++;
                if (i < format.Length && format[i] == '*')
                {
                    precision = argIndex < args.Count ? (int)args[argIndex++].AsInteger : 0;
                    if (precision < 0) { precision = -1; }
                    i++;
                }
                else
                {
                    while (i < format.Length && char.IsDigit(format[i]))
                    {
                        precision = precision * 10 + (format[i] - '0');
                        i++;
                    }
                }
            }
            if (i >= format.Length) { sb.Append('%'); break; }

            char spec = format[i];
            if (spec == '%')
            {
                sb.Append('%');
                continue;
            }

            SqlValue arg = argIndex < args.Count ? args[argIndex++] : SqlValue.Null;
            string formatted = FormatSpec(spec, arg, width, precision, argIndex - argOffset - 2, leftAlign, plus, space, zeroPad, alt);
            sb.Append(formatted);
        }

        return sb.ToString();
    }

    private static string FormatSpec(char spec, SqlValue arg, int width, int precision, int argIdx,
        bool leftAlign, bool plus, bool space, bool zeroPad, bool alt)
    {
        switch (spec)
        {
            case 'd':
            case 'i':
                return FormatInteger(arg, width, leftAlign, plus, space, zeroPad);
            case 's':
                return FormatString(arg.IsNull ? string.Empty : arg.AsText, width, precision, leftAlign);
            case 'f':
                return FormatFloat(arg, width, precision, leftAlign, plus, space, zeroPad);
            case 'e':
            case 'E':
                return FormatExponent(arg, width, precision, leftAlign, plus, space, zeroPad, spec == 'E');
            case 'g':
            case 'G':
                return FormatGeneral(arg, width, precision, leftAlign, plus, space, zeroPad, alt, spec == 'G');
            case 'x':
            case 'X':
                return FormatHexInt(arg, width, leftAlign, zeroPad, alt, spec == 'X');
            case 'q':
                return FormatString2(ScalarHelpers.QuoteForPrintf(arg), width, -1, false, leftAlign);
            case 'w':
                return FormatString2(ScalarHelpers.QuoteIdentifierForPrintf(arg.IsNull ? "" : arg.AsText), width, -1, false, leftAlign);
            case 'c':
                {
                    if (arg.IsNull) return Pad("", width, leftAlign, ' ');
                    if (arg.IsNumeric)
                    {
                        long code = arg.AsInteger;
                        string ch = (code >= 0 && code <= 0x10FFFF) ? char.ConvertFromUtf32((int)code) : string.Empty;
                        return Pad(ch, width, leftAlign, ' ');
                    }
                    string s = arg.AsText;
                    return Pad(s.Length > 0 ? s[..1] : string.Empty, width, leftAlign, ' ');
                }
            default:
                // Unknown spec: emit literally like SQLite does (approx) - keep %<spec>
                return "%" + spec;
        }
    }

    private static string FormatString(string s, int width, int precision, bool leftAlign)
    {
        if (precision >= 0 && s.Length > precision) s = s[..precision];
        if (s.Length >= width) return s;
        int pad = width - s.Length;
        return leftAlign ? s + new string(' ', pad) : new string(' ', pad) + s;
    }

    private static string FormatString2(string s, int width, int precision, bool leftAlign, bool zeroPad)
    {
        if (precision >= 0 && s.Length > precision) s = s[..precision];
        if (s.Length >= width) return s;
        int pad = width - s.Length;
        if (zeroPad) return new string('0', pad) + s;
        return leftAlign ? s + new string(' ', pad) : new string(' ', pad) + s;
    }

    private static string FormatInteger(SqlValue arg, int width, bool leftAlign, bool plus, bool space, bool zeroPad)
    {
        long v = arg.IsNull ? 0 : arg.AsInteger;
        string sign = v < 0 ? "-" : plus ? "+" : space ? " " : "";
        ulong abs = v < 0 ? (ulong)(-(v + 1)) + 1 : (ulong)v;
        string digits = abs.ToString(CultureInfo.InvariantCulture);
        return PadSigned(sign, digits, width, leftAlign, zeroPad);
    }

    private static string FormatHexInt(SqlValue arg, int width, bool leftAlign, bool zeroPad, bool alt, bool upper)
    {
        long v = arg.IsNull ? 0 : arg.AsInteger;
        string digits = ((ulong)v).ToString(upper ? "X" : "x", CultureInfo.InvariantCulture);
        string prefix = alt && v != 0 ? (upper ? "0X" : "0x") : "";
        return PadSigned(prefix, digits, width, leftAlign, zeroPad);
    }

    private static string FormatFloat(SqlValue arg, int width, int precision, bool leftAlign, bool plus, bool space, bool zeroPad)
    {
        double v = arg.IsNull ? 0.0 : arg.AsReal;
        if (double.IsNaN(v)) return Pad("NaN", width, leftAlign, ' ');
        if (double.IsPositiveInfinity(v)) return Pad(plus ? "+Inf" : "Inf", width, leftAlign, ' ');
        if (double.IsNegativeInfinity(v)) return Pad("-Inf", width, leftAlign, ' ');

        string sign = v < 0 || double.IsNegative(v) ? "-" : plus ? "+" : space ? " " : "";
        double abs = Math.Abs(v);
        string digits = abs.ToString("F" + precision, CultureInfo.InvariantCulture);
        return PadSigned(sign, digits, width, leftAlign, zeroPad);
    }

    private static string FormatExponent(SqlValue arg, int width, int precision, bool leftAlign, bool plus, bool space, bool zeroPad, bool upper)
    {
        double v = arg.IsNull ? 0.0 : arg.AsReal;
        if (double.IsNaN(v)) return Pad("NaN", width, leftAlign, ' ');
        if (double.IsPositiveInfinity(v)) return Pad(plus ? "+Inf" : "Inf", width, leftAlign, ' ');
        if (double.IsNegativeInfinity(v)) return Pad("-Inf", width, leftAlign, ' ');

        string sign = v < 0 || double.IsNegative(v) ? "-" : plus ? "+" : space ? " " : "";
        double abs = Math.Abs(v);
        string fmt = (upper ? "E" : "e") + precision;
        string digits = abs.ToString(fmt, CultureInfo.InvariantCulture);
        // Normalize exponent to at least 2 digits with sign
        digits = NormalizeExponent(digits, upper ? 'E' : 'e');
        return PadSigned(sign, digits, width, leftAlign, zeroPad);
    }

    private static string FormatGeneral(SqlValue arg, int width, int precision, bool leftAlign, bool plus, bool space, bool zeroPad, bool alt, bool upper)
    {
        double v = arg.IsNull ? 0.0 : arg.AsReal;
        if (double.IsNaN(v)) return Pad("NaN", width, leftAlign, ' ');
        if (double.IsPositiveInfinity(v)) return Pad(plus ? "+Inf" : "Inf", width, leftAlign, ' ');
        if (double.IsNegativeInfinity(v)) return Pad("-Inf", width, leftAlign, ' ');

        if (precision == 0) precision = 1;
        double abs = Math.Abs(v);
        int exp = abs == 0 ? 0 : (int)Math.Floor(Math.Log10(abs));
        string sign = v < 0 || double.IsNegative(v) ? "-" : plus ? "+" : space ? " " : "";

        string digits;
        bool useExp = exp < -4 || exp >= precision;
        if (useExp)
        {
            int p = Math.Max(0, precision - 1);
            string fmt = (upper ? "E" : "e") + p;
            digits = abs.ToString(fmt, CultureInfo.InvariantCulture);
            digits = NormalizeExponent(digits, upper ? 'E' : 'e');
            if (!alt) digits = TrimTrailingZerosExponent(digits, upper ? 'E' : 'e');
        }
        else
        {
            int p = Math.Max(0, precision - (exp + 1));
            digits = abs.ToString("F" + p, CultureInfo.InvariantCulture);
            if (!alt) digits = TrimTrailingZerosFloat(digits);
        }
        return PadSigned(sign, digits, width, leftAlign, zeroPad);
    }

    private static string NormalizeExponent(string s, char e)
    {
        int idx = s.IndexOf(e);
        if (idx < 0) return s;
        int signIdx = idx + 1;
        if (signIdx >= s.Length) return s;
        char expSign = s[signIdx];
        if (expSign != '+' && expSign != '-') { expSign = '+'; signIdx = idx + 1; }
        else signIdx++;
        string expDigits = s[signIdx..];
        if (expDigits.Length < 2) expDigits = expDigits.PadLeft(2, '0');
        return s[..(idx + 1)] + expSign + expDigits;
    }

    private static string TrimTrailingZerosFloat(string s)
    {
        int dot = s.IndexOf('.');
        if (dot < 0) return s;
        int end = s.Length - 1;
        while (end > dot && s[end] == '0') end--;
        if (end == dot) end--;
        return s[..(end + 1)];
    }

    private static string TrimTrailingZerosExponent(string s, char e)
    {
        int idx = s.IndexOf(e);
        if (idx < 0) return TrimTrailingZerosFloat(s);
        string mantissa = s[..idx];
        string exp = s[idx..];
        mantissa = TrimTrailingZerosFloat(mantissa);
        return mantissa + exp;
    }

    private static string Pad(string s, int width, bool leftAlign, char padChar)
    {
        if (s.Length >= width) return s;
        int pad = width - s.Length;
        return leftAlign ? s + new string(padChar, pad) : new string(padChar, pad) + s;
    }

    private static string PadSigned(string sign, string digits, int width, bool leftAlign, bool zeroPad)
    {
        string s = sign + digits;
        if (s.Length >= width) return s;
        int pad = width - s.Length;
        if (leftAlign) return s + new string(' ', pad);
        if (zeroPad) return sign + new string('0', pad) + digits;
        return new string(' ', pad) + s;
    }
}

internal sealed class FormatAliasFunction : IScalarFunction
{
    public string Name => "format";
    public FunctionArity Arity => FunctionArity.AtLeast(1);
    public bool IsDeterministic => true;
    private readonly PrintfFunction _inner = new();
    public MiniSql.Core.SqlValue Invoke(IReadOnlyList<MiniSql.Core.SqlValue> args, FunctionEvaluationContext context) => _inner.Invoke(args, context);
}
