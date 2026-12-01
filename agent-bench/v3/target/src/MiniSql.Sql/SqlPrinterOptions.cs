namespace MiniSql.Sql;

/// <summary>
/// Options controlling SQL pretty-printing. Kept small and deterministic for round-trip tests.
/// </summary>
public sealed class SqlPrinterOptions
{
    public static readonly SqlPrinterOptions Default = new();

    /// <summary>Whether to emit extra whitespace for readability.</summary>
    public bool Pretty { get; init; }

    /// <summary>Indent string when Pretty is enabled.</summary>
    public string Indent { get; init; } = "  ";
}
