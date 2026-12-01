using System.Globalization;
using System.Text;
using MiniSql.Core;

namespace MiniSql.Functions.Scalar;

/// <summary>Common helpers for scalar function implementations.</summary>
internal static class ScalarHelpers
{
    public static DbException WrongArgCount(string name, int expected, int got) =>
        new(DbErrorCode.Error, $"wrong number of arguments to function {name}(): expected {expected}, got {got}");

    public static DbException WrongArgCountRange(string name, int min, int max, int got) =>
        new(DbErrorCode.Error, $"wrong number of arguments to function {name}(): expected {min}..{max}, got {got}");

    public static DbException ArgType(string name, string detail) =>
        new(DbErrorCode.Error, $"function {name}(): {detail}");

    /// <summary>Returns true for NULL or numeric types.</summary>
    public static bool IsNumeric(SqlValue v) => v.IsNull || v.IsNumeric;

    /// <summary>Coerce to integer with SQLite-like semantics.</summary>
    public static long ToInt(SqlValue v) => v.AsInteger;

    /// <summary>Coerce to real.</summary>
    public static double ToReal(SqlValue v) => v.AsReal;

    /// <summary>Coerce to text.</summary>
    public static string ToText(SqlValue v) => v.AsText;

    /// <summary>
    /// SQLite SUBSTR character indexing: 1-based; negative start counts from end.
    /// Returns (startIndex0, length) in 0-based char indices, clamped to input.
    /// </summary>
    public static (int Start, int Length) ComputeSubstringRange(string input, long start1, long? length)
    {
        int n = input.Length;
        if (n == 0) return (0, 0);

        long s = start1;
        int start0;
        if (s > 0)
        {
            start0 = (int)Math.Min(s - 1, n);
        }
        else if (s == 0)
        {
            start0 = 0;
        }
        else
        {
            // negative: count from right end; -1 means last char
            long fromEnd = n + s + 1; // s is negative
            start0 = (int)Math.Max(0, fromEnd);
        }

        if (start0 < 0) start0 = 0;
        if (start0 > n) start0 = n;

        int len;
        if (length is null)
        {
            len = n - start0;
        }
        else
        {
            long l = length.Value;
            if (l < 0)
            {
                // negative length: move start left by |l| and make length |l|
                long newStart = start0 + l;
                long newLen = -l;
                // adjust so we don't go below 0
                if (newStart < 0)
                {
                    newLen += newStart;
                    newStart = 0;
                }
                start0 = (int)newStart;
                len = (int)Math.Max(0, Math.Min(newLen, n - start0));
                return (start0, len);
            }
            len = (int)Math.Min(l, n - start0);
        }

        if (len < 0) len = 0;
        return (start0, len);
    }

    /// <summary>Formats a double in a stable SQL-ish way.</summary>
    public static string FormatDouble(double d) => SqlValue.FormatReal(d);

    /// <summary>Returns the SQLite-like typeof name for a value.</summary>
    public static string TypeOf(SqlValue v) => v.Type switch
    {
        SqlType.Null => "null",
        SqlType.Integer => "integer",
        SqlType.Real => "real",
        SqlType.Text => "text",
        SqlType.Blob => "blob",
        _ => "null",
    };

    /// <summary>Parse a hex string into bytes; null if invalid.</summary>
    public static byte[]? ParseHex(string hex)
    {
        if (hex.Length == 0) return Array.Empty<byte>();
        if (hex.Length % 2 != 0) return null;
        var bytes = new byte[hex.Length / 2];
        for (int i = 0; i < bytes.Length; i++)
        {
            int hi = HexNibble(hex[i * 2]);
            int lo = HexNibble(hex[i * 2 + 1]);
            if (hi < 0 || lo < 0) return null;
            bytes[i] = (byte)((hi << 4) | lo);
        }
        return bytes;
    }

    private static int HexNibble(char c)
    {
        if (c >= '0' && c <= '9') return c - '0';
        if (c >= 'a' && c <= 'f') return c - 'a' + 10;
        if (c >= 'A' && c <= 'F') return c - 'A' + 10;
        return -1;
    }

    /// <summary>SQLite quote() formatting: strings single-quoted with doubled quotes, blobs as X'..', numbers as-is, NULL as NULL.</summary>
    public static string Quote(SqlValue v) => v.Type switch
    {
        SqlType.Null => "NULL",
        SqlType.Integer => v.AsInteger.ToString(CultureInfo.InvariantCulture),
        SqlType.Real => FormatDouble(v.AsReal),
        SqlType.Text => "'" + v.AsText.Replace("'", "''") + "'",
        SqlType.Blob => "X'" + Convert.ToHexString(v.AsBlob.ToArray()) + "'",
        _ => "NULL",
    };

    /// <summary>
    /// Implements SQLite printf %q: like quote for strings but also escapes embedded NUL as-is in text form;
    /// for NULL returns "NULL". For blobs/numbers same as quote.
    /// </summary>
    public static string QuoteForPrintf(SqlValue v)
    {
        if (v.Type == SqlType.Null) return "NULL";
        if (v.Type == SqlType.Text) return "'" + v.AsText.Replace("'", "''") + "'";
        return Quote(v);
    }

    /// <summary>Escape for printf %w: double-quote identifier style, doubling embedded double quotes.</summary>
    public static string QuoteIdentifierForPrintf(string s) => "\"" + s.Replace("\"", "\"\"") + "\"";
}
