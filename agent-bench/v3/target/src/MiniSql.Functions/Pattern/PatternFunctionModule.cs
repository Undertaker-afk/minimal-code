using MiniSql.Core;

namespace MiniSql.Functions.Pattern;

public static class PatternFunctionModule
{
    public static void Register(FunctionRegistry registry)
    {
        registry.RegisterScalar(new LikeFunction());
        registry.RegisterScalar(new GlobFunction());
    }
}

/// <summary>
/// SQL LIKE(pattern, string) - but SQL syntax is string LIKE pattern [ESCAPE esc].
/// As a function: like(pattern, str) or like(pattern, str, escape).
/// Case-insensitive for ASCII letters by default.
/// </summary>
internal sealed class LikeFunction : IScalarFunction
{
    public string Name => "like";
    public FunctionArity Arity => FunctionArity.Range(2, 3);
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull || args[1].IsNull) return SqlValue.Null;
        string pattern = args[0].AsText;
        string input = args[1].AsText;
        char? escape = null;
        if (args.Count == 3)
        {
            if (args[2].IsNull) return SqlValue.Null;
            string esc = args[2].AsText;
            if (esc.Length != 1)
                throw new DbException(DbErrorCode.Error, "ESCAPE expression must be a single character.");
            escape = esc[0];
        }
        bool match = LikeMatcher.Match(pattern, input, escape);
        return SqlValue.FromInteger(match ? 1 : 0);
    }
}

/// <summary>
/// GLOB(pattern, str) - case-sensitive, uses Unix-style wildcards * ? [...].
/// </summary>
internal sealed class GlobFunction : IScalarFunction
{
    public string Name => "glob";
    public FunctionArity Arity => FunctionArity.Exactly(2);
    public bool IsDeterministic => true;

    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull || args[1].IsNull) return SqlValue.Null;
        string pattern = args[0].AsText;
        string input = args[1].AsText;
        bool match = GlobMatcher.Match(pattern, input);
        return SqlValue.FromInteger(match ? 1 : 0);
    }
}

internal static class LikeMatcher
{
    public static bool Match(string pattern, string input, char? escape)
    {
        return MatchCore(pattern.AsSpan(), input.AsSpan(), escape);
    }

    private static bool MatchCore(ReadOnlySpan<char> pattern, ReadOnlySpan<char> input, char? escape)
    {
        int pi = 0, si = 0;
        int starPi = -1, starSi = -1;

        while (si < input.Length)
        {
            if (pi < pattern.Length)
            {
                char pc = pattern[pi];
                if (escape.HasValue && pc == escape.Value)
                {
                    pi++;
                    if (pi >= pattern.Length) return false; // trailing escape
                    pc = pattern[pi];
                    if (EqualsIgnoreAsciiCase(pc, input[si]))
                    {
                        pi++; si++;
                        continue;
                    }
                }
                else if (pc == '%')
                {
                    starPi = pi;
                    starSi = si;
                    pi++;
                    continue;
                }
                else if (pc == '_')
                {
                    pi++; si++;
                    continue;
                }
                else if (EqualsIgnoreAsciiCase(pc, input[si]))
                {
                    pi++; si++;
                    continue;
                }
            }

            if (starPi != -1)
            {
                pi = starPi + 1;
                starSi++;
                si = starSi;
                continue;
            }

            return false;
        }

        // handle trailing escape+char impossible case: if escape at end, not valid match
        if (pi < pattern.Length && escape.HasValue && pattern[pi] == escape.Value)
        {
            // escape with nothing after - pattern malformed; no match
            return false;
        }
        return pi == pattern.Length;
    }

    private static bool EqualsIgnoreAsciiCase(char a, char b)
    {
        if (a == b) return true;
        // ASCII case-insensitive
        if (a >= 'A' && a <= 'Z') a = (char)(a + 32);
        if (b >= 'A' && b <= 'Z') b = (char)(b + 32);
        return a == b;
    }
}

internal static class GlobMatcher
{
    public static bool Match(string pattern, string input)
    {
        return MatchCore(pattern.AsSpan(), input.AsSpan());
    }

    private static bool MatchCore(ReadOnlySpan<char> pattern, ReadOnlySpan<char> input)
    {
        int pi = 0, si = 0;
        int starPi = -1, starSi = -1;

        while (si < input.Length)
        {
            if (pi < pattern.Length)
            {
                char pc = pattern[pi];
                if (pc == '*')
                {
                    starPi = pi;
                    starSi = si;
                    pi++;
                    continue;
                }
                if (pc == '?')
                {
                    pi++; si++;
                    continue;
                }
                if (pc == '[')
                {
                    int consumed;
                    bool matches = MatchBracket(pattern[pi..], input[si], out consumed);
                    if (consumed > 0)
                    {
                        if (matches) { pi += consumed; si++; continue; }
                    }
                    else
                    {
                        // Unterminated bracket - treat '[' literally
                        if (pattern[pi] == input[si]) { pi++; si++; continue; }
                    }
                }
                else if (pc == input[si])
                {
                    pi++; si++;
                    continue;
                }
            }

            if (starPi != -1)
            {
                pi = starPi + 1;
                starSi++;
                si = starSi;
                continue;
            }

            return false;
        }

        while (pi < pattern.Length && pattern[pi] == '*') pi++;
        return pi == pattern.Length;
    }

    private static bool MatchBracket(ReadOnlySpan<char> pattern, char ch, out int consumed)
    {
        // pattern[0] == '['
        consumed = 0;
        if (pattern.Length < 2) return false;
        int i = 1;
        bool negate = false;
        if (i < pattern.Length && (pattern[i] == '^' || pattern[i] == '!'))
        {
            negate = true;
            i++;
        }

        bool matched = false;
        bool first = true;
        while (i < pattern.Length)
        {
            char c = pattern[i];
            if (c == ']' && !first)
            {
                consumed = i + 1;
                return negate ? !matched : matched;
            }
            first = false;

            // range or literal
            if (i + 2 < pattern.Length && pattern[i + 1] == '-' && pattern[i + 2] != ']')
            {
                char lo = c;
                char hi = pattern[i + 2];
                if (ch >= lo && ch <= hi) matched = true;
                i += 3;
            }
            else
            {
                if (ch == c) matched = true;
                i++;
            }
        }

        // unterminated
        consumed = 0;
        return false;
    }
}
