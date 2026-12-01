using Xunit;
using MiniSql.Sql;
using MiniSql.Sql.Ast;

namespace MiniSql.Sql.Tests;

public class ParserTests
{
    [Fact]
    public void Parse_SelectStar_ReturnsSelectStmt()
    {
        var stmt = Parser.Parse("SELECT * FROM users");
        var select = Assert.IsType<SelectStmt>(stmt);
        Assert.NotNull(select.Core);
        Assert.Single(select.Core.Columns);
        Assert.IsType<StarResultColumn>(select.Core.Columns[0]);
        var from = Assert.IsType<TableRef>(select.Core.From);
        Assert.Equal("users", from.Name.Name);
    }

    [Fact]
    public void Parse_SelectWithWhere_ReturnsWhereExpr()
    {
        var stmt = (SelectStmt)Parser.Parse("SELECT id FROM t WHERE id = 1");
        Assert.NotNull(stmt.Core.Where);
        var bin = Assert.IsType<BinaryExpr>(stmt.Core.Where);
        Assert.Equal(BinaryOp.Equal, bin.Op);
    }

    [Fact]
    public void ParseScript_MultipleStatements_ReturnsAll()
    {
        var stmts = Parser.ParseScript("SELECT 1; SELECT 2;");
        Assert.Equal(2, stmts.Count);
        Assert.All(stmts, s => Assert.IsType<SelectStmt>(s));
    }

    [Fact]
    public void ParseExpression_BinaryExpression_ReturnsExpr()
    {
        var expr = Parser.ParseExpression("1 + 2 * 3");
        var bin = Assert.IsType<BinaryExpr>(expr);
        Assert.Equal(BinaryOp.Add, bin.Op);
        Assert.IsType<LiteralIntegerExpr>(bin.Left);
        var right = Assert.IsType<BinaryExpr>(bin.Right);
        Assert.Equal(BinaryOp.Multiply, right.Op);
    }

    [Fact]
    public void Parse_InsertValues_ReturnsInsertStmt()
    {
        var stmt = Assert.IsType<InsertStmt>(Parser.Parse("INSERT INTO t(a,b) VALUES (1,2)"));
        Assert.Equal("t", stmt.Table.Name);
        Assert.NotNull(stmt.Columns);
        Assert.Equal(2, stmt.Columns!.Count);
        Assert.NotNull(stmt.Values);
        Assert.Single(stmt.Values!.Rows);
    }

    [Fact]
    public void Parse_UpdateWithSet_ReturnsUpdateStmt()
    {
        var stmt = Assert.IsType<UpdateStmt>(Parser.Parse("UPDATE t SET a = 1, b = 'x' WHERE id = 5"));
        Assert.Equal(2, stmt.Assignments.Count);
        Assert.NotNull(stmt.Where);
    }

    [Fact]
    public void Parse_DeleteWithWhere_ReturnsDeleteStmt()
    {
        var stmt = Assert.IsType<DeleteStmt>(Parser.Parse("DELETE FROM t WHERE x > 0"));
        Assert.Equal("t", stmt.Table.Name.Name);
        Assert.NotNull(stmt.Where);
    }

    [Fact]
    public void Parse_CreateTable_ReturnsCreateTableStmt()
    {
        var sql = "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL)";
        var stmt = Assert.IsType<CreateTableStmt>(Parser.Parse(sql));
        Assert.Equal("users", stmt.Name.Name);
        Assert.False(stmt.IfNotExists);
        Assert.NotNull(stmt.Columns);
        Assert.Equal(2, stmt.Columns!.Count);
        Assert.Equal("id", stmt.Columns[0].Name);
    }

    [Fact]
    public void Parse_CreateIndex_ReturnsCreateIndexStmt()
    {
        var stmt = Assert.IsType<CreateIndexStmt>(Parser.Parse("CREATE INDEX idx ON t(a, b DESC)"));
        Assert.Equal("idx", stmt.Name.Name);
        Assert.Equal("t", stmt.Table.Name);
        Assert.Equal(2, stmt.Columns.Count);
    }

    [Fact]
    public void Parse_DropTable_ReturnsDropStmt()
    {
        var stmt = Assert.IsType<DropStmt>(Parser.Parse("DROP TABLE IF EXISTS t"));
        Assert.Equal(DropObjectKind.Table, stmt.Kind);
        Assert.True(stmt.IfExists);
        Assert.Equal("t", stmt.Name.Name);
    }

    [Fact]
    public void Parse_TransactionStatements()
    {
        Assert.IsType<BeginStmt>(Parser.Parse("BEGIN"));
        Assert.IsType<CommitStmt>(Parser.Parse("COMMIT"));
        var rb = Assert.IsType<RollbackStmt>(Parser.Parse("ROLLBACK TO sp1"));
        Assert.Equal("sp1", rb.SavepointName);
    }

    [Fact]
    public void ParseInstance_ParseSingleStatement_AndParseScript()
    {
        var tokens = new Tokenizer("SELECT 1; SELECT 2").Tokenize();
        var parser = new Parser(tokens);
        var script = parser.ParseScript();
        Assert.Equal(2, script.Count);

        var parser2 = new Parser(new Tokenizer("SELECT 42").Tokenize());
        var single = parser2.ParseSingleStatement();
        Assert.IsType<SelectStmt>(single);
    }

    [Fact]
    public void Parse_SelectWithJoinAndOrderBy()
    {
        var sql = "SELECT a.x, b.y FROM a INNER JOIN b ON a.id = b.id ORDER BY a.x ASC LIMIT 10 OFFSET 5";
        var stmt = Assert.IsType<SelectStmt>(Parser.Parse(sql));
        Assert.NotNull(stmt.OrderBy);
        Assert.Single(stmt.OrderBy!);
        Assert.NotNull(stmt.Limit);
        Assert.NotNull(stmt.Offset);
        var join = Assert.IsType<JoinTableSource>(stmt.Core.From);
        Assert.Equal(JoinOperator.Inner, join.Op);
    }

    [Fact]
    public void Parse_WithCte_AndCompound()
    {
        var sql = "WITH c AS (SELECT 1 AS v) SELECT v FROM c UNION ALL SELECT 2";
        var stmt = Assert.IsType<SelectStmt>(Parser.Parse(sql));
        Assert.NotNull(stmt.With);
        Assert.Single(stmt.With!.Ctes);
        Assert.Single(stmt.Compounds);
        Assert.Equal(CompoundOp.UnionAll, stmt.Compounds[0].Op);
    }
}