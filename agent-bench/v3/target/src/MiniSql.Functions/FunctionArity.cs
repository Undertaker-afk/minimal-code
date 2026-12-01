namespace MiniSql.Functions;

/// <summary>
/// Describes argument count constraints for a registered SQL function.
/// Supports exact arities and variadic (minimum-argument) arities.
/// </summary>
public readonly struct FunctionArity : IEquatable<FunctionArity>
{
    /// <summary>Minimum number of arguments required.</summary>
    public int MinArgs { get; }

    /// <summary>Maximum number of arguments accepted; <see cref="int.MaxValue"/> for variadic.</summary>
    public int MaxArgs { get; }

    /// <summary>True when the function accepts a variable number of arguments.</summary>
    public bool IsVariadic => MaxArgs == int.MaxValue;

    /// <summary>True when the function accepts exactly <see cref="MinArgs"/> arguments.</summary>
    public bool IsExact => MinArgs == MaxArgs;

    private FunctionArity(int minArgs, int maxArgs)
    {
        if (minArgs < 0) throw new ArgumentOutOfRangeException(nameof(minArgs));
        if (maxArgs < minArgs) throw new ArgumentOutOfRangeException(nameof(maxArgs));
        MinArgs = minArgs;
        MaxArgs = maxArgs;
    }

    /// <summary>Creates an exact-arity descriptor.</summary>
    public static FunctionArity Exactly(int n) => new(n, n);

    /// <summary>Creates a variadic arity with the given minimum argument count.</summary>
    public static FunctionArity AtLeast(int minArgs) => new(minArgs, int.MaxValue);

    /// <summary>Creates a range arity [minArgs, maxArgs].</summary>
    public static FunctionArity Range(int minArgs, int maxArgs) => new(minArgs, maxArgs);

    /// <summary>Zero arguments.</summary>
    public static FunctionArity Nullary => Exactly(0);
    /// <summary>One argument.</summary>
    public static FunctionArity Unary => Exactly(1);
    /// <summary>Two arguments.</summary>
    public static FunctionArity Binary => Exactly(2);
    /// <summary>Three arguments.</summary>
    public static FunctionArity Ternary => Exactly(3);

    /// <summary>Returns true if <paramref name="argCount"/> satisfies this arity.</summary>
    public bool Accepts(int argCount) => argCount >= MinArgs && argCount <= MaxArgs;

    /// <inheritdoc />
    public bool Equals(FunctionArity other) => MinArgs == other.MinArgs && MaxArgs == other.MaxArgs;
    /// <inheritdoc />
    public override bool Equals(object? obj) => obj is FunctionArity a && Equals(a);
    /// <inheritdoc />
    public override int GetHashCode() => HashCode.Combine(MinArgs, MaxArgs);
    /// <inheritdoc />
    public override string ToString() => IsExact ? MinArgs.ToString() : IsVariadic ? $"{MinArgs}+" : $"{MinArgs}..{MaxArgs}";

    public static bool operator ==(FunctionArity left, FunctionArity right) => left.Equals(right);
    public static bool operator !=(FunctionArity left, FunctionArity right) => !left.Equals(right);
}
