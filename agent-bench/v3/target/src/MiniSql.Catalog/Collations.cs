using MiniSql.Catalog.Schema;
using MiniSql.Core;

namespace MiniSql.Catalog.Collations;

/// <summary>Compares and hashes SQL text values under a collation.</summary>
public interface ICollation
{
    /// <summary>Collation identifier.</summary>
    CatalogCollation Name { get; }

    /// <summary>Compares two text values.</summary>
    int Compare(string left, string right);

    /// <summary>Returns true when two text values are equal under this collation.</summary>
    bool Equals(string left, string right);

    /// <summary>Computes a hash code compatible with <see cref="Equals(string,string)"/>.</summary>
    int GetHashCode(string value);

    /// <summary>Normalizes a value for collation-sensitive key storage.</summary>
    string Normalize(string value);
}

/// <summary>Ordinal binary collation.</summary>
public sealed class BinaryCollation : ICollation
{
    /// <summary>Singleton instance.</summary>
    public static BinaryCollation Instance { get; } = new();
    private BinaryCollation() { }

    /// <inheritdoc />
    public CatalogCollation Name => CatalogCollation.Binary;

    /// <inheritdoc />
    public int Compare(string left, string right) => string.CompareOrdinal(left, right);

    /// <inheritdoc />
    public bool Equals(string left, string right) => string.Equals(left, right, StringComparison.Ordinal);

    /// <inheritdoc />
    public int GetHashCode(string value) => StringComparer.Ordinal.GetHashCode(value);

    /// <inheritdoc />
    public string Normalize(string value) => value;
}

/// <summary>Case-insensitive collation using invariant upper-case folding.</summary>
public sealed class NoCaseCollation : ICollation
{
    /// <summary>Singleton instance.</summary>
    public static NoCaseCollation Instance { get; } = new();
    private NoCaseCollation() { }

    /// <inheritdoc />
    public CatalogCollation Name => CatalogCollation.NoCase;

    /// <inheritdoc />
    public int Compare(string left, string right) => string.Compare(Normalize(left), Normalize(right), StringComparison.Ordinal);

    /// <inheritdoc />
    public bool Equals(string left, string right) => string.Equals(Normalize(left), Normalize(right), StringComparison.Ordinal);

    /// <inheritdoc />
    public int GetHashCode(string value) => StringComparer.Ordinal.GetHashCode(Normalize(value));

    /// <inheritdoc />
    public string Normalize(string value) => value.ToUpperInvariant();
}

/// <summary>Collation that ignores trailing ASCII spaces.</summary>
public sealed class RTrimCollation : ICollation
{
    /// <summary>Singleton instance.</summary>
    public static RTrimCollation Instance { get; } = new();
    private RTrimCollation() { }

    /// <inheritdoc />
    public CatalogCollation Name => CatalogCollation.RTrim;

    private static string TrimTrailing(string value) => value.TrimEnd(' ');

    /// <inheritdoc />
    public int Compare(string left, string right) => string.CompareOrdinal(TrimTrailing(left), TrimTrailing(right));

    /// <inheritdoc />
    public bool Equals(string left, string right) => string.Equals(TrimTrailing(left), TrimTrailing(right), StringComparison.Ordinal);

    /// <inheritdoc />
    public int GetHashCode(string value) => StringComparer.Ordinal.GetHashCode(TrimTrailing(value));

    /// <inheritdoc />
    public string Normalize(string value) => TrimTrailing(value);
}

/// <summary>Registry for built-in and custom collations.</summary>
public sealed class CollationRegistry
{
    private readonly Dictionary<string, ICollation> _collations = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>Creates a registry containing the built-in collations.</summary>
    public CollationRegistry()
    {
        Register(BinaryCollation.Instance);
        Register(NoCaseCollation.Instance);
        Register(RTrimCollation.Instance);
    }

    /// <summary>Default registry with built-in collations.</summary>
    public static CollationRegistry Default { get; } = new();

    /// <summary>Registers or replaces a collation by name.</summary>
    public void Register(ICollation collation)
    {
        ArgumentNullException.ThrowIfNull(collation);
        _collations[collation.Name.ToString()] = collation;
    }

    /// <summary>Registers a collation under an explicit name.</summary>
    public void Register(string name, ICollation collation)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        ArgumentNullException.ThrowIfNull(collation);
        _collations[name] = collation;
    }

    /// <summary>Resolves a collation by enum value.</summary>
    public ICollation Resolve(CatalogCollation collation) => collation switch
    {
        CatalogCollation.Binary => BinaryCollation.Instance,
        CatalogCollation.NoCase => NoCaseCollation.Instance,
        CatalogCollation.RTrim => RTrimCollation.Instance,
        _ => BinaryCollation.Instance,
    };

    /// <summary>Resolves a collation by name.</summary>
    public ICollation Resolve(string? name)
    {
        if (string.IsNullOrWhiteSpace(name)) return BinaryCollation.Instance;
        if (_collations.TryGetValue(name, out var c)) return c;
        throw DbException.NotFound("collation", name);
    }

    /// <summary>Tries to resolve a collation by name.</summary>
    public bool TryResolve(string? name, out ICollation? collation)
    {
        collation = null;
        if (string.IsNullOrWhiteSpace(name))
        {
            collation = BinaryCollation.Instance;
            return true;
        }
        return _collations.TryGetValue(name, out collation);
    }

    /// <summary>Compares two SQL values under a collation, using SQLite value ordering rules for non-text types.</summary>
    public int Compare(SqlValue left, SqlValue right, CatalogCollation collation = CatalogCollation.Binary)
    {
        if (left.Type == SqlType.Text && right.Type == SqlType.Text)
        {
            return Resolve(collation).Compare(left.AsText, right.AsText);
        }
        return left.CompareTo(right);
    }

    /// <summary>Tests equality of two SQL values under a collation.</summary>
    public bool Equals(SqlValue left, SqlValue right, CatalogCollation collation = CatalogCollation.Binary)
    {
        if (left.Type == SqlType.Null || right.Type == SqlType.Null) return false;
        if (left.Type == SqlType.Text && right.Type == SqlType.Text)
        {
            return Resolve(collation).Equals(left.AsText, right.AsText);
        }
        return left.Equals(right);
    }

    /// <summary>Computes a collation-aware hash for an SQL value.</summary>
    public int GetHashCode(SqlValue value, CatalogCollation collation = CatalogCollation.Binary)
    {
        if (value.Type == SqlType.Text)
        {
            return HashCode.Combine(SqlType.Text, Resolve(collation).GetHashCode(value.AsText));
        }
        return value.GetHashCode();
    }

    /// <summary>Static convenience: compares two SQL values using the default registry.</summary>
    public static int CompareValues(SqlValue left, SqlValue right, CatalogCollation collation = CatalogCollation.Binary)
        => Default.Compare(left, right, collation);

    /// <summary>Static convenience: equality under collation using the default registry.</summary>
    public static bool EqualsValues(SqlValue left, SqlValue right, CatalogCollation collation = CatalogCollation.Binary)
        => Default.Equals(left, right, collation);

    /// <summary>Static convenience: hash under collation using the default registry.</summary>
    public static int GetHashCodeValue(SqlValue value, CatalogCollation collation = CatalogCollation.Binary)
        => Default.GetHashCode(value, collation);
}
