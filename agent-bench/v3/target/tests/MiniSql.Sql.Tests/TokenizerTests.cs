using Xunit;
using MiniSql.Sql;

namespace MiniSql.Sql.Tests;

public class TokenizerTests
{
    [Fact]
    public void Tokenize_EmptyString_ReturnsEofToken()
    {
        // Arrange
        var tokenizer = new Tokenizer("");

        // Act
        var tokens = tokenizer.Tokenize();

        // Assert
        Assert.Single(tokens);
        Assert.Equal(TokenKind.Eof, tokens[0].Kind);
    }

    [Fact]
    public void Tokenize_WhitespaceOnly_ReturnsEofToken()
    {
        // Arrange
        var tokenizer = new Tokenizer("   \n\t  ");

        // Act
        var tokens = tokenizer.Tokenize();

        // Assert
        Assert.Single(tokens);
        Assert.Equal(TokenKind.Eof, tokens[0].Kind);
    }

    [Fact]
    public void Tokenize_SelectStatement_ProducesTokens()
    {
        // Arrange
        var sql = "SELECT * FROM users";
        var tokenizer = new Tokenizer(sql);

        // Act
        var tokens = tokenizer.Tokenize();

        // Assert
        Assert.Contains(tokens, t => t.Kind == TokenKind.Select);
        Assert.Contains(tokens, t => t.Kind == TokenKind.Star);
        Assert.Contains(tokens, t => t.Kind == TokenKind.From);
        Assert.Contains(tokens, t => t.Kind == TokenKind.Identifier);
        Assert.Single(tokens, t => t.IsEof);
    }

    [Fact]
    public void Tokenize_InsertStatement_ProducesTokens()
    {
        // Arrange
        var sql = "INSERT INTO t VALUES (1, 'hello')";
        var tokenizer = new Tokenizer(sql);

        // Act
        var tokens = tokenizer.Tokenize();

        // Assert
        Assert.Contains(tokens, t => t.Kind == TokenKind.Insert);
        Assert.Contains(tokens, t => t.Kind == TokenKind.Into);
        Assert.Contains(tokens, t => t.Kind == TokenKind.Identifier);
        Assert.Contains(tokens, t => t.Kind == TokenKind.Values);
        Assert.Contains(tokens, t => t.Kind == TokenKind.Integer);
        Assert.Contains(tokens, t => t.Kind == TokenKind.String);
        Assert.Single(tokens, t => t.IsEof);
    }

    [Fact]
    public void Tokenize_NextToken_AvailableTokens()
    {
        // Arrange
        var tokenizer = new Tokenizer("SELECT 1");

        // Act
        var t1 = tokenizer.NextToken();
        var t2 = tokenizer.NextToken();
        var t3 = tokenizer.NextToken();

        // Assert
        Assert.Equal(TokenKind.Select, t1.Kind);
        Assert.Equal(TokenKind.Integer, t2.Kind);
        Assert.True(t3.IsEof);
    }

    [Fact]
    public void Tokenize_NextToken_ReturnsEofRepeatedly()
    {
        var tokenizer = new Tokenizer("SELECT");
        var t1 = tokenizer.NextToken();
        Assert.Equal(TokenKind.Select, t1.Kind);
        var t2 = tokenizer.NextToken();
        Assert.True(t2.IsEof);
        var t3 = tokenizer.NextToken();
        Assert.True(t3.IsEof);
    }

    [Fact]
    public void Tokenize_OperatorsAndPunctuation_Recognized()
    {
        var tokens = new Tokenizer(".,;()+-*/%=< >|&~<<>>||==!=<= >=").Tokenize();
        var kinds = tokens.Where(t => !t.IsEof).Select(t => t.Kind).ToList();
        Assert.Contains(TokenKind.Dot, kinds);
        Assert.Contains(TokenKind.Comma, kinds);
        Assert.Contains(TokenKind.Semicolon, kinds);
        Assert.Contains(TokenKind.LeftParen, kinds);
        Assert.Contains(TokenKind.RightParen, kinds);
        Assert.Contains(TokenKind.Plus, kinds);
        Assert.Contains(TokenKind.Minus, kinds);
        Assert.Contains(TokenKind.Star, kinds);
        Assert.Contains(TokenKind.Slash, kinds);
        Assert.Contains(TokenKind.Percent, kinds);
        Assert.Contains(TokenKind.Equal, kinds);
        Assert.Contains(TokenKind.Less, kinds);
        Assert.Contains(TokenKind.Greater, kinds);
        Assert.Contains(TokenKind.Pipe, kinds);
        Assert.Contains(TokenKind.Ampersand, kinds);
        Assert.Contains(TokenKind.Tilde, kinds);
        Assert.Contains(TokenKind.ShiftLeft, kinds);
        Assert.Contains(TokenKind.ShiftRight, kinds);
        Assert.Contains(TokenKind.Concat, kinds);
        Assert.Contains(TokenKind.NotEqual, kinds);
        Assert.Contains(TokenKind.LessEqual, kinds);
        Assert.Contains(TokenKind.GreaterEqual, kinds);
    }

    [Fact]
    public void Tokenize_StringLiteral_PreservesText()
    {
        var tokens = new Tokenizer("'hello world'").Tokenize();
        var str = tokens.First(t => t.Kind == TokenKind.String);
        Assert.Equal("hello world", str.Text);
    }

    [Fact]
    public void Tokenize_IntegerAndFloat_Recognized()
    {
        var tokens = new Tokenizer("42 3.14").Tokenize();
        Assert.Contains(tokens, t => t.Kind == TokenKind.Integer && t.Text == "42");
        Assert.Contains(tokens, t => t.Kind == TokenKind.Float && t.Text == "3.14");
    }

    [Fact]
    public void Tokenize_ParameterTokens_Recognized()
    {
        var tokens = new Tokenizer("? @name :id $x").Tokenize();
        var parms = tokens.Where(t => t.Kind == TokenKind.Parameter).ToList();
        Assert.True(parms.Count >= 1);
    }

    [Fact]
    public void Tokenize_SourcePositions_AreTracked()
    {
        var tokens = new Tokenizer("SELECT\n  1").Tokenize();
        var select = tokens.First(t => t.Kind == TokenKind.Select);
        Assert.Equal(1, select.Span.Start.Line);
        Assert.Equal(1, select.Span.Start.Column);
        var one = tokens.First(t => t.Kind == TokenKind.Integer);
        Assert.Equal(2, one.Span.Start.Line);
    }

    [Fact]
    public void Token_SpanAndPosition_ToString()
    {
        var pos = new SourcePosition(0, 1, 1);
        Assert.Equal("1:1", pos.ToString());
        var span = new SourceSpan(pos, new SourcePosition(5, 1, 6));
        Assert.Contains("1:1", span.ToString());
        var at = SourceSpan.At(pos);
        Assert.Equal(at.Start, at.End);

        var tok = new Token(TokenKind.Select, "SELECT", span);
        Assert.True(tok.ToString().Contains("SELECT"));
        Assert.False(tok.IsEof);
    }
}