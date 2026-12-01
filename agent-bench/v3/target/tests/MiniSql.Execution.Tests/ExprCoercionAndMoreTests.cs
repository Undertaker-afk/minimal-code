using MiniSql.Core;
using MiniSql.Execution.Expressions;
using Xunit;

namespace MiniSql.Execution.Tests;

public class ExprCoercionAndMoreTests
{
    private static ExprEvalContext Ctx(params (string name, SqlValue value)[] cols)
    {
        var values = cols.Select(c => c.value).ToArray();
        var names = cols.Select(c => c.name).ToArray();
        return new ExprEvalContext(new Row(values), names);
    }

    [Fact]
    public void ExprCoercion_ApplyAffinity_Integer_Real_Numeric_Text()
    {
        var textInt = SqlValue.FromText("42");
        var coerced = ExprCoercion.ApplyAffinity(textInt, TypeAffinity.Integer);
        Assert.Equal(SqlType.Integer, coerced.Type);
        Assert.Equal(42L, coerced.AsInteger);

        var textReal = SqlValue.FromText("3.5");
        var real = ExprCoercion.ApplyAffinity(textReal, TypeAffinity.Real);
        Assert.Equal(SqlType.Real, real.Type);
        Assert.Equal(3.5, real.AsReal, 6);

        var numText = SqlValue.FromText("7");
        var num = ExprCoercion.ApplyAffinity(numText, TypeAffinity.Numeric);
        Assert.True(num.IsNumeric);
        Assert.Equal(7L, num.AsInteger);

        var intVal = SqlValue.FromInteger(9);
        var asText = ExprCoercion.ApplyAffinity(intVal, TypeAffinity.Text);
        Assert.Equal(SqlType.Text, asText.Type);
        Assert.Equal("9", asText.AsText);
    }

    [Fact]
    public void ExprCoercion_ToNumeric_And_Compare_SqlEquals()
    {
        Assert.Equal(12L, ExprCoercion.ToNumeric(SqlValue.FromText("12")).AsInteger);
        Assert.True(ExprCoercion.ToNumeric(SqlValue.FromText("abc")).IsNull);

        Assert.True(ExprCoercion.CompareValues(SqlValue.FromInteger(1), SqlValue.FromInteger(2)) < 0);
        Assert.True(ExprCoercion.CompareValues(SqlValue.FromText("b"), SqlValue.FromText("a")) > 0);
        Assert.Equal(0, ExprCoercion.CompareValues(SqlValue.FromInteger(10), SqlValue.FromReal(10.0)));

        Assert.True(ExprCoercion.SqlEquals(SqlValue.FromInteger(1), SqlValue.FromInteger(1)));
        Assert.False(ExprCoercion.SqlEquals(SqlValue.FromInteger(1), SqlValue.FromInteger(2)));
        Assert.Null(ExprCoercion.SqlEquals(SqlValue.Null, SqlValue.FromInteger(1)));
    }

    [Fact]
    public void UnaryExpr_Negate_Plus_BitwiseNot()
    {
        var ctx = Ctx(("n", SqlValue.FromInteger(5)));
        Assert.Equal(-5L, new UnaryExpr(UnaryOperator.Negate, new ColumnExpr("n")).Evaluate(ctx).AsInteger);
        Assert.Equal(5L, new UnaryExpr(UnaryOperator.Plus, new ColumnExpr("n")).Evaluate(ctx).AsInteger);
        Assert.Equal(~5L, new UnaryExpr(UnaryOperator.BitwiseNot, new ColumnExpr("n")).Evaluate(ctx).AsInteger);
        Assert.True(new UnaryExpr(UnaryOperator.Negate, new LiteralExpr(SqlValue.Null)).Evaluate(ctx).IsNull);
    }

    [Fact]
    public void UnaryExpr_IsNull_IsNotNull()
    {
        var ctx = Ctx();
        var isNull = new UnaryExpr(UnaryOperator.IsNull, new LiteralExpr(SqlValue.Null));
        var isNotNull = new UnaryExpr(UnaryOperator.IsNotNull, new LiteralExpr(SqlValue.FromInteger(1)));
        Assert.Equal(1L, isNull.Evaluate(ctx).AsInteger);
        Assert.Equal(1L, isNotNull.Evaluate(ctx).AsInteger);
        Assert.Equal(0L, new UnaryExpr(UnaryOperator.IsNull, new LiteralExpr(SqlValue.FromInteger(0))).Evaluate(ctx).AsInteger);
    }

    [Fact]
    public void BinaryExpr_Arithmetic_Compare_Concat_Bitwise()
    {
        var ctx = Ctx();
        Assert.Equal(6L, new BinaryExpr(BinaryOperator.Multiply, new LiteralExpr(SqlValue.FromInteger(2)), new LiteralExpr(SqlValue.FromInteger(3))).Evaluate(ctx).AsInteger);
        Assert.Equal(1L, new BinaryExpr(BinaryOperator.Subtract, new LiteralExpr(SqlValue.FromInteger(4)), new LiteralExpr(SqlValue.FromInteger(3))).Evaluate(ctx).AsInteger);
        Assert.Equal(1L, new BinaryExpr(BinaryOperator.Modulo, new LiteralExpr(SqlValue.FromInteger(7)), new LiteralExpr(SqlValue.FromInteger(3))).Evaluate(ctx).AsInteger);
        Assert.Equal("ab", new BinaryExpr(BinaryOperator.Concat, new LiteralExpr(SqlValue.FromText("a")), new LiteralExpr(SqlValue.FromText("b"))).Evaluate(ctx).AsText);
        Assert.Equal(1L, new BinaryExpr(BinaryOperator.BitwiseAnd, new LiteralExpr(SqlValue.FromInteger(3)), new LiteralExpr(SqlValue.FromInteger(1))).Evaluate(ctx).AsInteger);
        Assert.Equal(3L, new BinaryExpr(BinaryOperator.BitwiseOr, new LiteralExpr(SqlValue.FromInteger(2)), new LiteralExpr(SqlValue.FromInteger(1))).Evaluate(ctx).AsInteger);
        Assert.Equal(4L, new BinaryExpr(BinaryOperator.ShiftLeft, new LiteralExpr(SqlValue.FromInteger(1)), new LiteralExpr(SqlValue.FromInteger(2))).Evaluate(ctx).AsInteger);
        Assert.Equal(1L, new BinaryExpr(BinaryOperator.ShiftRight, new LiteralExpr(SqlValue.FromInteger(4)), new LiteralExpr(SqlValue.FromInteger(2))).Evaluate(ctx).AsInteger);
    }

    [Fact]
    public void BinaryExpr_Comparisons_And_Null()
    {
        var ctx = Ctx();
        Assert.Equal(1L, new BinaryExpr(BinaryOperator.NotEqual, new LiteralExpr(SqlValue.FromInteger(1)), new LiteralExpr(SqlValue.FromInteger(2))).Evaluate(ctx).AsInteger);
        Assert.Equal(1L, new BinaryExpr(BinaryOperator.LessOrEqual, new LiteralExpr(SqlValue.FromInteger(2)), new LiteralExpr(SqlValue.FromInteger(2))).Evaluate(ctx).AsInteger);
        Assert.Equal(1L, new BinaryExpr(BinaryOperator.Greater, new LiteralExpr(SqlValue.FromInteger(3)), new LiteralExpr(SqlValue.FromInteger(2))).Evaluate(ctx).AsInteger);
        Assert.Equal(1L, new BinaryExpr(BinaryOperator.GreaterOrEqual, new LiteralExpr(SqlValue.FromInteger(3)), new LiteralExpr(SqlValue.FromInteger(3))).Evaluate(ctx).AsInteger);
        Assert.True(new BinaryExpr(BinaryOperator.Equal, new LiteralExpr(SqlValue.Null), new LiteralExpr(SqlValue.FromInteger(1))).Evaluate(ctx).IsNull);
        Assert.Equal(0L, new BinaryExpr(BinaryOperator.Is, new LiteralExpr(SqlValue.Null), new LiteralExpr(SqlValue.FromInteger(1))).Evaluate(ctx).AsInteger);
    }

    [Fact]
    public void MoreExprs_Between_In_Like_Case_Cast_Collate()
    {
        var ctx = Ctx(("v", SqlValue.FromInteger(5)));
        Assert.Equal(0L, new BetweenExpr(new ColumnExpr("v"), new LiteralExpr(SqlValue.FromInteger(1)), new LiteralExpr(SqlValue.FromInteger(4)), negated: false).Evaluate(ctx).AsInteger);
        Assert.Equal(1L, new BetweenExpr(new ColumnExpr("v"), new LiteralExpr(SqlValue.FromInteger(1)), new LiteralExpr(SqlValue.FromInteger(4)), negated: true).Evaluate(ctx).AsInteger);

        Assert.Equal(1L, new InListExpr(new ColumnExpr("v"), new Expr[] { new LiteralExpr(SqlValue.FromInteger(5)) }, negated: false).Evaluate(ctx).AsInteger);
        Assert.Equal(0L, new InListExpr(new ColumnExpr("v"), new Expr[] { new LiteralExpr(SqlValue.FromInteger(5)) }, negated: true).Evaluate(ctx).AsInteger);

        var like = new LikeExpr(new LiteralExpr(SqlValue.FromText("Hello")), new LiteralExpr(SqlValue.FromText("H%")), null, false);
        Assert.Equal(1L, like.Evaluate(ctx).AsInteger);
        var likeNo = new LikeExpr(new LiteralExpr(SqlValue.FromText("Hello")), new LiteralExpr(SqlValue.FromText("h%")), null, false);
        Assert.Equal(0L, likeNo.Evaluate(ctx).AsInteger);

        var caseNoOperand = new CaseExpr(null, new[] {
            new CaseExpr.WhenBranch(new LiteralExpr(SqlValue.FromInteger(0)), new LiteralExpr(SqlValue.FromText("no"))),
            new CaseExpr.WhenBranch(new LiteralExpr(SqlValue.FromInteger(1)), new LiteralExpr(SqlValue.FromText("yes"))),
        }, new LiteralExpr(SqlValue.FromText("else")));
        Assert.Equal("yes", caseNoOperand.Evaluate(ctx).AsText);

        var cast = new CastExpr(new LiteralExpr(SqlValue.FromText("3.14")), "REAL");
        Assert.Equal(SqlType.Real, cast.Evaluate(ctx).Type);
        Assert.Equal(3.14, cast.Evaluate(ctx).AsReal, 3);

        var collate = new CollateExpr(new LiteralExpr(SqlValue.FromText("A")), "NOCASE");
        Assert.Equal("A", collate.Evaluate(ctx).AsText);
        Assert.Equal("NOCASE", collate.Collation);
    }

    [Fact]
    public void FunctionCallExpr_CoreFunctions()
    {
        var ctx = Ctx(("s", SqlValue.FromText("abc")), ("n", SqlValue.Null));
        Assert.Equal(3L, new FunctionCallExpr("length", new Expr[] { new ColumnExpr("s") }).Evaluate(ctx).AsInteger);
        Assert.Equal("ABC", new FunctionCallExpr("upper", new Expr[] { new ColumnExpr("s") }).Evaluate(ctx).AsText);
        Assert.Equal("abc", new FunctionCallExpr("lower", new Expr[] { new LiteralExpr(SqlValue.FromText("AbC")) }).Evaluate(ctx).AsText);
        Assert.True(new FunctionCallExpr("coalesce", new Expr[] { new ColumnExpr("n"), new LiteralExpr(SqlValue.FromInteger(7)) }).Evaluate(ctx).AsInteger == 7L);
        Assert.Equal(1L, new FunctionCallExpr("nullif", new Expr[] { new LiteralExpr(SqlValue.FromInteger(1)), new LiteralExpr(SqlValue.FromInteger(2)) }).Evaluate(ctx).AsInteger);
        Assert.Equal("integer", new FunctionCallExpr("typeof", new Expr[] { new LiteralExpr(SqlValue.FromInteger(1)) }).Evaluate(ctx).AsText.ToLowerInvariant());
        Assert.Equal(5L, new FunctionCallExpr("abs", new Expr[] { new LiteralExpr(SqlValue.FromInteger(-5)) }).Evaluate(ctx).AsInteger);
    }
}
