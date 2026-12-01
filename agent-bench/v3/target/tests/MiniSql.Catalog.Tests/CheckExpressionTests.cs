using MiniSql.Catalog.Checks;
using MiniSql.Core;

namespace MiniSql.Catalog.Tests;

public class CheckExpressionTests
{
    [Fact]
    public void Parse_And_Evaluate_True_Expression()
    {
        var expr = CheckExpression.Parse("x > 5");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(10) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_And_Evaluate_False_Expression()
    {
        var expr = CheckExpression.Parse("x > 5");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(3) };
        Assert.False(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_And_Evaluate_Unknown_When_Null()
    {
        var expr = CheckExpression.Parse("x > 5");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.Null };
        Assert.Null(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Comparison_Equality()
    {
        var expr = CheckExpression.Parse("x = 5");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(5) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Comparison_NotEqual()
    {
        var expr = CheckExpression.Parse("x <> 5");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(3) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Comparison_LessThan()
    {
        var expr = CheckExpression.Parse("x < 10");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(5) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Comparison_GreaterThan()
    {
        var expr = CheckExpression.Parse("x > 10");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(15) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Comparison_LessOrEqual()
    {
        var expr = CheckExpression.Parse("x <= 5");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(5) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Comparison_GreaterOrEqual()
    {
        var expr = CheckExpression.Parse("x >= 5");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(7) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Logical_And()
    {
        var expr = CheckExpression.Parse("x > 0 AND y < 10");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(5), ["y"] = SqlValue.FromInteger(3) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Logical_And_False_Left()
    {
        var expr = CheckExpression.Parse("x > 0 AND y < 10");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(-1), ["y"] = SqlValue.FromInteger(3) };
        Assert.False(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Logical_And_False_Right()
    {
        var expr = CheckExpression.Parse("x > 0 AND y < 10");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(5), ["y"] = SqlValue.FromInteger(15) };
        Assert.False(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Logical_Or()
    {
        var expr = CheckExpression.Parse("x > 0 OR y < 1");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(-1), ["y"] = SqlValue.FromInteger(0) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Logical_Or_False()
    {
        var expr = CheckExpression.Parse("x > 0 OR y < 1");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(-1), ["y"] = SqlValue.FromInteger(5) };
        Assert.False(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Is_Null()
    {
        var expr = CheckExpression.Parse("x IS NULL");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.Null };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Is_Not_Null()
    {
        var expr = CheckExpression.Parse("x IS NOT NULL");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(1) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Between()
    {
        var expr = CheckExpression.Parse("x BETWEEN 1 AND 10");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(5) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Between_Not()
    {
        var expr = CheckExpression.Parse("x NOT BETWEEN 1 AND 10");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(15) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_In()
    {
        var expr = CheckExpression.Parse("x IN (1, 2, 3)");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(2) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_In_Not()
    {
        var expr = CheckExpression.Parse("x NOT IN (1, 2, 3)");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(5) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Arithmetic_Expr()
    {
        var expr = CheckExpression.Parse("x + y > 5");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(2), ["y"] = SqlValue.FromInteger(4) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Arithmetic_Expr_Unknown()
    {
        var expr = CheckExpression.Parse("x + y > 5");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.Null, ["y"] = SqlValue.FromInteger(4) };
        Assert.Null(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Complex_Expression()
    {
        var expr = CheckExpression.Parse("x > 5 AND (y < 10 OR z = 3)");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(6), ["y"] = SqlValue.FromInteger(3), ["z"] = SqlValue.FromInteger(3) };
        Assert.True(expr.Evaluate(row));
    }

    [Fact]
    public void Parse_Complex_Expression_False()
    {
        var expr = CheckExpression.Parse("x > 5 AND (y < 10 OR z = 3)");
        var row = new Dictionary<string, SqlValue> { ["x"] = SqlValue.FromInteger(4), ["y"] = SqlValue.FromInteger(3), ["z"] = SqlValue.FromInteger(3) };
        Assert.False(expr.Evaluate(row));
    }

    [Fact]
    public void Evaluate_With_ColumnNamesAndValues()
    {
        var expr = CheckExpression.Parse("x > 5");
        var result = expr.Evaluate(["x"], [SqlValue.FromInteger(10)]);
        Assert.True(result);
    }

    [Fact]
    public void TryRenameIdentifier_Basic()
    {
        var result = CheckExpression.TryRenameIdentifier("SELECT x + 1", "x", "col");
        Assert.Equal("SELECT col + 1", result);
    }

    [Fact]
    public void TryRenameIdentifier_In_String()
    {
        var result = CheckExpression.TryRenameIdentifier("x > 'hello x'", "x", "col");
        Assert.Equal("col > 'hello x'", result); // bare x renamed, x inside quotes preserved
    }

    [Fact]
    public void TryRenameIdentifier_Not_Found()
    {
        var result = CheckExpression.TryRenameIdentifier("y > 5", "x", "col");
        Assert.Equal("y > 5", result);
    }
}
