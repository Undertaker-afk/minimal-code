using MiniSql.Core;
using MiniSql.Execution.Expressions;

namespace MiniSql.Execution.Plan;

/// <summary>
/// Filter operator: yields rows for which the predicate is true.
/// NULL predicate results are treated as false.
/// </summary>
public sealed class FilterNode : UnaryPlanNode
{
    private readonly Expr _predicate;
    private IReadOnlyList<string>? _columnNames;

    /// <summary>Creates a filter node.</summary>
    public FilterNode(PlanNode input, Expr predicate) : base(input)
    {
        _predicate = predicate ?? throw new ArgumentNullException(nameof(predicate));
    }

    /// <summary>The filter predicate.</summary>
    public Expr Predicate => _predicate;

    /// <inheritdoc />
    public override IReadOnlyList<PlanColumn> OutputColumns => Input.OutputColumns;

    /// <inheritdoc />
    public override void Open(ExecutionContext context)
    {
        Input.Open(context);
        _columnNames = ColumnNames(Input.OutputColumns);
    }

    /// <inheritdoc />
    public override Row? Next(ExecutionContext context)
    {
        while (true)
        {
            context.ThrowIfCancelled();
            var row = Input.Next(context);
            if (row is null) return null;
            context.Step();
            var ctx = context.CreateExprContext(row, _columnNames!);
            if (_predicate.Evaluate(ctx).AsTruth == true) return row;
        }
    }

    /// <inheritdoc />
    public override void Close(ExecutionContext context)
    {
        Input.Close(context);
    }
}