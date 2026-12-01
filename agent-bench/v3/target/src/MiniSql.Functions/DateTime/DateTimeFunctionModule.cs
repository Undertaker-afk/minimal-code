using System.Globalization;
using MiniSql.Core;

namespace MiniSql.Functions.DateTime;

public static class DateTimeFunctionModule
{
    public static void Register(FunctionRegistry registry)
    {
        registry.RegisterScalar(new DateFunction());
        registry.RegisterScalar(new TimeFunction());
        registry.RegisterScalar(new DateTimeScalarFunction());
        registry.RegisterScalar(new JuliandayFunction());
        registry.RegisterScalar(new UnixEpochFunction());
        registry.RegisterScalar(new StrftimeFunction());
    }
}

/// <summary>
/// Represents an instant in UTC for date/time computations.
/// We track as Julian Day Number in a double for julianday fidelity, plus original kind.
/// </summary>
internal readonly struct DateTimeValue
{
    public DateTimeValue(double julianDay)
    {
        JulianDay = julianDay;
    }

    public double JulianDay { get; }

    public DateTimeOffset ToUtcDateTimeOffset()
    {
        // Julian day 2440587.5 = 1970-01-01 00:00:00 UTC
        double unixDays = JulianDay - 2440587.5;
        long ticks = (long)Math.Round(unixDays * TimeSpan.TicksPerDay);
        // DateTimeOffset ticks are since 0001-01-01
        long dtoTicks = DateTimeOffset.UnixEpoch.Ticks + ticks;
        if (dtoTicks < DateTimeOffset.MinValue.Ticks) dtoTicks = DateTimeOffset.MinValue.Ticks;
        if (dtoTicks > DateTimeOffset.MaxValue.Ticks) dtoTicks = DateTimeOffset.MaxValue.Ticks;
        return new DateTimeOffset(dtoTicks, TimeSpan.Zero);
    }

    public static DateTimeValue FromDateTimeOffset(DateTimeOffset dto)
    {
        // Normalize to UTC
        var utc = dto.ToUniversalTime();
        double days = (utc.Ticks - DateTimeOffset.UnixEpoch.Ticks) / (double)TimeSpan.TicksPerDay;
        return new DateTimeValue(2440587.5 + days);
    }

    public static DateTimeValue FromUnixSeconds(double seconds)
    {
        return new DateTimeValue(2440587.5 + seconds / 86400.0);
    }

    public double ToUnixSeconds() => (JulianDay - 2440587.5) * 86400.0;
}

internal static class DateTimeParser
{
    private static readonly string[] DateFormats =
    {
        "yyyy-MM-dd",
        "yyyy-MM-dd HH:mm",
        "yyyy-MM-dd HH:mm:ss",
        "yyyy-MM-dd HH:mm:ss.f",
        "yyyy-MM-dd HH:mm:ss.ff",
        "yyyy-MM-dd HH:mm:ss.fff",
        "yyyy-MM-ddTHH:mm",
        "yyyy-MM-ddTHH:mm:ss",
        "yyyy-MM-ddTHH:mm:ss.f",
        "yyyy-MM-ddTHH:mm:ss.ff",
        "yyyy-MM-ddTHH:mm:ss.fff",
        "yyyy-MM-ddTHH:mm:ssK",
        "yyyy-MM-ddTHH:mm:ss.fK",
        "yyyy-MM-ddTHH:mm:ss.ffK",
        "yyyy-MM-ddTHH:mm:ss.fffK",
        "yyyy-MM-dd HH:mm:ssK",
        "yyyy-MM-dd HH:mm:ss.fK",
        "yyyy-MM-dd HH:mm:ss.ffK",
        "yyyy-MM-dd HH:mm:ss.fffK",
        "HH:mm",
        "HH:mm:ss",
        "HH:mm:ss.f",
        "HH:mm:ss.ff",
        "HH:mm:ss.fff",
    };

    public static bool TryParseTimeValue(SqlValue value, FunctionEvaluationContext context, out DateTimeValue result)
    {
        result = default;
        if (value.IsNull) return false;

        if (value.Type == SqlType.Integer || value.Type == SqlType.Real)
        {
            // SQLite treats numeric time values as julian day numbers in most contexts,
            // but unixepoch() takes unix seconds. Callers handle interpretation.
            result = new DateTimeValue(value.AsReal);
            return true;
        }

        string text = value.AsText.Trim();
        if (text.Length == 0) return false;

        // now / current date/time keywords
        if (string.Equals(text, "now", StringComparison.OrdinalIgnoreCase))
        {
            result = DateTimeValue.FromDateTimeOffset(DateTimeOffset.FromUnixTimeMilliseconds(context.Clock.NowMillis));
            return true;
        }

        // ISO-8601 like formats
        if (DateTimeOffset.TryParseExact(text, DateFormats, CultureInfo.InvariantCulture,
                DateTimeStyles.AllowWhiteSpaces | DateTimeStyles.AssumeUniversal, out var dto))
        {
            result = DateTimeValue.FromDateTimeOffset(dto);
            return true;
        }

        if (DateTimeOffset.TryParse(text, CultureInfo.InvariantCulture,
                DateTimeStyles.AllowWhiteSpaces | DateTimeStyles.AssumeUniversal, out dto))
        {
            result = DateTimeValue.FromDateTimeOffset(dto);
            return true;
        }

        // Try as julian day number
        if (double.TryParse(text, NumberStyles.Float, CultureInfo.InvariantCulture, out var jd))
        {
            result = new DateTimeValue(jd);
            return true;
        }

        return false;
    }

    public static bool TryParseUnixEpoch(SqlValue value, out DateTimeValue result)
    {
        result = default;
        if (value.IsNull) return false;
        if (value.Type == SqlType.Integer || value.Type == SqlType.Real)
        {
            result = DateTimeValue.FromUnixSeconds(value.AsReal);
            return true;
        }
        string text = value.AsText.Trim();
        if (double.TryParse(text, NumberStyles.Float, CultureInfo.InvariantCulture, out var sec))
        {
            result = DateTimeValue.FromUnixSeconds(sec);
            return true;
        }
        return false;
    }

    public static DateTimeValue ApplyModifiers(DateTimeValue value, IReadOnlyList<SqlValue> args, int startIndex, out bool ok)
    {
        ok = true;
        var current = value.ToUtcDateTimeOffset();
        TimeSpan offset = TimeSpan.Zero;
        bool localtime = false;
        bool utc = false;

        for (int i = startIndex; i < args.Count; i++)
        {
            if (args[i].IsNull) { ok = false; return value; }
            string mod = args[i].AsText.Trim();
            if (mod.Length == 0) { ok = false; return value; }

            if (string.Equals(mod, "localtime", StringComparison.OrdinalIgnoreCase))
            {
                localtime = true;
                utc = false;
                continue;
            }
            if (string.Equals(mod, "utc", StringComparison.OrdinalIgnoreCase))
            {
                utc = true;
                localtime = false;
                continue;
            }
            if (string.Equals(mod, "unixepoch", StringComparison.OrdinalIgnoreCase))
            {
                // interpret current as unix seconds (used in datetime/unixepoch contexts)
                current = DateTimeOffset.FromUnixTimeMilliseconds((long)Math.Round((DateTimeValue.FromDateTimeOffset(current).JulianDay - 2440587.5) * 86400000.0));
                // Actually easier: re-interpret raw julian as unix seconds - caller should handle. 
                // Here we assume the stored DateTimeValue already represents the instant; unixepoch modifier is a no-op in our flow when parsing was done correctly.
                continue;
            }
            if (string.Equals(mod, "julianday", StringComparison.OrdinalIgnoreCase))
            {
                continue;
            }
            if (string.Equals(mod, "auto", StringComparison.OrdinalIgnoreCase))
            {
                continue;
            }
            if (string.Equals(mod, "subsec", StringComparison.OrdinalIgnoreCase) || string.Equals(mod, "subsecond", StringComparison.OrdinalIgnoreCase))
            {
                continue; // we preserve subsecond precision by default
            }
            if (string.Equals(mod, "start of month", StringComparison.OrdinalIgnoreCase))
            {
                current = new DateTimeOffset(current.Year, current.Month, 1, 0, 0, 0, TimeSpan.Zero);
                continue;
            }
            if (string.Equals(mod, "start of year", StringComparison.OrdinalIgnoreCase))
            {
                current = new DateTimeOffset(current.Year, 1, 1, 0, 0, 0, TimeSpan.Zero);
                continue;
            }
            if (string.Equals(mod, "start of day", StringComparison.OrdinalIgnoreCase))
            {
                current = new DateTimeOffset(current.Year, current.Month, current.Day, 0, 0, 0, TimeSpan.Zero);
                continue;
            }
            if (mod.StartsWith("start of ", StringComparison.OrdinalIgnoreCase))
            {
                ok = false; return value;
            }
            if (mod.StartsWith("weekday ", StringComparison.OrdinalIgnoreCase))
            {
                if (!int.TryParse(mod.Substring(8).Trim(), NumberStyles.Integer, CultureInfo.InvariantCulture, out int targetWd) || targetWd < 0 || targetWd > 6)
                { ok = false; return value; }
                int currentWd = (int)current.DayOfWeek; // Sunday=0
                int delta = (targetWd - currentWd + 7) % 7;
                // SQLite weekday N moves forward to next weekday N unless already that day? SQLite: "advance to next date where weekday is N"
                // SQLite semantics: if already on that weekday, it advances 0? "weekday N" moves date forward until weekday is N, where Sunday==0. If already N, no change.
                current = current.AddDays(delta);
                continue;
            }

            // +/- NNN units
            if (mod.Length > 1 && (mod[0] == '+' || mod[0] == '-'))
            {
                if (!TryApplySignedModifier(current, mod, out current))
                { ok = false; return value; }
                continue;
            }

            ok = false;
            return value;
        }

        // localtime/utc are applied via supplied offset conceptually; we have no timezone DB.
        // The spec says "localtime handled via a supplied offset" - we support "localtime" modifier
        // as a no-op shift marker and also accept "+HH:MM" style offsets as modifiers.
        // For testability with FixedClock, "now" is UTC; localtime without explicit offset keeps UTC.
        if (localtime)
        {
            // Apply system local offset? Spec says "handled via a supplied offset" - we interpret
            // localtime as converting to local representation but since we only have UTC DateTimeOffset
            // and no offset arg, we keep UTC. A supplied offset can be passed as modifier "+HH:MM".
            // No-op here keeps determinism.
        }
        if (utc)
        {
            // ensure UTC
            current = current.ToUniversalTime();
        }

        return DateTimeValue.FromDateTimeOffset(current);
    }

    private static bool TryApplySignedModifier(DateTimeOffset current, string mod, out DateTimeOffset result)
    {
        result = current;
        // formats: "+1 day", "-3 hours", "+1.5 hours", "+HH:MM", "+HH:MM:SS"
        string s = mod.Trim();
        char signChar = s[0];
        int sign = signChar == '-' ? -1 : 1;
        string rest = s.Substring(1).Trim();
        if (rest.Length == 0) return false;

        // HH:MM or HH:MM:SS offset
        if (rest.Contains(':') && !rest.Contains(' '))
        {
            var parts = rest.Split(':');
            if (parts.Length >= 2 &&
                int.TryParse(parts[0], NumberStyles.Integer, CultureInfo.InvariantCulture, out int hh) &&
                int.TryParse(parts[1], NumberStyles.Integer, CultureInfo.InvariantCulture, out int mm))
            {
                int ss = 0;
                if (parts.Length >= 3) int.TryParse(parts[2], NumberStyles.Integer, CultureInfo.InvariantCulture, out ss);
                var ts = new TimeSpan(hh, mm, ss);
                result = current.Add(sign == -1 ? ts.Negate() : ts);
                return true;
            }
        }

        // split number and unit
        int i = 0;
        while (i < rest.Length && (char.IsDigit(rest[i]) || rest[i] == '.' || rest[i] == '-')) i++;
        if (i == 0) return false;
        string numStr = rest.Substring(0, i);
        string unit = rest.Substring(i).Trim().ToLowerInvariant();
        if (!double.TryParse(numStr, NumberStyles.Float, CultureInfo.InvariantCulture, out double amount))
            return false;
        amount *= sign;

        // normalize unit
        if (unit.EndsWith('s') && unit != "seconds" && unit != "secs" && unit != "second" && unit != "sec") { /* maybe plural */ }

        switch (unit)
        {
            case "day":
            case "days":
                result = current.AddDays(amount);
                return true;
            case "hour":
            case "hours":
                result = current.AddHours(amount);
                return true;
            case "minute":
            case "minutes":
                result = current.AddMinutes(amount);
                return true;
            case "second":
            case "seconds":
            case "sec":
            case "secs":
                result = current.AddSeconds(amount);
                return true;
            case "month":
            case "months":
                result = AddMonths(current, amount);
                return true;
            case "year":
            case "years":
                result = AddYears(current, amount);
                return true;
            default:
                return false;
        }
    }

    private static DateTimeOffset AddMonths(DateTimeOffset dt, double months)
    {
        int wholeMonths = (int)Math.Truncate(months);
        double frac = months - wholeMonths;
        dt = dt.AddMonths(wholeMonths);
        if (frac != 0)
        {
            // approximate fractional month as 30 days? SQLite uses calendar months for integer part;
            // fractional months are unusual. Use 30-day approximation for fraction.
            dt = dt.AddDays(frac * 30.0);
        }
        return dt;
    }

    private static DateTimeOffset AddYears(DateTimeOffset dt, double years)
    {
        int wholeYears = (int)Math.Truncate(years);
        double frac = years - wholeYears;
        dt = dt.AddYears(wholeYears);
        if (frac != 0)
        {
            dt = dt.AddDays(frac * 365.0);
        }
        return dt;
    }

    public static string FormatDate(DateTimeValue v)
    {
        var dto = v.ToUtcDateTimeOffset();
        return dto.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture);
    }

    public static string FormatTime(DateTimeValue v)
    {
        var dto = v.ToUtcDateTimeOffset();
        return dto.ToString("HH:mm:ss", CultureInfo.InvariantCulture);
    }

    public static string FormatDateTime(DateTimeValue v)
    {
        var dto = v.ToUtcDateTimeOffset();
        return dto.ToString("yyyy-MM-dd HH:mm:ss", CultureInfo.InvariantCulture);
    }
}

internal abstract class DateTimeBaseFunction : IScalarFunction
{
    public abstract string Name { get; }
    public FunctionArity Arity => FunctionArity.AtLeast(1);
    public bool IsDeterministic => false; // because of 'now'; conservative

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args.Count == 0) return SqlValue.Null;
        if (!TryEvaluate(args, context, out var dtv)) return SqlValue.Null;
        return FormatResult(dtv);
    }

    protected abstract SqlValue FormatResult(DateTimeValue value);

    internal static bool TryEvaluate(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context, out DateTimeValue result)
    {
        result = default;
        if (args.Count == 0) return false;
        SqlValue timeArg = args[0];
        int modStart = 1;

        // Special case: unixepoch(time-value, ...) - first arg is unix seconds
        // but this is handled by UnixEpochFunction overriding.
        if (timeArg.IsNull) return false;

        if (!DateTimeParser.TryParseTimeValue(timeArg, context, out var dtv))
            return false;

        dtv = DateTimeParser.ApplyModifiers(dtv, args, modStart, out bool ok);
        if (!ok) return false;
        result = dtv;
        return true;
    }
}

internal sealed class DateFunction : DateTimeBaseFunction
{
    public override string Name => "date";
    protected override SqlValue FormatResult(DateTimeValue value) => SqlValue.FromText(DateTimeParser.FormatDate(value));
}

internal sealed class TimeFunction : DateTimeBaseFunction
{
    public override string Name => "time";
    protected override SqlValue FormatResult(DateTimeValue value) => SqlValue.FromText(DateTimeParser.FormatTime(value));
}

internal sealed class DateTimeScalarFunction : DateTimeBaseFunction
{
    public override string Name => "datetime";
    protected override SqlValue FormatResult(DateTimeValue value) => SqlValue.FromText(DateTimeParser.FormatDateTime(value));
}

internal sealed class JuliandayFunction : IScalarFunction
{
    public string Name => "julianday";
    public FunctionArity Arity => FunctionArity.AtLeast(1);
    public bool IsDeterministic => false;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (!DateTimeBaseFunction.TryEvaluate(args, context, out var dtv)) return SqlValue.Null;
        return SqlValue.FromReal(dtv.JulianDay);
    }
}

internal sealed class UnixEpochFunction : IScalarFunction
{
    public string Name => "unixepoch";
    public FunctionArity Arity => FunctionArity.AtLeast(1);
    public bool IsDeterministic => false;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args.Count == 0 || args[0].IsNull) return SqlValue.Null;

        DateTimeValue dtv;
        // unixepoch takes a time-value; if it's numeric, SQLite interprets as julian day by default
        // but unixepoch('now') etc. We parse as time value then return unix seconds.
        // Also common pattern unixepoch(time) where time is a datetime string.
        if (!DateTimeParser.TryParseTimeValue(args[0], context, out dtv))
        {
            // try unix seconds directly
            if (!DateTimeParser.TryParseUnixEpoch(args[0], out dtv)) return SqlValue.Null;
        }

        dtv = DateTimeParser.ApplyModifiers(dtv, args, 1, out bool ok);
        if (!ok) return SqlValue.Null;
        double sec = dtv.ToUnixSeconds();
        // Return integer when it's a whole number
        long rounded = (long)Math.Truncate(sec);
        if (Math.Abs(sec - rounded) < 1e-9) return SqlValue.FromInteger(rounded);
        return SqlValue.FromReal(sec);
    }
}

internal sealed class StrftimeFunction : IScalarFunction
{
    public string Name => "strftime";
    public FunctionArity Arity => FunctionArity.AtLeast(2);
    public bool IsDeterministic => false;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        string format = args[0].AsText;

        // Build args list for time evaluation: time-value is args[1], modifiers args[2..]
        var timeArgs = new List<SqlValue> { args[1] };
        for (int i = 2; i < args.Count; i++) timeArgs.Add(args[i]);
        if (!DateTimeBaseFunction.TryEvaluate(timeArgs, context, out var dtv)) return SqlValue.Null;

        if (format == "%J") return SqlValue.FromReal(dtv.JulianDay);
        if (format == "%s")
        {
            double sec = dtv.ToUnixSeconds();
            long rounded = (long)Math.Truncate(sec);
            if (Math.Abs(sec - rounded) < 1e-9) return SqlValue.FromInteger(rounded);
            return SqlValue.FromReal(sec);
        }

        var dto = dtv.ToUtcDateTimeOffset();
        return SqlValue.FromText(FormatStrftime(format, dto, dtv));
    }

    private static string FormatStrftime(string format, DateTimeOffset dto, DateTimeValue dtv)
    {
        var sb = new System.Text.StringBuilder(format.Length + 16);
        for (int i = 0; i < format.Length; i++)
        {
            char c = format[i];
            if (c != '%' || i + 1 >= format.Length)
            {
                sb.Append(c);
                continue;
            }
            i++;
            char spec = format[i];
            switch (spec)
            {
                case 'd': sb.Append(dto.ToString("dd", CultureInfo.InvariantCulture)); break;
                case 'e': sb.Append(dto.Day.ToString(CultureInfo.InvariantCulture).PadLeft(2, ' ')); break;
                case 'f': sb.Append(dto.ToString("ss.fff", CultureInfo.InvariantCulture)); break;
                case 'F': sb.Append(dto.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture)); break;
                case 'G': sb.Append(IsoYear(dto).ToString("0000", CultureInfo.InvariantCulture)); break;
                case 'g': sb.Append((IsoYear(dto) % 100).ToString("00", CultureInfo.InvariantCulture)); break;
                case 'H': sb.Append(dto.ToString("HH", CultureInfo.InvariantCulture)); break;
                case 'I': sb.Append(dto.ToString("hh", CultureInfo.InvariantCulture)); break;
                case 'j': sb.Append(dto.DayOfYear.ToString("000", CultureInfo.InvariantCulture)); break;
                case 'J': sb.Append(dtv.JulianDay.ToString(CultureInfo.InvariantCulture)); break;
                case 'k': sb.Append(dto.Hour.ToString(CultureInfo.InvariantCulture).PadLeft(2, ' ')); break;
                case 'l': sb.Append(((dto.Hour + 11) % 12 + 1).ToString(CultureInfo.InvariantCulture).PadLeft(2, ' ')); break;
                case 'm': sb.Append(dto.ToString("MM", CultureInfo.InvariantCulture)); break;
                case 'M': sb.Append(dto.ToString("mm", CultureInfo.InvariantCulture)); break;
                case 'p': sb.Append(dto.Hour < 12 ? "AM" : "PM"); break;
                case 'P': sb.Append(dto.Hour < 12 ? "am" : "pm"); break;
                case 'R': sb.Append(dto.ToString("HH:mm", CultureInfo.InvariantCulture)); break;
                case 's':
                    {
                        double sec = dtv.ToUnixSeconds();
                        sb.Append(((long)Math.Truncate(sec)).ToString(CultureInfo.InvariantCulture));
                        break;
                    }
                case 'S': sb.Append(dto.ToString("ss", CultureInfo.InvariantCulture)); break;
                case 'T': sb.Append(dto.ToString("HH:mm:ss", CultureInfo.InvariantCulture)); break;
                case 'u': sb.Append(((int)dto.DayOfWeek == 0 ? 7 : (int)dto.DayOfWeek).ToString(CultureInfo.InvariantCulture)); break;
                case 'U': sb.Append((WeekOfYearSunday(dto) / 7).ToString("00", CultureInfo.InvariantCulture)); break;
                case 'V': sb.Append(IsoWeek(dto).ToString("00", CultureInfo.InvariantCulture)); break;
                case 'w': sb.Append(((int)dto.DayOfWeek).ToString(CultureInfo.InvariantCulture)); break;
                case 'W': sb.Append((WeekOfYearMonday(dto) / 7).ToString("00", CultureInfo.InvariantCulture)); break;
                case 'Y': sb.Append(dto.ToString("yyyy", CultureInfo.InvariantCulture)); break;
                case '%': sb.Append('%'); break;
                default: sb.Append('%').Append(spec); break;
            }
        }
        return sb.ToString();
    }

    private static int IsoYear(DateTimeOffset dto)
    {
        int day = (int)dto.DayOfWeek;
        if (day == 0) day = 7;
        var thu = dto.AddDays(4 - day);
        return thu.Year;
    }

    private static int IsoWeek(DateTimeOffset dto)
    {
        int day = (int)dto.DayOfWeek;
        if (day == 0) day = 7;
        var thu = dto.AddDays(4 - day);
        int isoYear = thu.Year;
        var jan1 = new DateTimeOffset(isoYear, 1, 1, 0, 0, 0, TimeSpan.Zero);
        return (thu.DayOfYear - jan1.DayOfYear) / 7 + 1;
    }

    private static int WeekOfYearSunday(DateTimeOffset dto)
    {
        int dayOfYear = dto.DayOfYear - 1; // 0-based
        int wday = (int)dto.DayOfWeek; // 0=sunday
        return dayOfYear - wday + 7; // approximation matching strftime %U style day-count
    }

    private static int WeekOfYearMonday(DateTimeOffset dto)
    {
        int dayOfYear = dto.DayOfYear - 1;
        int wday = ((int)dto.DayOfWeek + 6) % 7; // 0=monday
        return dayOfYear - wday + 7;
    }
}
