using MiniSql.Core;

namespace MiniSql.Execution.Expressions;

/// <summary>Unary operator kinds.</summary>
public enum UnaryOperator
{
    /// <summary>Arithmetic negation.</summary>
    Negate,
    /// <summary>Unary plus (no-op numeric coercion).</summary>
    Plus,
    /// <summary>Bitwise NOT.</summary>
    BitwiseNot,
    /// <summary>Logical NOT with SQL three-valued logic.</summary>
    Not,
    /// <summary>IS NULL test.</summary>
    IsNull,
    /// <summary>IS NOT NULL test.</summary>
    IsNotNull,
}

/// <summary>Unary expression.</summary>
public sealed class UnaryExpr : Expr
{
    /// <summary>Creates a unary expression.</summary>
    public UnaryExpr(UnaryOperator op, Expr operand)
    {
        Op = op;
        Operand = operand ?? throw new ArgumentNullException(nameof(operand));
    }

    /// <summary>The operator.</summary>
    public UnaryOperator Op { get; }

    /// <summary>The operand.</summary>
    public Expr Operand { get; }

    /// <inheritdoc />
    public override SqlValue Evaluate(in ExprEvalContext ctx)
    {
        var v = Operand.Evaluate(ctx);
        return Op switch
        {
            UnaryOperator.Negate => Negate(v),
            UnaryOperator.Plus => Plus(v),
            UnaryOperator.BitwiseNot => BitwiseNot(v),
            UnaryOperator.Not => Not(v),
            UnaryOperator.IsNull => SqlValue.FromBool(v.IsNull),
            UnaryOperator.IsNotNull => SqlValue.FromBool(!v.IsNull),
            _ => throw new DbException(DbErrorCode.Internal, $"Unknown unary operator {Op}"),
        };
    }

    private static SqlValue Negate(SqlValue v)
    {
        if (v.IsNull) return SqlValue.Null;
        if (v.Type == SqlType.Integer) return SqlValue.FromInteger(unchecked(-v.AsInteger));
        if (v.Type == SqlType.Real) return SqlValue.FromReal(-v.AsReal);
        if (v.Type == SqlType.Text)
        {
            var n = ExprCoercion.ToNumeric(v);
            if (n.IsNull) return SqlValue.FromInteger(0);
            return n.Type == SqlType.Integer ? SqlValue.FromInteger(unchecked(-n.AsInteger)) : SqlValue.FromReal(-n.AsReal);
        }
        return SqlValue.Null;
    }

    private static SqlValue Plus(SqlValue v)
    {
        if (v.IsNull) return SqlValue.Null;
        if (v.IsNumeric) return v;
        var n = ExprCoercion.ToNumeric(v);
        return n.IsNull ? SqlValue.FromInteger(0) : n;
    }

    private static SqlValue BitwiseNot(SqlValue v)
    {
        if (v.IsNull) return SqlValue.Null;
        return SqlValue.FromInteger(~v.AsInteger);
    }

    private static SqlValue Not(SqlValue v)
    {
        var t = v.AsTruth;
        return t is null ? SqlValue.Null : SqlValue.FromBool(!t.Value);
    }

    /// <inheritdoc />
    public override string ToDebugString() => $"{Op}({Operand.ToDebugString()})";
}