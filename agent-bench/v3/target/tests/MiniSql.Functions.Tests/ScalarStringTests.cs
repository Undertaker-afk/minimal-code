using MiniSql.Core;
using MiniSql.Functions;
using Xunit;

namespace MiniSql.Functions.Tests;

public class ScalarStringTests
{
    private static readonly FunctionRegistry Reg = CreateRegistry();
    private static readonly FunctionEvaluationContext Ctx = FunctionEvaluationContext.Default;

    private static FunctionRegistry CreateRegistry()
    {
        var r = new FunctionRegistry();
        BuiltinFunctions.RegisterAll(r);
        return r;
    }

    private static SqlValue Eval(string name, params SqlValue[] args)
    {
        var d = Reg.Resolve(name, args.Length, FunctionKind.Scalar);
        return d.Scalar!.Invoke(args, Ctx);
    }

    [Fact] public void Substr_Basic()
    {
        Assert.Equal("ell", Eval("substr", SqlValue.FromText("hello"), SqlValue.FromInteger(2), SqlValue.FromInteger(3)).AsText);
    }
    [Fact] public void Substr_NegativeLength()
    {
        // SQLite behavior: negative length returns chars left of start
        var r = Eval("substr", SqlValue.FromText("hello"), SqlValue.FromInteger(4), SqlValue.FromInteger(-2));
        Assert.Equal("el", r.AsText);
    }
    [Fact] public void Substr_1Based()
    {
        Assert.Equal("h", Eval("substr", SqlValue.FromText("hello"), SqlValue.FromInteger(1), SqlValue.FromInteger(1)).AsText);
    }
    [Fact] public void Substr_Null() => Assert.True(Eval("substr", SqlValue.Null, SqlValue.FromInteger(1)).IsNull);

    [Fact] public void Substring_Alias()
    {
        Assert.Equal("ell", Eval("substring", SqlValue.FromText("hello"), SqlValue.FromInteger(2), SqlValue.FromInteger(3)).AsText);
    }

    [Fact] public void Trim_Default()
    {
        Assert.Equal("hi", Eval("trim", SqlValue.FromText("  hi  ")).AsText);
    }
    [Fact] public void Trim_Chars()
    {
        Assert.Equal("hi", Eval("trim", SqlValue.FromText("xxhixx"), SqlValue.FromText("x")).AsText);
    }
    [Fact] public void Ltrim_Rtrim()
    {
        Assert.Equal("hi  ", Eval("ltrim", SqlValue.FromText("  hi  ")).AsText);
        Assert.Equal("  hi", Eval("rtrim", SqlValue.FromText("  hi  ")).AsText);
    }
    [Fact] public void Ltrim_Chars()
    {
        Assert.Equal("hixx", Eval("ltrim", SqlValue.FromText("xxhixx"), SqlValue.FromText("x")).AsText);
    }

    [Fact] public void Replace_Basic()
    {
        Assert.Equal("heXXo", Eval("replace", SqlValue.FromText("hello"), SqlValue.FromText("ll"), SqlValue.FromText("XX")).AsText);
    }
    [Fact] public void Replace_NoMatch()
    {
        Assert.Equal("hello", Eval("replace", SqlValue.FromText("hello"), SqlValue.FromText("zz"), SqlValue.FromText("X")).AsText);
    }
    [Fact] public void Replace_Null() => Assert.True(Eval("replace", SqlValue.Null, SqlValue.FromText("a"), SqlValue.FromText("b")).IsNull);

    [Fact] public void Printf_Basic()
    {
        var r = Eval("printf", SqlValue.FromText("Hello %s #%d"), SqlValue.FromText("world"), SqlValue.FromInteger(7));
        Assert.Equal("Hello world #7", r.AsText);
    }
    [Fact] public void Printf_Percent()
    {
        var r = Eval("printf", SqlValue.FromText("100%%"));
        Assert.Equal("100%", r.AsText);
    }
    [Fact] public void Printf_Float()
    {
        var r = Eval("printf", SqlValue.FromText("%.2f"), SqlValue.FromReal(3.14159));
        Assert.Equal("3.14", r.AsText);
    }
    [Fact] public void Printf_Q()
    {
        var r = Eval("printf", SqlValue.FromText("%q"), SqlValue.FromText("it's"));
        Assert.Equal("'it''s'", r.AsText);
    }
    [Fact] public void Printf_Q_Null()
    {
        var r = Eval("printf", SqlValue.FromText("%q"), SqlValue.Null);
        Assert.Equal("NULL", r.AsText);
    }
    [Fact] public void Format_Alias()
    {
        var r = Eval("format", SqlValue.FromText("%s-%d"), SqlValue.FromText("a"), SqlValue.FromInteger(1));
        Assert.Equal("a-1", r.AsText);
    }
}
