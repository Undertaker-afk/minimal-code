using MiniSql.Functions.Pattern;

namespace MiniSql.Functions.Scalar;

/// <summary>Registers built-in scalar functions.</summary>
internal static class ScalarFunctionModule
{
    public static void Register(FunctionRegistry registry)
    {
        // Numeric / core
        registry.RegisterScalar(new AbsFunction());
        registry.RegisterScalar(new RoundFunction());
        registry.RegisterScalar(new RandomFunction());
        registry.RegisterScalar(new SignFunction());
        registry.RegisterScalar(new ModFunction());
        registry.RegisterScalar(new PiFunction());

        // Math
        registry.RegisterScalar(new SqrtFunction());
        registry.RegisterScalar(new PowFunction());
        registry.RegisterScalar(new PowerAliasFunction());
        registry.RegisterScalar(new LogFunction());
        registry.RegisterScalar(new Log10Function());

        registry.RegisterScalar(new Log2Function());
        registry.RegisterScalar(new TruncFunction());
        registry.RegisterScalar(new LnFunction());
        registry.RegisterScalar(new ExpFunction());
        registry.RegisterScalar(new FloorFunction());
        registry.RegisterScalar(new CeilFunction());
        registry.RegisterScalar(new CeilingAliasFunction());
        registry.RegisterScalar(new SinFunction());
        registry.RegisterScalar(new CosFunction());
        registry.RegisterScalar(new TanFunction());
        registry.RegisterScalar(new AsinFunction());
        registry.RegisterScalar(new AcosFunction());
        registry.RegisterScalar(new AtanFunction());
        registry.RegisterScalar(new Atan2Function());
        registry.RegisterScalar(new DegreesFunction());
        registry.RegisterScalar(new RadiansFunction());

        // Null / conditional
        registry.RegisterScalar(new CoalesceFunction());
        registry.RegisterScalar(new IfNullFunction());
        registry.RegisterScalar(new NullIfFunction());
        registry.RegisterScalar(new IifFunction());

        // Type / encoding
        registry.RegisterScalar(new TypeOfFunction());
        registry.RegisterScalar(new QuoteFunction());
        registry.RegisterScalar(new HexFunction());
        registry.RegisterScalar(new UnhexFunction());
        registry.RegisterScalar(new ZeroBlobFunction());
        registry.RegisterScalar(new CharFunction());
        registry.RegisterScalar(new UnicodeFunction());

        // String
        registry.RegisterScalar(new LengthFunction());
        registry.RegisterScalar(new LowerFunction());
        registry.RegisterScalar(new UpperFunction());
        registry.RegisterScalar(new SubstrFunction());
        registry.RegisterScalar(new SubstringAliasFunction());
        registry.RegisterScalar(new TrimFunction());
        registry.RegisterScalar(new LTrimFunction());
        registry.RegisterScalar(new RTrimFunction());
        registry.RegisterScalar(new ReplaceFunction());
        registry.RegisterScalar(new InstrFunction());
        registry.RegisterScalar(new PrintfFunction());
        registry.RegisterScalar(new FormatAliasFunction());

        // JSON
        registry.RegisterScalar(new JsonValidFunction());
        registry.RegisterScalar(new JsonExtractFunction());
        registry.RegisterScalar(new JsonTypeFunction());
        registry.RegisterScalar(new JsonArrayFunction());
        registry.RegisterScalar(new JsonObjectFunction());
        registry.RegisterScalar(new JsonSetFunction());
        registry.RegisterScalar(new JsonInsertFunction());
        registry.RegisterScalar(new JsonReplaceFunction());
        registry.RegisterScalar(new JsonRemoveFunction());
    }
}

internal sealed class SubstringAliasFunction : IScalarFunction
{
    public string Name => "substring";
    public FunctionArity Arity => FunctionArity.Range(2, 3);
    public bool IsDeterministic => true;
    private readonly SubstrFunction _inner = new();
    public MiniSql.Core.SqlValue Invoke(IReadOnlyList<MiniSql.Core.SqlValue> args, FunctionEvaluationContext context) => _inner.Invoke(args, context);
}
