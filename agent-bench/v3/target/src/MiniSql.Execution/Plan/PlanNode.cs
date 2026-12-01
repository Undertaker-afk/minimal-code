using MiniSql.Core;
using MiniSql.Execution.Expressions;

namespace MiniSql.Execution.Plan;

/// <summary>
/// Output column descriptor for a plan node.
/// </summary>
public sealed record PlanColumn(string Name, SqlType? DeclaredType = null);

/// <summary>
/// Base class for physical plan nodes in the volcano executor.
/// Each node produces rows via <see cref="Open"/>, <see cref="Next"/>, <see cref="Close"/>.
/// </summary>
public abstract class PlanNode
{
    /// <summary>The child nodes.</summary>
    public virtual IReadOnlyList<PlanNode> Children => Array.Empty<PlanNode>();

    /// <summary>Schema of rows produced by this node.</summary>
    public abstract IReadOnlyList<PlanColumn> OutputColumns { get; }

    /// <summary>Prepares the node for execution.</summary>
    public abstract void Open(ExecutionContext context);

    /// <summary>Returns the next row, or null if exhausted.</summary>
    public abstract Row? Next(ExecutionContext context);

    /// <summary>Releases resources held by the node.</summary>
    public abstract void Close(ExecutionContext context);

    /// <summary>Resets node state for re-execution (used by nested loops).</summary>
    public virtual void Reset(ExecutionContext context)
    {
        Close(context);
        Open(context);
    }

    /// <summary>Utility: builds column names list for evaluation contexts.</summary>
    protected static IReadOnlyList<string> ColumnNames(IReadOnlyList<PlanColumn> cols)
    {
        var names = new string[cols.Count];
        for (int i = 0; i < cols.Count; i++) names[i] = cols[i].Name;
        return names;
    }
}

/// <summary>
/// A plan node that has a single input.
/// </summary>
public abstract class UnaryPlanNode : PlanNode
{
    /// <summary>Creates a unary plan node.</summary>
    protected UnaryPlanNode(PlanNode input)
    {
        Input = input ?? throw new ArgumentNullException(nameof(input));
    }

    /// <summary>The input node.</summary>
    public PlanNode Input { get; }

    /// <inheritdoc />
    public override IReadOnlyList<PlanNode> Children => new[] { Input };
}

/// <summary>
/// A plan node with two inputs.
/// </summary>
public abstract class BinaryPlanNode : PlanNode
{
    /// <summary>Creates a binary plan node.</summary>
    protected BinaryPlanNode(PlanNode left, PlanNode right)
    {
        Left = left ?? throw new ArgumentNullException(nameof(left));
        Right = right ?? throw new ArgumentNullException(nameof(right));
    }

    /// <summary>Left input.</summary>
    public PlanNode Left { get; }
    /// <summary>Right input.</summary>
    public PlanNode Right { get; }

    /// <inheritdoc />
    public override IReadOnlyList<PlanNode> Children => new[] { Left, Right };
}