using System.Text;

namespace MiniSql.Cli;

/// <summary>
/// Represents one statement extracted from a SQL input buffer.
/// </summary>
public sealed class SqlStatement
{
    /// <summary>Creates a statement.</summary>
    public SqlStatement(string text, int startLine, int startColumn)
    {
        Text = text ?? throw new ArgumentNullException(nameof(text));
        StartLine = startLine;
        StartColumn = startColumn;
    }

    /// <summary>SQL text, excluding the trailing semicolon.</summary>
    public string Text { get; }

    /// <summary>1-based start line in the original source.</summary>
    public int StartLine { get; }

    /// <summary>1-based start column in the original source.</summary>
    public int StartColumn { get; }

    /// <inheritdoc />
    public override string ToString() => Text;
}

/// <summary>
/// Splits SQL text into executable statements while respecting quotes, comments,
/// and BEGIN...END blocks (commonly used in trigger bodies).
/// </summary>
public static class StatementSplitter
{
    /// <summary>
    /// Splits input into complete statements. If <paramref name="remainder"/> is non-empty,
    /// the caller should prompt for continuation and append more input.
    /// </summary>
    public static IReadOnlyList<SqlStatement> Split(string input, out string remainder)
    {
        ArgumentNullException.ThrowIfNull(input);
        var statements = new List<SqlStatement>();
        var current = new StringBuilder();
        int line = 1;
        int col = 1;
        int stmtLine = 1;
        int stmtCol = 1;
        bool hasContent = false;

        bool inSingle = false;
        bool inDouble = false;
        bool inBacktick = false;
        bool inBracket = false;
        bool inLineComment = false;
        bool inBlockComment = false;
        int beginDepth = 0;

        for (int i = 0; i < input.Length; i++)
        {
            char c = input[i];
            char next = i + 1 < input.Length ? input[i + 1] : '\0';

            if (inLineComment)
            {
                current.Append(c);
                if (c == '\n')
                {
                    inLineComment = false;
                }

                Advance(c, ref line, ref col);
                continue;
            }

            if (inBlockComment)
            {
                current.Append(c);
                if (c == '*' && next == '/')
                {
                    current.Append(next);
                    i++;
                    Advance('*', ref line, ref col);
                    Advance('/', ref line, ref col);
                    inBlockComment = false;
                    continue;
                }

                Advance(c, ref line, ref col);
                continue;
            }

            if (inSingle)
            {
                current.Append(c);
                if (c == '\'' && next == '\'')
                {
                    current.Append(next);
                    i++;
                    Advance('\'', ref line, ref col);
                    Advance('\'', ref line, ref col);
                    continue;
                }

                if (c == '\'')
                {
                    inSingle = false;
                }

                Advance(c, ref line, ref col);
                continue;
            }

            if (inDouble)
            {
                current.Append(c);
                if (c == '"' && next == '"')
                {
                    current.Append(next);
                    i++;
                    Advance('"', ref line, ref col);
                    Advance('"', ref line, ref col);
                    continue;
                }

                if (c == '"')
                {
                    inDouble = false;
                }

                Advance(c, ref line, ref col);
                continue;
            }

            if (inBacktick)
            {
                current.Append(c);
                if (c == '`' && next == '`')
                {
                    current.Append(next);
                    i++;
                    Advance('`', ref line, ref col);
                    Advance('`', ref line, ref col);
                    continue;
                }

                if (c == '`')
                {
                    inBacktick = false;
                }

                Advance(c, ref line, ref col);
                continue;
            }

            if (inBracket)
            {
                current.Append(c);
                if (c == ']')
                {
                    inBracket = false;
                }

                Advance(c, ref line, ref col);
                continue;
            }

            if (c == '-' && next == '-')
            {
                EnsureStatementStart(ref hasContent, current, line, col, ref stmtLine, ref stmtCol);
                current.Append(c);
                current.Append(next);
                i++;
                Advance('-', ref line, ref col);
                Advance('-', ref line, ref col);
                inLineComment = true;
                continue;
            }

            if (c == '/' && next == '*')
            {
                EnsureStatementStart(ref hasContent, current, line, col, ref stmtLine, ref stmtCol);
                current.Append(c);
                current.Append(next);
                i++;
                Advance('/', ref line, ref col);
                Advance('*', ref line, ref col);
                inBlockComment = true;
                continue;
            }

            if (c == '\'')
            {
                EnsureStatementStart(ref hasContent, current, line, col, ref stmtLine, ref stmtCol);
                current.Append(c);
                inSingle = true;
                Advance(c, ref line, ref col);
                continue;
            }

            if (c == '"')
            {
                EnsureStatementStart(ref hasContent, current, line, col, ref stmtLine, ref stmtCol);
                current.Append(c);
                inDouble = true;
                Advance(c, ref line, ref col);
                continue;
            }

            if (c == '`')
            {
                EnsureStatementStart(ref hasContent, current, line, col, ref stmtLine, ref stmtCol);
                current.Append(c);
                inBacktick = true;
                Advance(c, ref line, ref col);
                continue;
            }

            if (c == '[')
            {
                EnsureStatementStart(ref hasContent, current, line, col, ref stmtLine, ref stmtCol);
                current.Append(c);
                inBracket = true;
                Advance(c, ref line, ref col);
                continue;
            }

            if (IsWordStart(c))
            {
                EnsureStatementStart(ref hasContent, current, line, col, ref stmtLine, ref stmtCol);
                int start = i;
                while (i < input.Length && IsWordChar(input[i]))
                {
                    i++;
                }

                var word = input[start..i];
                current.Append(word);
                for (int k = 0; k < word.Length; k++)
                {
                    Advance(word[k], ref line, ref col);
                }

                if (word.Equals("BEGIN", StringComparison.OrdinalIgnoreCase))
                {
                    beginDepth++;
                }
                else if (word.Equals("END", StringComparison.OrdinalIgnoreCase) && beginDepth > 0)
                {
                    beginDepth--;
                }

                i--; // outer loop increments
                continue;
            }

            if (c == ';' && beginDepth == 0)
            {
                var text = current.ToString().Trim();
                if (text.Length > 0)
                {
                    statements.Add(new SqlStatement(text, stmtLine, stmtCol));
                }

                current.Clear();
                hasContent = false;
                Advance(c, ref line, ref col);
                continue;
            }

            if (!hasContent && char.IsWhiteSpace(c))
            {
                Advance(c, ref line, ref col);
                continue;
            }

            EnsureStatementStart(ref hasContent, current, line, col, ref stmtLine, ref stmtCol);
            current.Append(c);
            Advance(c, ref line, ref col);
        }

        remainder = current.ToString();
        if (string.IsNullOrWhiteSpace(remainder))
        {
            remainder = string.Empty;
        }

        return statements;
    }

    /// <summary>
    /// Returns true when the input has an unfinished statement/construct that requires continuation.
    /// </summary>
    public static bool NeedsContinuation(string input)
    {
        Split(input, out var remainder);
        if (!string.IsNullOrWhiteSpace(remainder))
        {
            return true;
        }

        // Unclosed quote/comment should also continue. Split returns remainder for content; detect unclosed constructs explicitly.
        return HasUnclosedConstruct(input);
    }

    private static bool HasUnclosedConstruct(string input)
    {
        bool inSingle = false;
        bool inDouble = false;
        bool inBacktick = false;
        bool inBracket = false;
        bool inLineComment = false;
        bool inBlockComment = false;
        for (int i = 0; i < input.Length; i++)
        {
            char c = input[i];
            char next = i + 1 < input.Length ? input[i + 1] : '\0';
            if (inLineComment)
            {
                if (c == '\n') inLineComment = false;
                continue;
            }

            if (inBlockComment)
            {
                if (c == '*' && next == '/')
                {
                    inBlockComment = false;
                    i++;
                }

                continue;
            }

            if (inSingle)
            {
                if (c == '\'' && next == '\'') { i++; continue; }
                if (c == '\'') inSingle = false;
                continue;
            }

            if (inDouble)
            {
                if (c == '"' && next == '"') { i++; continue; }
                if (c == '"') inDouble = false;
                continue;
            }

            if (inBacktick)
            {
                if (c == '`' && next == '`') { i++; continue; }
                if (c == '`') inBacktick = false;
                continue;
            }

            if (inBracket)
            {
                if (c == ']') inBracket = false;
                continue;
            }

            if (c == '-' && next == '-') { inLineComment = true; i++; continue; }
            if (c == '/' && next == '*') { inBlockComment = true; i++; continue; }
            if (c == '\'') { inSingle = true; continue; }
            if (c == '"') { inDouble = true; continue; }
            if (c == '`') { inBacktick = true; continue; }
            if (c == '[') { inBracket = true; continue; }
        }

        var hasUnterminated = inSingle || inDouble || inBacktick || inBracket || inBlockComment;
        return hasUnterminated;
    }

    private static void EnsureStatementStart(ref bool hasContent, StringBuilder current, int line, int col, ref int stmtLine, ref int stmtCol)
    {
        if (!hasContent)
        {
            hasContent = true;
            stmtLine = line;
            stmtCol = col;
            // current should be empty or whitespace-only; keep as-is because we may have accumulated nothing meaningful.
            if (current.Length > 0 && string.IsNullOrWhiteSpace(current.ToString()))
            {
                current.Clear();
            }
        }
    }

    private static bool IsWordStart(char c) => char.IsLetter(c) || c == '_';
    private static bool IsWordChar(char c) => char.IsLetterOrDigit(c) || c == '_' || c == '$';

    private static void Advance(char c, ref int line, ref int col)
    {
        if (c == '\n')
        {
            line++;
            col = 1;
        }
        else
        {
            col++;
        }
    }
}
