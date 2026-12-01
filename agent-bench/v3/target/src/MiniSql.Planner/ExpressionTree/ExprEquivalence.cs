using MiniSql.Core;

namespace MiniSql.Planner.ExpressionTree;

/// <summary>
/// Provides shallow/deep structural comparison helpers for expressions.
/// Useful for rule conditions and testing.
/// </summary>
public static class ExprEquivalence
{
    public static bool StructurallyEqual(Expr? a, Expr? b)
    {
        if (ReferenceEquals(a, b)) return true;
        if (a is null || b is null) return false;
        return (a, b) switch
        {
            (LiteralExpr la, LiteralExpr lb) => la.Value.Equals(lb.Value),
            (BooleanLiteralExpr ba, BooleanLiteralExpr bb) => ba.Value == bb.Value,
            (ColumnExpr ca, ColumnExpr cb) => ColumnRefEquals(ca.Column, cb.Column),
            (ParameterExpr pa, ParameterExpr pb) => pa.Index == pb.Index && string.Equals(pa.Name, pb.Name, StringComparison.Ordinal),
            (UnaryExpr ua, UnaryExpr ub) => ua.Op == ub.Op && StructurallyEqual(ua.Operand, ub.Operand),
            (BinaryExpr ba, BinaryExpr bb) => ba.Op == bb.Op && StructurallyEqual(ba.Left, bb.Left) && StructurallyEqual(ba.Right, bb.Right),
            (FunctionExpr fa, FunctionExpr fb) => string.Equals(fa.FunctionName, fb.FunctionName, StringComparison.OrdinalIgnoreCase)
                && fa.IsDistinct == fb.IsDistinct
                && fa.Arguments.Count == fb.Arguments.Count
                && fa.Arguments.Zip(fb.Arguments, StructurallyEqual).All(x => x),
            (CaseExpr ca, CaseExpr cb) => StructurallyEqual(ca.Operand, cb.Operand)
                && ca.WhenThenPairs.Count == cb.WhenThenPairs.Count
                && ca.WhenThenPairs.Zip(cb.WhenThenPairs, (wa, wb) => StructurallyEqual(wa.When, wb.When) && StructurallyEqual(wa.Then, wb.Then)).All(x => x)
                && StructurallyEqual(ca.ElseResult, cb.ElseResult),
            (InExpr ia, InExpr ib) => ia.Negated == ib.Negated
                && StructurallyEqual(ia.Left, ib.Left)
                && ia.Values.Count == ib.Values.Count
                && ia.Values.Zip(ib.Values, StructurallyEqual).All(x => x),
            (IsNullExpr na, IsNullExpr nb) => na.Negated == nb.Negated && StructurallyEqual(na.Operand, nb.Operand),
            _ => false
        };
    }

    private static bool ColumnRefEquals(ColumnRef a, ColumnRef b)
    {
        return string.Equals(a.TableName, b.TableName, StringComparison.OrdinalIgnoreCase)
            && string.Equals(a.ColumnName, b.ColumnName, StringComparison.OrdinalIgnoreCase);
    }

    /// <summary>Returns true if expr contains the given column reference (by name).</summary>
    public static bool ContainsColumn(Expr expr, string columnName, string? tableName = null)
    {
        var cols = ColumnRefCollector.Collect(expr);
        foreach (var c in cols)
        {
            if (!string.Equals(c.ColumnName, columnName, StringComparison.OrdinalIgnoreCase)) continue;
            if (tableName == null || c.TableName == null || string.Equals(c.TableName, tableName, StringComparison.OrdinalIgnoreCase))
                return true;
        }
        return false;
    }

    /// <summary>Returns true if expr is a constant (contains no column references).</summary>
    public static bool IsConstantExpression(Expr expr)
    {
        var cols = ColumnRefCollector.Collect(expr);
        return cols.Count == 0;
    }
}
