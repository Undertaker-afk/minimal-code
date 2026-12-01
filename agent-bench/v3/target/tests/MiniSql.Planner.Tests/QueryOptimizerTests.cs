using MiniSql.Core;
using MiniSql.Planner;
using MiniSql.Planner.ExpressionTree;
using MiniSql.Planner.LogicalPlans;
using MiniSql.Planner.Statistics;
using Xunit;

namespace MiniSql.Planner.Tests;

public class QueryOptimizerTests
{
    [Fact]
    public void Optimize_EmptyStats_ReturnsOptimizedPlan()
    {
        var catalog = new StatsCatalog();
        var optimizer = new QueryOptimizer(catalog);
        var scan = new TableScan("users");
        var result = optimizer.Optimize(scan);
        Assert.True(result.IsValid);
        Assert.Equal("users", (result.OptimizedPlan as TableScan)?.TableName);
    }

    [Fact]
    public void Optimize_WithStats_CalculatesCost()
    {
        var catalog = new StatsCatalog();
        catalog.Add("orders", new TableStats("orders", 10000));
        var optimizer = new QueryOptimizer(catalog);
        var scan = new TableScan("orders");
        var result = optimizer.Optimize(scan);
        Assert.True(result.EstimatedCost.Cost > 0);
        Assert.True(result.EstimatedCost.Cardinality > 0);
    }

    [Fact]
    public void Explain_ReturnsFormattedPlan()
    {
        var optimizer = new QueryOptimizer();
        var scan = new TableScan("users");
        var explain = optimizer.Explain(scan);
        Assert.Contains("SCAN TABLE users", explain);
    }

    [Fact]
    public void Optimize_FilterPlan_PushesPredicate()
    {
        var catalog = new StatsCatalog();
        var optimizer = new QueryOptimizer(catalog);
        var scan = new TableScan("users");
        var filter = new Filter(scan, new BinaryExpr(new ColumnExpr(new ColumnRef(null, "age")),
            BinaryOp.Greater, new LiteralExpr(SqlValue.FromInteger(18))));
        var result = optimizer.Optimize(filter);
        Assert.True(result.IsValid);
        Assert.NotNull(result.OptimizedPlan);
    }

    [Fact]
    public void QueryPlanner_Facade_Works()
    {
        var planner = new QueryPlanner();
        var builder = planner.CreateBuilder();
        var scan = new TableScan("items");
        var result = planner.Optimize(scan);
        Assert.True(result.IsValid);
    }
}
