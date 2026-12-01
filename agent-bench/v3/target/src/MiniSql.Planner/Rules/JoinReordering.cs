using MiniSql.Planner.ExpressionTree;
using MiniSql.Planner.LogicalPlans;
using MiniSql.Planner.Statistics;

namespace MiniSql.Planner.Rules;

/// <summary>
/// Join reordering using cost-based greedy heuristic (left-deep trees).
/// Reorders joins of >= 2 tables to minimize estimated cardinality.
/// </summary>
public sealed class JoinReorderingRewriter
{
    private readonly StatsCatalog? _catalog;

    public JoinReorderingRewriter(StatsCatalog? catalog = null)
    {
        _catalog = catalog;
    }

    public Plan Rewrite(Plan plan)
    {
        return plan switch
        {
            Join join => RewriteJoin(join),
            Filter filter => new Filter(Rewrite(filter.Input), filter.Predicate),
            Project proj => new Project(Rewrite(proj.Input), proj.OutputExpressions),
            Aggregate agg => new Aggregate(Rewrite(agg.Input), agg.GroupByExpressions, agg.Aggregates),
            Sort sort => new Sort(Rewrite(sort.Input), sort.OrderByExpressions),
            Limit limit => new Limit(Rewrite(limit.Input), limit.RowCount, limit.Offset),
            Distinct dist => new Distinct(Rewrite(dist.Input), dist.DistinctExpressions),
            Union union => new Union(Rewrite(union.Left), Rewrite(union.Right), union.All),
            _ => plan,
        };
    }

    private Plan RewriteJoin(Join join)
    {
        // Rewrite inputs first
        var rewrittenInputs = join.Inputs.Select(Rewrite).ToArray();
        if (rewrittenInputs.Length <= 2)
        {
            return new Join(rewrittenInputs, join.JoinType, join.Predicate, join.Algorithm);
        }

        // For chains of joins (2+), try to reorder
        if (join.JoinType != JoinType.Inner || join.Predicate != null)
        {
            return new Join(rewrittenInputs, join.JoinType, join.Predicate, join.Algorithm);
        }

        var reordered = ReorderInnerJoins(rewrittenInputs);
        if (reordered.SequenceEqual(rewrittenInputs)) return new Join(rewrittenInputs, join.JoinType, join.Predicate, join.Algorithm);
        return new Join(reordered, JoinType.Inner, null, JoinAlgorithm.Hash);
    }

    private Plan[] ReorderInnerJoins(Plan[] inputs)
    {
        if (inputs.Length <= 2) return inputs;

        var order = new List<Plan> { inputs[0] };
        var remaining = new List<Plan>(inputs.Skip(1));

        while (remaining.Count > 0)
        {
            Plan? best = null;
            long bestEst = long.MaxValue;
            foreach (var candidate in remaining)
            {
                var est = EstimateLeftDeep(order, candidate);
                if (est < bestEst)
                {
                    bestEst = est;
                    best = candidate;
                }
            }
            if (best == null) break;
            order.Add(best);
            remaining.Remove(best);
        }

        return order.ToArray();
    }

    private long EstimateLeftDeep(List<Plan> leftSide, Plan candidate)
    {
        var leftCard = EstimateCardinality(leftSide.FirstOrDefault() ?? candidate);
        foreach (var p in leftSide.Skip(1))
            leftCard = Math.Max(1, (leftCard * EstimateCardinality(p)) / 100);
        var candCard = EstimateCardinality(candidate);
        return Math.Max(1, (leftCard * candCard) / 100);
    }

    private long EstimateCardinality(Plan plan)
    {
        return plan switch
        {
            TableScan ts => _catalog?.GetStats(ts.TableName)?.RowCount ?? 1000L,
            IndexScan iscan => _catalog?.GetStats(iscan.TableName)?.RowCount ?? 1000L,
            Filter f => EstimateCardinality(f.Input) / 10L,
            Project p => EstimateCardinality(p.Input),
            Join j => Math.Max(1, j.Inputs.Select(EstimateCardinality).Aggregate((a, b) => a * b) / 1000L),
            Limit l => Math.Min(EstimateCardinality(l.Input), l.RowCount ?? EstimateCardinality(l.Input)),
            Aggregate agg => agg.GroupByExpressions.Count > 0 ? Math.Max(1, EstimateCardinality(agg.Input) / 10L) : 1L,
            Distinct dist => Math.Max(1, EstimateCardinality(dist.Input) / 2L),
            Sort s => EstimateCardinality(s.Input),
            Values v => v.Rows.Count,
            Union u => EstimateCardinality(u.Left) + EstimateCardinality(u.Right),
            _ => 1000L
        };
    }
}