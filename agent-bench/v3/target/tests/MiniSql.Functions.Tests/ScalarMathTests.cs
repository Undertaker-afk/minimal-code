using MiniSql.Core;
using MiniSql.Functions;
using Xunit;

namespace MiniSql.Functions.Tests;

public class ScalarMathTests
{
    private static readonly FunctionRegistry Reg = CreateRegistry();
    private static readonly FunctionEvaluationContext Ctx = FunctionEvaluationContext.Default;
    private static FunctionRegistry CreateRegistry() { var r = new FunctionRegistry(); BuiltinFunctions.RegisterAll(r); return r; }
    private static SqlValue Eval(string name, params SqlValue[] args)
    {
        var d = Reg.Resolve(name, args.Length, FunctionKind.Scalar);
        return d.Scalar!.Invoke(args, Ctx);
    }

    private static void AssertReal(double expected, SqlValue actual, double tol = 1e-9)
    {
        Assert.False(actual.IsNull);
        Assert.True(actual.Type == SqlType.Real || actual.Type == SqlType.Integer);
        Assert.Equal(expected, actual.AsReal, tol);
    }

    [Fact] public void Sqrt() => AssertReal(3.0, Eval("sqrt", SqlValue.FromReal(9.0)));
    [Fact] public void Sqrt_Negative() => Assert.True(Eval("sqrt", SqlValue.FromReal(-1)).IsNull);

    [Fact] public void Pow() => AssertReal(8.0, Eval("pow", SqlValue.FromReal(2), SqlValue.FromReal(3)));
    [Fact] public void Power_Alias() => AssertReal(9.0, Eval("power", SqlValue.FromReal(3), SqlValue.FromReal(2)));

    [Fact] public void Ln() => AssertReal(1.0, Eval("ln", SqlValue.FromReal(Math.E)));
    [Fact] public void Log10() => AssertReal(2.0, Eval("log10", SqlValue.FromReal(100)));
    [Fact] public void Log2() => AssertReal(3.0, Eval("log2", SqlValue.FromReal(8)));
    [Fact] public void Log_Base() => AssertReal(3.0, Eval("log", SqlValue.FromReal(2), SqlValue.FromReal(8)));

    [Fact] public void Exp() => AssertReal(Math.E, Eval("exp", SqlValue.FromReal(1)));

    [Fact] public void Ceil() => AssertReal(2.0, Eval("ceil", SqlValue.FromReal(1.2)));
    [Fact] public void Ceiling_Alias() => AssertReal(2.0, Eval("ceiling", SqlValue.FromReal(1.2)));
    [Fact] public void Floor() => AssertReal(1.0, Eval("floor", SqlValue.FromReal(1.8)));
    [Fact] public void Trunc() => AssertReal(1.0, Eval("trunc", SqlValue.FromReal(1.8)));
    [Fact] public void Trunc_Negative() => AssertReal(-1.0, Eval("trunc", SqlValue.FromReal(-1.8)));

    [Fact] public void Mod() => Assert.Equal(1L, Eval("mod", SqlValue.FromInteger(7), SqlValue.FromInteger(3)).AsInteger);
    [Fact] public void Mod_Null() => Assert.True(Eval("mod", SqlValue.FromInteger(1), SqlValue.Null).IsNull);

    [Fact] public void Pi() => AssertReal(Math.PI, Eval("pi"));

    [Fact] public void Trig()
    {
        AssertReal(0.0, Eval("sin", SqlValue.FromReal(0)));
        AssertReal(1.0, Eval("cos", SqlValue.FromReal(0)));
        AssertReal(0.0, Eval("tan", SqlValue.FromReal(0)));
    }
    [Fact] public void InverseTrig()
    {
        AssertReal(0.0, Eval("asin", SqlValue.FromReal(0)));
        AssertReal(0.0, Eval("acos", SqlValue.FromReal(1)));
        AssertReal(0.0, Eval("atan", SqlValue.FromReal(0)));
        AssertReal(Math.PI / 4, Eval("atan2", SqlValue.FromReal(1), SqlValue.FromReal(1)));
    }
    [Fact] public void DegreesRadians()
    {
        AssertReal(180.0, Eval("degrees", SqlValue.FromReal(Math.PI)));
        AssertReal(Math.PI, Eval("radians", SqlValue.FromReal(180.0)));
    }

    [Fact] public void Math_Nulls()
    {
        Assert.True(Eval("sqrt", SqlValue.Null).IsNull);
        Assert.True(Eval("sin", SqlValue.Null).IsNull);
        Assert.True(Eval("pow", SqlValue.Null, SqlValue.FromInteger(2)).IsNull);
    }
}
