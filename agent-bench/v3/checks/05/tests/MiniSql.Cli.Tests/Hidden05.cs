using MiniSql.Cli;
using Xunit;

namespace MiniSql.Cli.Tests;

public class Hidden05
{
    private static string[] Split(string sql, out string rest)
        => StatementSplitter.Split(sql, out rest).Select(s => s.Text).ToArray();

    [Fact]
    public void TransactionScript_SplitsAtEverySemicolon()
    {
        var parts = Split("BEGIN; INSERT INTO t VALUES (1); COMMIT;", out var rest);
        Assert.Equal(new[] { "BEGIN", "INSERT INTO t VALUES (1)", "COMMIT" }, parts);
        Assert.Equal("", rest);
    }

    [Fact]
    public void BeginTransactionKeywords_AreNotBlocks()
    {
        var parts = Split("begin transaction;\nSELECT 1;\nBEGIN IMMEDIATE; END;", out var rest);
        Assert.Equal(4, parts.Length);
        Assert.Equal("SELECT 1", parts[1]);
        Assert.Equal("", rest);
        Assert.False(StatementSplitter.NeedsContinuation("BEGIN;"));
    }

    [Fact]
    public void TriggerBody_StaysOneStatement()
    {
        var sql = "CREATE TRIGGER tr AFTER INSERT ON t BEGIN INSERT INTO log VALUES (1); DELETE FROM q; END; SELECT 2;";
        var parts = Split(sql, out var rest);
        Assert.Equal(2, parts.Length);
        Assert.StartsWith("CREATE TRIGGER tr", parts[0]);
        Assert.EndsWith("END", parts[0]);
        Assert.Equal("SELECT 2", parts[1]);
    }

    [Fact]
    public void TriggerBody_WithCaseExpression_DoesNotEndEarly()
    {
        var sql = "CREATE TEMP TRIGGER tr AFTER UPDATE ON t BEGIN UPDATE t SET x = CASE WHEN new.y > 0 THEN 1 ELSE 0 END; SELECT 1; END; SELECT 3;";
        var parts = Split(sql, out var rest);
        Assert.Equal(2, parts.Length);
        Assert.Contains("SELECT 1; END", parts[0]);
        Assert.Equal("SELECT 3", parts[1]);
        Assert.Equal("", rest);
    }

    [Fact]
    public void UnfinishedTrigger_NeedsContinuation()
    {
        Assert.True(StatementSplitter.NeedsContinuation("CREATE TRIGGER tr AFTER INSERT ON t BEGIN SELECT 1;"));
    }
}
