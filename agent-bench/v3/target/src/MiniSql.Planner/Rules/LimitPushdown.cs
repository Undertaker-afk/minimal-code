using MiniSql.Planner.LogicalPlans;

namespace MiniSql.Planner.Rules;

/// <summary>LIMIT pushdown: pushes LIMIT through certain operators (e.g., Project) when safe.</summary>
public sealed class LimitPushdownRewriter
{
    public Plan Rewrite(Plan plan)
    {
        if (plan is not LogicalPlans.Limit limit) return RewriteRecursive(plan);
        var input = RewriteRecursive(limit.Input);
        // Push limit through Project
        if (input is LogicalPlans.Project proj)
        {
            var newInput = new LogicalPlans.Limit(proj.Input, limit.RowCount, limit.Offset);
            return new LogicalPlans.Project(newInput, proj.OutputExpressions);
        }
        // Push limit through Filter only if we are conservative (small heuristic): allow
        if (input is LogicalPlans.Filter filter)
        {
            var newInput = new LogicalPlans.Limit(filter.Input, limit.RowCount, limit.Offset);
            return new LogicalPlans.Filter(newInput, filter.Predicate);
        }
        if (ReferenceEquals(input, limit.Input)) return limit;
        return new LogicalPlans.Limit(input, limit.RowCount, limit.Offset);
    }

    private Plan RewriteRecursive(Plan plan)
    {
        return plan switch
        {
            LogicalPlans.Filter f => new LogicalPlans.Filter(RewriteRecursive(f.Input), f.Predicate),
            LogicalPlans.Project p => new LogicalPlans.Project(RewriteRecursive(p.Input), p.OutputExpressions),
            LogicalPlans.Sort s => new LogicalPlans.Sort(RewriteRecursive(s.Input), s.OrderByExpressions),
            LogicalPlans.Limit l => Rewrite(l),
            LogicalPlans.Join j => new LogicalPlans.Join(j.Inputs.Select(RewriteRecursive).ToArray(), j.JoinType, j.Predicate, j.Algorithm),
            LogicalPlans.Aggregate a => new LogicalPlans.Aggregate(RewriteRecursive(a.Input), a.GroupByExpressions, a.Aggregates),
            LogicalPlans.Distinct d => new LogicalPlans.Distinct(RewriteRecursive(d.Input), d.DistinctExpressions),
            _ => plan,
        };
    }
}
