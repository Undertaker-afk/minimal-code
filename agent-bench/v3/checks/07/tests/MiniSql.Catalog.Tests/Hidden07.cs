using MiniSql.Catalog.Collations;
using MiniSql.Catalog.Schema;
using Xunit;

namespace MiniSql.Catalog.Tests;

public class Hidden07
{
    private static readonly ICollation NoCase = CollationRegistry.Default.Resolve(CatalogCollation.NoCase);

    [Fact]
    public void AsciiLetters_CompareEqual()
    {
        Assert.True(NoCase.Equals("Hello World", "hELLO wORLD"));
        Assert.Equal(0, NoCase.Compare("ABC", "abc"));
        Assert.Equal(NoCase.GetHashCode("MiXeD"), NoCase.GetHashCode("mixed"));
    }

    [Theory]
    [InlineData("a", "_")]
    [InlineData("A", "_")]
    [InlineData("z", "^")]
    [InlineData("B", "[")]
    public void Ordering_FoldsToLowerCase(string letter, string punctuation)
    {
        // like SQLite: letters fold to lower case, which sorts after _ ^ [ (0x5B-0x5F)
        Assert.True(NoCase.Compare(letter, punctuation) > 0);
        Assert.True(NoCase.Compare(punctuation, letter) < 0);
    }

    [Theory]
    [InlineData("ä", "Ä")]
    [InlineData("straße", "STRASSE")]
    [InlineData("ǆ", "Ǆ")]
    public void NonAsciiLetters_AreNotFolded(string a, string b)
    {
        Assert.False(NoCase.Equals(a, b));
        Assert.NotEqual(0, NoCase.Compare(a, b));
    }

    [Fact]
    public void Normalize_LowercasesAsciiOnly()
        => Assert.Equal("abc_ä", NoCase.Normalize("AbC_ä"));
}
