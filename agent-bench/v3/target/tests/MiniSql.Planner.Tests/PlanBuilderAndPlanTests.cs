using MiniSql.Core;
using MiniSql.Planner.ExpressionTree;
using MiniSql.Planner.LogicalPlans;
using MiniSql.Planner.PlanBuilder;

namespace MiniSql.Planner.Tests;

public class PlanBuilderAndPlanTests
{
    [Fact]
    public void Build_ScanPlan()
    {
        var plan = QueryPlanBuilder.Scan("users").Build();
        Assert.IsType<TableScan>(plan);
        Assert.Equal("users", ((TableScan)plan).TableName);
    }

    [Fact]
    public void Build_FilterProjectLimit()
    {
        var plan = QueryPlanBuilder.Scan("users")
            .Filter(new BinaryExpr(new ColumnExpr("age"), BinaryOp.Greater, new LiteralExpr(SqlValue.FromInteger(18))))
            .Project(new ColumnExpr("name"), new ColumnExpr("age"))
            .Limit(10, 5)
            .Build();
        Assert.IsType<LogicalPlans.Limit>(plan);
        var limit = (LogicalPlans.Limit)plan;
        Assert.Equal(10L, limit.RowCount);
        Assert.Equal(5L, limit.Offset);
    }

    [Fact]
    public void Build_JoinPlans()
    {
        var p = QueryPlanBuilder.Scan("a").JoinPlan(
            QueryPlanBuilder.Scan("b").Build(),
            new BinaryExpr(new ColumnExpr("a", "id"), BinaryOp.Equal, new ColumnExpr("b", "id")));
        Assert.IsType<LogicalPlans.Join>(p.Build());
    }

    [Fact]
    public void ValuesPlan_Created()
    {
        var rows = new List<Row> { new Row(SqlValue.FromInteger(1), SqlValue.FromText("a")) };
        var plan = QueryPlanBuilder.Values(rows).Build();
        Assert.IsType<LogicalPlans.Values>(plan);
    }
}
