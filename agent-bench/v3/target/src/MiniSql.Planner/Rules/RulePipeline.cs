using MiniSql.Planner.LogicalPlans;
using MiniSql.Planner.Statistics;

namespace MiniSql.Planner.Rules;

/// <summary>
/// Orchestrates rule-based rewrites in a fixed sequence.
/// </summary>
public sealed class RulePipeline
{
    /// <summary>Options to control which rewrites run.</summary>
    public bool EnableConstantFolding { get; set; } = true;
    public bool EnablePredicateSimplification { get; set; } = true;
    public bool EnablePredicatePushdown { get; set; } = true;
    public bool EnableProjectionPruning { get; set; } = true;
    public bool EnableJoinReordering { get; set; } = true;
    public bool EnableLimitPushdown { get; set; } = true;

    private readonly StatsCatalog? _catalog;
    public RulePipeline(StatsCatalog? catalog = null) { _catalog = catalog; }

    /// <summary>Apply all enabled rules (multiple passes for convergence).</summary>
    public Plan Optimize(Plan plan, int maxPasses = 3)
    {
        var current = plan;
        for (int pass = 0; pass < maxPasses; pass++)
        {
            var next = ApplyOnce(current);
            if (ReferenceEquals(next, current)) break;
            current = next;
        }
        return current;
    }

    private Plan ApplyOnce(Plan plan)
    {
        var p = plan;
        if (EnablePredicateSimplification)
        {
            p = ApplyExprRewrite(p, new PredicateSimplifier());
        }
        if (EnableConstantFolding)
        {
            p = ApplyExprRewrite(p, new ConstantFoldRewriter());
        }
        if (EnablePredicatePushdown)
        {
            var pp = new PredicatePushdownRewriter();
            p = pp.Rewrite(p);
        }
        if (EnableProjectionPruning)
        {
            var pr = new ProjectionPruningRewriter();
            p = pr.Rewrite(p);
        }
        if (EnableLimitPushdown)
        {
            var lp = new LimitPushdownRewriter();
            p = lp.Rewrite(p);
        }
        if (EnableJoinReordering && _catalog != null)
        {
            var jr = new JoinReorderingRewriter(_catalog);
            p = jr.Rewrite(p);
        }
        else if (EnableJoinReordering && _catalog == null)
        {
            // If no catalog provided, still attempt with a temp empty catalog
            var jr = new JoinReorderingRewriter(new StatsCatalog());
            p = jr.Rewrite(p);
        }
        return p;
    }

    private Plan ApplyExprRewrite(Plan plan, ExpressionTree.ExprRewriter rewriter)
    {
        return WalkAndRewriteExprs(plan, rewriter);
    }

    private Plan WalkAndRewriteExprs(Plan plan, ExpressionTree.ExprRewriter rewriter)
    {
        return plan switch
        {
            LogicalPlans.Filter f => new LogicalPlans.Filter(WalkAndRewriteExprs(f.Input, rewriter), f.Predicate.Accept(rewriter)),
            LogicalPlans.Project p => new LogicalPlans.Project(WalkAndRewriteExprs(p.Input, rewriter),
                p.OutputExpressions.Select(e => e?.Accept(rewriter)).ToList()),
            LogicalPlans.Sort s => new LogicalPlans.Sort(WalkAndRewriteExprs(s.Input, rewriter),
                s.OrderByExpressions.Select(o => (o.Expr.Accept(rewriter), o.Descending)).ToList()),
            LogicalPlans.Limit l => new LogicalPlans.Limit(WalkAndRewriteExprs(l.Input, rewriter), l.RowCount, l.Offset),
            LogicalPlans.Distinct d => new LogicalPlans.Distinct(WalkAndRewriteExprs(d.Input, rewriter),
                d.DistinctExpressions?.Select(e => e.Accept(rewriter)).ToList()),
            LogicalPlans.Join j => new LogicalPlans.Join(j.Inputs.Select(i => WalkAndRewriteExprs(i, rewriter)).ToArray(), j.JoinType,
                j.Predicate?.Accept(rewriter), j.Algorithm),
            LogicalPlans.Aggregate a => new LogicalPlans.Aggregate(WalkAndRewriteExprs(a.Input, rewriter), a.GroupByExpressions,
                a.Aggregates.Select(ag => (ag.Aggr.Accept(rewriter), ag.Alias)).ToList()),
            LogicalPlans.Union u => new LogicalPlans.Union(WalkAndRewriteExprs(u.Left, rewriter), WalkAndRewriteExprs(u.Right, rewriter), u.All),
            _ => plan,
        };
    }
}