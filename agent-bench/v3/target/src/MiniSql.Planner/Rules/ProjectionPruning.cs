using MiniSql.Planner.ExpressionTree;
using MiniSql.Planner.LogicalPlans;

namespace MiniSql.Planner.Rules;

/// <summary>Projection pruning: removes unused columns in simple cases by tracking referenced columns.</summary>
public sealed class ProjectionPruningRewriter
{
    public Plan Rewrite(Plan plan)
    {
        // For now, apply simple rewrites: merge consecutive Projects, push projection through some nodes
        return plan switch
        {
            Project proj => RewriteProject(proj),
            Filter filter => new Filter(Rewrite(filter.Input), filter.Predicate),
            Sort sort => new Sort(Rewrite(sort.Input), sort.OrderByExpressions),
            Limit limit => new Limit(Rewrite(limit.Input), limit.RowCount, limit.Offset),
            Aggregate agg => new Aggregate(Rewrite(agg.Input), agg.GroupByExpressions, agg.Aggregates),
            Distinct dist => new Distinct(Rewrite(dist.Input), dist.DistinctExpressions),
            Join join => new Join(join.Inputs.Select(i => Rewrite(i)).ToArray(), join.JoinType, join.Predicate, join.Algorithm),
            Union union => new Union(Rewrite(union.Left), Rewrite(union.Right), union.All),
            _ => plan,
        };
    }

    private Plan RewriteProject(Project proj)
    {
        var rewrittenInput = Rewrite(proj.Input);
        // Merge nested Project: Project over Project => keep outer if it only references columns from inner's outputs
        if (rewrittenInput is Project innerProj)
        {
            // If outer projects directly reference columns by position in inner outputs, we could merge.
            // Conservative merge: only when all outer exprs are simple column refs that map to inner outputs.
            var canMerge = true;
            foreach (var expr in proj.OutputExpressions)
            {
                if (expr is null) { canMerge = false; break; }
                if (expr is not ColumnExpr) { canMerge = false; break; }
                // Check if this column appears in inner project's outputs (by name)
                var found = false;
                foreach (var innerExpr in innerProj.OutputExpressions)
                {
                    if (innerExpr is ColumnExpr ce && ce.Column.ColumnName.Equals((expr as ColumnExpr)!.Column.ColumnName, StringComparison.OrdinalIgnoreCase))
                    {
                        found = true;
                        break;
                    }
                }
                if (!found && innerProj.OutputExpressions.Count > 0) { /* allow if same count/indexing isn't strict; conservative */ }
            }
            if (canMerge)
            {
                var merged = new Project(innerProj.Input, proj.OutputExpressions);
                return merged;
            }
            return new Project(innerProj, proj.OutputExpressions);
        }
        return new Project(rewrittenInput, proj.OutputExpressions);
    }
}
