using MiniSql.Planner.LogicalPlans;
using MiniSql.Planner.PlanBuilder;
using MiniSql.Planner.Rules;
using MiniSql.Planner.Statistics;

namespace MiniSql.Planner;

/// <summary>
/// High-level query planner facade that combines plan building and optimization.
/// </summary>
public sealed class QueryPlanner
{
    private readonly StatsCatalog _statsCatalog;
    private readonly QueryOptimizer _optimizer;

    public QueryPlanner(StatsCatalog? statsCatalog = null)
    {
        _statsCatalog = statsCatalog ?? new StatsCatalog();
        _optimizer = new QueryOptimizer(_statsCatalog);
    }

    public StatsCatalog Statistics => _statsCatalog;
    public QueryOptimizer Optimizer => _optimizer;

    /// <summary>Create a new plan builder.</summary>
    public QueryPlanBuilder CreateBuilder() => QueryPlanBuilder.Values(new List<MiniSql.Core.Row>());

    /// <summary>Optimize an existing plan.</summary>
    public OptimizationResult Optimize(Plan plan) => _optimizer.Optimize(plan);

    /// <summary>Build and optimize a plan.</summary>
    public OptimizationResult BuildAndOptimize(QueryPlanBuilder builder)
    {
        var plan = builder.Build();
        return _optimizer.Optimize(plan);
    }

    /// <summary>Explain a plan.</summary>
    public string Explain(Plan plan) => _optimizer.Explain(plan);
}