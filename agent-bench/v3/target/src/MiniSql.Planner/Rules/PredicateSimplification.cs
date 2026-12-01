using MiniSql.Planner.ExpressionTree;

namespace MiniSql.Planner.Rules;

/// <summary>
/// Simplifies boolean expressions: removes double negation, AND/OR with constants, etc.
/// </summary>
public sealed class PredicateSimplifier : ExprRewriter
{
    public override Expr VisitUnary(UnaryExpr expr)
    {
        var op = expr.Operand.Accept(this);
        if (expr.Op == UnaryOp.Not)
        {
            if (op is LiteralExpr l)
            {
                if (l.Value.IsNull) return new LiteralExpr(MiniSql.Core.SqlValue.Null);
                if (l.Value.Type == MiniSql.Core.SqlType.Integer)
                    return new LiteralExpr(MiniSql.Core.SqlValue.FromInteger(l.Value.AsInteger == 0 ? 1 : 0));
            }
            if (op is UnaryExpr u && u.Op == UnaryOp.Not)
                return u.Operand;
            if (op is BooleanLiteralExpr bl)
                return new BooleanLiteralExpr(!bl.Value);
        }
        return ReferenceEquals(op, expr.Operand) ? expr : new UnaryExpr(expr.Op, op);
    }

    public override Expr VisitBinary(BinaryExpr expr)
    {
        var left = expr.Left.Accept(this);
        var right = expr.Right.Accept(this);

        // AND simplifications
        if (expr.Op == BinaryOp.And)
        {
            if (IsFalse(left) || IsFalse(right)) return new LiteralExpr(MiniSql.Core.SqlValue.FromInteger(0));
            if (IsTrue(left)) return right;
            if (IsTrue(right)) return left;
        }
        // OR simplifications
        if (expr.Op == BinaryOp.Or)
        {
            if (IsTrue(left) || IsTrue(right)) return new LiteralExpr(MiniSql.Core.SqlValue.FromInteger(1));
            if (IsFalse(left)) return right;
            if (IsFalse(right)) return left;
        }
        // NULL comparisons simplifications for equality on NULL literal is NULL, but keep simple
        if ((expr.Op == BinaryOp.Equal || expr.Op == BinaryOp.NotEqual) && (IsNullLit(left) || IsNullLit(right)))
        {
            // Conservative: keep as-is, runtime behavior
        }
        return ReferenceEquals(left, expr.Left) && ReferenceEquals(right, expr.Right) ? expr : new BinaryExpr(left, expr.Op, right);
    }

    private static bool IsTrue(Expr e) => e is BooleanLiteralExpr bl && bl.Value || e is LiteralExpr l && l.Value.Type == MiniSql.Core.SqlType.Integer && l.Value.AsInteger != 0;
    private static bool IsFalse(Expr e) => e is BooleanLiteralExpr bl && !bl.Value || e is LiteralExpr l && l.Value.Type == MiniSql.Core.SqlType.Integer && l.Value.AsInteger == 0;
    private static bool IsNullLit(Expr e) => e is LiteralExpr l && l.Value.IsNull;
}
