using Xunit;
using MiniSql.Sql;
using MiniSql.Sql.Ast;

namespace MiniSql.Sql.Tests;

public class StmtAstTests
{
    [Fact]
    public void CreateTable_WithConstraints_Parsed()
    {
        var sql = @"CREATE TABLE t (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            age INTEGER DEFAULT 0,
            CHECK (age >= 0)
        )";
        var stmt = Assert.IsType<CreateTableStmt>(Parser.Parse(sql));
        Assert.Equal("t", stmt.Name.Name);
        Assert.Equal(3, stmt.Columns!.Count);
        Assert.NotNull(stmt.Constraints);
        Assert.Single(stmt.Constraints!);
        Assert.IsType<CheckTableConstraint>(stmt.Constraints[0]);
    }

    [Fact]
    public void CreateTable_IfNotExists_AndTemp()
    {
        var stmt = Assert.IsType<CreateTableStmt>(Parser.Parse("CREATE TEMP TABLE IF NOT EXISTS tmp (x INT)"));
        Assert.True(stmt.Temporary);
        Assert.True(stmt.IfNotExists);
        Assert.Equal("tmp", stmt.Name.Name);
    }

    [Fact]
    public void CreateView_Parsed()
    {
        var sql = "CREATE VIEW v AS SELECT id FROM t";
        var stmt = Assert.IsType<CreateViewStmt>(Parser.Parse(sql));
        Assert.Equal("v", stmt.Name.Name);
        Assert.NotNull(stmt.Select);
    }

    [Fact]
    public void AlterTable_Rename_Parsed()
    {
        var stmt = Assert.IsType<AlterTableStmt>(Parser.Parse("ALTER TABLE t RENAME TO t2"));
        Assert.Equal("t", stmt.Name.Name);
        var rename = Assert.IsType<RenameTableAction>(stmt.Action);
        Assert.Equal("t2", rename.NewName);
    }

    [Fact]
    public void Pragma_Parsed()
    {
        var stmt = Assert.IsType<PragmaStmt>(Parser.Parse("PRAGMA journal_mode = WAL"));
        Assert.True(stmt.Name.Name == "journal_mode" || stmt.Name.Name == "JOURNAL_MODE", $"got {stmt.Name.Name}");
        Assert.NotNull(stmt.Value);
    }

    [Fact]
    public void Explain_Parsed()
    {
        var stmt = Assert.IsType<ExplainStmt>(Parser.Parse("EXPLAIN QUERY PLAN SELECT 1"));
        Assert.True(stmt.QueryPlan);
        Assert.IsType<SelectStmt>(stmt.Inner);
    }

    [Fact]
    public void Transaction_SavepointRelease_Parsed()
    {
        Assert.IsType<BeginStmt>(Parser.Parse("BEGIN TRANSACTION"));
        Assert.IsType<CommitStmt>(Parser.Parse("COMMIT"));

        var sp = Assert.IsType<SavepointStmt>(Parser.Parse("SAVEPOINT s1"));
        Assert.Equal("s1", sp.Name);
        var rel = Assert.IsType<ReleaseStmt>(Parser.Parse("RELEASE SAVEPOINT s1"));
        Assert.Equal("s1", rel.Name);
        var rb = Assert.IsType<RollbackStmt>(Parser.Parse("ROLLBACK"));
        Assert.Null(rb.SavepointName);
    }

    [Fact]
    public void Select_OrderByLimitOffset_GroupByHaving()
    {
        var sql = "SELECT dept, COUNT(*) FROM emp GROUP BY dept HAVING COUNT(*) > 1 ORDER BY dept DESC LIMIT 5 OFFSET 2";
        var stmt = Assert.IsType<SelectStmt>(Parser.Parse(sql));
        Assert.NotNull(stmt.Core.GroupBy);
        Assert.NotNull(stmt.Core.Having);
        Assert.NotNull(stmt.OrderBy);
        Assert.NotNull(stmt.Limit);
        Assert.NotNull(stmt.Offset);
        Assert.Equal(SortOrder.Desc, stmt.OrderBy![0].Order);
    }

    [Fact]
    public void Insert_DefaultValues_AndReturning()
    {
        var stmt = Assert.IsType<InsertStmt>(Parser.Parse("INSERT INTO t DEFAULT VALUES"));
        Assert.True(stmt.DefaultValues);

        var ret = Assert.IsType<InsertStmt>(Parser.Parse("INSERT INTO t(a) VALUES (1) RETURNING a"));
        Assert.NotNull(ret.Returning);
        Assert.Single(ret.Returning!);
    }

    [Fact]
    public void QualifiedName_AndObjectName_ToString()
    {
        var qn = new QualifiedName("main", "users");
        Assert.Equal("main.users", qn.ToString());
        var qn2 = new QualifiedName(null, "users");
        Assert.Equal("users", qn2.ToString());

        var on = new ObjectName("users");
        Assert.Equal("users", on.ToString());
        var on2 = new ObjectName("main", "users");
        Assert.Contains("users", on2.ToDisplay());
        var on3 = new ObjectName("cat", "main", "users");
        Assert.Contains("users", on3.ToDisplay());
    }
}