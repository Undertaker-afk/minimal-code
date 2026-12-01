using MiniSql.Core;
using MiniSql.Planner.ExpressionTree;
using MiniSql.Planner.LogicalPlans;
using MiniSql.Planner.PlanBuilder;
using MiniSql.Planner.Rules;
using MiniSql.Planner.Statistics;

namespace MiniSql.Planner.Tests;

public class MoreRuleAndPlanTests
{
    [Fact]
    public void JoinReordering_WithSmallJoins()
    {
        var t1 = QueryPlanBuilder.Scan("t1").Build();
        var t2 = QueryPlanBuilder.Scan("t2").Build();
        var t3 = QueryPlanBuilder.Scan("t3").Build();
        var join = new Join(new[] { t1, t2, t3 }, JoinType.Inner);
        var stats = new StatsCatalog();
        stats.AddOrUpdate("t1", new TableStats("t1", 100));
        stats.AddOrUpdate("t2", new TableStats("t2", 200));
        stats.AddOrUpdate("t3", new TableStats("t3", 50));
        var rewriter = new JoinReorderingRewriter(stats);
        var result = rewriter.Rewrite(join);
        Assert.NotNull(result);
    }

    [Fact]
    public void PlanBuilder_Values_CreatesValuesPlan()
    {
        var rows = new List<Row> { new Row(SqlValue.FromInteger(1)) };
        var plan = QueryPlanBuilder.Values(rows).Build();
        Assert.IsType<LogicalPlans.Values>(plan);
    }

    [Fact]
    public void PlanBuilder_Distinct_Sort()
    {
        var plan = QueryPlanBuilder.Scan("t")
            .Project(new ColumnExpr("x"))
            .Distinct(new[] { new ColumnExpr("x") })
            .Sort((new ColumnExpr("x"), true))
            .Build();
        Assert.IsType<LogicalPlans.Sort>(plan);
    }

    [Fact]
    public void ProjectionPruning_RewritesPlan()
    {
        var plan = QueryPlanBuilder.Scan("t")
            .Project(new ColumnExpr("a"), new ColumnExpr("b"), new ColumnExpr("c"))
            .Filter(new BinaryExpr(new ColumnExpr("a"), BinaryOp.Equal, new LiteralExpr(SqlValue.FromInteger(1))))
            .Build();
        var rewriter = new ProjectionPruningRewriter();
        var res = rewriter.Rewrite(plan);
        Assert.NotNull(res);
    }
}
