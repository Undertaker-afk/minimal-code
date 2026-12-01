using MiniSql.Core;
using MiniSql.Functions;
using Xunit;

namespace MiniSql.Functions.Tests;

public class PatternTests
{
    private static readonly FunctionRegistry Reg = CreateRegistry();
    private static readonly FunctionEvaluationContext Ctx = FunctionEvaluationContext.Default;
    private static FunctionRegistry CreateRegistry() { var r = new FunctionRegistry(); BuiltinFunctions.RegisterAll(r); return r; }
    private static SqlValue Eval(string name, params SqlValue[] args)
    {
        var d = Reg.Resolve(name, args.Length, FunctionKind.Scalar);
        return d.Scalar!.Invoke(args, Ctx);
    }

    [Fact] public void Like_Basic()
    {
        Assert.Equal(1L, Eval("like", SqlValue.FromText("h%o"), SqlValue.FromText("hello")).AsInteger);
        Assert.Equal(0L, Eval("like", SqlValue.FromText("h%z"), SqlValue.FromText("hello")).AsInteger);
    }
    [Fact] public void Like_CaseInsensitiveAscii()
    {
        Assert.Equal(1L, Eval("like", SqlValue.FromText("HELLO"), SqlValue.FromText("hello")).AsInteger);
        Assert.Equal(1L, Eval("like", SqlValue.FromText("hello"), SqlValue.FromText("HELLO")).AsInteger);
    }
    [Fact] public void Like_Underscore()
    {
        Assert.Equal(1L, Eval("like", SqlValue.FromText("h_llo"), SqlValue.FromText("hello")).AsInteger);
        Assert.Equal(0L, Eval("like", SqlValue.FromText("h_llo"), SqlValue.FromText("heello")).AsInteger);
    }
    [Fact] public void Like_Escape()
    {
        Assert.Equal(1L, Eval("like", SqlValue.FromText(@"100\%"), SqlValue.FromText("100%"), SqlValue.FromText(@"\")).AsInteger);
        Assert.Equal(0L, Eval("like", SqlValue.FromText(@"100\%"), SqlValue.FromText("1000"), SqlValue.FromText(@"\")).AsInteger);
    }
    [Fact] public void Like_Null()
    {
        Assert.True(Eval("like", SqlValue.Null, SqlValue.FromText("a")).IsNull);
        Assert.True(Eval("like", SqlValue.FromText("a"), SqlValue.Null).IsNull);
    }

    [Fact] public void Glob_Basic()
    {
        Assert.Equal(1L, Eval("glob", SqlValue.FromText("h*o"), SqlValue.FromText("hello")).AsInteger);
        Assert.Equal(0L, Eval("glob", SqlValue.FromText("h*z"), SqlValue.FromText("hello")).AsInteger);
    }
    [Fact] public void Glob_CaseSensitive()
    {
        Assert.Equal(0L, Eval("glob", SqlValue.FromText("HELLO"), SqlValue.FromText("hello")).AsInteger);
        Assert.Equal(1L, Eval("glob", SqlValue.FromText("hello"), SqlValue.FromText("hello")).AsInteger);
    }
    [Fact] public void Glob_QuestionAndBracket()
    {
        Assert.Equal(1L, Eval("glob", SqlValue.FromText("h?llo"), SqlValue.FromText("hello")).AsInteger);
        Assert.Equal(1L, Eval("glob", SqlValue.FromText("h[ae]llo"), SqlValue.FromText("hello")).AsInteger);
        Assert.Equal(0L, Eval("glob", SqlValue.FromText("h[!ae]llo"), SqlValue.FromText("hello")).AsInteger);
    }
    [Fact] public void Glob_Null() => Assert.True(Eval("glob", SqlValue.Null, SqlValue.FromText("a")).IsNull);
}
