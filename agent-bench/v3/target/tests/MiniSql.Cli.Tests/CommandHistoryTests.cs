using MiniSql.Cli;

namespace MiniSql.Cli.Tests;

public class CommandHistoryTests
{
    [Fact]
    public void NewHistory_IsEmpty()
    {
        var h = new CommandHistory();
        Assert.Equal(0, h.Count);
        Assert.Empty(h.Entries);
        Assert.Null(h.MostRecent());
    }

    [Fact]
    public void Add_IgnoresNullAndWhitespace()
    {
        var h = new CommandHistory();
        h.Add(null);
        h.Add("");
        h.Add("   ");
        Assert.Equal(0, h.Count);
    }

    [Fact]
    public void Add_TrimsAndStores()
    {
        var h = new CommandHistory();
        h.Add("  SELECT 1;  ");
        Assert.Equal(1, h.Count);
        Assert.Equal("SELECT 1;", h.Entries[0]);
    }

    [Fact]
    public void Add_SkipsConsecutiveDuplicate()
    {
        var h = new CommandHistory();
        h.Add("SELECT 1");
        h.Add("SELECT 1");
        h.Add("select 1");
        Assert.Equal(1, h.Count);
    }

    [Fact]
    public void Add_AllowsNonConsecutiveDuplicate()
    {
        var h = new CommandHistory();
        h.Add("A");
        h.Add("B");
        h.Add("A");
        Assert.Equal(3, h.Count);
    }

    [Fact]
    public void MaxEntries_EvictsOldest()
    {
        var h = new CommandHistory(maxEntries: 3);
        h.Add("1");
        h.Add("2");
        h.Add("3");
        h.Add("4");
        Assert.Equal(3, h.Count);
        Assert.Equal(new[] { "2", "3", "4" }, h.Entries.ToArray());
    }

    [Fact]
    public void Clear_RemovesAll()
    {
        var h = new CommandHistory();
        h.Add("A");
        h.Add("B");
        h.Clear();
        Assert.Equal(0, h.Count);
        Assert.Null(h.MostRecent());
    }

    [Fact]
    public void MostRecent_ReturnsLast()
    {
        var h = new CommandHistory();
        h.Add("first");
        h.Add("second");
        Assert.Equal("second", h.MostRecent());
    }

    [Fact]
    public void SearchBackward_FindsMatch()
    {
        var h = new CommandHistory();
        h.Add("SELECT 1");
        h.Add("INSERT INTO t VALUES(1)");
        h.Add("SELECT 2");
        var match = h.SearchBackward("SELECT");
        Assert.Equal("SELECT 2", match);
        var older = h.SearchBackward("SELECT", 2); // start before index 2
        Assert.Equal("SELECT 1", older);
    }

    [Fact]
    public void SearchBackward_NoMatch_ReturnsNull()
    {
        var h = new CommandHistory();
        h.Add("SELECT 1");
        Assert.Null(h.SearchBackward("DELETE"));
        Assert.Null(h.SearchBackward(""));
        Assert.Null(h.SearchBackward("  "));
    }

    [Fact]
    public void FindMatches_ReturnsCaseInsensitiveContains()
    {
        var h = new CommandHistory();
        h.Add("SELECT 1");
        h.Add("INSERT 2");
        h.Add("select 3");
        var matches = h.FindMatches("select");
        Assert.Equal(2, matches.Count);
        Assert.Contains("SELECT 1", matches);
        Assert.Contains("select 3", matches);
    }
}
