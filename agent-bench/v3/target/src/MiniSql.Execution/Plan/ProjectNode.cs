using MiniSql.Core;
using MiniSql.Execution.Expressions;

namespace MiniSql.Execution.Plan;

/// <summary>
/// A projected output item.
/// </summary>
public sealed class ProjectItem
{
    /// <summary>Creates a projection item.</summary>
    public ProjectItem(Expr expression, string outputName)
    {
        Expression = expression ?? throw new ArgumentNullException(nameof(expression));
        OutputName = outputName ?? throw new ArgumentNullException(nameof(outputName));
    }

    /// <summary>The expression to evaluate.</summary>
    public Expr Expression { get; }

    /// <summary>Output column name.</summary>
    public string OutputName { get; }

    /// <summary>True when this item is a wildcard expansion marker.</summary>
    public bool IsWildcard => Expression is WildcardExpr;
}

/// <summary>
/// Projection operator.
/// </summary>
public sealed class ProjectNode : UnaryPlanNode
{
    private readonly IReadOnlyList<ProjectItem> _items;
    private IReadOnlyList<PlanColumn>? _outputColumns;
    private IReadOnlyList<string>? _inputNames;

    /// <summary>Creates a project node.</summary>
    public ProjectNode(PlanNode input, IReadOnlyList<ProjectItem> items) : base(input)
    {
        _items = items ?? throw new ArgumentNullException(nameof(items));
    }

    /// <summary>Projection items.</summary>
    public IReadOnlyList<ProjectItem> Items => _items;

    /// <inheritdoc />
    public override IReadOnlyList<PlanColumn> OutputColumns => _outputColumns ??= BuildOutputColumns();

    /// <inheritdoc />
    public override void Open(ExecutionContext context)
    {
        Input.Open(context);
        _inputNames = ColumnNames(Input.OutputColumns);
        _outputColumns = BuildOutputColumns();
    }

    /// <inheritdoc />
    public override Row? Next(ExecutionContext context)
    {
        context.ThrowIfCancelled();
        var row = Input.Next(context);
        if (row is null) return null;
        context.Step();
        var evalCtx = context.CreateExprContext(row, _inputNames!);

        var values = new SqlValue[_outputColumns!.Count];
        int outIdx = 0;
        foreach (var item in _items)
        {
            if (item.IsWildcard)
            {
                for (int i = 0; i < row.Count; i++) values[outIdx++] = row[i];
            }
            else
            {
                values[outIdx++] = item.Expression.Evaluate(evalCtx);
            }
        }
        return new Row(values);
    }

    /// <inheritdoc />
    public override void Close(ExecutionContext context)
    {
        Input.Close(context);
    }

    private IReadOnlyList<PlanColumn> BuildOutputColumns()
    {
        var cols = new List<PlanColumn>();
        foreach (var item in _items)
        {
            if (item.IsWildcard)
            {
                foreach (var c in Input.OutputColumns) cols.Add(c);
            }
            else
            {
                cols.Add(new PlanColumn(item.OutputName));
            }
        }
        return cols;
    }
}