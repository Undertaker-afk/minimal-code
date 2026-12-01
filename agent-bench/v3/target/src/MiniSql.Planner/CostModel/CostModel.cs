using MiniSql.Planner.ExpressionTree;
using MiniSql.Planner.LogicalPlans;
using MiniSql.Planner.Statistics;

namespace MiniSql.Planner.CostModel;

/// <summary>Estimated cost and cardinality for a plan subtree.</summary>
public readonly record struct CostEstimate(double Cost, long Cardinality)
{
    public static CostEstimate Zero => new(0, 0);
}

/// <summary>Cost model for estimating plan execution cost using statistics.</summary>
public sealed class CostModel
{
    private readonly StatsCatalog _catalog;

    private const double SeqScanPerRow = 1.0;
    private const double IndexRangePerRow = 0.5;
    private const double JoinPair = 0.5;
    private const double FilterPerRow = 0.1;
    private const double SortPerRow = 0.4;
    private const double SortFactor = 0.5;
    private const double AggregatePerRow = 0.3;
    private const double DistinctPerRow = 0.2;
    private const double ProjectPerRow = 0.05;

    public CostModel(StatsCatalog catalog)
    {
        _catalog = catalog ?? throw new ArgumentNullException(nameof(catalog));
    }

    public CostEstimate Estimate(Plan plan)
    {
        return plan switch
        {
            TableScan ts => EstimateTableScan(ts),
            IndexScan iscan => EstimateIndexScan(iscan),
            Filter f => EstimateFilter(f),
            Project p => EstimateProject(p),
            Join j => EstimateJoin(j),
            Aggregate a => EstimateAggregate(a),
            Sort s => EstimateSort(s),
            Limit l => EstimateLimit(l),
            Distinct d => EstimateDistinct(d),
            Union u => EstimateUnion(u),
            Values v => new CostEstimate(v.Rows.Count * 0.01, v.Rows.Count),
            _ => new CostEstimate(1000, 1000),
        };
    }

    private CostEstimate EstimateTableScan(TableScan ts)
    {
        var stats = _catalog.GetStats(ts.TableName);
        var rows = stats?.RowCount ?? 1000L;
        return new CostEstimate(rows * SeqScanPerRow, rows);
    }

    private CostEstimate EstimateIndexScan(IndexScan iscan)
    {
        var stats = _catalog.GetStats(iscan.TableName);
        var rows = stats?.RowCount ?? 1000L;
        var selectivity = EstimateSelectivity(iscan.SearchPredicate);
        var estimatedRows = Math.Max(1L, (long)(rows * selectivity));
        return new CostEstimate(estimatedRows * IndexRangePerRow + 5.0, estimatedRows);
    }

    private CostEstimate EstimateFilter(Filter filter)
    {
        var child = Estimate(filter.Input);
        var selectivity = EstimateSelectivity(filter.Predicate);
        var outRows = Math.Max(1L, (long)(child.Cardinality * selectivity));
        return new CostEstimate(child.Cost + child.Cardinality * FilterPerRow, outRows);
    }

    private CostEstimate EstimateProject(Project proj)
    {
        var child = Estimate(proj.Input);
        return new CostEstimate(child.Cost + child.Cardinality * ProjectPerRow, child.Cardinality);
    }

    private CostEstimate EstimateJoin(Join join)
    {
        if (join.Inputs.Length == 0) return CostEstimate.Zero;
        var inputEsts = join.Inputs.Select(Estimate).ToArray();
        var left = inputEsts[0];
        var resultCard = left.Cardinality;
        var resultCost = left.Cost;
        for (int i = 1; i < inputEsts.Length; i++)
        {
            var right = inputEsts[i];
            // Use histogram-based selectivity if available
            var selectivity = EstimateJoinSelectivity(left, right, join.Inputs.Skip(1).Take(i));
            resultCard = Math.Max(1L, (long)(resultCard * right.Cardinality * selectivity));
            resultCost += right.Cost + (resultCard * right.Cardinality * JoinPair);
            resultCard = Math.Max(1L, resultCard);
            left = new CostEstimate(resultCost, resultCard);
        }
        return new CostEstimate(resultCost, resultCard);
    }

    private double EstimateJoinSelectivity(CostEstimate left, CostEstimate right, IEnumerable<Plan> joinInputs)
    {
        var baseSel = 0.1;
        // Simple heuristic: if any join input has Filter with equality, tighten
        foreach (var input in joinInputs)
        {
            if (input is Filter f && f.Predicate is BinaryExpr be && be.Op == BinaryOp.Equal)
            {
                return baseSel * 0.1;
            }
        }
        return baseSel;
    }

    private CostEstimate EstimateAggregate(Aggregate agg)
    {
        var child = Estimate(agg.Input);
        long groupCount;
        if (agg.GroupByExpressions.Count > 0)
            groupCount = Math.Max(1L, (long)(child.Cardinality * 0.5 / Math.Max(1, agg.GroupByExpressions.Count)));
        else
            groupCount = 1L;
        return new CostEstimate(child.Cost + child.Cardinality * AggregatePerRow, groupCount);
    }

    private CostEstimate EstimateSort(Sort sort)
    {
        var child = Estimate(sort.Input);
        var cost = child.Cost + child.Cardinality * SortPerRow * Math.Log2(Math.Max(2, child.Cardinality));
        return new CostEstimate(cost, child.Cardinality);
    }

    private CostEstimate EstimateLimit(Limit limit)
    {
        var child = Estimate(limit.Input);
        var limitRows = limit.RowCount ?? child.Cardinality;
        var outRows = Math.Min(child.Cardinality, limitRows + (limit.Offset ?? 0));
        var frac = outRows / Math.Max(1.0, child.Cardinality);
        return new CostEstimate(child.Cost * Math.Min(1.0, frac), outRows);
    }

    private CostEstimate EstimateDistinct(Distinct distinct)
    {
        var child = Estimate(distinct.Input);
        var outRows = Math.Max(1L, (long)(child.Cardinality * 0.8));
        return new CostEstimate(child.Cost + child.Cardinality * DistinctPerRow, outRows);
    }

    private CostEstimate EstimateUnion(Union union)
    {
        var left = Estimate(union.Left);
        var right = Estimate(union.Right);
        var rows = left.Cardinality + right.Cardinality;
        if (!union.All) rows = (long)(rows * 0.9);
        return new CostEstimate(left.Cost + right.Cost, rows);
    }

    private double EstimateSelectivity(Expr? predicate)
    {
        if (predicate == null) return 1.0;
        if (predicate is BinaryExpr be)
        {
            return be.Op switch
            {
                BinaryOp.Equal => 0.1,
                BinaryOp.NotEqual => 0.9,
                BinaryOp.Less or BinaryOp.LessOrEqual or BinaryOp.Greater or BinaryOp.GreaterOrEqual => 0.33,
                BinaryOp.Like => 0.25,
                BinaryOp.And => Math.Min(EstimateSelectivityExpr(be.Left), EstimateSelectivityExpr(be.Right)),
                BinaryOp.Or => Math.Min(1.0, EstimateSelectivityExpr(be.Left) + EstimateSelectivityExpr(be.Right)),
                _ => 0.5,
            };
        }
        if (predicate is IsNullExpr) return 0.1;
        if (predicate is InExpr ie) return Math.Min(0.5, ie.Values.Count * 0.05);
        return 0.5;
    }

    private double EstimateSelectivityExpr(Expr e) => EstimateSelectivity(e);
}