using MiniSql.Core;

namespace MiniSql.Planner.ExpressionTree;

/// <summary>
/// Normalizes expressions to a canonical-ish form for comparison and rule matching:
/// - pushes NOT down through AND/OR (De Morgan) when beneficial in simple cases
/// - normalizes commutative binary ops by ordering literals/columns (very light)
/// </summary>
public sealed class ExpressionNormalizer : ExprRewriter
{
    public override Expr VisitUnary(UnaryExpr expr)
    {
        var op = expr.Operand.Accept(this);
        if (op is LiteralExpr l)
        {
            if (expr.Op == UnaryOp.Not && l.Value.Type == SqlType.Integer)
                return new LiteralExpr(SqlValue.FromInteger(l.Value.AsInteger == 0 ? 1 : 0));
            if (expr.Op == UnaryOp.Minus && l.Value.Type == SqlType.Integer)
                return new LiteralExpr(SqlValue.FromInteger(-l.Value.AsInteger));
            if (expr.Op == UnaryOp.Minus && l.Value.Type == SqlType.Real)
                return new LiteralExpr(SqlValue.FromReal(-l.Value.AsReal));
        }
        if (op is UnaryExpr u && u.Op == UnaryOp.Not && expr.Op == UnaryOp.Not)
            return u.Operand;

        // De Morgan's: NOT (A AND B) => (NOT A OR NOT B), NOT (A OR B) => (NOT A AND NOT B)
        if (expr.Op == UnaryOp.Not && op is BinaryExpr be)
        {
            if (be.Op == BinaryOp.And)
            {
                return new BinaryExpr(new UnaryExpr(UnaryOp.Not, be.Left), BinaryOp.Or, new UnaryExpr(UnaryOp.Not, be.Right));
            }
            if (be.Op == BinaryOp.Or)
            {
                return new BinaryExpr(new UnaryExpr(UnaryOp.Not, be.Left), BinaryOp.And, new UnaryExpr(UnaryOp.Not, be.Right));
            }
        }
        return ReferenceEquals(op, expr.Operand) ? expr : new UnaryExpr(expr.Op, op);
    }

    public override Expr VisitBinary(BinaryExpr expr)
    {
        var left = expr.Left.Accept(this);
        var right = expr.Right.Accept(this);

        // Normalize: (literal op column) for commutative ops -> (column op literal)
        if (IsCommutative(expr.Op) && left is LiteralExpr && right is ColumnExpr)
        {
            return new BinaryExpr(right, expr.Op, left);
        }

        // Normalize comparisons: (literal > col) -> (col < literal), (literal < col) -> (col > literal), etc.
        if (IsComparison(expr.Op) && left is LiteralExpr && right is ColumnExpr)
        {
            var flipped = FlipComparison(expr.Op);
            return new BinaryExpr(right, flipped, left);
        }

        // (literal op literal) should have been folded by ConstantFoldRewriter; keep as-is here.
        return ReferenceEquals(left, expr.Left) && ReferenceEquals(right, expr.Right) ? expr : new BinaryExpr(left, expr.Op, right);
    }

    private static bool IsCommutative(BinaryOp op) => op is BinaryOp.Add or BinaryOp.Multiply or BinaryOp.And or BinaryOp.Or or BinaryOp.Equal or BinaryOp.NotEqual;

    private static bool IsComparison(BinaryOp op) => op is BinaryOp.Equal or BinaryOp.NotEqual or BinaryOp.Less or BinaryOp.LessOrEqual
        or BinaryOp.Greater or BinaryOp.GreaterOrEqual or BinaryOp.Like or BinaryOp.Glob;

    private static BinaryOp FlipComparison(BinaryOp op) => op switch
    {
        BinaryOp.Less => BinaryOp.Greater,
        BinaryOp.LessOrEqual => BinaryOp.GreaterOrEqual,
        BinaryOp.Greater => BinaryOp.Less,
        BinaryOp.GreaterOrEqual => BinaryOp.LessOrEqual,
        BinaryOp.Equal => BinaryOp.Equal,
        BinaryOp.NotEqual => BinaryOp.NotEqual,
        BinaryOp.Like => BinaryOp.Like,
        BinaryOp.Glob => BinaryOp.Glob,
        _ => op
    };
}
