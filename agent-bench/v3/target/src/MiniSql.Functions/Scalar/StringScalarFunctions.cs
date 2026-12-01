using System.Text;
using MiniSql.Core;

namespace MiniSql.Functions.Scalar;

internal sealed class SubstrFunction : IScalarFunction
{
    public string Name => "substr";
    public FunctionArity Arity => FunctionArity.Range(2, 3);
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        var src = args[0];
        if (src.IsNull || args[1].IsNull) return SqlValue.Null;
        if (args.Count > 2 && args[2].IsNull) return SqlValue.Null;

        long start1 = args[1].AsInteger;
        long? len = args.Count > 2 ? args[2].AsInteger : null;

        if (src.Type == SqlType.Blob)
        {
            var blob = src.AsBlob.ToArray();
            var (s, l) = ScalarHelpers.ComputeSubstringRange(Encoding.Latin1.GetString(blob), start1, len);
            // For blobs, operate on bytes directly using same index semantics.
            var (bs, bl) = ComputeBlobRange(blob.Length, start1, len);
            if (bl <= 0) return SqlValue.FromBlob(Array.Empty<byte>());
            var outBlob = new byte[bl];
            Array.Copy(blob, bs, outBlob, 0, bl);
            return SqlValue.FromBlob(outBlob);
        }

        string text = src.AsText;
        var (start, length) = ScalarHelpers.ComputeSubstringRange(text, start1, len);
        if (length <= 0) return SqlValue.FromText(string.Empty);
        return SqlValue.FromText(text.Substring(start, length));
    }

    private static (int Start, int Length) ComputeBlobRange(int n, long start1, long? length)
    {
        long s = start1;
        int start0;
        if (s > 0) start0 = (int)Math.Min(s - 1, n);
        else if (s == 0) start0 = 0;
        else start0 = (int)Math.Max(0, n + s);

        if (start0 < 0) start0 = 0;
        if (start0 > n) start0 = n;
        int len;
        if (length is null) len = n - start0;
        else
        {
            long l = length.Value;
            if (l < 0)
            {
                long newStart = start0 + l;
                long newLen = -l;
                if (newStart < 0) { newLen += newStart; newStart = 0; }
                start0 = (int)newStart;
                len = (int)Math.Max(0, Math.Min(newLen, n - start0));
                return (start0, len);
            }
            len = (int)Math.Min(l, n - start0);
        }
        if (len < 0) len = 0;
        return (start0, len);
    }
}

internal sealed class TrimFunction : IScalarFunction
{
    public string Name => "trim";
    public FunctionArity Arity => FunctionArity.Range(1, 2);
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        var a = args[0];
        if (a.IsNull) return SqlValue.Null;
        if (args.Count == 1) return SqlValue.FromText(a.AsText.Trim());
        if (args[1].IsNull) return SqlValue.Null;
        var chars = args[1].AsText.ToCharArray();
        return SqlValue.FromText(a.AsText.Trim(chars));
    }
}

internal sealed class LTrimFunction : IScalarFunction
{
    public string Name => "ltrim";
    public FunctionArity Arity => FunctionArity.Range(1, 2);
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        var a = args[0];
        if (a.IsNull) return SqlValue.Null;
        if (args.Count == 1) return SqlValue.FromText(a.AsText.TrimStart());
        if (args[1].IsNull) return SqlValue.Null;
        var chars = args[1].AsText.ToCharArray();
        return SqlValue.FromText(a.AsText.TrimStart(chars));
    }
}

internal sealed class RTrimFunction : IScalarFunction
{
    public string Name => "rtrim";
    public FunctionArity Arity => FunctionArity.Range(1, 2);
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        var a = args[0];
        if (a.IsNull) return SqlValue.Null;
        if (args.Count == 1) return SqlValue.FromText(a.AsText.TrimEnd());
        if (args[1].IsNull) return SqlValue.Null;
        var chars = args[1].AsText.ToCharArray();
        return SqlValue.FromText(a.AsText.TrimEnd(chars));
    }
}

internal sealed class ReplaceFunction : IScalarFunction
{
    public string Name => "replace";
    public FunctionArity Arity => FunctionArity.Ternary;
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull || args[1].IsNull || args[2].IsNull) return SqlValue.Null;
        string src = args[0].AsText;
        string find = args[1].AsText;
        string repl = args[2].AsText;
        if (find.Length == 0) return SqlValue.FromText(src);
        return SqlValue.FromText(src.Replace(find, repl, StringComparison.Ordinal));
    }
}

internal sealed class InstrFunction : IScalarFunction
{
    public string Name => "instr";
    public FunctionArity Arity => FunctionArity.Binary;
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull || args[1].IsNull) return SqlValue.Null;
        var haystack = args[0];
        var needle = args[1];

        if (haystack.Type == SqlType.Blob || needle.Type == SqlType.Blob)
        {
            var h = haystack.Type == SqlType.Blob ? haystack.AsBlob.ToArray() : Encoding.UTF8.GetBytes(haystack.AsText);
            var n = needle.Type == SqlType.Blob ? needle.AsBlob.ToArray() : Encoding.UTF8.GetBytes(needle.AsText);
            int idx = IndexOfBytes(h, n);
            return SqlValue.FromInteger(idx < 0 ? 0 : idx + 1);
        }

        string hs = haystack.AsText;
        string nd = needle.AsText;
        int found = hs.IndexOf(nd, StringComparison.Ordinal);
        return SqlValue.FromInteger(found < 0 ? 0 : found + 1);
    }

    private static int IndexOfBytes(byte[] haystack, byte[] needle)
    {
        if (needle.Length == 0) return 0;
        for (int i = 0; i <= haystack.Length - needle.Length; i++)
        {
            bool match = true;
            for (int j = 0; j < needle.Length; j++)
            {
                if (haystack[i + j] != needle[j]) { match = false; break; }
            }
            if (match) return i;
        }
        return -1;
    }
}
