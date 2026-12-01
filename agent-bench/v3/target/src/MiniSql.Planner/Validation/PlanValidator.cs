using MiniSql.Planner.ExpressionTree;
using MiniSql.Planner.LogicalPlans;

namespace MiniSql.Planner.Validation;

/// <summary>
/// Validates logical plan structure and basic invariants (names, offsets/limits, join shapes).
/// </summary>
public sealed class PlanValidator
{
    /// <summary>Validation error messages collected during the last <see cref="Validate"/> call.</summary>
    public List<string> Errors { get; } = new();

    /// <summary>Returns true if the plan is valid; errors are in <see cref="Errors"/>.</summary>
    public bool Validate(Plan plan)
    {
        Errors.Clear();
        Visit(plan);
        return Errors.Count == 0;
    }

    private void Visit(Plan plan)
    {
        switch (plan)
        {
            case TableScan ts:
                if (string.IsNullOrWhiteSpace(ts.TableName))
                    Errors.Add("TableScan: TableName must not be empty.");
                break;
            case IndexScan iscan:
                if (string.IsNullOrWhiteSpace(iscan.TableName))
                    Errors.Add("IndexScan: TableName must not be empty.");
                if (string.IsNullOrWhiteSpace(iscan.IndexName))
                    Errors.Add("IndexScan: IndexName must not be empty.");
                if (iscan.SearchPredicate != null) ValidateExpr(iscan.SearchPredicate);
                break;
            case Filter f:
                if (f.Predicate == null)
                    Errors.Add("Filter: Predicate must not be null.");
                else ValidateExpr(f.Predicate);
                Visit(f.Input);
                break;
            case Project p:
                Visit(p.Input);
                foreach (var e in p.OutputExpressions)
                {
                    if (e == null)
                    {
                        // Allow null as placeholder (e.g. SELECT * semantics); no validation.
                        continue;
                    }
                    ValidateExpr(e);
                }
                break;
            case Join j:
                if (j.Inputs == null || j.Inputs.Length < 2)
                {
                    Errors.Add("Join: must have at least 2 inputs.");
                }
                else
                {
                    foreach (var input in j.Inputs)
                    {
                        if (input != null) Visit(input);
                    }
                }
                if (j.Predicate != null) ValidateExpr(j.Predicate);
                break;
            case Aggregate a:
                Visit(a.Input);
                foreach (var g in a.GroupByExpressions)
                {
                    if (g != null) ValidateExpr(g);
                }
                foreach (var (aggr, alias) in a.Aggregates)
                {
                    if (aggr != null) ValidateExpr(aggr);
                    if (string.IsNullOrWhiteSpace(alias))
                        Errors.Add("Aggregate: aggregate alias must not be empty.");
                }
                break;
            case Sort s:
                Visit(s.Input);
                if (s.OrderByExpressions.Count == 0)
                    Errors.Add("Sort: OrderByExpressions must not be empty.");
                foreach (var (e, _) in s.OrderByExpressions) ValidateExpr(e);
                break;
            case Limit l:
                Visit(l.Input);
                if (l.RowCount.HasValue && l.RowCount.Value < 0)
                    Errors.Add("Limit: RowCount must not be negative.");
                if (l.Offset.HasValue && l.Offset.Value < 0)
                    Errors.Add("Limit: Offset must not be negative.");
                break;
            case Distinct d:
                Visit(d.Input);
                if (d.DistinctExpressions != null)
                {
                    foreach (var e in d.DistinctExpressions) ValidateExpr(e);
                }
                break;
            case Union u:
                Visit(u.Left);
                Visit(u.Right);
                break;
            case Values:
                // Valid regardless of row count in this validator
                break;
            default:
                Errors.Add($"Unknown plan node type: {plan.GetType().Name}");
                break;
        }
    }

    private void ValidateExpr(Expr expr)
    {
        try
        {
            _ = expr.ToString();
        }
        catch (Exception ex)
        {
            Errors.Add($"Expression: failed to format: {ex.Message}");
        }
    }
}
