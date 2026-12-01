using MiniSql.Core;

namespace MiniSql.Functions;

/// <summary>
/// Case-insensitive registry of scalar and aggregate SQL functions.
/// Supports overload resolution by argument count, including variadic arities.
/// </summary>
public sealed class FunctionRegistry
{
    private readonly Dictionary<string, List<FunctionDescriptor>> _scalars = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, List<FunctionDescriptor>> _aggregates = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>Creates an empty registry.</summary>
    public FunctionRegistry() { }

    /// <summary>Creates a registry preloaded with the standard built-in functions.</summary>
    public static FunctionRegistry CreateDefault()
    {
        var reg = new FunctionRegistry();
        BuiltinFunctions.RegisterAll(reg);
        return reg;
    }

    /// <summary>Registers a scalar function. Multiple overloads may share the same name.</summary>
    public void RegisterScalar(IScalarFunction function)
    {
        ArgumentNullException.ThrowIfNull(function);
        var desc = new FunctionDescriptor(function);
        Add(_scalars, desc);
    }

    /// <summary>Registers an aggregate function. Multiple overloads may share the same name.</summary>
    public void RegisterAggregate(IAggregateFunction function)
    {
        ArgumentNullException.ThrowIfNull(function);
        var desc = new FunctionDescriptor(function);
        Add(_aggregates, desc);
    }

    /// <summary>Registers a descriptor (scalar or aggregate) directly.</summary>
    public void Register(FunctionDescriptor descriptor)
    {
        ArgumentNullException.ThrowIfNull(descriptor);
        if (descriptor.Kind == FunctionKind.Scalar)
            Add(_scalars, descriptor);
        else
            Add(_aggregates, descriptor);
    }

    private static void Add(Dictionary<string, List<FunctionDescriptor>> map, FunctionDescriptor desc)
    {
        if (!map.TryGetValue(desc.Name, out var list))
        {
            list = new List<FunctionDescriptor>(2);
            map[desc.Name] = list;
        }

        for (int i = 0; i < list.Count; i++)
        {
            if (list[i].Arity == desc.Arity)
            {
                list[i] = desc;
                return;
            }
        }
        list.Add(desc);
    }

    /// <summary>Resolves a scalar function by name and argument count. Returns null when no matching function exists.</summary>
    public IScalarFunction? TryResolveScalar(string name, int argCount)
    {
        var desc = Resolve(_scalars, name, argCount, FunctionKind.Scalar);
        return desc?.Scalar;
    }

    /// <summary>Resolves an aggregate function by name and argument count. Returns null when no matching function exists.</summary>
    public IAggregateFunction? TryResolveAggregate(string name, int argCount)
    {
        var desc = Resolve(_aggregates, name, argCount, FunctionKind.Aggregate);
        return desc?.Aggregate;
    }

    /// <summary>Resolves a descriptor by name, arg count, and kind. Returns null if not found.</summary>
    public FunctionDescriptor? TryResolveDescriptor(string name, int argCount, FunctionKind kind)
    {
        return kind == FunctionKind.Scalar
            ? Resolve(_scalars, name, argCount, FunctionKind.Scalar)
            : Resolve(_aggregates, name, argCount, FunctionKind.Aggregate);
    }

    /// <summary>Resolves a descriptor by name, arg count, and kind, or throws.</summary>
    public FunctionDescriptor Resolve(string name, int argCount, FunctionKind kind)
    {
        var desc = TryResolveDescriptor(name, argCount, kind);
        if (desc != null) return desc;
        throw FunctionNotFound(name, argCount, kind);
    }

    /// <summary>Try-style API matching tests: TryResolve(name, argCount, kind, out descriptor).</summary>
    public bool TryResolve(string name, int argCount, FunctionKind kind, out FunctionDescriptor? descriptor)
    {
        descriptor = TryResolveDescriptor(name, argCount, kind);
        return descriptor != null;
    }

    /// <summary>Resolves a scalar or throws.</summary>
    public IScalarFunction ResolveScalar(string name, int argCount)
    {
        return TryResolveScalar(name, argCount)
            ?? throw FunctionNotFound(name, argCount, FunctionKind.Scalar);
    }

    /// <summary>Resolves an aggregate or throws.</summary>
    public IAggregateFunction ResolveAggregate(string name, int argCount)
    {
        return TryResolveAggregate(name, argCount)
            ?? throw FunctionNotFound(name, argCount, FunctionKind.Aggregate);
    }

    /// <summary>Returns all registered scalar descriptors for a name (case-insensitive).</summary>
    public IReadOnlyList<FunctionDescriptor> GetScalarOverloads(string name)
    {
        return _scalars.TryGetValue(name, out var list) ? list : Array.Empty<FunctionDescriptor>();
    }

    /// <summary>Returns all registered aggregate descriptors for a name (case-insensitive).</summary>
    public IReadOnlyList<FunctionDescriptor> GetAggregateOverloads(string name)
    {
        return _aggregates.TryGetValue(name, out var list) ? list : Array.Empty<FunctionDescriptor>();
    }

    /// <summary>Returns true if any scalar or aggregate with the name is registered.</summary>
    public bool Contains(string name) => _scalars.ContainsKey(name) || _aggregates.ContainsKey(name);

    /// <summary>All registered scalar function names (canonical casing as registered).</summary>
    public IEnumerable<string> ScalarNames => _scalars.Values.SelectMany(v => v).Select(d => d.Name).Distinct(StringComparer.OrdinalIgnoreCase);

    /// <summary>All registered aggregate function names.</summary>
    public IEnumerable<string> AggregateNames => _aggregates.Values.SelectMany(v => v).Select(d => d.Name).Distinct(StringComparer.OrdinalIgnoreCase);

    /// <summary>All registered descriptors (scalars and aggregates).</summary>
    public IEnumerable<FunctionDescriptor> GetDescriptors()
    {
        foreach (var list in _scalars.Values)
            foreach (var d in list)
                yield return d;
        foreach (var list in _aggregates.Values)
            foreach (var d in list)
                yield return d;
    }

    private static FunctionDescriptor? Resolve(Dictionary<string, List<FunctionDescriptor>> map, string name, int argCount, FunctionKind kind)
    {
        if (!map.TryGetValue(name, out var list)) return null;

        FunctionDescriptor? variadicMatch = null;
        foreach (var desc in list)
        {
            if (!desc.Arity.Accepts(argCount)) continue;
            if (desc.Arity.IsExact) return desc;
            if (variadicMatch is null || desc.Arity.MinArgs > variadicMatch.Arity.MinArgs)
                variadicMatch = desc;
        }
        return variadicMatch;
    }

    private DbException FunctionNotFound(string name, int argCount, FunctionKind kind)
    {
        var map = kind == FunctionKind.Scalar ? _scalars : _aggregates;
        if (map.TryGetValue(name, out var list) && list.Count > 0)
        {
            var expected = string.Join(", ", list.Select(d => d.Arity.ToString()));
            return new DbException(DbErrorCode.Error, $"wrong number of arguments to function {name}(): got {argCount}, expected {expected}");
        }

        var other = kind == FunctionKind.Scalar ? _aggregates : _scalars;
        if (other.ContainsKey(name))
            return new DbException(DbErrorCode.Error, $"function {name}() is { (kind == FunctionKind.Scalar ? "an aggregate" : "a scalar") } function, not {kind.ToString().ToLowerInvariant()}");

        return DbException.NotFound("function", name);
    }
}
