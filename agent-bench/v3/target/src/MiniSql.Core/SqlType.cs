namespace MiniSql.Core;

/// <summary>Storage classes supported by MiniSql (SQLite-like dynamic typing).</summary>
public enum SqlType : byte
{
    Null = 0,
    Integer = 1,
    Real = 2,
    Text = 3,
    Blob = 4,
}

/// <summary>Declared column affinity, derived from a column's declared type name.</summary>
public enum TypeAffinity : byte
{
    Blob = 0,
    Text = 1,
    Numeric = 2,
    Integer = 3,
    Real = 4,
}

public static class TypeAffinityRules
{
    /// <summary>Derives an affinity from a declared type name using the SQLite rules (section 3.1).</summary>
    public static TypeAffinity FromDeclaredType(string? declared)
    {
        if (string.IsNullOrWhiteSpace(declared)) return TypeAffinity.Blob;
        var t = declared.ToUpperInvariant();
        if (t.Contains("INT")) return TypeAffinity.Integer;
        if (t.Contains("CHAR") || t.Contains("CLOB") || t.Contains("TEXT")) return TypeAffinity.Text;
        if (t.Contains("BLOB")) return TypeAffinity.Blob;
        if (t.Contains("REAL") || t.Contains("FLOA") || t.Contains("DOUB")) return TypeAffinity.Real;
        return TypeAffinity.Numeric;
    }
}
