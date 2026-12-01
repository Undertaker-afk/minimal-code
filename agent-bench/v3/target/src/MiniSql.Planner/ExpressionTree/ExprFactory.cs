using MiniSql.Core;

namespace MiniSql.Planner.ExpressionTree;

/// <summary>
/// Helper factory methods for constructing common expressions.
/// </summary>
public static class ExprFactory
{
    public static LiteralExpr Literal(SqlValue value) => new(value);
    public static LiteralExpr Int(long value) => new(SqlValue.FromInteger(value));
    public static LiteralExpr Real(double value) => new(SqlValue.FromReal(value));
    public static LiteralExpr Text(string value) => new(SqlValue.FromText(value));
    public static LiteralExpr Null => new(SqlValue.Null);
    public static BooleanLiteralExpr Bool(bool value) => new(value);

    public static ColumnExpr Col(string name) => new(name);
    public static ColumnExpr Col(string table, string name) => new(table, name);

    public static BinaryExpr Eq(Expr left, Expr right) => new(left, BinaryOp.Equal, right);
    public static BinaryExpr Neq(Expr left, Expr right) => new(left, BinaryOp.NotEqual, right);
    public static BinaryExpr Lt(Expr left, Expr right) => new(left, BinaryOp.Less, right);
    public static BinaryExpr Lte(Expr left, Expr right) => new(left, BinaryOp.LessOrEqual, right);
    public static BinaryExpr Gt(Expr left, Expr right) => new(left, BinaryOp.Greater, right);
    public static BinaryExpr Gte(Expr left, Expr right) => new(left, BinaryOp.GreaterOrEqual, right);
    public static BinaryExpr And(Expr left, Expr right) => new(left, BinaryOp.And, right);
    public static BinaryExpr Or(Expr left, Expr right) => new(left, BinaryOp.Or, right);
    public static BinaryExpr Add(Expr left, Expr right) => new(left, BinaryOp.Add, right);
    public static BinaryExpr Sub(Expr left, Expr right) => new(left, BinaryOp.Subtract, right);
    public static BinaryExpr Mul(Expr left, Expr right) => new(left, BinaryOp.Multiply, right);
    public static BinaryExpr Div(Expr left, Expr right) => new(left, BinaryOp.Divide, right);
    public static BinaryExpr Like(Expr left, Expr right) => new(left, BinaryOp.Like, right);

    public static UnaryExpr Not(Expr operand) => new(UnaryOp.Not, operand);
    public static UnaryExpr Neg(Expr operand) => new(UnaryOp.Minus, operand);
    public static UnaryExpr Pos(Expr operand) => new(UnaryOp.Plus, operand);

    public static IsNullExpr IsNull(Expr operand, bool not) => new(operand, not);
    public static IsNullExpr IsNotNull(Expr operand) => new(operand, true);

    public static InExpr In(Expr left, IEnumerable<Expr> values, bool notIn = false) => new(left, values.ToList(), notIn);

    public static FunctionExpr Func(string name, params Expr[] args) => new(name, args);
    public static FunctionExpr Func(string name, IEnumerable<Expr> args) => new(name, args.ToList());

    public static CaseExpr SimpleCase(Expr operand, IEnumerable<(Expr When, Expr Then)> whenThen, Expr? elseResult)
        => new(operand, whenThen.ToList(), elseResult);

    public static CaseExpr SearchedCase(IEnumerable<(Expr When, Expr Then)> whenThen, Expr? elseResult)
        => new(null, whenThen.ToList(), elseResult);

    /// <summary>Flatten AND chain into conjuncts.</summary>
    public static List<Expr> FlattenAnd(Expr expr)
    {
        var result = new List<Expr>();
        if (expr is BinaryExpr be && be.Op == BinaryOp.And)
        {
            result.AddRange(FlattenAnd(be.Left));
            result.AddRange(FlattenAnd(be.Right));
        }
        else
        {
            result.Add(expr);
        }
        return result;
    }

    /// <summary>Flatten OR chain into disjuncts.</summary>
    public static List<Expr> FlattenOr(Expr expr)
    {
        var result = new List<Expr>();
        if (expr is BinaryExpr be && be.Op == BinaryOp.Or)
        {
            result.AddRange(FlattenOr(be.Left));
            result.AddRange(FlattenOr(be.Right));
        }
        else
        {
            result.Add(expr);
        }
        return result;
    }

    /// <summary>Combine conjuncts with AND; returns Literal true if empty (caller decides).</summary>
    public static Expr? CombineAnd(IEnumerable<Expr> exprs)
    {
        var list = exprs.Where(e => e != null).ToList();
        if (list.Count == 0) return null;
        var result = list[0];
        for (int i = 1; i < list.Count; i++)
            result = new BinaryExpr(result, BinaryOp.And, list[i]);
        return result;
    }

    /// <summary>Combine disjuncts with OR; returns null if empty.</summary>
    public static Expr? CombineOr(IEnumerable<Expr> exprs)
    {
        var list = exprs.Where(e => e != null).ToList();
        if (list.Count == 0) return null;
        var result = list[0];
        for (int i = 1; i < list.Count; i++)
            result = new BinaryExpr(result, BinaryOp.Or, list[i]);
        return result;
    }
}
