using MiniSql.Core;
using MiniSql.Planner.ExpressionTree;
using MiniSql.Planner.LogicalPlans;
using MiniSql.Planner.PlanBuilder;
using MiniSql.Planner.Validation;

namespace MiniSql.Planner.Tests;

public class PlanValidationTests
{
    [Fact]
    public void Validate_ValidPlan_ReturnsTrue()
    {
        var plan = QueryPlanBuilder.Scan("users").Filter(new BinaryExpr(new ColumnExpr("id"), BinaryOp.Equal, new LiteralExpr(SqlValue.FromInteger(1)))).Build();
        var val = new PlanValidator();
        Assert.True(val.Validate(plan));
    }

    [Fact]
    public void Validate_TableScan_EmptyName_ReturnsFalse()
    {
        var scan = new TableScan("");
        var val = new PlanValidator();
        Assert.False(val.Validate(scan));
        Assert.NotEmpty(val.Errors);
    }

    [Fact]
    public void Validate_LimitNegative_ReturnsFalse()
    {
        var plan = new Limit(new TableScan("t"), -5);
        var val = new PlanValidator();
        Assert.False(val.Validate(plan));
        Assert.NotEmpty(val.Errors);
    }
}
