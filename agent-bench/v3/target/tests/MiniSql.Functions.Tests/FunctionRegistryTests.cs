using MiniSql.Core;
using MiniSql.Functions;
using Xunit;

namespace MiniSql.Functions.Tests;

public class FunctionRegistryTests
{
    [Fact]
    public void RegisterAndResolveScalar_CaseInsensitive()
    {
        var reg = new FunctionRegistry();
        BuiltinFunctions.RegisterAll(reg);

        Assert.True(reg.TryResolve("ABS", 1, FunctionKind.Scalar, out var desc));
        Assert.NotNull(desc);
        Assert.Equal(FunctionKind.Scalar, desc!.Kind);
        Assert.Equal("abs", desc.Name, ignoreCase: true);
    }

    [Fact]
    public void Resolve_UnknownFunction_Throws()
    {
        var reg = new FunctionRegistry();
        BuiltinFunctions.RegisterAll(reg);
        var ex = Assert.Throws<DbException>(() => reg.Resolve("no_such_function", 1, FunctionKind.Scalar));
        Assert.Equal(DbErrorCode.NotFound, ex.Code);
    }

    [Fact]
    public void Resolve_WrongArity_Throws()
    {
        var reg = new FunctionRegistry();
        BuiltinFunctions.RegisterAll(reg);
        var ex = Assert.Throws<DbException>(() => reg.Resolve("abs", 2, FunctionKind.Scalar));
        Assert.Equal(DbErrorCode.Error, ex.Code);
    }

    [Fact]
    public void Resolve_WrongKind_Throws()
    {
        var reg = new FunctionRegistry();
        BuiltinFunctions.RegisterAll(reg);
        var ex = Assert.Throws<DbException>(() => reg.Resolve("sum", 1, FunctionKind.Scalar));
        Assert.Equal(DbErrorCode.Error, ex.Code);
    }

    [Fact]
    public void Contains_Works()
    {
        var reg = new FunctionRegistry();
        BuiltinFunctions.RegisterAll(reg);
        Assert.True(reg.Contains("length"));
        Assert.True(reg.Contains("LENGTH"));
        Assert.False(reg.Contains("not_a_fn"));
    }

    [Fact]
    public void GetDescriptors_ContainsRegistered()
    {
        var reg = new FunctionRegistry();
        BuiltinFunctions.RegisterAll(reg);
        var all = reg.GetDescriptors().ToList();
        Assert.Contains(all, d => d.Name.Equals("abs", StringComparison.OrdinalIgnoreCase));
        Assert.Contains(all, d => d.Name.Equals("count", StringComparison.OrdinalIgnoreCase));
    }

    [Fact]
    public void OverloadResolution_Variadic()
    {
        var reg = new FunctionRegistry();
        BuiltinFunctions.RegisterAll(reg);
        Assert.False(reg.TryResolve("coalesce", 1, FunctionKind.Scalar, out _));
        Assert.True(reg.TryResolve("coalesce", 2, FunctionKind.Scalar, out _));
        Assert.True(reg.TryResolve("coalesce", 5, FunctionKind.Scalar, out _));
        Assert.True(reg.TryResolve("printf", 1, FunctionKind.Scalar, out _));
        Assert.True(reg.TryResolve("printf", 3, FunctionKind.Scalar, out _));
    }

    [Fact]
    public void RegisterScalar_DuplicateSameArity_ReplacesOrThrowsConsistently()
    {
        var reg = new FunctionRegistry();
        reg.RegisterScalar(new TestScalar("foo", FunctionArity.Exactly(1), true, args => SqlValue.FromInteger(1)));
        reg.RegisterScalar(new TestScalar("foo", FunctionArity.Exactly(1), true, args => SqlValue.FromInteger(2)));
        var d = reg.Resolve("foo", 1, FunctionKind.Scalar);
        var result = d.Scalar!.Invoke(new[] { SqlValue.Null }, FunctionEvaluationContext.Default);
        Assert.Equal(2L, result.AsInteger);
    }

    [Fact]
    public void RegisterAggregate_AndResolve()
    {
        var reg = new FunctionRegistry();
        BuiltinFunctions.RegisterAll(reg);
        Assert.True(reg.TryResolve("sum", 1, FunctionKind.Aggregate, out var d));
        Assert.Equal(FunctionKind.Aggregate, d!.Kind);
        Assert.NotNull(d.Aggregate);
    }

    private sealed class TestScalar : IScalarFunction
    {
        private readonly Func<IReadOnlyList<SqlValue>, SqlValue> _impl;
        public TestScalar(string name, FunctionArity arity, bool det, Func<IReadOnlyList<SqlValue>, SqlValue> impl)
        { Name = name; Arity = arity; IsDeterministic = det; _impl = impl; }
        public string Name { get; }
        public FunctionArity Arity { get; }
        public bool IsDeterministic { get; }
        public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context) => _impl(args);
    }
}
