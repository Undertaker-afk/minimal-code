using MiniSql.Core;
using MiniSql.Execution.Expressions;

namespace MiniSql.Execution.Plan;

/// <summary>
/// LIMIT/OFFSET node.
/// </summary>
public sealed class LimitNode : UnaryPlanNode
{
    private readonly Expr? _limitExpr;
    private readonly Expr? _offsetExpr;
    private long _remaining;
    private bool _offsetApplied;

    /// <summary>Creates a limit node.</summary>
    public LimitNode(PlanNode input, Expr? limitExpr, Expr? offsetExpr = null)
        : base(input)
    {
        _limitExpr = limitExpr;
        _offsetExpr = offsetExpr;
    }

    /// <summary>Limit expression.</summary>
    public Expr? LimitExpr => _limitExpr;
    /// <summary>Offset expression.</summary>
    public Expr? OffsetExpr => _offsetExpr;

    /// <inheritdoc />
    public override IReadOnlyList<PlanColumn> OutputColumns => Input.OutputColumns;

    /// <inheritdoc />
    public override void Open(ExecutionContext context)
    {
        Input.Open(context);
        var evalCtx = context.CreateExprContext(new Row(Array.Empty<SqlValue>()), Array.Empty<string>());
        long limit = _limitExpr is null ? long.MaxValue : Math.Max(0, _limitExpr.Evaluate(evalCtx).AsInteger);
        _remaining = limit;
        _offsetApplied = false;
    }

    /// <inheritdoc />
    public override Row? Next(ExecutionContext context)
    {
        if (!_offsetApplied)
        {
            _offsetApplied = true;
            var evalCtx = context.CreateExprContext(new Row(Array.Empty<SqlValue>()), Array.Empty<string>());
            long offset = _offsetExpr is null ? 0 : Math.Max(0, _offsetExpr.Evaluate(evalCtx).AsInteger);
            for (long i = 0; i < offset; i++)
            {
                context.ThrowIfCancelled();
                context.Step();
                if (Input.Next(context) is null) { _remaining = 0; return null; }
            }
        }

        if (_remaining <= 0) return null;
        context.Step();
        var row = Input.Next(context);
        if (row is null) { _remaining = 0; return null; }
        _remaining--;
        context.CountProducedRow();
        return row;
    }

    /// <inheritdoc />
    public override void Close(ExecutionContext context)
    {
        _remaining = 0;
        _offsetApplied = false;
        Input.Close(context);
    }
}

/// <summary>
/// DISTINCT node that removes duplicate rows.
/// </summary>
public sealed class DistinctNode : UnaryPlanNode
{
    private HashSet<Row>? _seen;

    /// <summary>Creates a distinct node.</summary>
    public DistinctNode(PlanNode input) : base(input) { }

    /// <inheritdoc />
    public override IReadOnlyList<PlanColumn> OutputColumns => Input.OutputColumns;

    /// <inheritdoc />
    public override void Open(ExecutionContext context)
    {
        Input.Open(context);
        _seen = new HashSet<Row>();
    }

    /// <inheritdoc />
    public override Row? Next(ExecutionContext context)
    {
        if (_seen is null) return null;
        while (true)
        {
            context.ThrowIfCancelled();
            context.Step();
            var row = Input.Next(context);
            if (row is null) return null;
            if (_seen.Add(row))
            {
                context.CountProducedRow();
                return row;
            }
        }
    }

    /// <inheritdoc />
    public override void Close(ExecutionContext context)
    {
        _seen = null;
        Input.Close(context);
    }
}