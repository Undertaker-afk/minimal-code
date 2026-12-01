namespace MiniSql.Core;

/// <summary>Result/error codes shared by all MiniSql components (loosely modelled on SQLite).</summary>
public enum DbErrorCode
{
    Ok = 0,
    Error = 1,
    Internal = 2,
    Busy = 5,
    Locked = 6,
    ReadOnly = 8,
    Interrupted = 9,
    IoError = 10,
    Corrupt = 11,
    NotFound = 12,
    Full = 13,
    CantOpen = 14,
    Protocol = 15,
    Schema = 17,
    TooBig = 18,
    Constraint = 19,
    Mismatch = 20,
    Misuse = 21,
    Range = 25,
    Syntax = 26,
    Conflict = 27,
}

/// <summary>The single exception type thrown by MiniSql components.</summary>
public class DbException : Exception
{
    public DbErrorCode Code { get; }

    public DbException(DbErrorCode code, string message, Exception? inner = null) : base(message, inner)
    {
        Code = code;
    }

    public static DbException Syntax(string message, int line = 0, int column = 0) =>
        new(DbErrorCode.Syntax, line > 0 ? $"{message} at line {line}, column {column}" : message);

    public static DbException Constraint(string message) => new(DbErrorCode.Constraint, message);
    public static DbException NotFound(string kind, string name) => new(DbErrorCode.NotFound, $"no such {kind}: {name}");
    public static DbException Corrupt(string message) => new(DbErrorCode.Corrupt, "database disk image is malformed: " + message);
    public static DbException Misuse(string message) => new(DbErrorCode.Misuse, message);

    public override string ToString() => $"[{Code}] {Message}";
}
