using MiniSql.Core;

namespace MiniSql.Execution.Expressions;

/// <summary>Binary operator kinds.</summary>
public enum BinaryOperator
{
    /// <summary>Addition.</summary>
    Add,
    /// <summary>Subtraction.</summary>
    Subtract,
    /// <summary>Multiplication.</summary>
    Multiply,
    /// <summary>Division.</summary>
    Divide,
    /// <summary>Remainder.</summary>
    Modulo,
    /// <summary>String concatenation.</summary>
    Concat,
    /// <summary>Bitwise AND.</summary>
    BitwiseAnd,
    /// <summary>Bitwise OR.</summary>
    BitwiseOr,
    /// <summary>Left shift.</summary>
    ShiftLeft,
    /// <summary>Right shift.</summary>
    ShiftRight,
    /// <summary>Equality (=).</summary>
    Equal,
    /// <summary>Inequality (!=).</summary>
    NotEqual,
    /// <summary>Less than.</summary>
    Less,
    /// <summary>Less or equal.</summary>
    LessOrEqual,
    /// <summary>Greater than.</summary>
    Greater,
    /// <summary>Greater or equal.</summary>
    GreaterOrEqual,
    /// <summary>IS (null-safe equality).</summary>
    Is,
    /// <summary>IS NOT (null-safe inequality).</summary>
    IsNot,
    /// <summary>Logical AND (three-valued).</summary>
    And,
    /// <summary>Logical OR (three-valued).</summary>
    Or,
}

/// <summary>Binary expression with SQL semantics.</summary>
public sealed class BinaryExpr : Expr
{
    /// <summary>Creates a binary expression.</summary>
    public BinaryExpr(BinaryOperator op, Expr left, Expr right)
    {
        Op = op;
        Left = left ?? throw new ArgumentNullException(nameof(left));
        Right = right ?? throw new ArgumentNullException(nameof(right));
    }

    /// <summary>Operator.</summary>
    public BinaryOperator Op { get; }

    /// <summary>Left operand.</summary>
    public Expr Left { get; }

    /// <summary>Right operand.</summary>
    public Expr Right { get; }

    /// <inheritdoc />
    public override SqlValue Evaluate(in ExprEvalContext ctx)
    {
        return Op switch
        {
            BinaryOperator.And => EvalAnd(ctx),
            BinaryOperator.Or => EvalOr(ctx),
            _ => EvalSimple(ctx),
        };
    }

    private SqlValue EvalAnd(in ExprEvalContext ctx)
    {
        var l = Left.Evaluate(ctx).AsTruth;
        if (l == false) return SqlValue.FromBool(false);
        var r = Right.Evaluate(ctx).AsTruth;
        if (r == false) return SqlValue.FromBool(false);
        if (l is null || r is null) return SqlValue.Null;
        return SqlValue.FromBool(true);
    }

    private SqlValue EvalOr(in ExprEvalContext ctx)
    {
        var l = Left.Evaluate(ctx).AsTruth;
        if (l == true) return SqlValue.FromBool(true);
        var r = Right.Evaluate(ctx).AsTruth;
        if (r == true) return SqlValue.FromBool(true);
        if (l is null || r is null) return SqlValue.Null;
        return SqlValue.FromBool(false);
    }

    private SqlValue EvalSimple(in ExprEvalContext ctx)
    {
        var l = Left.Evaluate(ctx);
        var r = Right.Evaluate(ctx);

        return Op switch
        {
            BinaryOperator.Add => Arithmetic(l, r, static (a, b) => a + b, static (a, b) => a + b),
            BinaryOperator.Subtract => Arithmetic(l, r, static (a, b) => a - b, static (a, b) => a - b),
            BinaryOperator.Multiply => Arithmetic(l, r, static (a, b) => a * b, static (a, b) => a * b),
            BinaryOperator.Divide => Divide(l, r),
            BinaryOperator.Modulo => Modulo(l, r),
            BinaryOperator.Concat => Concat(l, r),
            BinaryOperator.BitwiseAnd => Bitwise(l, r, static (a, b) => a & b),
            BinaryOperator.BitwiseOr => Bitwise(l, r, static (a, b) => a | b),
            BinaryOperator.ShiftLeft => Bitwise(l, r, static (a, b) => a << (int)(b & 63)),
            BinaryOperator.ShiftRight => Bitwise(l, r, static (a, b) => a >> (int)(b & 63)),
            BinaryOperator.Equal => CompareOp(l, r, static c => c == 0, nullSafe: false),
            BinaryOperator.NotEqual => CompareOp(l, r, static c => c != 0, nullSafe: false),
            BinaryOperator.Less => CompareOp(l, r, static c => c < 0, nullSafe: false),
            BinaryOperator.LessOrEqual => CompareOp(l, r, static c => c <= 0, nullSafe: false),
            BinaryOperator.Greater => CompareOp(l, r, static c => c > 0, nullSafe: false),
            BinaryOperator.GreaterOrEqual => CompareOp(l, r, static c => c >= 0, nullSafe: false),
            BinaryOperator.Is => IsOp(l, r, negate: false),
            BinaryOperator.IsNot => IsOp(l, r, negate: true),
            _ => throw new DbException(DbErrorCode.Internal, $"Unknown binary operator {Op}"),
        };
    }

    private static SqlValue Concat(SqlValue l, SqlValue r)
    {
        if (l.IsNull || r.IsNull) return SqlValue.Null;
        return SqlValue.FromText(l.AsText + r.AsText);
    }

    private static SqlValue Arithmetic(SqlValue l, SqlValue r, Func<long, long, long> intOp, Func<double, double, double> realOp)
    {
        if (l.IsNull || r.IsNull) return SqlValue.Null;
        var ln = ExprCoercion.ToNumeric(l);
        var rn = ExprCoercion.ToNumeric(r);
        if (ln.IsNull || rn.IsNull) return SqlValue.Null;
        if (ln.Type == SqlType.Integer && rn.Type == SqlType.Integer)
        {
            return SqlValue.FromInteger(unchecked(intOp(ln.AsInteger, rn.AsInteger)));
        }
        return SqlValue.FromReal(realOp(ln.AsReal, rn.AsReal));
    }

    private static SqlValue Divide(SqlValue l, SqlValue r)
    {
        if (l.IsNull || r.IsNull) return SqlValue.Null;
        var ln = ExprCoercion.ToNumeric(l);
        var rn = ExprCoercion.ToNumeric(r);
        if (ln.IsNull || rn.IsNull) return SqlValue.Null;
        var denom = rn.AsReal;
        if (denom == 0.0) return SqlValue.Null;
        if (ln.Type == SqlType.Integer && rn.Type == SqlType.Integer)
        {
            var ri = rn.AsInteger;
            if (ri == 0) return SqlValue.Null;
            return SqlValue.FromInteger(ln.AsInteger / ri);
        }
        return SqlValue.FromReal(ln.AsReal / denom);
    }

    private static SqlValue Modulo(SqlValue l, SqlValue r)
    {
        if (l.IsNull || r.IsNull) return SqlValue.Null;
        var ln = ExprCoercion.ToNumeric(l);
        var rn = ExprCoercion.ToNumeric(r);
        if (ln.IsNull || rn.IsNull) return SqlValue.Null;
        if (rn.AsReal == 0.0) return SqlValue.Null;
        if (ln.Type == SqlType.Integer && rn.Type == SqlType.Integer)
        {
            var ri = rn.AsInteger;
            if (ri == 0) return SqlValue.Null;
            return SqlValue.FromInteger(ln.AsInteger % ri);
        }
        return SqlValue.FromReal(ln.AsReal % rn.AsReal);
    }

    private static SqlValue Bitwise(SqlValue l, SqlValue r, Func<long, long, long> op)
    {
        if (l.IsNull || r.IsNull) return SqlValue.Null;
        return SqlValue.FromInteger(op(l.AsInteger, r.AsInteger));
    }

    private static SqlValue CompareOp(SqlValue l, SqlValue r, Func<int, bool> pred, bool nullSafe)
    {
        if (l.IsNull || r.IsNull)
        {
            return nullSafe ? SqlValue.FromBool(pred(CompareNullSafe(l, r))) : SqlValue.Null;
        }
        var cmp = ExprCoercion.CompareValues(l, r);
        return SqlValue.FromBool(pred(cmp));
    }

    private static SqlValue IsOp(SqlValue l, SqlValue r, bool negate)
    {
        int cmp = CompareNullSafe(l, r);
        bool eq = cmp == 0;
        return SqlValue.FromBool(negate ? !eq : eq);
    }

    private static int CompareNullSafe(SqlValue l, SqlValue r)
    {
        if (l.IsNull && r.IsNull) return 0;
        if (l.IsNull) return -1;
        if (r.IsNull) return 1;
        return ExprCoercion.CompareValues(l, r);
    }

    /// <inheritdoc />
    public override string ToDebugString() => $"({Left.ToDebugString()} {Op} {Right.ToDebugString()})";
}