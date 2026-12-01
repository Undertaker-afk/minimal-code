using MiniSql.Core;

namespace MiniSql.Planner.ExpressionTree;

/// <summary>Collects all column references.</summary>
public static class ExprColumnHelpers
{
    public static List<ColumnRef> CollectAllColumnRefs(Expr expr)
    {
        return ColumnRefCollector.Collect(expr).ToList();
    }
}

/// <summary>Counts expression node types by walking the tree.</summary>
public sealed class ExprNodeCounter : IExprVisitor<object?>
{
    public int LiteralCount { get; private set; }
    public int BooleanLiteralCount { get; private set; }
    public int ColumnCount { get; private set; }
    public int ParameterCount { get; private set; }
    public int UnaryCount { get; private set; }
    public int BinaryCount { get; private set; }
    public int FunctionCount { get; private set; }
    public int CaseCount { get; private set; }
    public int InCount { get; private set; }
    public int IsNullCount { get; private set; }

    public int Total => LiteralCount + BooleanLiteralCount + ColumnCount + ParameterCount +
                        UnaryCount + BinaryCount + FunctionCount + CaseCount + InCount + IsNullCount;

    public object? VisitLiteral(LiteralExpr expr) { LiteralCount++; return null; }
    public object? VisitBooleanLiteral(BooleanLiteralExpr expr) { BooleanLiteralCount++; return null; }
    public object? VisitColumn(ColumnExpr expr) { ColumnCount++; return null; }
    public object? VisitParameter(ParameterExpr expr) { ParameterCount++; return null; }

    public object? VisitUnary(UnaryExpr expr)
    {
        UnaryCount++;
        expr.Operand.Accept(this);
        return null;
    }

    public object? VisitBinary(BinaryExpr expr)
    {
        BinaryCount++;
        expr.Left.Accept(this);
        expr.Right.Accept(this);
        return null;
    }

    public object? VisitFunction(FunctionExpr expr)
    {
        FunctionCount++;
        foreach (var arg in expr.Arguments)
            arg.Accept(this);
        return null;
    }

    public object? VisitCase(CaseExpr expr)
    {
        CaseCount++;
        expr.Operand?.Accept(this);
        foreach (var wt in expr.WhenThenPairs)
        {
            wt.When.Accept(this);
            wt.Then.Accept(this);
        }
        expr.ElseResult?.Accept(this);
        return null;
    }

    public object? VisitIn(InExpr expr)
    {
        InCount++;
        expr.Left.Accept(this);
        foreach (var v in expr.Values)
            v.Accept(this);
        return null;
    }

    public object? VisitIsNull(IsNullExpr expr)
    {
        IsNullCount++;
        expr.Operand.Accept(this);
        return null;
    }
}

/// <summary>Replaces column references matching a predicate with a replacement expression.</summary>
public sealed class ColumnSubstitutor : ExprRewriter
{
    private readonly Func<ColumnExpr, Expr?> _substitute;

    public ColumnSubstitutor(Func<ColumnExpr, Expr?> substitute)
    {
        _substitute = substitute ?? throw new ArgumentNullException(nameof(substitute));
    }

    public override Expr VisitColumn(ColumnExpr expr)
    {
        var replacement = _substitute(expr);
        return replacement ?? expr;
    }
}
