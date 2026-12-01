using MiniSql.Core;
using MiniSql.Functions;
using Xunit;

namespace MiniSql.Functions.Tests;

public class Hidden01
{
    private static readonly FunctionRegistry Reg = Create();
    private static FunctionRegistry Create() { var r = new FunctionRegistry(); BuiltinFunctions.RegisterAll(r); return r; }
    private static SqlValue Eval(string name, params SqlValue[] args)
        => Reg.Resolve(name, args.Length, FunctionKind.Scalar).Scalar!.Invoke(args, FunctionEvaluationContext.Default);
    private static SqlValue T(string s) => SqlValue.FromText(s);

    [Theory]
    [InlineData("abc%", "abc")]
    [InlineData("abc%%", "abc")]
    [InlineData("%", "")]
    [InlineData("a%", "a")]
    [InlineData("%c%", "abc")]
    public void Like_TrailingPercent_MatchesEmptyRemainder(string pattern, string input)
        => Assert.Equal(1L, Eval("like", T(pattern), T(input)).AsInteger);

    [Fact]
    public void Like_TrailingPercent_StillRejectsWrongPrefix()
        => Assert.Equal(0L, Eval("like", T("abd%"), T("abc")).AsInteger);

    [Theory]
    [InlineData(-1, "o")]
    [InlineData(-3, "llo")]
    [InlineData(-5, "hello")]
    [InlineData(-9, "hello")]
    public void Substr_NegativeStart_CountsFromEnd(long start, string expected)
        => Assert.Equal(expected, Eval("substr", T("hello"), SqlValue.FromInteger(start)).AsText);

    [Fact]
    public void Substr_NegativeStart_WithLength()
        => Assert.Equal("ll", Eval("substr", T("hello"), SqlValue.FromInteger(-3), SqlValue.FromInteger(2)).AsText);
}
