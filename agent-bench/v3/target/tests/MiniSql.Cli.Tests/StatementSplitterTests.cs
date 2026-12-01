using MiniSql.Cli;

namespace MiniSql.Cli.Tests;

public class StatementSplitterTests
{
    [Fact]
    public void Split_SimpleStatements_ReturnsStatements()
    {
        var stmts = StatementSplitter.Split("SELECT 1; SELECT 2;", out var remainder);

        Assert.Equal(2, stmts.Count);
        Assert.Equal("SELECT 1", stmts[0].Text.Trim());
        Assert.Equal("SELECT 2", stmts[1].Text.Trim());
        Assert.Equal(string.Empty, remainder);
    }

    [Fact]
    public void Split_NoTrailingSemicolon_ReturnsRemainderOrStatement()
    {
        var stmts = StatementSplitter.Split("SELECT 1", out var remainder);

        // Implementation may return as remainder (needs continuation/completion) or as statement.
        var all = stmts.Select(s => s.Text.Trim()).Concat(string.IsNullOrWhiteSpace(remainder) ? Array.Empty<string>() : new[] { remainder.Trim() }).ToList();
        Assert.Contains("SELECT 1", all);
    }

    [Fact]
    public void Split_RespectsSingleQuotes()
    {
        var sql = "INSERT INTO t(v) VALUES('a; b'); SELECT 1;";
        var stmts = StatementSplitter.Split(sql, out var remainder);

        Assert.Equal(2, stmts.Count);
        Assert.Contains("a; b", stmts[0].Text);
        Assert.Equal(string.Empty, remainder.Trim());
    }

    [Fact]
    public void Split_RespectsDoubleQuotes()
    {
        var sql = "SELECT \"col;name\" FROM t; SELECT 2;";
        var stmts = StatementSplitter.Split(sql, out _);

        Assert.Equal(2, stmts.Count);
        Assert.Contains("col;name", stmts[0].Text);
    }

    [Fact]
    public void Split_RespectsLineComment()
    {
        var sql = "SELECT 1; -- comment; with semicolon\nSELECT 2;";
        var stmts = StatementSplitter.Split(sql, out _);

        Assert.Equal(2, stmts.Count);
        Assert.Contains("SELECT 1", stmts[0].Text);
        Assert.Contains("SELECT 2", stmts[1].Text);
    }

    [Fact]
    public void Split_RespectsBlockComment()
    {
        var sql = "SELECT /* ; ; */ 1; SELECT 2;";
        var stmts = StatementSplitter.Split(sql, out _);

        Assert.Equal(2, stmts.Count);
        Assert.Contains("SELECT", stmts[0].Text);
    }

    [Fact]
    public void Split_BeginEndTriggerBody_DoesNotSplitInside()
    {
        var sql = """
            CREATE TRIGGER t AFTER INSERT ON a BEGIN
              INSERT INTO b(v) VALUES(1);
              INSERT INTO b(v) VALUES(2);
            END;
            SELECT 1;
            """;
        var stmts = StatementSplitter.Split(sql, out var remainder);

        Assert.Equal(2, stmts.Count);
        Assert.Contains("CREATE TRIGGER", stmts[0].Text, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("END", stmts[0].Text, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("SELECT 1", stmts[1].Text, StringComparison.OrdinalIgnoreCase);
        Assert.True(string.IsNullOrWhiteSpace(remainder));
    }

    [Fact]
    public void NeedsContinuation_UnterminatedString_ReturnsTrue()
    {
        Assert.True(StatementSplitter.NeedsContinuation("INSERT INTO t(v) VALUES('abc"));
    }

    [Fact]
    public void NeedsContinuation_UnterminatedBlockComment_ReturnsTrue()
    {
        Assert.True(StatementSplitter.NeedsContinuation("SELECT 1 /* comment"));
    }

    [Fact]
    public void NeedsContinuation_CompleteStatement_ReturnsFalse()
    {
        Assert.False(StatementSplitter.NeedsContinuation("SELECT 1;"));
    }

    [Fact]
    public void NeedsContinuation_BeginWithoutEnd_ReturnsTrue()
    {
        var sql = "CREATE TRIGGER t AFTER INSERT ON a BEGIN INSERT INTO b(v) VALUES(1);";
        Assert.True(StatementSplitter.NeedsContinuation(sql));
    }

    [Fact]
    public void Split_TracksStartLineAndColumn()
    {
        var sql = "\n  SELECT 1;\nSELECT 2;";
        var stmts = StatementSplitter.Split(sql, out _);

        Assert.True(stmts.Count >= 2);
        Assert.True(stmts[0].StartLine >= 1);
        Assert.True(stmts[0].StartColumn >= 1);
    }

}
