namespace MiniSql.Planner.ExpressionTree;

/// <summary>Visitor for traversing and transforming expression trees.</summary>
public interface IExprVisitor<T>
{
    T VisitLiteral(LiteralExpr expr);
    T VisitColumn(ColumnExpr expr);
    T VisitUnary(UnaryExpr expr);
    T VisitBinary(BinaryExpr expr);
    T VisitFunction(FunctionExpr expr);
    T VisitCase(CaseExpr expr);
    T VisitIn(InExpr expr);
    T VisitParameter(ParameterExpr expr);
    T VisitIsNull(IsNullExpr expr);
    T VisitBooleanLiteral(BooleanLiteralExpr expr);
}

/// <summary>
/// Base class that implements tree rewrites: returns a new node only if children changed.
/// </summary>
public abstract class ExprRewriter : IExprVisitor<Expr>
{
    protected virtual Expr RewriteChildren(Expr expr) => expr.Accept(this);

    public virtual Expr VisitLiteral(LiteralExpr expr) => expr;
    public virtual Expr VisitColumn(ColumnExpr expr) => expr;
    public virtual Expr VisitParameter(ParameterExpr expr) => expr;
    public virtual Expr VisitBooleanLiteral(BooleanLiteralExpr expr) => expr;

    public virtual Expr VisitUnary(UnaryExpr expr)
    {
        var operand = expr.Operand.Accept(this);
        return ReferenceEquals(operand, expr.Operand) ? expr : new UnaryExpr(expr.Op, operand);
    }

    public virtual Expr VisitBinary(BinaryExpr expr)
    {
        var left = expr.Left.Accept(this);
        var right = expr.Right.Accept(this);
        return ReferenceEquals(left, expr.Left) && ReferenceEquals(right, expr.Right) ? expr : new BinaryExpr(left, expr.Op, right);
    }

    public virtual Expr VisitFunction(FunctionExpr expr)
    {
        var changed = false;
        var newArgs = new List<Expr>(expr.Arguments.Count);
        foreach (var a in expr.Arguments)
        {
            var na = a.Accept(this);
            newArgs.Add(na);
            if (!ReferenceEquals(na, a)) changed = true;
        }
        return changed ? new FunctionExpr(expr.FunctionName, newArgs, expr.IsDistinct) : expr;
    }

    public virtual Expr VisitCase(CaseExpr expr)
    {
        var changed = false;
        var newOperand = expr.Operand?.Accept(this);
        if (newOperand != expr.Operand) changed = true;
        var newPairs = new List<(Expr When, Expr Then)>(expr.WhenThenPairs.Count);
        foreach (var wt in expr.WhenThenPairs)
        {
            var w = wt.When.Accept(this);
            var t = wt.Then.Accept(this);
            newPairs.Add((w, t));
            if (!ReferenceEquals(w, wt.When) || !ReferenceEquals(t, wt.Then)) changed = true;
        }
        var newElse = expr.ElseResult?.Accept(this);
        if (newElse != expr.ElseResult) changed = true;
        return changed ? new CaseExpr(newOperand, newPairs, newElse) : expr;
    }

    public virtual Expr VisitIn(InExpr expr)
    {
        var changed = false;
        var left = expr.Left.Accept(this);
        if (!ReferenceEquals(left, expr.Left)) changed = true;
        var newValues = new List<Expr>(expr.Values.Count);
        foreach (var v in expr.Values)
        {
            var nv = v.Accept(this);
            newValues.Add(nv);
            if (!ReferenceEquals(nv, v)) changed = true;
        }
        return changed ? new InExpr(left, newValues, expr.Negated) : expr;
    }

    public virtual Expr VisitIsNull(IsNullExpr expr)
    {
        var operand = expr.Operand.Accept(this);
        return ReferenceEquals(operand, expr.Operand) ? expr : new IsNullExpr(operand, expr.Negated);
    }
}

/// <summary>Collects all column references from an expression.</summary>
public sealed class ColumnCollector : IExprVisitor<object?>
{
    private readonly HashSet<ColumnRef> _cols = new(new ColumnRefComparer());
    public IReadOnlyCollection<ColumnRef> Columns => _cols;
    public static IReadOnlyCollection<ColumnRef> Collect(Expr expr)
    {
        var c = new ColumnCollector();
        expr.Accept(c);
        return c.Columns;
    }
    public object? VisitLiteral(LiteralExpr expr) => null;
    public object? VisitBooleanLiteral(BooleanLiteralExpr expr) => null;
    public object? VisitColumn(ColumnExpr expr) { _cols.Add(expr.Column); return null; }
    public object? VisitParameter(ParameterExpr expr) => null;
    public object? VisitUnary(UnaryExpr expr) { expr.Operand.Accept(this); return null; }
    public object? VisitBinary(BinaryExpr expr) { expr.Left.Accept(this); expr.Right.Accept(this); return null; }
    public object? VisitFunction(FunctionExpr expr) { foreach (var a in expr.Arguments) a.Accept(this); return null; }
    public object? VisitCase(CaseExpr expr)
    {
        expr.Operand?.Accept(this);
        foreach (var wt in expr.WhenThenPairs) { wt.When.Accept(this); wt.Then.Accept(this); }
        expr.ElseResult?.Accept(this);
        return null;
    }
    public object? VisitIn(InExpr expr) { expr.Left.Accept(this); foreach (var v in expr.Values) v.Accept(this); return null; }
    public object? VisitIsNull(IsNullExpr expr) { expr.Operand.Accept(this); return null; }

    private sealed class ColumnRefComparer : IEqualityComparer<ColumnRef>
    {
        public bool Equals(ColumnRef? x, ColumnRef? y) => x is not null && y is not null && x.TableName == y.TableName && x.ColumnName == y.ColumnName;
        public int GetHashCode(ColumnRef obj) => HashCode.Combine(obj.TableName, obj.ColumnName);
    }
}

/// <summary>Alias for <see cref="ColumnCollector"/>.</summary>
public static class ColumnRefCollector
{
    public static IReadOnlyCollection<ColumnRef> Collect(Expr expr) => ColumnCollector.Collect(expr);
}

/// <summary>Base walker that visits all nodes.</summary>
public abstract class ExprWalker : IExprVisitor<object?>
{
    public virtual object? VisitLiteral(LiteralExpr expr) => null;
    public virtual object? VisitBooleanLiteral(BooleanLiteralExpr expr) => null;
    public virtual object? VisitColumn(ColumnExpr expr) => null;
    public virtual object? VisitParameter(ParameterExpr expr) => null;
    public virtual object? VisitUnary(UnaryExpr expr) { expr.Operand.Accept(this); return null; }
    public virtual object? VisitBinary(BinaryExpr expr) { expr.Left.Accept(this); expr.Right.Accept(this); return null; }
    public virtual object? VisitFunction(FunctionExpr expr) { foreach (var a in expr.Arguments) a.Accept(this); return null; }
    public virtual object? VisitCase(CaseExpr expr)
    {
        expr.Operand?.Accept(this);
        foreach (var wt in expr.WhenThenPairs) { wt.When.Accept(this); wt.Then.Accept(this); }
        expr.ElseResult?.Accept(this);
        return null;
    }
    public virtual object? VisitIn(InExpr expr) { expr.Left.Accept(this); foreach (var v in expr.Values) v.Accept(this); return null; }
    public virtual object? VisitIsNull(IsNullExpr expr) { expr.Operand.Accept(this); return null; }
}
