using MiniSql.Planner.Explain;
using MiniSql.Planner.LogicalPlans;
using MiniSql.Planner.Rules;
using MiniSql.Planner.Statistics;
using MiniSql.Planner.Validation;
using CostModelType = MiniSql.Planner.CostModel.CostModel;
using CostEstimateType = MiniSql.Planner.CostModel.CostEstimate;

namespace MiniSql.Planner;

/// <summary>
/// Top-level query optimizer entry point that applies rule-based rewrites and cost estimation.
/// </summary>
public sealed class QueryOptimizer
{
    private readonly StatsCatalog _statsCatalog;
    private readonly CostModelType _costModel;
    private readonly RulePipeline _pipeline;
    private readonly bool _enableValidation;

    public QueryOptimizer(StatsCatalog? statsCatalog = null, RulePipeline? pipeline = null, bool enableValidation = true)
    {
        _statsCatalog = statsCatalog ?? new StatsCatalog();
        _costModel = new CostModelType(_statsCatalog);
        _pipeline = pipeline ?? new RulePipeline();
        _enableValidation = enableValidation;
    }

    public StatsCatalog Statistics => _statsCatalog;
    public CostModelType CostModel => _costModel;
    public RulePipeline Pipeline => _pipeline;

    /// <summary>Optimize a logical plan through rule pipeline and validation.</summary>
    public OptimizationResult Optimize(Plan plan)
    {
        var optimized = _pipeline.Optimize(plan);
        if (_enableValidation)
        {
            var validator = new PlanValidator();
            var isValid = validator.Validate(optimized);
            if (!isValid)
                return new OptimizationResult(optimized, _costModel.Estimate(optimized), false, validator.Errors);
        }
        return new OptimizationResult(optimized, _costModel.Estimate(optimized), true, Array.Empty<string>());
    }

    /// <summary>Estimate the cost of a plan.</summary>
    public CostEstimateType EstimateCost(Plan plan) => _costModel.Estimate(plan);

    /// <summary>Explain a plan in text form.</summary>
    public string Explain(Plan plan) => ExplainPlan.Render(plan);
}

/// <summary>Result of optimizing a logical plan.</summary>
public sealed class OptimizationResult
{
    public Plan OptimizedPlan { get; }
    public CostEstimateType EstimatedCost { get; }
    public bool IsValid { get; }
    public IReadOnlyList<string> ValidationErrors { get; }

    public OptimizationResult(Plan optimizedPlan, CostEstimateType estimatedCost, bool isValid, IReadOnlyList<string> validationErrors)
    {
        OptimizedPlan = optimizedPlan;
        EstimatedCost = estimatedCost;
        IsValid = isValid;
        ValidationErrors = validationErrors;
    }

    public string Explain() => ExplainPlan.Render(OptimizedPlan);
}