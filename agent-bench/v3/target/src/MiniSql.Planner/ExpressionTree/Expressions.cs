using MiniSql.Core;

namespace MiniSql.Planner.ExpressionTree;

/// <summary>Unary operators in the expression tree.</summary>
public enum UnaryOp
{
    Not,
    Minus,
    Plus,
}

/// <summary>Binary operators in the expression tree.</summary>
public enum BinaryOp
{
    // Comparison
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Like,
    Glob,
    // Arithmetic
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
    // Logical
    And,
    Or,
    // String concatenation
    Concat,
}

/// <summary>Base class for expressions in the MiniSql.Planner logical tree.</summary>
public abstract class Expr
{
    /// <summary>Whether this expression is a constant (evaluates to a constant value).</summary>
    public virtual bool IsConstant => false;
    /// <summary>Whether this expression may contain null in some cases.</summary>
    public virtual bool MayBeNull => true;

    /// <summary>Accepts a visitor to traverse or transform.</summary>
    public abstract T Accept<T>(IExprVisitor<T> visitor);
}

/// <summary>A literal value expression (from SqlValue).</summary>
public sealed class LiteralExpr : Expr
{
    public readonly SqlValue Value;
    public LiteralExpr(SqlValue value) { Value = value; }
    public override bool IsConstant => true;
    public override bool MayBeNull => Value.IsNull;
    public override T Accept<T>(IExprVisitor<T> visitor) => visitor.VisitLiteral(this);
    public override string ToString() => Value.ToSqlLiteral();
}

/// <summary>A column reference expression.</summary>
public sealed class ColumnExpr : Expr
{
    public readonly ColumnRef Column;
    public ColumnExpr(ColumnRef column) { Column = column; }
    public ColumnExpr(string columnName) : this(new ColumnRef(columnName)) { }
    public ColumnExpr(string tableName, string columnName) : this(new ColumnRef(tableName, columnName)) { }
    public override T Accept<T>(IExprVisitor<T> visitor) => visitor.VisitColumn(this);
    public override string ToString() => Column.ToString();
}

/// <summary>A unary operation (NOT, -, +).</summary>
public sealed class UnaryExpr : Expr
{
    public readonly UnaryOp Op;
    public readonly Expr Operand;
    public UnaryExpr(UnaryOp op, Expr operand) { Op = op; Operand = operand; }
    public override bool IsConstant => Operand.IsConstant;
    public override bool MayBeNull => Operand.MayBeNull;
    public override T Accept<T>(IExprVisitor<T> visitor) => visitor.VisitUnary(this);
    public override string ToString() => $"({Op} {Operand})";
}

/// <summary>A binary operation (comparison, arithmetic, logical, etc.).</summary>
public sealed class BinaryExpr : Expr
{
    public readonly Expr Left;
    public readonly BinaryOp Op;
    public readonly Expr Right;
    public BinaryExpr(Expr left, BinaryOp op, Expr right) { Left = left; Op = op; Right = right; }
    public override bool IsConstant => Left.IsConstant && Right.IsConstant;
    public override bool MayBeNull => Left.MayBeNull || Right.MayBeNull || 
        Op == BinaryOp.And || Op == BinaryOp.Or; // OR/AND can propagate nulls
    public override T Accept<T>(IExprVisitor<T> visitor) => visitor.VisitBinary(this);
    public override string ToString() => $"({Left} {Op} {Right})";
}

/// <summary>A function call expression (name + args).</summary>
public sealed class FunctionExpr : Expr
{
    public readonly string FunctionName;
    public readonly IReadOnlyList<Expr> Arguments;
    public readonly bool IsDistinct;
    public FunctionExpr(string name, IReadOnlyList<Expr> args, bool isDistinct = false)
    { FunctionName = name; Arguments = args; IsDistinct = isDistinct; }
    public override bool IsConstant => Arguments.Count == 0; // treat 0-arg as constant only by convention
    public override T Accept<T>(IExprVisitor<T> visitor) => visitor.VisitFunction(this);
    public override string ToString() => $"{FunctionName}({string.Join(", ", Arguments)})";
}

/// <summary>A CASE expression (simple or searched form).</summary>
public sealed class CaseExpr : Expr
{
    public readonly Expr? Operand; // null = searched CASE
    public readonly IReadOnlyList<(Expr When, Expr Then)> WhenThenPairs;
    public readonly Expr? ElseResult;
    public CaseExpr(Expr? operand, IReadOnlyList<(Expr When, Expr Then)> whenThenPairs, Expr? elseResult)
    { Operand = operand; WhenThenPairs = whenThenPairs; ElseResult = elseResult; }
    public override bool IsConstant => (Operand?.IsConstant ?? true) && WhenThenPairs.All(wt => wt.When.IsConstant && wt.Then.IsConstant) && (ElseResult?.IsConstant ?? true);
    public override T Accept<T>(IExprVisitor<T> visitor) => visitor.VisitCase(this);
    public override string ToString() => "CASE ... END";
}

/// <summary>An IN expression: expr IN (list...) or expr IN (subquery) — here we support list only.</summary>
public sealed class InExpr : Expr
{
    public readonly Expr Left;
    public readonly IReadOnlyList<Expr> Values;
    public readonly bool Negated;
    public InExpr(Expr left, IReadOnlyList<Expr> values, bool negated = false)
    { Left = left; Values = values; Negated = negated; }
    public override bool IsConstant => Left.IsConstant && Values.All(v => v.IsConstant);
    public override T Accept<T>(IExprVisitor<T> visitor) => visitor.VisitIn(this);
    public override string ToString() => $"{Left} {(Negated ? "NOT IN" : "IN")} ({string.Join(", ", Values)})";
}

/// <summary>A parameter expression (? or $N).</summary>
public sealed class ParameterExpr : Expr
{
    public readonly int Index; // 0-based
    public readonly string? Name;
    public ParameterExpr(int index, string? name = null) { Index = index; Name = name; }
    public override T Accept<T>(IExprVisitor<T> visitor) => visitor.VisitParameter(this);
    public override string ToString() => Name ?? $"?{Index}";
}

/// <summary>An IS NULL expression.</summary>
public sealed class IsNullExpr : Expr
{
    public readonly Expr Operand;
    public readonly bool Negated;
    public IsNullExpr(Expr operand, bool negated = false) { Operand = operand; Negated = negated; }
    public override bool IsConstant => false;
    public override T Accept<T>(IExprVisitor<T> visitor) => visitor.VisitIsNull(this);
    public override string ToString() => $"{Operand} {(Negated ? "IS NOT NULL" : "IS NULL")}";
}

/// <summary>An IS TRUE/FALSE expression (extended). Simplified here as boolean test.</summary>
public sealed class BooleanLiteralExpr : Expr
{
    public readonly bool Value;
    public BooleanLiteralExpr(bool value) { Value = value; }
    public override bool IsConstant => true;
    public override bool MayBeNull => false;
    public override T Accept<T>(IExprVisitor<T> visitor) => visitor.VisitBooleanLiteral(this);
    public override string ToString() => Value ? "TRUE" : "FALSE";
}
