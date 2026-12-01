using MiniSql.Planner.ExpressionTree;
using MiniSql.Planner.LogicalPlans;

namespace MiniSql.Planner.Rules;

/// <summary>
/// Pushes predicates down toward scans where possible (very conservative).
/// </summary>
public sealed class PredicatePushdownRewriter
{
    public Plan Rewrite(Plan plan)
    {
        return RewritePlan(plan);
    }

    private Plan RewritePlan(Plan plan)
    {
        return plan switch
        {
            Filter f => RewriteFilter(f),
            Project p => RewriteProject(p),
            Join j => RewriteJoin(j),
            Sort s => new Sort(RewritePlan(s.Input), s.OrderByExpressions),
            Distinct d => new Distinct(RewritePlan(d.Input), d.DistinctExpressions),
            Limit l => new Limit(RewritePlan(l.Input), l.RowCount, l.Offset),
            Aggregate a => new Aggregate(RewritePlan(a.Input), a.GroupByExpressions, a.Aggregates),
            Union u => new Union(RewritePlan(u.Left), RewritePlan(u.Right), u.All),
            LogicalPlans.Values v => new LogicalPlans.Values(v.Rows),
            _ => plan
        };
    }

    private Plan RewriteFilter(Filter f)
    {
        var newInput = RewritePlan(f.Input);
        if (ReferenceEquals(newInput, f.Input))
            return f;
        if (newInput is Filter f2)
        {
            var merged = new BinaryExpr(f2.Predicate, BinaryOp.And, f.Predicate);
            return new Filter(RewritePlan(f2.Input), merged);
        }
        if (newInput is Project p)
        {
            var refs = ColumnRefCollector.Collect(f.Predicate);
            var projCols = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var pe in p.OutputExpressions)
            {
                if (pe == null) continue;
                foreach (var c in ColumnRefCollector.Collect(pe))
                    projCols.Add(c.ColumnName);
            }
            var allCovered = refs.Count == 0 || refs.All(r => projCols.Contains(r.ColumnName));
            if (allCovered)
                return new Project(new Filter(RewritePlan(p.Input), f.Predicate), p.OutputExpressions);
        }
        return new Filter(newInput, f.Predicate);
    }

    private Plan RewriteProject(Project p)
    {
        var newInput = RewritePlan(p.Input);
        if (ReferenceEquals(newInput, p.Input)) return p;
        return new Project(newInput, p.OutputExpressions);
    }

    private Plan RewriteJoin(Join join)
    {
        var newLeft = RewritePlan(join.Inputs.Length > 0 ? join.Inputs[0] : join.Inputs[0]);
        if (join.Inputs.Length == 1)
        {
            return new Join(new[] { newLeft }, join.JoinType, join.Predicate, join.Algorithm);
        }
        var newRight = RewritePlan(join.Inputs[1]);
        if (ReferenceEquals(newLeft, join.Inputs[0]) && ReferenceEquals(newRight, join.Inputs[1]))
            return join;
        return new Join(newLeft, newRight, join.JoinType, join.Predicate, join.Algorithm);
    }
}
