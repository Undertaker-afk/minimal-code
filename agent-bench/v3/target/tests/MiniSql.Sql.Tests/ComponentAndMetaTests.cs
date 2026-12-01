using Xunit;
using MiniSql.Sql;
using MiniSql.Sql.Ast;

namespace MiniSql.Sql.Tests;

public class ComponentAndMetaTests
{
    [Fact]
    public void ComponentInfo_HasNameAndDescription()
    {
        Assert.Equal("MiniSql.Sql", ComponentInfo.Name);
        Assert.False(string.IsNullOrWhiteSpace(ComponentInfo.Description));
        Assert.Contains("SQL", ComponentInfo.Description, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void SqlPrinterOptions_Defaults()
    {
        var opts = SqlPrinterOptions.Default;
        Assert.False(opts.Pretty);
        Assert.Equal("  ", opts.Indent);

        var custom = new SqlPrinterOptions { Pretty = true, Indent = "\t" };
        Assert.True(custom.Pretty);
        Assert.Equal("\t", custom.Indent);
    }

    [Fact]
    public void SourcePosition_And_Span_Behavior()
    {
        var p1 = new SourcePosition(0, 1, 1);
        var p2 = new SourcePosition(6, 1, 7);
        Assert.Equal(0, p1.Offset);
        Assert.Equal(1, p1.Line);
        Assert.Equal(1, p1.Column);
        Assert.Equal("1:1", p1.ToString());

        var span = new SourceSpan(p1, p2);
        Assert.Equal(p1, span.Start);
        Assert.Equal(p2, span.End);
        Assert.Contains("1:1", span.ToString());
        Assert.Contains("1:7", span.ToString());

        var at = SourceSpan.At(p2);
        Assert.Equal(p2, at.Start);
        Assert.Equal(p2, at.End);
    }

    [Fact]
    public void Token_Properties_AndToString()
    {
        var span = new SourceSpan(new SourcePosition(0, 1, 1), new SourcePosition(6, 1, 7));
        var tok = new Token(TokenKind.Select, "SELECT", span);
        Assert.Equal(TokenKind.Select, tok.Kind);
        Assert.Equal("SELECT", tok.Text);
        Assert.Equal(span, tok.Span);
        Assert.False(tok.IsEof);
        Assert.Contains("Select", tok.ToString());

        var eof = new Token(TokenKind.Eof, "", SourceSpan.At(new SourcePosition(0, 1, 1)));
        Assert.True(eof.IsEof);
    }

    [Fact]
    public void ObjectName_Variants()
    {
        var t = new ObjectName("tbl");
        Assert.Equal("tbl", t.Table);
        Assert.Null(t.Schema);
        Assert.Null(t.Catalog);
        Assert.Equal("tbl", t.ToDisplay());

        var st = new ObjectName("sch", "tbl");
        Assert.Equal("sch", st.Schema);
        Assert.Equal("tbl", st.Table);
        Assert.Equal("sch.tbl", st.ToDisplay());

        var cst = new ObjectName("cat", "sch", "tbl");
        Assert.Equal("cat", cst.Catalog);
        Assert.Equal("sch", cst.Schema);
        Assert.Equal("tbl", cst.Table);
        Assert.Equal("cat.sch.tbl", cst.ToDisplay());
    }

    [Fact]
    public void QualifiedName_ToStringAndEquality()
    {
        var a = new QualifiedName(null, "t");
        var b = new QualifiedName(null, "t");
        Assert.Equal(a, b);
        Assert.Equal("t", a.ToString());

        var s = new QualifiedName("s", "t");
        Assert.Equal("s.t", s.ToString());
        Assert.NotEqual(a, s);
    }

    [Fact]
    public void Parser_ParseExpression_ThrowsOnGarbage()
    {
        var ex = Assert.ThrowsAny<Exception>(() => Parser.ParseExpression("1 +"));
        Assert.NotNull(ex);
    }

    [Fact]
    public void Parser_Parse_ThrowsOnInvalidSql()
    {
        Assert.ThrowsAny<Exception>(() => Parser.Parse("SELECT FROM"));
    }

    [Fact]
    public void TokenKind_HasExpectedValues()
    {
        Assert.Equal(0, (int)TokenKind.Eof);
        Assert.True(Enum.IsDefined(typeof(TokenKind), TokenKind.Select));
        Assert.True(Enum.IsDefined(typeof(TokenKind), TokenKind.Insert));
        Assert.True(Enum.IsDefined(typeof(TokenKind), TokenKind.Create));
        Assert.True(Enum.IsDefined(typeof(TokenKind), TokenKind.Join));
    }

    [Fact]
    public void SqlPrinter_PrintNode_WorksForStatements()
    {
        var stmt = Parser.Parse("CREATE INDEX IF NOT EXISTS idx ON t(c)");
        var printed = new SqlPrinter().PrintNode(stmt);
        Assert.Contains("INDEX", printed, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("idx", printed);
    }
}