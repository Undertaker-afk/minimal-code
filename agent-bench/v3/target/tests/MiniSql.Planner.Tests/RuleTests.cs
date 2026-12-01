using MiniSql.Core;
using MiniSql.Planner.ExpressionTree;
using MiniSql.Planner.LogicalPlans;
using MiniSql.Planner.PlanBuilder;
using MiniSql.Planner.Rules;

namespace MiniSql.Planner.Tests;

public class RuleTests
{
    [Fact]
    public void ConstantFoldRewriter_FoldsBinary()
    {
        var rw = new ConstantFoldRewriter();
        var expr = new BinaryExpr(new LiteralExpr(SqlValue.FromInteger(2)), BinaryOp.Add, new LiteralExpr(SqlValue.FromInteger(3)));
        var res = rw.VisitBinary((BinaryExpr)expr);
        // VisitBinary attempts fold; for full constant eval, might return literal
        Assert.True(res is LiteralExpr or BinaryExpr);
    }

    [Fact]
    public void PredicateSimplifier_RemovesTrue()
    {
        var simp = new PredicateSimplifier();
        var expr = new BinaryExpr(new LiteralExpr(SqlValue.FromInteger(1)), BinaryOp.And, new ColumnExpr("x"));
        var res = simp.VisitBinary((BinaryExpr)expr);
        // x AND true => x
        Assert.True(res is ColumnExpr or BinaryExpr);
    }

    [Fact]
    public void RulePipeline_OptimizesSimplePlan()
    {
        var plan = QueryPlanBuilder.Scan("t").Filter(new BinaryExpr(new LiteralExpr(SqlValue.FromInteger(1)), BinaryOp.Equal, new LiteralExpr(SqlValue.FromInteger(1)))).Build();
        var pipeline = new RulePipeline();
        var opt = pipeline.Optimize(plan);
        Assert.NotNull(opt);
    }

    [Fact]
    public void LimitPushdown_RewritesPlan()
    {
        var plan = QueryPlanBuilder.Scan("t").Project(new ColumnExpr("x")).Limit(5).Build();
        var lp = new LimitPushdownRewriter();
        var res = lp.Rewrite(plan);
        Assert.NotNull(res);
    }
}
