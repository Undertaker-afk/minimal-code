namespace MiniSql.Functions;

/// <summary>
/// Registers the standard MiniSql built-in functions into a <see cref="FunctionRegistry"/>.
/// </summary>
public static class BuiltinFunctions
{
    /// <summary>Registers all built-in scalar and aggregate functions.</summary>
    public static void RegisterAll(FunctionRegistry registry)
    {
        ArgumentNullException.ThrowIfNull(registry);
        Scalar.ScalarFunctionModule.Register(registry);
        Pattern.PatternFunctionModule.Register(registry);
        DateTime.DateTimeFunctionModule.Register(registry);
        Aggregate.AggregateFunctionModule.Register(registry);
    }
}
