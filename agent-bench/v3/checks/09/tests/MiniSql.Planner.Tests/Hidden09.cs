using MiniSql.Core;
using MiniSql.Planner.ExpressionTree;
using MiniSql.Planner.LogicalPlans;
using MiniSql.Planner.PlanBuilder;
using MiniSql.Planner.Rules;
using Xunit;

namespace MiniSql.Planner.Tests;

public class Hidden09
{
    private static Expr Pred() => new BinaryExpr(new ColumnExpr("x"), BinaryOp.Greater, new LiteralExpr(SqlValue.FromInteger(10)));

    // Walks single-input chains and fails if a Limit appears anywhere below a Filter.
    private static void AssertNoLimitBelowFilter(Plan p, bool underFilter = false)
    {
        switch (p)
        {
            case Limit l:
                Assert.False(underFilter, "LIMIT was pushed below a FILTER");
                AssertNoLimitBelowFilter(l.Input, underFilter); break;
            case Filter f: AssertNoLimitBelowFilter(f.Input, true); break;
            case Project pr: AssertNoLimitBelowFilter(pr.Input, underFilter); break;
            case Sort s: AssertNoLimitBelowFilter(s.Input, underFilter); break;
        }
    }

    private static Limit FindLimit(Plan p) => p switch
    {
        Limit l => l,
        Filter f => FindLimit(f.Input),
        Project pr => FindLimit(pr.Input),
        Sort s => FindLimit(s.Input),
        _ => throw new Xunit.Sdk.XunitException("no LIMIT in plan"),
    };

    [Fact]
    public void Limit_StaysAboveFilter()
    {
        var plan = QueryPlanBuilder.Scan("t").Filter(Pred()).Limit(5, 2).Build();
        var res = new LimitPushdownRewriter().Rewrite(plan);
        AssertNoLimitBelowFilter(res);
        var l = Assert.IsType<Limit>(res);
        Assert.Equal(5, l.RowCount);
        Assert.Equal(2, l.Offset);
        Assert.IsType<Filter>(l.Input);
    }

    [Fact]
    public void Limit_OverProjectOverFilter_StopsAtFilter()
    {
        var plan = QueryPlanBuilder.Scan("t").Filter(Pred()).Project(new ColumnExpr("x")).Limit(3).Build();
        var res = new LimitPushdownRewriter().Rewrite(plan);
        AssertNoLimitBelowFilter(res);
        var proj = Assert.IsType<Project>(res);
        var l = Assert.IsType<Limit>(proj.Input);
        Assert.Equal(3, l.RowCount);
        Assert.IsType<Filter>(l.Input);
    }

    [Fact]
    public void Limit_StillPushedThroughProject()
    {
        var plan = QueryPlanBuilder.Scan("t").Project(new ColumnExpr("x")).Limit(7).Build();
        var res = new LimitPushdownRewriter().Rewrite(plan);
        var proj = Assert.IsType<Project>(res);
        Assert.Equal(7, Assert.IsType<Limit>(proj.Input).RowCount);
    }

    [Fact]
    public void NestedLimitUnderSort_NotPushedBelowFilter()
    {
        var inner = QueryPlanBuilder.Scan("t").Filter(Pred()).Limit(4).Build();
        var plan = QueryPlanBuilder.From(inner).SortBy(new ColumnExpr("x")).Build();
        var res = new LimitPushdownRewriter().Rewrite(plan);
        AssertNoLimitBelowFilter(res);
        Assert.Equal(4, FindLimit(res).RowCount);
    }
}
