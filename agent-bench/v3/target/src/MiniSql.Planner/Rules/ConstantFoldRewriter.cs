using MiniSql.Core;
using MiniSql.Planner.ExpressionTree;

namespace MiniSql.Planner.Rules;

/// <summary>Evaluates constant expressions and folds them into literal nodes.</summary>
public sealed class ConstantFoldRewriter : ExprRewriter
{
    public Expr Rewrite(Expr expr) => expr.Accept(this);

    public override Expr VisitBinary(BinaryExpr expr)
    {
        var left = expr.Left.Accept(this);
        var right = expr.Right.Accept(this);
        if (left is LiteralExpr le && right is LiteralExpr re)
        {
            var folded = TryEvaluateBinary(le.Value, expr.Op, re.Value);
            if (folded.HasValue) return new LiteralExpr(folded.Value);
        }
        // Simplify arithmetic identities
        if (expr.Op == BinaryOp.Add && right is LiteralExpr lr && lr.Value.IsNumeric && lr.Value.Type == SqlType.Integer && lr.Value.AsInteger == 0)
            return left;
        if (expr.Op == BinaryOp.Add && left is LiteralExpr ll && ll.Value.IsNumeric && ll.Value.Type == SqlType.Integer && ll.Value.AsInteger == 0)
            return right;
        if (expr.Op == BinaryOp.Multiply && (IsZero(left) || IsZero(right)))
            return new LiteralExpr(SqlValue.FromInteger(0));
        if (expr.Op == BinaryOp.Multiply && right is LiteralExpr lr1 && lr1.Value.Type == SqlType.Integer && lr1.Value.AsInteger == 1)
            return left;
        if (expr.Op == BinaryOp.Multiply && left is LiteralExpr ll1 && ll1.Value.Type == SqlType.Integer && ll1.Value.AsInteger == 1)
            return right;
        return new BinaryExpr(left, expr.Op, right);
    }

    private static bool IsZero(Expr e) => e is LiteralExpr l && l.Value.Type == SqlType.Integer && l.Value.AsInteger == 0;

    public override Expr VisitUnary(UnaryExpr expr)
    {
        var operand = expr.Operand.Accept(this);
        if (operand is LiteralExpr le)
        {
            if (expr.Op == UnaryOp.Not)
            {
                if (le.Value.IsNull) return new LiteralExpr(SqlValue.Null);
                if (le.Value.Type == SqlType.Integer) return new LiteralExpr(SqlValue.FromInteger(le.Value.AsInteger == 0 ? 1 : 0));
            }
            if (expr.Op == UnaryOp.Minus)
            {
                if (le.Value.Type == SqlType.Integer) return new LiteralExpr(SqlValue.FromInteger(-le.Value.AsInteger));
                if (le.Value.Type == SqlType.Real) return new LiteralExpr(SqlValue.FromReal(-le.Value.AsReal));
            }
        }
        return new UnaryExpr(expr.Op, operand);
    }

    private static SqlValue? TryEvaluateBinary(SqlValue a, BinaryOp op, SqlValue b)
    {
        try
        {
            switch (op)
            {
                case BinaryOp.Add:
                    if (a.Type == SqlType.Integer && b.Type == SqlType.Integer) return SqlValue.FromInteger(a.AsInteger + b.AsInteger);
                    if (a.IsNumeric && b.IsNumeric) return SqlValue.FromReal(a.AsReal + b.AsReal);
                    break;
                case BinaryOp.Subtract:
                    if (a.Type == SqlType.Integer && b.Type == SqlType.Integer) return SqlValue.FromInteger(a.AsInteger - b.AsInteger);
                    if (a.IsNumeric && b.IsNumeric) return SqlValue.FromReal(a.AsReal - b.AsReal);
                    break;
                case BinaryOp.Multiply:
                    if (a.Type == SqlType.Integer && b.Type == SqlType.Integer) return SqlValue.FromInteger(a.AsInteger * b.AsInteger);
                    if (a.IsNumeric && b.IsNumeric) return SqlValue.FromReal(a.AsReal * b.AsReal);
                    break;
                case BinaryOp.Equal:
                    return SqlValue.FromInteger(a.Equals(b) ? 1 : 0);
                case BinaryOp.NotEqual:
                    return SqlValue.FromInteger(!a.Equals(b) ? 1 : 0);
                case BinaryOp.Less:
                    return SqlValue.FromInteger(a.CompareTo(b) < 0 ? 1 : 0);
                case BinaryOp.LessOrEqual:
                    return SqlValue.FromInteger(a.CompareTo(b) <= 0 ? 1 : 0);
                case BinaryOp.Greater:
                    return SqlValue.FromInteger(a.CompareTo(b) > 0 ? 1 : 0);
                case BinaryOp.GreaterOrEqual:
                    return SqlValue.FromInteger(a.CompareTo(b) >= 0 ? 1 : 0);
            }
        }
        catch { }
        return null;
    }
}
