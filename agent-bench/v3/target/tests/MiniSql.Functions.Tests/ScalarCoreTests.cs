using MiniSql.Core;
using MiniSql.Functions;
using Xunit;

namespace MiniSql.Functions.Tests;

public class ScalarCoreTests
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

    private static SqlValue EvalCtx(string name, FunctionEvaluationContext ctx, params SqlValue[] args)
    {
        var d = Reg.Resolve(name, args.Length, FunctionKind.Scalar);
        return d.Scalar!.Invoke(args, ctx);
    }

    [Fact] public void Abs_Integer() => Assert.Equal(SqlValue.FromInteger(5), Eval("abs", SqlValue.FromInteger(-5)));
    [Fact] public void Abs_Real() => Assert.Equal(SqlValue.FromReal(3.5), Eval("abs", SqlValue.FromReal(-3.5)));
    [Fact] public void Abs_Null() => Assert.True(Eval("abs", SqlValue.Null).IsNull);
    [Fact] public void Abs_TextNumeric() => Assert.Equal(SqlValue.FromReal(2.5), Eval("abs", SqlValue.FromText("-2.5")));

    [Fact] public void Coalesce_ReturnsFirstNonNull()
    {
        var r = Eval("coalesce", SqlValue.Null, SqlValue.FromInteger(7), SqlValue.FromInteger(9));
        Assert.Equal(7L, r.AsInteger);
    }
    [Fact] public void Coalesce_AllNull() => Assert.True(Eval("coalesce", SqlValue.Null, SqlValue.Null).IsNull);

    [Fact] public void IfNull_ReturnsSecond() => Assert.Equal(SqlValue.FromText("x"), Eval("ifnull", SqlValue.Null, SqlValue.FromText("x")));
    [Fact] public void IfNull_ReturnsFirst() => Assert.Equal(SqlValue.FromInteger(1), Eval("ifnull", SqlValue.FromInteger(1), SqlValue.FromInteger(2)));

    [Fact] public void NullIf_Equal() => Assert.True(Eval("nullif", SqlValue.FromInteger(1), SqlValue.FromInteger(1)).IsNull);
    [Fact] public void NullIf_NotEqual() => Assert.Equal(SqlValue.FromInteger(1), Eval("nullif", SqlValue.FromInteger(1), SqlValue.FromInteger(2)));

    [Fact] public void Iif_True() => Assert.Equal(SqlValue.FromText("a"), Eval("iif", SqlValue.FromInteger(1), SqlValue.FromText("a"), SqlValue.FromText("b")));
    [Fact] public void Iif_False() => Assert.Equal(SqlValue.FromText("b"), Eval("iif", SqlValue.FromInteger(0), SqlValue.FromText("a"), SqlValue.FromText("b")));
    [Fact] public void Iif_NullCondition_IsFalse() => Assert.Equal(SqlValue.FromText("b"), Eval("iif", SqlValue.Null, SqlValue.FromText("a"), SqlValue.FromText("b")));

    [Fact] public void TypeOf() 
    {
        Assert.Equal("null", Eval("typeof", SqlValue.Null).AsText);
        Assert.Equal("integer", Eval("typeof", SqlValue.FromInteger(1)).AsText);
        Assert.Equal("real", Eval("typeof", SqlValue.FromReal(1.5)).AsText);
        Assert.Equal("text", Eval("typeof", SqlValue.FromText("hi")).AsText);
        Assert.Equal("blob", Eval("typeof", SqlValue.FromBlob(new byte[] {1})).AsText);
    }

    [Fact] public void Length_Text() => Assert.Equal(5L, Eval("length", SqlValue.FromText("hello")).AsInteger);
    [Fact] public void Length_Blob() => Assert.Equal(3L, Eval("length", SqlValue.FromBlob(new byte[] {1,2,3})).AsInteger);
    [Fact] public void Length_Null() => Assert.True(Eval("length", SqlValue.Null).IsNull);

    [Fact] public void Lower_Upper()
    {
        Assert.Equal("abc", Eval("lower", SqlValue.FromText("AbC")).AsText);
        Assert.Equal("ABC", Eval("upper", SqlValue.FromText("AbC")).AsText);
    }

    [Fact] public void Hex_RoundTrip()
    {
        var blob = SqlValue.FromBlob(new byte[] { 0xAB, 0xCD, 0x00, 0x0F });
        Assert.Equal("ABCD000F", Eval("hex", blob).AsText);
    }
    [Fact] public void Hex_Text() => Assert.Equal("4142", Eval("hex", SqlValue.FromText("AB")).AsText);
    [Fact] public void Hex_Null() => Assert.True(Eval("hex", SqlValue.Null).IsNull);

    [Fact] public void Unhex_Valid() 
    {
        var r = Eval("unhex", SqlValue.FromText("4142"));
        Assert.Equal(SqlType.Blob, r.Type);
        Assert.Equal(new byte[] { 0x41, 0x42 }, r.AsBlob.ToArray());
    }
    [Fact] public void Unhex_Invalid_ReturnsNull() => Assert.True(Eval("unhex", SqlValue.FromText("ZZ")).IsNull);
    [Fact] public void Unhex_OddLength_ReturnsNull() => Assert.True(Eval("unhex", SqlValue.FromText("ABC")).IsNull);

    [Fact] public void Quote_Values()
    {
        Assert.Equal("NULL", Eval("quote", SqlValue.Null).AsText);
        Assert.Equal("123", Eval("quote", SqlValue.FromInteger(123)).AsText);
        Assert.Equal("'it''s'", Eval("quote", SqlValue.FromText("it's")).AsText);
    }
    [Fact] public void Quote_Blob()
    {
        var r = Eval("quote", SqlValue.FromBlob(new byte[] { 0x0A, 0xFF }));
        Assert.Equal("X'0AFF'", r.AsText);
    }

    [Fact] public void Random_DeterministicWithSeededSource()
    {
        var ctx = new FunctionEvaluationContext(new FixedClock(0), new SeededRandomSource(42));
        var a = EvalCtx("random", ctx);
        var ctx2 = new FunctionEvaluationContext(new FixedClock(0), new SeededRandomSource(42));
        var b = EvalCtx("random", ctx2);
        Assert.Equal(a.AsInteger, b.AsInteger);
    }

    [Fact] public void ZeroBlob()
    {
        var r = Eval("zeroblob", SqlValue.FromInteger(4));
        Assert.Equal(SqlType.Blob, r.Type);
        Assert.Equal(new byte[] {0,0,0,0}, r.AsBlob.ToArray());
    }
    [Fact] public void ZeroBlob_Negative_ReturnsEmptyOrNull()
    {
        var r = Eval("zeroblob", SqlValue.FromInteger(-1));
        Assert.True(r.IsNull || (r.Type == SqlType.Blob && r.AsBlob.Length == 0));
    }

    [Fact] public void Char_And_Unicode()
    {
        var r = Eval("char", SqlValue.FromInteger(65), SqlValue.FromInteger(66));
        Assert.Equal("AB", r.AsText);
        Assert.Equal(65L, Eval("unicode", SqlValue.FromText("A")).AsInteger);
    }
    [Fact] public void Unicode_Null() => Assert.True(Eval("unicode", SqlValue.Null).IsNull);
    [Fact] public void Unicode_Empty() => Assert.True(Eval("unicode", SqlValue.FromText("")).IsNull || Eval("unicode", SqlValue.FromText("")).AsInteger == 0);

    [Fact] public void Instr_Basic()
    {
        Assert.Equal(2L, Eval("instr", SqlValue.FromText("hello"), SqlValue.FromText("e")).AsInteger);
        Assert.Equal(0L, Eval("instr", SqlValue.FromText("hello"), SqlValue.FromText("z")).AsInteger);
    }
    [Fact] public void Instr_Null() => Assert.True(Eval("instr", SqlValue.Null, SqlValue.FromText("a")).IsNull);

    [Fact] public void Round_Basic()
    {
        var r = Eval("round", SqlValue.FromReal(3.14159), SqlValue.FromInteger(2));
        Assert.Equal(3.14, r.AsReal, 5);
    }
    [Fact] public void Round_NegativeDigits()
    {
        var r = Eval("round", SqlValue.FromReal(1234.0), SqlValue.FromInteger(-2));
        Assert.Equal(1200.0, r.AsReal, 5);
    }

    [Fact] public void Sign_Values()
    {
        Assert.Equal(-1L, Eval("sign", SqlValue.FromInteger(-5)).AsInteger);
        Assert.Equal(0L, Eval("sign", SqlValue.FromInteger(0)).AsInteger);
        Assert.Equal(1L, Eval("sign", SqlValue.FromReal(2.5)).AsInteger);
        Assert.True(Eval("sign", SqlValue.Null).IsNull);
    }
}
