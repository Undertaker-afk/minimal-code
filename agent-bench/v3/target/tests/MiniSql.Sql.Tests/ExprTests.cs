using Xunit;
using MiniSql.Sql.Ast;

namespace MiniSql.Sql.Tests;

public class ExprTests
{
    [Fact]
    public void LiteralNodes_StoreValues()
    {
        var n = new LiteralNullExpr();
        Assert.NotNull(n);

        var i = new LiteralIntegerExpr(42, "42");
        Assert.Equal(42, i.Value);
        Assert.Equal("42", i.RawText);

        var r = new LiteralRealExpr(3.5, "3.5");
        Assert.Equal(3.5, r.Value);

        var s = new LiteralStringExpr("hello");
        Assert.Equal("hello", s.Value);

        var b = new LiteralBoolExpr(true);
        Assert.True(b.Value);
    }

    [Fact]
    public void LiteralBlob_ToBytes_DecodesHex()
    {
        var blob = new LiteralBlobExpr("0A0B");
        var bytes = blob.ToBytes();
        Assert.Equal(new byte[] { 0x0A, 0x0B }, bytes);
        Assert.Equal("0A0B", blob.Hex);
    }

    [Fact]
    public void IdentifierAndStar_Shape()
    {
        var id = new IdentifierExpr("col");
        Assert.Null(id.Table);
        Assert.Equal("col", id.Name);

        var qualified = new IdentifierExpr("t", "c");
        Assert.Equal("t", qualified.Table);
        Assert.Equal("c", qualified.Name);

        var star = new StarExpr();
        Assert.Null(star.Table);
        var tstar = new StarExpr("t");
        Assert.Equal("t", tstar.Table);
    }

    [Fact]
    public void UnaryAndBinaryExpr_Shape()
    {
        var u = new UnaryExpr(UnaryOp.Negate, new LiteralIntegerExpr(1));
        Assert.Equal(UnaryOp.Negate, u.Op);
        Assert.IsType<LiteralIntegerExpr>(u.Operand);

        var bin = new BinaryExpr(BinaryOp.Add, new LiteralIntegerExpr(1), new LiteralIntegerExpr(2));
        Assert.Equal(BinaryOp.Add, bin.Op);
        Assert.IsType<LiteralIntegerExpr>(bin.Left);
        Assert.IsType<LiteralIntegerExpr>(bin.Right);
    }

    [Fact]
    public void BetweenInLikeIsNull_Shape()
    {
        var between = new BetweenExpr(new IdentifierExpr("x"), new LiteralIntegerExpr(1), new LiteralIntegerExpr(10), false);
        Assert.False(between.Not);

        var inList = new InListExpr(new IdentifierExpr("x"), new Expr[] { new LiteralIntegerExpr(1) }, true);
        Assert.True(inList.Not);
        Assert.Single(inList.Items);

        var like = new LikeExpr(new IdentifierExpr("s"), new LiteralStringExpr("%a%"), null, LikeOp.Like, false);
        Assert.Equal(LikeOp.Like, like.Op);
        Assert.Null(like.Escape);

        var isNull = new IsNullExpr(new IdentifierExpr("x"), true);
        Assert.True(isNull.Not);
    }

    [Fact]
    public void CaseCastCollate_Shape()
    {
        var when = new CaseWhen(new LiteralIntegerExpr(1), new LiteralStringExpr("one"));
        var caseExpr = new CaseExpr(null, new[] { when }, new LiteralStringExpr("other"));
        Assert.Null(caseExpr.Operand);
        Assert.Single(caseExpr.Whens);
        Assert.NotNull(caseExpr.ElseExpr);

        var cast = new CastExpr(new LiteralStringExpr("1"), new TypeName("INTEGER"));
        Assert.Equal("INTEGER", cast.TypeName.Name);
        Assert.Equal("INTEGER", cast.TypeName.ToString());

        var tn = new TypeName("DECIMAL", 10, 2);
        Assert.Contains("DECIMAL", tn.ToString());

        var collate = new CollateExpr(new IdentifierExpr("name"), "NOCASE");
        Assert.Equal("NOCASE", collate.Collation);
    }

    [Fact]
    public void FunctionCallExistsSubqueryRaise_Shape()
    {
        var fn = new FunctionCallExpr("COUNT", new Expr[] { new StarExpr() }, false, true, null);
        Assert.Equal("COUNT", fn.Name);
        Assert.True(fn.StarArg);
        Assert.False(fn.Distinct);

        var sel = new SelectStmt { Core = new SelectCore { Columns = new ResultColumn[] { new StarResultColumn(null) } } };
        var exists = new ExistsExpr(sel, false);
        Assert.False(exists.Not);

        var sub = new SubqueryExpr(sel);
        Assert.NotNull(sub.Select);

        var raise = new RaiseExpr(RaiseAction.Ignore, null);
        Assert.Equal(RaiseAction.Ignore, raise.Action);
    }

    [Fact]
    public void BindParamAndCurrentTime_Shape()
    {
        var bp = new BindParamExpr("?1");
        Assert.Equal("?1", bp.Name);

        var ct = new CurrentTimeExpr("CURRENT_TIME");
        Assert.Equal("CURRENT_TIME", ct.Keyword);
    }

    [Fact]
    public void InSelectAndInTable_Shape()
    {
        var sel = new SelectStmt { Core = new SelectCore { Columns = new ResultColumn[] { new ExprResultColumn(new LiteralIntegerExpr(1), null) } } };
        var inSel = new InSelectExpr(new IdentifierExpr("id"), sel, false);
        Assert.False(inSel.Not);
        Assert.NotNull(inSel.Select);

        var inTable = new InTableExpr(new IdentifierExpr("id"), new QualifiedName(null, "other"), true);
        Assert.True(inTable.Not);
        Assert.Equal("other", inTable.Table.Name);
    }
}