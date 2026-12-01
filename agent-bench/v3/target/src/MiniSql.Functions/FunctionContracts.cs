using MiniSql.Core;

namespace MiniSql.Functions;

/// <summary>Kind of registered SQL function.</summary>
public enum FunctionKind
{
    /// <summary>Scalar function: produces one value per invocation.</summary>
    Scalar = 0,
    /// <summary>Aggregate function: accumulates values across rows.</summary>
    Aggregate = 1,
}

/// <summary>
/// Evaluation context passed to scalar functions. Provides deterministic sources
/// for time and randomness so functions never access ambient state.
/// </summary>
public sealed class FunctionEvaluationContext
{
    /// <summary>Clock used for <c>now</c>/<c>current_timestamp</c> style functions.</summary>
    public IClock Clock { get; }

    /// <summary>Seeded random source for <c>random</c>/<c>randomblob</c>; null if unavailable.</summary>
    public IRandomSource? Random { get; }

    /// <summary>
    /// UTC offset in minutes applied by date/time <c>localtime</c>/<c>utc</c> modifiers.
    /// Defaults to 0 (UTC).
    /// </summary>
    public int LocalTimeOffsetMinutes { get; }

    /// <summary>Creates a context with explicit clock/random/offset.</summary>
    public FunctionEvaluationContext(IClock? clock = null, IRandomSource? random = null, int localTimeOffsetMinutes = 0)
    {
        Clock = clock ?? SystemClock.Instance;
        Random = random;
        LocalTimeOffsetMinutes = localTimeOffsetMinutes;
    }

    /// <summary>Default context: system clock, no random source, UTC local offset.</summary>
    public static FunctionEvaluationContext Default { get; } = new();
}

/// <summary>
/// Deterministic random source for SQL functions like <c>random</c>.
/// </summary>
public interface IRandomSource
{
    /// <summary>Returns the next signed 64-bit random value.</summary>
    long NextInt64();
}

/// <summary>Simple deterministic random source backed by <see cref="System.Random"/>.</summary>
public sealed class SeededRandomSource : IRandomSource
{
    private readonly Random _random;
    private readonly object _lock = new();

    /// <summary>Creates a random source with the given seed.</summary>
    public SeededRandomSource(int seed)
    {
        _random = new Random(seed);
    }

    /// <inheritdoc />
    public long NextInt64()
    {
        lock (_lock)
        {
            Span<byte> buf = stackalloc byte[8];
            _random.NextBytes(buf);
            return BitConverter.ToInt64(buf);
        }
    }
}

/// <summary>Contract implemented by scalar SQL functions.</summary>
public interface IScalarFunction
{
    /// <summary>Canonical function name.</summary>
    string Name { get; }

    /// <summary>Accepted argument arity.</summary>
    FunctionArity Arity { get; }

    /// <summary>True when the function is deterministic for equal inputs and context.</summary>
    bool IsDeterministic { get; }

    /// <summary>
    /// Invokes the scalar function.
    /// </summary>
    /// <param name="args">Evaluated arguments.</param>
    /// <param name="context">Evaluation context.</param>
    /// <returns>Result value.</returns>
    SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context);
}

/// <summary>
/// Per-group accumulator for an aggregate SQL function.
/// Instances are stateful and must not be shared across groups.
/// </summary>
public interface IAggregateAccumulator
{
    /// <summary>Adds one row's argument(s) to the aggregate state.</summary>
    void Step(IReadOnlyList<SqlValue> args);

    /// <summary>Produces the final aggregate value for the group.</summary>
    SqlValue Finalize();
}

/// <summary>Contract implemented by aggregate SQL functions.</summary>
public interface IAggregateFunction
{
    /// <summary>Canonical function name.</summary>
    string Name { get; }

    /// <summary>Accepted argument arity.</summary>
    FunctionArity Arity { get; }

    /// <summary>True when the aggregate is deterministic.</summary>
    bool IsDeterministic { get; }

    /// <summary>Creates a fresh accumulator for a new aggregation group.</summary>
    IAggregateAccumulator CreateAccumulator();
}

/// <summary>Immutable descriptor stored in the function registry.</summary>
public sealed class FunctionDescriptor
{
    /// <summary>Canonical function name.</summary>
    public string Name { get; }

    /// <summary>Scalar or aggregate.</summary>
    public FunctionKind Kind { get; }

    /// <summary>Accepted arity.</summary>
    public FunctionArity Arity { get; }

    /// <summary>Whether the function is deterministic.</summary>
    public bool IsDeterministic { get; }

    /// <summary>The registered scalar implementation, when <see cref="Kind"/> is Scalar.</summary>
    public IScalarFunction? Scalar { get; }

    /// <summary>The registered aggregate implementation, when <see cref="Kind"/> is Aggregate.</summary>
    public IAggregateFunction? Aggregate { get; }

    /// <summary>Creates a scalar descriptor.</summary>
    public FunctionDescriptor(IScalarFunction scalar)
    {
        Scalar = scalar ?? throw new ArgumentNullException(nameof(scalar));
        Name = scalar.Name;
        Kind = FunctionKind.Scalar;
        Arity = scalar.Arity;
        IsDeterministic = scalar.IsDeterministic;
    }

    /// <summary>Creates an aggregate descriptor.</summary>
    public FunctionDescriptor(IAggregateFunction aggregate)
    {
        Aggregate = aggregate ?? throw new ArgumentNullException(nameof(aggregate));
        Name = aggregate.Name;
        Kind = FunctionKind.Aggregate;
        Arity = aggregate.Arity;
        IsDeterministic = aggregate.IsDeterministic;
    }

    /// <inheritdoc />
    public override string ToString() => $"{Kind} {Name}/{Arity}";
}
