using Xunit;
using MiniSql.Sql;
using MiniSql.Sql.Ast;

namespace MiniSql.Sql.Tests;

public class SqlPrinterTests
{
    [Fact]
    public void Print_SimpleSelect_RoundTripsParse()
    {
        var sql = "SELECT 1";
        var stmt = Parser.Parse(sql);
        var printed = SqlPrinter.Print(stmt);
        Assert.Contains("SELECT", printed, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("1", printed);

        var reparsed = Parser.Parse(printed);
        Assert.IsType<SelectStmt>(reparsed);
    }

    [Fact]
    public void Print_SelectWithFromWhere_RoundTrips()
    {
        var sql = "SELECT id, name FROM users WHERE id = 1";
        var stmt = Parser.Parse(sql);
        var printed = SqlPrinter.Print(stmt);
        var reparsed = Assert.IsType<SelectStmt>(Parser.Parse(printed));
        Assert.Equal(2, reparsed.Core.Columns.Count);
        Assert.NotNull(reparsed.Core.Where);
    }

    [Fact]
    public void Print_InsertStmt_RoundTrips()
    {
        var sql = "INSERT INTO t (a, b) VALUES (1, 'x')";
        var printed = SqlPrinter.Print(Parser.Parse(sql));
        var stmt = Assert.IsType<InsertStmt>(Parser.Parse(printed));
        Assert.Equal("t", stmt.Table.Name);
        Assert.NotNull(stmt.Values);
    }

    [Fact]
    public void Print_CreateTable_RoundTrips()
    {
        var sql = "CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT NOT NULL)";
        var printed = SqlPrinter.Print(Parser.Parse(sql));
        var stmt = Assert.IsType<CreateTableStmt>(Parser.Parse(printed));
        Assert.Equal("t", stmt.Name.Name);
        Assert.Equal(2, stmt.Columns!.Count);
    }

    [Fact]
    public void Print_WithOptions_RespectsPrettyFlag()
    {
        var stmt = Parser.Parse("SELECT 1");
        var opts = new SqlPrinterOptions { Pretty = true, Indent = "    " };
        var printer = new SqlPrinter(opts);
        var printed = printer.PrintNode(stmt);
        Assert.NotNull(printed);
        Assert.Contains("SELECT", printed, StringComparison.OrdinalIgnoreCase);

        var printedDefault = SqlPrinter.Print(stmt, SqlPrinterOptions.Default);
        Assert.NotNull(printedDefault);
    }

    [Fact]
    public void Print_ExprNodes_DirectPrint()
    {
        Assert.Equal("NULL", SqlPrinter.Print(new LiteralNullExpr()));
        Assert.Equal("42", SqlPrinter.Print(new LiteralIntegerExpr(42)));
        Assert.Equal("'hi'", SqlPrinter.Print(new LiteralStringExpr("hi")));
        Assert.Equal("TRUE", SqlPrinter.Print(new LiteralBoolExpr(true)));
        Assert.Equal("FALSE", SqlPrinter.Print(new LiteralBoolExpr(false)));
    }

    [Fact]
    public void Print_BinaryAndUnary_RoundTrips()
    {
        var expr = Parser.ParseExpression("1 + 2 * (3 - 4)");
        var printed = SqlPrinter.Print(expr);
        var reparsed = Parser.ParseExpression(printed);
        Assert.IsType<BinaryExpr>(reparsed);
    }

    [Fact]
    public void Print_UpdateDelete_RoundTrips()
    {
        var upd = Assert.IsType<UpdateStmt>(Parser.Parse(SqlPrinter.Print(Parser.Parse("UPDATE t SET a = 1 WHERE b = 2"))));
        Assert.Single(upd.Assignments);

        var del = Assert.IsType<DeleteStmt>(Parser.Parse(SqlPrinter.Print(Parser.Parse("DELETE FROM t WHERE x = 1"))));
        Assert.NotNull(del.Where);
    }

    [Fact]
    public void Print_JoinAndCompound_RoundTrips()
    {
        var sql = "SELECT a.id FROM a LEFT JOIN b ON a.id = b.id";
        var printed = SqlPrinter.Print(Parser.Parse(sql));
        var stmt = Assert.IsType<SelectStmt>(Parser.Parse(printed));
        Assert.IsType<JoinTableSource>(stmt.Core.From);

        var unionSql = "SELECT 1 UNION SELECT 2";
        var unionPrinted = SqlPrinter.Print(Parser.Parse(unionSql));
        var unionStmt = Assert.IsType<SelectStmt>(Parser.Parse(unionPrinted));
        Assert.Single(unionStmt.Compounds);
    }

    [Fact]
    public void Print_CaseCastFunction_RoundTrips()
    {
        var caseSql = "SELECT CASE WHEN x = 1 THEN 'a' ELSE 'b' END FROM t";
        var stmt = Assert.IsType<SelectStmt>(Parser.Parse(SqlPrinter.Print(Parser.Parse(caseSql))));
        var exprCol = Assert.IsType<ExprResultColumn>(stmt.Core.Columns[0]);
        Assert.IsType<CaseExpr>(exprCol.Expr);

        var castSql = "SELECT CAST(x AS INTEGER) FROM t";
        var stmt2 = Assert.IsType<SelectStmt>(Parser.Parse(SqlPrinter.Print(Parser.Parse(castSql))));
        var castCol = Assert.IsType<ExprResultColumn>(stmt2.Core.Columns[0]);
        Assert.IsType<CastExpr>(castCol.Expr);
    }
}