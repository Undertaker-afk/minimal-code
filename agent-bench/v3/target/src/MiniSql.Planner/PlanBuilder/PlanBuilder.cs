using MiniSql.Core;
using MiniSql.Planner.ExpressionTree;
using MiniSql.Planner.LogicalPlans;

namespace MiniSql.Planner.PlanBuilder;

/// <summary>
/// Fluent plan builder to construct logical plans stepwise.
/// </summary>
public sealed class QueryPlanBuilder
{
    private Plan _root;

    private QueryPlanBuilder(Plan root) { _root = root; }

    /// <summary>Begin a query from a table scan.</summary>
    public static QueryPlanBuilder Scan(string tableName, IReadOnlyList<string>? columns = null)
    {
        return new QueryPlanBuilder(new TableScan(tableName, columns));
    }

    /// <summary>Begin a query from a set of literal rows.</summary>
    public static QueryPlanBuilder Values(IReadOnlyList<Row> rows)
    {
        return new QueryPlanBuilder(new LogicalPlans.Values(rows));
    }

    /// <summary>Begin a query from an existing plan (for composition).</summary>
    public static QueryPlanBuilder From(Plan plan) => new QueryPlanBuilder(plan);

    /// <summary>Append a filter predicate.</summary>
    public QueryPlanBuilder Filter(Expr predicate)
    {
        _root = new LogicalPlans.Filter(_root, predicate);
        return this;
    }

    /// <summary>Append a projection.</summary>
    public QueryPlanBuilder Project(params Expr?[] exprs)
    {
        _root = new LogicalPlans.Project(_root, exprs);
        return this;
    }

    /// <summary>Append a projection by column names (pass-through refs).</summary>
    public QueryPlanBuilder ProjectColumns(params string[] cols)
    {
        var exprs = cols.Select(c => (Expr?)(Expr)new ColumnExpr(c)).ToList();
        _root = new LogicalPlans.Project(_root, exprs);
        return this;
    }

    /// <summary>Append an ORDER BY.</summary>
    public QueryPlanBuilder Sort(params (Expr Expr, bool Descending)[] orderBy)
    {
        _root = new LogicalPlans.Sort(_root, orderBy);
        return this;
    }

    /// <summary>Append ORDER BY ascending.</summary>
    public QueryPlanBuilder SortBy(params Expr[] orderBy)
    {
        _root = new LogicalPlans.Sort(_root, orderBy.Select(e => (e, false)).ToList());
        return this;
    }

    /// <summary>Append a LIMIT.</summary>
    public QueryPlanBuilder Limit(long limit, long? offset = null)
    {
        _root = new LogicalPlans.Limit(_root, limit, offset);
        return this;
    }

    /// <summary>Append DISTINCT.</summary>
    public QueryPlanBuilder Distinct(params Expr[] exprs)
    {
        _root = new LogicalPlans.Distinct(_root, exprs.Length > 0 ? exprs : null);
        return this;
    }

    /// <summary>Append DISTINCT on all columns.</summary>
    public QueryPlanBuilder DistinctAll()
    {
        _root = new LogicalPlans.Distinct(_root, null);
        return this;
    }

    /// <summary>Inner join with another builder/root plan.</summary>
    public QueryPlanBuilder Join(QueryPlanBuilder other, Expr? predicate = null, JoinAlgorithm algorithm = JoinAlgorithm.NestedLoops)
    {
        _root = new LogicalPlans.Join(_root, other.Build(), JoinType.Inner, predicate, algorithm);
        return this;
    }

    /// <summary>Inner join with an existing plan.</summary>
    public QueryPlanBuilder JoinPlan(Plan right, Expr? predicate = null, JoinAlgorithm algorithm = JoinAlgorithm.NestedLoops)
    {
        _root = new LogicalPlans.Join(_root, right, JoinType.Inner, predicate, algorithm);
        return this;
    }

    /// <summary>Left join with a plan.</summary>
    public QueryPlanBuilder LeftJoin(Plan right, Expr? predicate = null, JoinAlgorithm algorithm = JoinAlgorithm.NestedLoops)
    {
        _root = new LogicalPlans.Join(_root, right, JoinType.LeftOuter, predicate, algorithm);
        return this;
    }

    /// <summary>Cross join with a plan.</summary>
    public QueryPlanBuilder CrossJoin(Plan right)
    {
        _root = new LogicalPlans.Join(_root, right, JoinType.Cross, null, JoinAlgorithm.NestedLoops);
        return this;
    }

    /// <summary>Append an aggregate (GROUP BY).</summary>
    public QueryPlanBuilder Aggregate(IReadOnlyList<Expr?> groupBy, IReadOnlyList<(Expr Aggr, string Alias)> aggregates)
    {
        _root = new LogicalPlans.Aggregate(_root, groupBy, aggregates);
        return this;
    }

    /// <summary>Union with another plan.</summary>
    public QueryPlanBuilder Union(Plan right, bool all = false)
    {
        _root = new LogicalPlans.Union(_root, right, all);
        return this;
    }

    /// <summary>Build and return the current root plan.</summary>
    public Plan Build() => _root;
}
