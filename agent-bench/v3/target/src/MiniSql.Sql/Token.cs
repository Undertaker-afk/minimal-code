namespace MiniSql.Sql;

/// <summary>Token categories produced by <see cref="Tokenizer"/>.</summary>
public enum TokenKind
{
    // Special
    Eof = 0,
    Error,

    // Literals / identifiers
    Identifier,
    String,
    Blob,
    Integer,
    Float,
    Parameter,

    // Punctuation / operators
    Dot,
    Comma,
    Semicolon,
    LeftParen,
    RightParen,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Ampersand,
    Pipe,
    Tilde,
    Equal,
    EqualEqual,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    ShiftLeft,
    ShiftRight,
    Concat, // ||

    // Keywords (alphabetical by name where practical)
    Add,
    All,
    Alter,
    And,
    As,
    Asc,
    Begin,
    Between,
    By,
    Case,
    Cast,
    Check,
    Collate,
    Column,
    Commit,
    Conflict,
    Constraint,
    Create,
    Cross,
    Cte, // WITH pseudo-marker not used as token; actual keyword is With
    Current,
    Default,
    Delete,
    Desc,
    Distinct,
    Do,
    Drop,
    Else,
    End,
    Escape,
    Except,
    Exclude,
    Exists,
    Explain,
    False,
    First,
    Following,
    For,
    Foreign,
    From,
    Full,
    Glob,
    Group,
    Groups,
    Having,
    If,
    In,
    Index,
    Inner,
    Insert,
    Intersect,
    Into,
    Is,
    IsNull,
    Join,
    Key,
    Last,
    Left,
    Like,
    Limit,
    Match,
    Natural,
    No,
    Not,
    NotNull,
    Nothing,
    Null,
    Nulls,
    Offset,
    On,
    Or,
    Order,
    Others,
    Outer,
    Over,
    Partition,
    Plan,
    Pragma,
    Preceding,
    Primary,
    Query,
    Raise,
    Range,
    Recursive,
    References,
    Regexp,
    Release,
    Rename,
    Returning,
    Right,
    Rollback,
    Row,
    Rows,
    Savepoint,
    Select,
    Set,
    Table,
    Then,
    Ties,
    To,
    Transaction,
    True,
    Unbounded,
    Union,
    Unique,
    Update,
    Using,
    Values,
    View,
    When,
    Where,
    Window,
    With,
    Without,

    // Extra keywords recognized by tokenizer/parser for SQLite-compatible surface.
    Abort,
    Action,
    After,
    Always,
    Analyze,
    Attach,
    AutoIncrement,
    Before,
    Cascade,
    Database,
    Deferrable,
    Deferred,
    Detach,
    Each,
    Exclusive,
    Fail,
    Filter,
    Generated,
    Ignore,
    Immediate,
    Indexed,
    Initially,
    Instead,
    Materialized,
    Of,
    Reindex,
    Replace,
    Restrict,
    RowId,
    Stored,
    Temp,
    Temporary,
    Trigger,
    Vacuum,
    Virtual,

    // Function-like / type keywords
    CurrentDate,
    CurrentTime,
    CurrentTimestamp,
    DateKw,
    IntKw,
    IntegerKw,
    RealKw,
    TextKw,
    BlobKw,
    TimeKw,
    TimestampKw,
}

/// <summary>A 1-based source position.</summary>
/// <param name="Offset">0-based character offset.</param>
/// <param name="Line">1-based line number.</param>
/// <param name="Column">1-based column number.</param>
public readonly record struct SourcePosition(int Offset, int Line, int Column)
{
    /// <inheritdoc />
    public override string ToString() => $"{Line}:{Column}";
}

/// <summary>A half-open source span.</summary>
/// <param name="Start">Inclusive start position.</param>
/// <param name="End">Exclusive end position.</param>
public readonly record struct SourceSpan(SourcePosition Start, SourcePosition End)
{
    /// <summary>A zero-length span at the given position.</summary>
    public static SourceSpan At(SourcePosition pos) => new(pos, pos);

    /// <inheritdoc />
    public override string ToString() => $"{Start}-{End}";
}

/// <summary>
/// A lexical token. <see cref="Text"/> is the original source slice (or normalized keyword text).
/// For string literals <see cref="Text"/> contains the unescaped value; for blob literals it contains
/// the hex payload.
/// </summary>
/// <param name="Kind">Token kind.</param>
/// <param name="Text">Token text/value.</param>
/// <param name="Span">Source location.</param>
public readonly record struct Token(TokenKind Kind, string Text, SourceSpan Span)
{
    /// <summary>True when this token is the end-of-input sentinel.</summary>
    public bool IsEof => Kind == TokenKind.Eof;

    /// <inheritdoc />
    public override string ToString() => $"{Kind}({Text})@{Span.Start}";
}
