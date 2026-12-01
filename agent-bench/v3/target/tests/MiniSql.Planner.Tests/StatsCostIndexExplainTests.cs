using MiniSql.Core;
using MiniSql.Planner.Explain;
using MiniSql.Planner.IndexSupport;
using MiniSql.Planner.LogicalPlans;
using MiniSql.Planner.PlanBuilder;
using MiniSql.Planner.Statistics;
using CM = MiniSql.Planner.CostModel.CostModel;

namespace MiniSql.Planner.Tests;

public class StatsCostIndexExplainTests
{
    [Fact]
    public void StatsCatalog_StoresAndRetrieves()
    {
        var cat = new StatsCatalog();
        cat.AddOrUpdate("users", new TableStats("users", 100, new Dictionary<string, long> { ["id"] = 100 }));
        var s = cat.GetStats("users");
        Assert.NotNull(s);
        Assert.Equal(100L, s!.RowCount);
    }

    [Fact]
    public void CostModel_EstimatesScan()
    {
        var cat = new StatsCatalog();
        cat.AddOrUpdate("t", new TableStats("t", 50));
        var cm = new CM(cat);
        var plan = QueryPlanBuilder.Scan("t").Build();
        var est = cm.Estimate(plan);
        Assert.True(est.Cardinality >= 0);
    }

    [Fact]
    public void IndexSelector_SelectsIndex()
    {
        var sel = new IndexSelector();
        var idx = new IndexDefinition("idx_id", "t", new List<string> { "id" });
        var predicate = new MiniSql.Planner.ExpressionTree.BinaryExpr(new MiniSql.Planner.ExpressionTree.ColumnExpr("id"), MiniSql.Planner.ExpressionTree.BinaryOp.Equal, new MiniSql.Planner.ExpressionTree.LiteralExpr(SqlValue.FromInteger(1)));
        var res = sel.SelectIndex("t", new List<IndexDefinition> { idx }, predicate);
        Assert.NotNull(res);
    }

    [Fact]
    public void ExplainPlan_Renders()
    {
        var plan = QueryPlanBuilder.Scan("t").Filter(new MiniSql.Planner.ExpressionTree.BinaryExpr(new MiniSql.Planner.ExpressionTree.ColumnExpr("id"), MiniSql.Planner.ExpressionTree.BinaryOp.Equal, new MiniSql.Planner.ExpressionTree.LiteralExpr(SqlValue.FromInteger(1)))).Build();
        var text = ExplainPlan.Render(plan);
        Assert.Contains("SCAN TABLE", text);
        Assert.Contains("FILTER", text);
    }
}