using System.Globalization;
using System.Text;
using MiniSql.Core;

namespace MiniSql.Sql;

/// <summary>
/// SQL tokenizer producing <see cref="Token"/> instances with 1-based line/column positions.
/// Supports keywords, identifiers (plain/"quoted"/[bracketed]/`backtick`), string literals with ''
/// escapes, blob literals X'..', integers/hex/reals/exponents, parameters (? ?NNN :name @name $name),
/// operators, punctuation, and -- / /* */ comments.
/// </summary>
public sealed class Tokenizer
{
    private static readonly Dictionary<string, TokenKind> Keywords = BuildKeywords();

    private readonly string _source;
    private int _offset;
    private int _line;
    private int _column;

    /// <summary>Creates a tokenizer over the given SQL source.</summary>
    public Tokenizer(string source)
    {
        _source = source ?? throw new ArgumentNullException(nameof(source));
        _offset = 0;
        _line = 1;
        _column = 1;
    }

    /// <summary>Tokenizes the entire source into a list including the final EOF token.</summary>
    public IReadOnlyList<Token> Tokenize()
    {
        var tokens = new List<Token>();
        while (true)
        {
            var t = NextToken();
            tokens.Add(t);
            if (t.Kind == TokenKind.Eof) break;
            if (t.Kind == TokenKind.Error)
                throw DbException.Syntax(t.Text, t.Span.Start.Line, t.Span.Start.Column);
        }
        return tokens;
    }

    /// <summary>Returns the next token.</summary>
    public Token NextToken()
    {
        SkipTrivia();
        if (IsAtEnd()) return MakeToken(TokenKind.Eof, string.Empty, CurrentPosition(), CurrentPosition());

        var start = CurrentPosition();
        char c = Peek();

        if (IsIdentifierStart(c)) return ScanIdentifierOrKeyword(start);
        if (char.IsDigit(c)) return ScanNumber(start);
        if (c == '\'') return ScanString(start);
        if (c == '"') return ScanQuotedIdentifier(start, '"', '"');
        if (c == '[') return ScanQuotedIdentifier(start, '[', ']');
        if (c == '`') return ScanQuotedIdentifier(start, '`', '`');
        if ((c == 'X' || c == 'x') && Peek(1) == '\'') return ScanBlob(start);
        if (c == '.' && char.IsDigit(Peek(1))) return ScanNumber(start);
        if (c == '?') return ScanQuestionParameter(start);
        if (c == ':' || c == '@' || c == '$') return ScanNamedParameter(start);

        return ScanOperatorOrPunctuation(start);
    }

    private Token ScanIdentifierOrKeyword(SourcePosition start)
    {
        int startOffset = _offset;
        Advance(); // first char
        while (!IsAtEnd() && IsIdentifierPart(Peek())) Advance();
        string text = _source[startOffset.._offset];
        string upper = text.ToUpperInvariant();
        if (Keywords.TryGetValue(upper, out var kind))
            return MakeToken(kind, upper, start, CurrentPosition());
        return MakeToken(TokenKind.Identifier, text, start, CurrentPosition());
    }

    private Token ScanNumber(SourcePosition start)
    {
        int startOffset = _offset;
        bool isHex = false;
        bool isFloat = false;

        if (Peek() == '0' && (Peek(1) == 'x' || Peek(1) == 'X'))
        {
            isHex = true;
            Advance();
            Advance();
            int digits = 0;
            while (!IsAtEnd() && IsHexDigit(Peek())) { Advance(); digits++; }
            if (digits == 0)
                return ErrorToken("invalid hexadecimal literal", start);
            // Hex integer only in SQL literal form; 0x... stays integer token.
            return MakeToken(TokenKind.Integer, _source[startOffset.._offset], start, CurrentPosition());
        }

        while (!IsAtEnd() && char.IsDigit(Peek())) Advance();

        if (!IsAtEnd() && Peek() == '.' && char.IsDigit(Peek(1)))
        {
            isFloat = true;
            Advance(); // .
            while (!IsAtEnd() && char.IsDigit(Peek())) Advance();
        }
        else if (!IsAtEnd() && Peek() == '.' && !IsIdentifierStart(Peek(1)) && Peek(1) != '.')
        {
            // trailing dot like 1. is tolerated as float in many SQL dialects; keep simple
            // but only if next isn't another dot.
            // Do not consume lone dot; leave it for dot token or range-like constructs.
        }

        if (!IsAtEnd() && (Peek() == 'e' || Peek() == 'E'))
        {
            int saveOffset = _offset;
            int saveLine = _line;
            int saveCol = _column;
            isFloat = true;
            Advance();
            if (!IsAtEnd() && (Peek() == '+' || Peek() == '-')) Advance();
            int expDigits = 0;
            while (!IsAtEnd() && char.IsDigit(Peek())) { Advance(); expDigits++; }
            if (expDigits == 0)
            {
                _offset = saveOffset; _line = saveLine; _column = saveCol;
                return ErrorToken("invalid exponent in numeric literal", start);
            }
        }

        string text = _source[startOffset.._offset];
        // A numeric literal followed immediately by identifier chars is an error in SQLite;
        // we keep it lenient only for cases we don't need. Here, produce token and let parser decide,
        // except obvious identifier continuation like 123abc which is bad.
        if (!IsAtEnd() && IsIdentifierStart(Peek()))
            return ErrorToken($"invalid numeric literal '{text}{Peek()}'", start);

        if (isHex)
            return MakeToken(TokenKind.Integer, text, start, CurrentPosition());

        return MakeToken(isFloat ? TokenKind.Float : TokenKind.Integer, text, start, CurrentPosition());
    }

    private Token ScanString(SourcePosition start)
    {
        Advance(); // opening '
        var sb = new StringBuilder();
        while (!IsAtEnd())
        {
            char c = Advance();
            if (c == '\'')
            {
                if (!IsAtEnd() && Peek() == '\'')
                {
                    sb.Append('\'');
                    Advance();
                    continue;
                }
                return MakeToken(TokenKind.String, sb.ToString(), start, CurrentPosition());
            }
            sb.Append(c);
        }
        return ErrorToken("unterminated string literal", start);
    }

    private Token ScanBlob(SourcePosition start)
    {
        Advance(); // X/x
        Advance(); // '
        int contentStart = _offset;
        while (!IsAtEnd() && Peek() != '\'')
        {
            if (!IsHexDigit(Peek()))
                return ErrorToken("invalid character in blob literal", start);
            Advance();
        }
        if (IsAtEnd()) return ErrorToken("unterminated blob literal", start);
        string hex = _source[contentStart.._offset];
        Advance(); // closing '
        if (hex.Length % 2 != 0)
            return ErrorToken("blob literal must have an even number of hex digits", start);
        return MakeToken(TokenKind.Blob, hex.ToUpperInvariant(), start, CurrentPosition());
    }

    private Token ScanQuotedIdentifier(SourcePosition start, char open, char close)
    {
        Advance(); // opening quote/bracket
        var sb = new StringBuilder();
        while (!IsAtEnd())
        {
            char c = Advance();
            if (c == close)
            {
                if (open == close && !IsAtEnd() && Peek() == close)
                {
                    sb.Append(close);
                    Advance();
                    continue;
                }
                return MakeToken(TokenKind.Identifier, sb.ToString(), start, CurrentPosition());
            }
            sb.Append(c);
        }
        return ErrorToken($"unterminated identifier", start);
    }

    private Token ScanQuestionParameter(SourcePosition start)
    {
        Advance(); // ?
        int startOffset = _offset;
        while (!IsAtEnd() && char.IsDigit(Peek())) Advance();
        string digits = _source[startOffset.._offset];
        string name = digits.Length == 0 ? "?" : "?" + digits;
        return MakeToken(TokenKind.Parameter, name, start, CurrentPosition());
    }

    private Token ScanNamedParameter(SourcePosition start)
    {
        char prefix = Advance(); // :, @, $
        int startOffset = _offset;
        while (!IsAtEnd() && IsIdentifierPart(Peek())) Advance();
        if (_offset == startOffset)
            return ErrorToken($"invalid parameter name after '{prefix}'", start);
        string name = prefix + _source[startOffset.._offset];
        return MakeToken(TokenKind.Parameter, name, start, CurrentPosition());
    }

    private Token ScanOperatorOrPunctuation(SourcePosition start)
    {
        char c = Advance();
        switch (c)
        {
            case '.': return MakeToken(TokenKind.Dot, ".", start, CurrentPosition());
            case ',': return MakeToken(TokenKind.Comma, ",", start, CurrentPosition());
            case ';': return MakeToken(TokenKind.Semicolon, ";", start, CurrentPosition());
            case '(': return MakeToken(TokenKind.LeftParen, "(", start, CurrentPosition());
            case ')': return MakeToken(TokenKind.RightParen, ")", start, CurrentPosition());
            case '+': return MakeToken(TokenKind.Plus, "+", start, CurrentPosition());
            case '-': return MakeToken(TokenKind.Minus, "-", start, CurrentPosition());
            case '*': return MakeToken(TokenKind.Star, "*", start, CurrentPosition());
            case '/': return MakeToken(TokenKind.Slash, "/", start, CurrentPosition());
            case '%': return MakeToken(TokenKind.Percent, "%", start, CurrentPosition());
            case '&': return MakeToken(TokenKind.Ampersand, "&", start, CurrentPosition());
            case '~': return MakeToken(TokenKind.Tilde, "~", start, CurrentPosition());
            case '=':
                if (Match('=')) return MakeToken(TokenKind.EqualEqual, "==", start, CurrentPosition());
                return MakeToken(TokenKind.Equal, "=", start, CurrentPosition());
            case '!':
                if (Match('=')) return MakeToken(TokenKind.NotEqual, "!=", start, CurrentPosition());
                return ErrorToken("unexpected '!'", start);
            case '<':
                if (Match('=')) return MakeToken(TokenKind.LessEqual, "<=", start, CurrentPosition());
                if (Match('<')) return MakeToken(TokenKind.ShiftLeft, "<<", start, CurrentPosition());
                if (Match('>')) return MakeToken(TokenKind.NotEqual, "<>", start, CurrentPosition());
                return MakeToken(TokenKind.Less, "<", start, CurrentPosition());
            case '>':
                if (Match('=')) return MakeToken(TokenKind.GreaterEqual, ">=", start, CurrentPosition());
                if (Match('>')) return MakeToken(TokenKind.ShiftRight, ">>", start, CurrentPosition());
                return MakeToken(TokenKind.Greater, ">", start, CurrentPosition());
            case '|':
                if (Match('|')) return MakeToken(TokenKind.Concat, "||", start, CurrentPosition());
                return MakeToken(TokenKind.Pipe, "|", start, CurrentPosition());
            default:
                return ErrorToken($"unexpected character '{c}'", start);
        }
    }

    private void SkipTrivia()
    {
        while (!IsAtEnd())
        {
            char c = Peek();
            if (char.IsWhiteSpace(c))
            {
                Advance();
                continue;
            }
            if (c == '-' && Peek(1) == '-')
            {
                Advance();
                Advance();
                while (!IsAtEnd() && Peek() != '\n') Advance();
                continue;
            }
            if (c == '/' && Peek(1) == '*')
            {
                var start = CurrentPosition();
                Advance();
                Advance();
                bool closed = false;
                while (!IsAtEnd())
                {
                    if (Peek() == '*' && Peek(1) == '/')
                    {
                        Advance();
                        Advance();
                        closed = true;
                        break;
                    }
                    Advance();
                }
                if (!closed)
                    throw DbException.Syntax("unterminated block comment", start.Line, start.Column);
                continue;
            }
            break;
        }
    }

    private bool IsAtEnd() => _offset >= _source.Length;

    private char Peek(int lookahead = 0)
    {
        int idx = _offset + lookahead;
        return idx >= 0 && idx < _source.Length ? _source[idx] : '\0';
    }

    private char Advance()
    {
        char c = _source[_offset++];
        if (c == '\n')
        {
            _line++;
            _column = 1;
        }
        else
        {
            _column++;
        }
        return c;
    }

    private bool Match(char expected)
    {
        if (IsAtEnd() || _source[_offset] != expected) return false;
        Advance();
        return true;
    }

    private SourcePosition CurrentPosition() => new(_offset, _line, _column);

    private static Token MakeToken(TokenKind kind, string text, SourcePosition start, SourcePosition end) =>
        new(kind, text, new SourceSpan(start, end));

    private static Token ErrorToken(string message, SourcePosition start) =>
        new(TokenKind.Error, message, SourceSpan.At(start));

    private static bool IsIdentifierStart(char c) => char.IsLetter(c) || c == '_';

    private static bool IsIdentifierPart(char c) => char.IsLetterOrDigit(c) || c == '_' || c == '$';

    private static bool IsHexDigit(char c) =>
        (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F');

    private static Dictionary<string, TokenKind> BuildKeywords()
    {
        return new Dictionary<string, TokenKind>(StringComparer.OrdinalIgnoreCase)
        {
            ["ADD"] = TokenKind.Add,
            ["ALL"] = TokenKind.All,
            ["ALTER"] = TokenKind.Alter,
            ["AND"] = TokenKind.And,
            ["AS"] = TokenKind.As,
            ["ASC"] = TokenKind.Asc,
            ["BEGIN"] = TokenKind.Begin,
            ["BETWEEN"] = TokenKind.Between,
            ["BY"] = TokenKind.By,
            ["CASE"] = TokenKind.Case,
            ["CAST"] = TokenKind.Cast,
            ["CHECK"] = TokenKind.Check,
            ["COLLATE"] = TokenKind.Collate,
            ["COLUMN"] = TokenKind.Column,
            ["COMMIT"] = TokenKind.Commit,
            ["CONFLICT"] = TokenKind.Conflict,
            ["CONSTRAINT"] = TokenKind.Constraint,
            ["CREATE"] = TokenKind.Create,
            ["CROSS"] = TokenKind.Cross,
            ["CURRENT"] = TokenKind.Current,
            ["DEFAULT"] = TokenKind.Default,
            ["DELETE"] = TokenKind.Delete,
            ["DESC"] = TokenKind.Desc,
            ["DISTINCT"] = TokenKind.Distinct,
            ["DO"] = TokenKind.Do,
            ["DROP"] = TokenKind.Drop,
            ["ELSE"] = TokenKind.Else,
            ["END"] = TokenKind.End,
            ["ESCAPE"] = TokenKind.Escape,
            ["EXCEPT"] = TokenKind.Except,
            ["EXCLUDE"] = TokenKind.Exclude,
            ["EXISTS"] = TokenKind.Exists,
            ["EXPLAIN"] = TokenKind.Explain,
            ["FALSE"] = TokenKind.False,
            ["FIRST"] = TokenKind.First,
            ["FOLLOWING"] = TokenKind.Following,
            ["FOR"] = TokenKind.For,
            ["FOREIGN"] = TokenKind.Foreign,
            ["FROM"] = TokenKind.From,
            ["FULL"] = TokenKind.Full,
            ["GLOB"] = TokenKind.Glob,
            ["GROUP"] = TokenKind.Group,
            ["GROUPS"] = TokenKind.Groups,
            ["HAVING"] = TokenKind.Having,
            ["IF"] = TokenKind.If,
            ["IN"] = TokenKind.In,
            ["INDEX"] = TokenKind.Index,
            ["INNER"] = TokenKind.Inner,
            ["INSERT"] = TokenKind.Insert,
            ["INTERSECT"] = TokenKind.Intersect,
            ["INTO"] = TokenKind.Into,
            ["IS"] = TokenKind.Is,
            ["ISNULL"] = TokenKind.IsNull,
            ["JOIN"] = TokenKind.Join,
            ["KEY"] = TokenKind.Key,
            ["LAST"] = TokenKind.Last,
            ["LEFT"] = TokenKind.Left,
            ["LIKE"] = TokenKind.Like,
            ["LIMIT"] = TokenKind.Limit,
            ["MATCH"] = TokenKind.Match,
            ["NATURAL"] = TokenKind.Natural,
            ["NO"] = TokenKind.No,
            ["NOT"] = TokenKind.Not,
            ["NOTNULL"] = TokenKind.NotNull,
            ["NOTHING"] = TokenKind.Nothing,
            ["NULL"] = TokenKind.Null,
            ["NULLS"] = TokenKind.Nulls,
            ["OFFSET"] = TokenKind.Offset,
            ["ON"] = TokenKind.On,
            ["OR"] = TokenKind.Or,
            ["ORDER"] = TokenKind.Order,
            ["OTHERS"] = TokenKind.Others,
            ["OUTER"] = TokenKind.Outer,
            ["OVER"] = TokenKind.Over,
            ["PARTITION"] = TokenKind.Partition,
            ["PLAN"] = TokenKind.Plan,
            ["PRAGMA"] = TokenKind.Pragma,
            ["PRECEDING"] = TokenKind.Preceding,
            ["PRIMARY"] = TokenKind.Primary,
            ["QUERY"] = TokenKind.Query,
            ["RAISE"] = TokenKind.Raise,
            ["RANGE"] = TokenKind.Range,
            ["RECURSIVE"] = TokenKind.Recursive,
            ["REFERENCES"] = TokenKind.References,
            ["REGEXP"] = TokenKind.Regexp,
            ["RELEASE"] = TokenKind.Release,
            ["RENAME"] = TokenKind.Rename,
            ["RETURNING"] = TokenKind.Returning,
            ["RIGHT"] = TokenKind.Right,
            ["ROLLBACK"] = TokenKind.Rollback,
            ["ROW"] = TokenKind.Row,
            ["ROWS"] = TokenKind.Rows,
            ["SAVEPOINT"] = TokenKind.Savepoint,
            ["SELECT"] = TokenKind.Select,
            ["SET"] = TokenKind.Set,
            ["TABLE"] = TokenKind.Table,
            ["THEN"] = TokenKind.Then,
            ["TIES"] = TokenKind.Ties,
            ["TO"] = TokenKind.To,
            ["TRANSACTION"] = TokenKind.Transaction,
            ["TRUE"] = TokenKind.True,
            ["UNBOUNDED"] = TokenKind.Unbounded,
            ["UNION"] = TokenKind.Union,
            ["UNIQUE"] = TokenKind.Unique,
            ["UPDATE"] = TokenKind.Update,
            ["USING"] = TokenKind.Using,
            ["VALUES"] = TokenKind.Values,
            ["VIEW"] = TokenKind.View,
            ["WHEN"] = TokenKind.When,
            ["WHERE"] = TokenKind.Where,
            ["WINDOW"] = TokenKind.Window,
            ["WITH"] = TokenKind.With,
            ["WITHOUT"] = TokenKind.Without,

            // Extended keywords
            ["ABORT"] = TokenKind.Abort,
            ["ACTION"] = TokenKind.Action,
            ["AFTER"] = TokenKind.After,
            ["ALWAYS"] = TokenKind.Always,
            ["ANALYZE"] = TokenKind.Analyze,
            ["ATTACH"] = TokenKind.Attach,
            ["AUTOINCREMENT"] = TokenKind.AutoIncrement,
            ["BEFORE"] = TokenKind.Before,
            ["CASCADE"] = TokenKind.Cascade,
            ["DATABASE"] = TokenKind.Database,
            ["DEFERRABLE"] = TokenKind.Deferrable,
            ["DEFERRED"] = TokenKind.Deferred,
            ["DETACH"] = TokenKind.Detach,
            ["EACH"] = TokenKind.Each,
            ["EXCLUSIVE"] = TokenKind.Exclusive,
            ["FAIL"] = TokenKind.Fail,
            ["FILTER"] = TokenKind.Filter,
            ["GENERATED"] = TokenKind.Generated,
            ["IGNORE"] = TokenKind.Ignore,
            ["IMMEDIATE"] = TokenKind.Immediate,
            ["INDEXED"] = TokenKind.Indexed,
            ["INITIALLY"] = TokenKind.Initially,
            ["INSTEAD"] = TokenKind.Instead,
            ["MATERIALIZED"] = TokenKind.Materialized,
            ["OF"] = TokenKind.Of,
            ["REINDEX"] = TokenKind.Reindex,
            ["REPLACE"] = TokenKind.Replace,
            ["RESTRICT"] = TokenKind.Restrict,
            ["ROWID"] = TokenKind.RowId,
            ["STORED"] = TokenKind.Stored,
            ["TEMP"] = TokenKind.Temp,
            ["TEMPORARY"] = TokenKind.Temporary,
            ["TRIGGER"] = TokenKind.Trigger,
            ["VACUUM"] = TokenKind.Vacuum,
            ["VIRTUAL"] = TokenKind.Virtual,

            // Function-like / type names
            ["CURRENT_DATE"] = TokenKind.CurrentDate,
            ["CURRENT_TIME"] = TokenKind.CurrentTime,
            ["CURRENT_TIMESTAMP"] = TokenKind.CurrentTimestamp,
            ["DATE"] = TokenKind.DateKw,
            ["INT"] = TokenKind.IntKw,
            ["INTEGER"] = TokenKind.IntegerKw,
            ["REAL"] = TokenKind.RealKw,
            ["TEXT"] = TokenKind.TextKw,
            ["BLOB"] = TokenKind.BlobKw,
            ["TIME"] = TokenKind.TimeKw,
            ["TIMESTAMP"] = TokenKind.TimestampKw,
        };
    }
}
