using System.Globalization;
using System.Text;

namespace MiniSql.Core;

/// <summary>
/// An immutable SQL value: NULL, 64-bit integer, double, UTF-8 text or blob.
/// Comparison follows SQLite ordering: NULL &lt; numbers &lt; text &lt; blob.
/// </summary>
public readonly struct SqlValue : IEquatable<SqlValue>, IComparable<SqlValue>
{
    private readonly long _int;
    private readonly double _real;
    private readonly object? _ref;

    public SqlType Type { get; }

    private SqlValue(SqlType type, long i, double r, object? o)
    {
        Type = type; _int = i; _real = r; _ref = o;
    }

    public static readonly SqlValue Null = default;

    public static SqlValue FromInteger(long v) => new(SqlType.Integer, v, 0, null);
    public static SqlValue FromReal(double v) => new(SqlType.Real, 0, v, null);
    public static SqlValue FromText(string v) => new(SqlType.Text, 0, 0, v ?? throw new ArgumentNullException(nameof(v)));
    public static SqlValue FromBlob(byte[] v) => new(SqlType.Blob, 0, 0, (byte[])(v ?? throw new ArgumentNullException(nameof(v))).Clone());
    public static SqlValue FromBool(bool v) => FromInteger(v ? 1 : 0);

    public bool IsNull => Type == SqlType.Null;
    public bool IsNumeric => Type is SqlType.Integer or SqlType.Real;

    public long AsInteger => Type switch
    {
        SqlType.Integer => _int,
        SqlType.Real => (long)_real,
        SqlType.Text => long.TryParse((string)_ref!, NumberStyles.Integer, CultureInfo.InvariantCulture, out var l) ? l
            : double.TryParse((string)_ref!, NumberStyles.Float, CultureInfo.InvariantCulture, out var d) ? (long)d : 0,
        _ => 0,
    };

    public double AsReal => Type switch
    {
        SqlType.Integer => _int,
        SqlType.Real => _real,
        SqlType.Text => double.TryParse((string)_ref!, NumberStyles.Float, CultureInfo.InvariantCulture, out var d) ? d : 0.0,
        _ => 0.0,
    };

    public string AsText => Type switch
    {
        SqlType.Null => "",
        SqlType.Integer => _int.ToString(CultureInfo.InvariantCulture),
        SqlType.Real => FormatReal(_real),
        SqlType.Text => (string)_ref!,
        SqlType.Blob => Encoding.UTF8.GetString((byte[])_ref!),
        _ => "",
    };

    public ReadOnlySpan<byte> AsBlob => Type switch
    {
        SqlType.Blob => (byte[])_ref!,
        SqlType.Null => ReadOnlySpan<byte>.Empty,
        _ => Encoding.UTF8.GetBytes(AsText),
    };

    /// <summary>SQL truthiness: NULL is unknown (null), zero is false, everything else numeric-converted.</summary>
    public bool? AsTruth => Type == SqlType.Null ? null : AsReal != 0.0;

    public static string FormatReal(double d)
    {
        if (double.IsPositiveInfinity(d)) return "Inf";
        if (double.IsNegativeInfinity(d)) return "-Inf";
        if (double.IsNaN(d)) return "NaN";
        var s = d.ToString("R", CultureInfo.InvariantCulture);
        return s.Contains('.') || s.Contains('E') ? s : s + ".0";
    }

    private static int ClassRank(SqlType t) => t switch
    {
        SqlType.Null => 0,
        SqlType.Integer or SqlType.Real => 1,
        SqlType.Text => 2,
        _ => 3,
    };

    public int CompareTo(SqlValue other) => Compare(this, other, StringComparer.Ordinal);

    /// <summary>Total ordering used for sorting and index keys.</summary>
    public static int Compare(SqlValue a, SqlValue b, StringComparer textComparer)
    {
        int ra = ClassRank(a.Type), rb = ClassRank(b.Type);
        if (ra != rb) return ra.CompareTo(rb);
        switch (ra)
        {
            case 0: return 0;
            case 1:
                if (a.Type == SqlType.Integer && b.Type == SqlType.Integer) return a._int.CompareTo(b._int);
                return a.AsReal.CompareTo(b.AsReal);
            case 2: return Math.Sign(textComparer.Compare((string)a._ref!, (string)b._ref!));
            default: return ((byte[])a._ref!).AsSpan().SequenceCompareTo((byte[])b._ref!);
        }
    }

    public bool Equals(SqlValue other) => Type == other.Type
        ? CompareTo(other) == 0
        : IsNumeric && other.IsNumeric && AsReal == other.AsReal;

    public override bool Equals(object? obj) => obj is SqlValue v && Equals(v);

    public override int GetHashCode() => Type switch
    {
        SqlType.Null => 0,
        SqlType.Integer => _int.GetHashCode(),
        SqlType.Real => _real == Math.Floor(_real) && Math.Abs(_real) < 9.2e18 ? ((long)_real).GetHashCode() : _real.GetHashCode(),
        SqlType.Text => StringComparer.Ordinal.GetHashCode((string)_ref!),
        _ => ((byte[])_ref!).Length,
    };

    public static bool operator ==(SqlValue a, SqlValue b) => a.Equals(b);
    public static bool operator !=(SqlValue a, SqlValue b) => !a.Equals(b);

    /// <summary>SQL literal rendering, e.g. <c>'it''s'</c>, <c>X'0A'</c>, <c>NULL</c>.</summary>
    public string ToSqlLiteral() => Type switch
    {
        SqlType.Null => "NULL",
        SqlType.Integer => _int.ToString(CultureInfo.InvariantCulture),
        SqlType.Real => FormatReal(_real),
        SqlType.Text => "'" + ((string)_ref!).Replace("'", "''") + "'",
        _ => "X'" + Convert.ToHexString((byte[])_ref!) + "'",
    };

    public override string ToString() => Type == SqlType.Null ? "NULL" : AsText;
}
