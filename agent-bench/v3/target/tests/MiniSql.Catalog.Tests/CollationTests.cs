using MiniSql.Catalog.Collations;
using MiniSql.Catalog.Schema;

namespace MiniSql.Catalog.Tests;

public class CollationTests
{
    [Fact]
    public void BinaryCollation_Properties()
    {
        var c = BinaryCollation.Instance;
        Assert.Equal(CatalogCollation.Binary, c.Name);
        Assert.Equal("abc", c.Normalize("abc"));
        Assert.Equal("ABC", c.Normalize("ABC"));
    }

    [Fact]
    public void BinaryCollation_CompareAndEquals()
    {
        var c = BinaryCollation.Instance;
        Assert.Equal(0, c.Compare("abc", "abc"));
        Assert.True(c.Compare("abc", "def") < 0);
        Assert.True(c.Compare("def", "abc") > 0);
        Assert.True(c.Equals("abc", "abc"));
        Assert.False(c.Equals("abc", "def"));
    }

    [Fact]
    public void BinaryCollation_GetHashCode()
    {
        var c = BinaryCollation.Instance;
        Assert.Equal("abc".GetHashCode(), c.GetHashCode("abc"));
        Assert.NotEqual("abc".GetHashCode(), c.GetHashCode("def"));
    }

    [Fact]
    public void NoCaseCollation_PropertiesAndCompare()
    {
        var c = NoCaseCollation.Instance;
        Assert.Equal(CatalogCollation.NoCase, c.Name);
        Assert.Equal(0, c.Compare("HELLO", "hello"));
        Assert.True(c.Equals("HELLO", "hello"));
    }

    [Fact]
    public void RTrimCollation_PropertiesAndCompare()
    {
        var c = RTrimCollation.Instance;
        Assert.Equal(CatalogCollation.RTrim, c.Name);
        Assert.Equal(0, c.Compare("abc   ", "abc"));
        Assert.True(c.Compare("abc", "abd") < 0);
        Assert.True(c.Equals("abc   ", "abc"));
        Assert.False(c.Equals("abc", "abcd"));
    }

    [Fact]
    public void CollationRegistry_DefaultHasBuiltIns()
    {
        var registry = CollationRegistry.Default;
        Assert.True(registry.TryResolve("BINARY", out var binary));
        Assert.Equal(CatalogCollation.Binary, binary!.Name);
        Assert.True(registry.TryResolve("NOCASE", out var noCase));
        Assert.Equal(CatalogCollation.NoCase, noCase!.Name);
        Assert.True(registry.TryResolve("RTRIM", out var rtrim));
        Assert.Equal(CatalogCollation.RTrim, rtrim!.Name);
    }

    [Fact]
    public void CollationRegistry_ResolveByEnum()
    {
        var registry = CollationRegistry.Default;
        Assert.Equal(BinaryCollation.Instance, registry.Resolve(CatalogCollation.Binary));
        Assert.Equal(NoCaseCollation.Instance, registry.Resolve(CatalogCollation.NoCase));
        Assert.Equal(RTrimCollation.Instance, registry.Resolve(CatalogCollation.RTrim));
    }

    [Fact]
    public void CollationRegistry_RegisterAndResolveByName()
    {
        var registry = new CollationRegistry();
        var myColl = new SimpleTestCollation(CatalogCollation.Binary);
        registry.Register("SimpleTestCollation", myColl);
        Assert.True(registry.TryResolve("SimpleTestCollation", out var resolved));
        Assert.Same(myColl, resolved);
    }

    [Fact]
    public void CollationRegistry_ResolveUnknownThrows()
    {
        var registry = new CollationRegistry();
        // Resolve throws DbException.NotFound for unknown collations
        var ex = Assert.ThrowsAny<Exception>(() => registry.Resolve("NonExistent"));
        Assert.NotNull(ex);
    }

    [Fact]
    public void CollationRegistry_TryResolveUnknownReturnsFalse()
    {
        var registry = new CollationRegistry();
        Assert.False(registry.TryResolve("NonExistent", out _));
    }
}

internal class SimpleTestCollation : ICollation
{
    private readonly CatalogCollation _name;

    public SimpleTestCollation(CatalogCollation name) => _name = name;

    public CatalogCollation Name => _name;
    public int Compare(string left, string right) => string.CompareOrdinal(left, right);
    public bool Equals(string left, string right) => string.Equals(left, right, StringComparison.Ordinal);
    public int GetHashCode(string value) => StringComparer.Ordinal.GetHashCode(value);
    public string Normalize(string value) => value;
}
