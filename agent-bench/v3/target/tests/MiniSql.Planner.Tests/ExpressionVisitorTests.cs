using MiniSql.Core;
using MiniSql.Planner.ExpressionTree;

namespace MiniSql.Planner.Tests;

public class ExpressionVisitorTests
{
    private class CountingVisitor : IExprVisitor<int>
    {
        public int VisitColumn(ColumnExpr expr) => 1;
        public int VisitLiteral(LiteralExpr expr) => 1;
        public int VisitBinary(BinaryExpr expr) => 1 + expr.Left.Accept(this) + expr.Right.Accept(this);
        public int VisitUnary(UnaryExpr expr) => 1 + expr.Operand.Accept(this);
        public int VisitFunction(FunctionExpr expr) => 1 + expr.Arguments.Sum(a => a.Accept(this));
        public int VisitCase(CaseExpr expr)
        {
            var sum = 1;
            if (expr.Operand != null) sum += expr.Operand.Accept(this);
            foreach (var (w, t) in expr.WhenThenPairs) { sum += w.Accept(this); sum += t.Accept(this); }
            if (expr.ElseResult != null) sum += expr.ElseResult.Accept(this);
            return sum;
        }
        public int VisitIn(InExpr expr) => 1 + expr.Left.Accept(this) + expr.Values.Sum(v => v.Accept(this));
        public int VisitIsNull(IsNullExpr expr) => 1 + expr.Operand.Accept(this);
        public int VisitParameter(ParameterExpr expr) => 1;
        public int VisitBooleanLiteral(BooleanLiteralExpr expr) => 1;
    }

    [Fact]
    public void Visitor_CountsNodes()
    {
        var expr = new BinaryExpr(new ColumnExpr("a"), BinaryOp.Add, new LiteralExpr(SqlValue.FromInteger(1)));
        var v = new CountingVisitor();
        Assert.Equal(3, expr.Accept(v));
    }

    [Fact]
    public void Visitor_FunctionCounts()
    {
        var expr = new FunctionExpr("SUM", new List<Expr> { new ColumnExpr("x"), new ColumnExpr("y") });
        var v = new CountingVisitor();
        Assert.Equal(3, expr.Accept(v));
    }
}
