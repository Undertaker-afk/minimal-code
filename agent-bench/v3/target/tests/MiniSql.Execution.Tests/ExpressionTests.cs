using MiniSql.Core;
using MiniSql.Execution.Expressions;
using Xunit;

namespace MiniSql.Execution.Tests;

public class ExpressionTests
{
    private static ExprEvalContext Ctx(params (string name, SqlValue value)[] cols)
    {
        var values = cols.Select(c => c.value).ToArray();
        var names = cols.Select(c => c.name).ToArray();
        return new ExprEvalContext(new Row(values), names);
    }

    [Fact]
    public void Literal_And_ColumnRef_Work()
    {
        var ctx = Ctx(("a", SqlValue.FromInteger(7)));
        Assert.Equal(7L, new LiteralExpr(SqlValue.FromInteger(7)).Evaluate(ctx).AsInteger);
        Assert.Equal(7L, new ColumnExpr("a").Evaluate(ctx).AsInteger);
        Assert.Throws<MiniSql.Core.DbException>(() => new ColumnExpr("missing").Evaluate(ctx));
    }

    [Fact]
    public void Arithmetic_And_Null_Propagation()
    {
        var ctx = Ctx(("a", SqlValue.FromInteger(2)), ("b", SqlValue.FromInteger(5)));
        var add = new BinaryExpr(BinaryOperator.Add, new ColumnExpr("a"), new ColumnExpr("b"));
        Assert.Equal(7L, add.Evaluate(ctx).AsInteger);
        var divNull = new BinaryExpr(BinaryOperator.Divide, new ColumnExpr("a"), new LiteralExpr(SqlValue.FromInteger(0)));
        Assert.True(divNull.Evaluate(ctx).IsNull);
        var nullAdd = new BinaryExpr(BinaryOperator.Add, new ColumnExpr("a"), new LiteralExpr(SqlValue.Null));
        Assert.True(nullAdd.Evaluate(ctx).IsNull);
    }

    [Fact]
    public void ThreeValuedLogic_And_Or_Not()
    {
        var ctx = Ctx();
        var t = new LiteralExpr(SqlValue.FromInteger(1));
        var f = new LiteralExpr(SqlValue.FromInteger(0));
        var n = new LiteralExpr(SqlValue.Null);

        Assert.Equal(1L, new BinaryExpr(BinaryOperator.And, t, t).Evaluate(ctx).AsInteger);
        Assert.Equal(0L, new BinaryExpr(BinaryOperator.And, t, f).Evaluate(ctx).AsInteger);
        Assert.True(new BinaryExpr(BinaryOperator.And, t, n).Evaluate(ctx).IsNull);
        Assert.Equal(0L, new BinaryExpr(BinaryOperator.And, f, n).Evaluate(ctx).AsInteger);

        Assert.Equal(1L, new BinaryExpr(BinaryOperator.Or, t, n).Evaluate(ctx).AsInteger);
        Assert.True(new BinaryExpr(BinaryOperator.Or, f, n).Evaluate(ctx).IsNull);
        Assert.Equal(0L, new BinaryExpr(BinaryOperator.Or, f, f).Evaluate(ctx).AsInteger);

        Assert.Equal(0L, new UnaryExpr(UnaryOperator.Not, t).Evaluate(ctx).AsInteger);
        Assert.True(new UnaryExpr(UnaryOperator.Not, n).Evaluate(ctx).IsNull);
    }

    [Fact]
    public void Comparison_Uses_Numeric_Affinity_Across_Types()
    {
        var ctx = Ctx();
        var expr = new BinaryExpr(BinaryOperator.Equal,
            new LiteralExpr(SqlValue.FromInteger(10)),
            new LiteralExpr(SqlValue.FromText("10")));
        Assert.Equal(1L, expr.Evaluate(ctx).AsInteger);

        var lt = new BinaryExpr(BinaryOperator.Less,
            new LiteralExpr(SqlValue.FromText("2")),
            new LiteralExpr(SqlValue.FromInteger(10)));
        Assert.Equal(1L, lt.Evaluate(ctx).AsInteger);
    }

    [Fact]
    public void Is_And_IsNot_Have_Sql_Is_Semantics()
    {
        var ctx = Ctx();
        var isNull = new BinaryExpr(BinaryOperator.Is, new LiteralExpr(SqlValue.Null), new LiteralExpr(SqlValue.Null));
        Assert.Equal(1L, isNull.Evaluate(ctx).AsInteger);
        var isNot = new BinaryExpr(BinaryOperator.IsNot, new LiteralExpr(SqlValue.FromInteger(1)), new LiteralExpr(SqlValue.Null));
        Assert.Equal(1L, isNot.Evaluate(ctx).AsInteger);
    }

    [Fact]
    public void Between_In_Like_Case_Coalesce_Cast()
    {
        var ctx = Ctx(("x", SqlValue.FromInteger(5)), ("s", SqlValue.FromText("abc")));
        var between = new BetweenExpr(new ColumnExpr("x"), new LiteralExpr(SqlValue.FromInteger(1)), new LiteralExpr(SqlValue.FromInteger(10)), false);
        Assert.Equal(1L, between.Evaluate(ctx).AsInteger);

        var inList = new InListExpr(new ColumnExpr("x"), new Expr[] { new LiteralExpr(SqlValue.FromInteger(1)), new LiteralExpr(SqlValue.FromInteger(5)) }, false);
        Assert.Equal(1L, inList.Evaluate(ctx).AsInteger);

        var like = new LikeExpr(new ColumnExpr("s"), new LiteralExpr(SqlValue.FromText("a_c")), null, false);
        Assert.Equal(1L, like.Evaluate(ctx).AsInteger);

        var caseExpr = new CaseExpr(null,
            new CaseExpr.WhenBranch[] { new CaseExpr.WhenBranch(new BinaryExpr(BinaryOperator.Equal, new ColumnExpr("x"), new LiteralExpr(SqlValue.FromInteger(5))), new LiteralExpr(SqlValue.FromText("five"))) },
            new LiteralExpr(SqlValue.FromText("other")));
        Assert.Equal("five", caseExpr.Evaluate(ctx).AsText);

        var coalesce = new FunctionCallExpr("coalesce", new Expr[] { new LiteralExpr(SqlValue.Null), new LiteralExpr(SqlValue.FromInteger(9)) });
        Assert.Equal(9L, coalesce.Evaluate(ctx).AsInteger);

        var cast = new CastExpr(new LiteralExpr(SqlValue.FromText("123")), "INTEGER");
        Assert.Equal(123L, cast.Evaluate(ctx).AsInteger);
    }

    [Fact]
    public void Scalar_Functions_Behave()
    {
        var ctx = Ctx(("s", SqlValue.FromText("Hello")));
        Assert.Equal("hello", new FunctionCallExpr("lower", new Expr[] { new ColumnExpr("s") }).Evaluate(ctx).AsText);
        Assert.Equal(5L, new FunctionCallExpr("length", new Expr[] { new ColumnExpr("s") }).Evaluate(ctx).AsInteger);
        Assert.Equal("ell", new FunctionCallExpr("substr", new Expr[] { new ColumnExpr("s"), new LiteralExpr(SqlValue.FromInteger(2)), new LiteralExpr(SqlValue.FromInteger(3)) }).Evaluate(ctx).AsText);
        Assert.Equal(SqlType.Text.ToString().ToLowerInvariant(), new FunctionCallExpr("typeof", new Expr[] { new ColumnExpr("s") }).Evaluate(ctx).AsText.ToLowerInvariant());
        Assert.True(new FunctionCallExpr("nullif", new Expr[] { new LiteralExpr(SqlValue.FromInteger(1)), new LiteralExpr(SqlValue.FromInteger(1)) }).Evaluate(ctx).IsNull);
    }
}
