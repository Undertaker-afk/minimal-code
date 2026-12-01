namespace MiniSql.Execution;

/// <summary>
/// Component info overview for MiniSql.Execution.
/// This class documents the namespace layout and key types of the execution engine.
/// </summary>
public static class ComponentInfo
{
    /// <summary>The namespace for the execution engine's physical plan operators.</summary>
    public const string PlanNamespace = "MiniSql.Execution.Plan";

    /// <summary>The namespace for the execution engine's expression evaluator.</summary>
    public const string ExpressionNamespace = "MiniSql.Execution.Expressions";

    /// <summary>The namespace for the execution engine's table store.</summary>
    public const string TableNamespace = "MiniSql.Execution.Tables";

    /// <summary>The namespace for the execution engine's DML executors.</summary>
    public const string DmlNamespace = "MiniSql.Execution.Dml";

    /// <summary>The namespace for the execution engine's transaction/execution context.</summary>
    public const string ContextNamespace = "MiniSql.Execution.Context";

    /// <summary>The namespace for the execution engine's utility types.</summary>
    public const string UtilitiesNamespace = "MiniSql.Execution.Utilities";
}