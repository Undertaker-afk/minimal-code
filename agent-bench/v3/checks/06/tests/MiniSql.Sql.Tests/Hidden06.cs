using MiniSql.Core;
using MiniSql.Sql;
using Xunit;

namespace MiniSql.Sql.Tests;

public class Hidden06
{
    private static List<Token> Lex(string s) => new Tokenizer(s).Tokenize().Where(t => t.Kind != TokenKind.Eof).ToList();

    [Theory]
    [InlineData("X'0aFF'", "0AFF")]
    [InlineData("x''", "")]
    [InlineData("x'00'", "00")]
    public void BlobLiteral_IsOneBlobToken(string src, string hex)
    {
        var t = Assert.Single(Lex(src));
        Assert.Equal(TokenKind.Blob, t.Kind);
        Assert.Equal(hex, t.Text);
    }

    [Fact]
    public void BlobLiteral_InSelect()
    {
        var toks = Lex("SELECT X'CAFE' AS b, x FROM t");
        Assert.Contains(toks, t => t.Kind == TokenKind.Blob && t.Text == "CAFE");
        Assert.Contains(toks, t => t.Kind == TokenKind.Identifier && t.Text == "x");
        Parser.Parse("SELECT X'CAFE' AS b, x FROM t");
    }

    [Fact]
    public void BlobLiteral_OddDigits_IsSyntaxError()
        => Assert.Throws<DbException>(() => new Tokenizer("SELECT x'abc'").Tokenize());

    [Fact]
    public void IdentifiersStartingWithX_StillWork()
    {
        var toks = Lex("xs xy_1 X");
        Assert.All(toks, t => Assert.Equal(TokenKind.Identifier, t.Kind));
    }

    [Theory]
    [InlineData("5.", "5.")]
    [InlineData(".5", ".5")]
    [InlineData("12.25", "12.25")]
    public void RealLiterals(string src, string text)
    {
        var t = Assert.Single(Lex(src));
        Assert.Equal(TokenKind.Float, t.Kind);
        Assert.Equal(text, t.Text);
    }

    [Fact]
    public void TrailingDotReal_BeforeComma()
    {
        var toks = Lex("SELECT 5., 1 FROM t");
        Assert.Equal(TokenKind.Float, toks[1].Kind);
        Assert.Equal(TokenKind.Comma, toks[2].Kind);
        Parser.Parse("SELECT 5., 1 FROM t");
    }

    [Fact]
    public void QualifiedColumn_IsNotANumber()
    {
        var toks = Lex("t.c");
        Assert.Equal(new[] { TokenKind.Identifier, TokenKind.Dot, TokenKind.Identifier }, toks.Select(t => t.Kind).ToArray());
    }
}
