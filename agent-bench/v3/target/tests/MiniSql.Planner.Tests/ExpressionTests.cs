using MiniSql.Core;
using MiniSql.Planner.ExpressionTree;

namespace MiniSql.Planner.Tests;

public class ExpressionTests
{
    [Fact]
    public void ColumnRefEquality_Works()
    {
        var c1 = new ColumnRef("id");
        var c2 = new ColumnRef("id");
        var c3 = new ColumnRef("t", "id");
        Assert.Equal(c1, c2);
        Assert.NotEqual(c1, c3);
        Assert.Contains("id", c1.ToString());
    }

    [Fact]
    public void LiteralExpr_StoresValue()
    {
        var e = new LiteralExpr(SqlValue.FromInteger(42));
        Assert.Equal(42L, e.Value.AsInteger);
    }

    [Fact]
    public void ColumnExpr_StoresColumnRef()
    {
        var e = new ColumnExpr("users", "name");
        Assert.Equal("users", e.Column.TableName);
        Assert.Equal("name", e.Column.ColumnName);
    }

    [Fact]
    public void BinaryExpr_And_Or()
    {
        var a = new BinaryExpr(new ColumnExpr("a"), BinaryOp.Equal, new LiteralExpr(SqlValue.FromInteger(1)));
        var b = new BinaryExpr(new ColumnExpr("b"), BinaryOp.Equal, new LiteralExpr(SqlValue.FromInteger(2)));
        var andExpr = new BinaryExpr(a, BinaryOp.And, b);
        Assert.NotNull(andExpr);
        Assert.Equal(BinaryOp.And, andExpr.Op);
    }

    [Fact]
    public void UnaryExpr_Not()
    {
        var e = new UnaryExpr(UnaryOp.Not, new LiteralExpr(SqlValue.FromInteger(1)));
        Assert.Equal(UnaryOp.Not, e.Op);
    }

    [Fact]
    public void FunctionExpr_Creates()
    {
        var e = new FunctionExpr("COUNT", new List<Expr> { new ColumnExpr("id") }, false);
        Assert.Equal("COUNT", e.FunctionName);
        Assert.Single(e.Arguments);
    }

    [Fact]
    public void CaseExpr_Creates()
    {
        var e = new CaseExpr(null, new List<(Expr When, Expr Then)>
        {
            (new LiteralExpr(SqlValue.FromInteger(1)), new LiteralExpr(SqlValue.FromText("one")))
        }, new LiteralExpr(SqlValue.FromText("other")));
        Assert.Null(e.Operand);
        Assert.Single(e.WhenThenPairs);
    }

    [Fact]
    public void InExpr_Creates()
    {
        var e = new InExpr(new ColumnExpr("x"), new List<Expr> { new LiteralExpr(SqlValue.FromInteger(1)) }, false);
        Assert.False(e.Negated);
        Assert.Single(e.Values);
    }

    [Fact]
    public void IsNullExpr_Creates()
    {
        var e = new IsNullExpr(new ColumnExpr("y"), true);
        Assert.True(e.Negated);
    }
}
