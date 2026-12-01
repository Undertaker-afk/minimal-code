using Xunit;
using MiniSql.Sql;
using MiniSql.Sql.Ast;

namespace MiniSql.Sql.Tests;

public class AstVisitorTests
{
    private sealed class NodeCountingVisitor : SqlAstVisitor<int>
    {
        protected override int Default => 0;
        public override int VisitLiteralInteger(LiteralIntegerExpr node) => 1;
        public override int VisitIdentifier(IdentifierExpr node) => 1;
        public override int VisitBinary(BinaryExpr node) => 1 + Visit(node.Left) + Visit(node.Right);
        public override int VisitSelectCore(SelectCore node)
        {
            int count = 1;
            foreach (var c in node.Columns)
            {
                if (c is ExprResultColumn erc) count += Visit(erc.Expr);
            }
            if (node.Where != null) count += Visit(node.Where);
            return count;
        }
        public override int VisitSelectStmt(SelectStmt node) => 1 + Visit(node.Core);
    }

    [Fact]
    public void SqlAstVisitor_CountsNodes()
    {
        var stmt = Parser.Parse("SELECT a + 1 FROM t WHERE b = 2");
        var counter = new NodeCountingVisitor();
        var count = stmt.Accept(counter);
        Assert.True(count >= 4, $"expected at least 4 counted nodes, got {count}");
    }

    private sealed class RenameIdentifierRewriter : SqlAstRewriter
    {
        private readonly string _from;
        private readonly string _to;
        public RenameIdentifierRewriter(string from, string to) { _from = from; _to = to; }

        public override ISqlNode VisitIdentifier(IdentifierExpr node)
        {
            if (node.Name == _from) return node with { Name = _to };
            return node;
        }
    }

    [Fact]
    public void SqlAstRewriter_RenamesIdentifiers()
    {
        var stmt = (SelectStmt)Parser.Parse("SELECT old_col FROM t WHERE old_col = 1");
        var rewriter = new RenameIdentifierRewriter("old_col", "new_col");
        var rewritten = (SelectStmt)stmt.Accept(rewriter);

        var col = (ExprResultColumn)rewritten.Core.Columns[0];
        var id = Assert.IsType<IdentifierExpr>(col.Expr);
        Assert.Equal("new_col", id.Name);

        var where = Assert.IsType<BinaryExpr>(rewritten.Core.Where);
        var left = Assert.IsType<IdentifierExpr>(where.Left);
        Assert.Equal("new_col", left.Name);
    }

    [Fact]
    public void SqlAstRewriter_DefaultReturnsSameNode()
    {
        var expr = new LiteralIntegerExpr(7);
        var rewriter = new RenameIdentifierRewriter("x", "y");
        var result = expr.Accept(rewriter);
        Assert.Same(expr, result);
    }

    [Fact]
    public void SqlPrinter_ImplementsVisitor_ForAllExprTypes()
    {
        var nodes = new Expr[]
        {
            new LiteralNullExpr(),
            new LiteralIntegerExpr(1),
            new LiteralRealExpr(1.5),
            new LiteralStringExpr("s"),
            new LiteralBlobExpr("FF"),
            new LiteralBoolExpr(true),
            new CurrentTimeExpr("CURRENT_TIMESTAMP"),
            new BindParamExpr("?1"),
            new IdentifierExpr("c"),
            new StarExpr(),
        };

        foreach (var node in nodes)
        {
            var printed = SqlPrinter.Print(node);
            Assert.False(string.IsNullOrWhiteSpace(printed));
        }
    }

    [Fact]
    public void Visitor_VisitDispatchesThroughNodeAccept()
    {
        var expr = new BinaryExpr(BinaryOp.Add, new LiteralIntegerExpr(1), new LiteralIntegerExpr(2));
        var printer = new SqlPrinter();
        var output = expr.Accept(printer);
        Assert.Contains("+", output);
        Assert.Contains("1", output);
        Assert.Contains("2", output);
    }
}