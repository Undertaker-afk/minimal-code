using MiniSql.Core;
using MiniSql.Planner.ExpressionTree;

namespace MiniSql.Planner.Rules;

/// <summary>Helper utilities shared by rule rewriters.</summary>
public static class RuleUtilities
{
    public static bool TryEvaluateConstant(Expr expr, out SqlValue result)
    {
        result = SqlValue.Null;
        switch (expr)
        {
            case LiteralExpr lit:
                result = lit.Value;
                return true;
            case BooleanLiteralExpr blit:
                result = SqlValue.FromInteger(blit.Value ? 1 : 0);
                return true;
            case UnaryExpr ue when ue.Op == UnaryOp.Not && TryEvaluateConstant(ue.Operand, out var inner):
                if (inner.IsNull)
                {
                    result = SqlValue.Null;
                    return true;
                }
                result = SqlValue.FromInteger(inner.AsReal != 0.0 ? 0 : 1);
                return true;
            case BinaryExpr be:
                if (TryEvaluateBinary(be, out result)) return true;
                return false;
            default:
                return false;
        }
    }

    public static bool TryEvaluateBinary(BinaryExpr be, out SqlValue result)
    {
        result = SqlValue.Null;
        if (!TryEvaluateConstant(be.Left, out var left) || !TryEvaluateConstant(be.Right, out var right))
            return false;

        if (left.IsNull || right.IsNull)
        {
            result = SqlValue.Null;
            return true;
        }

        try
        {
            switch (be.Op)
            {
                case BinaryOp.Add:
                    if (left.Type == SqlType.Integer && right.Type == SqlType.Integer)
                    { result = SqlValue.FromInteger(left.AsInteger + right.AsInteger); return true; }
                    if (left.IsNumeric && right.IsNumeric)
                    { result = SqlValue.FromReal(left.AsReal + right.AsReal); return true; }
                    break;
                case BinaryOp.Subtract:
                    if (left.Type == SqlType.Integer && right.Type == SqlType.Integer)
                    { result = SqlValue.FromInteger(left.AsInteger - right.AsInteger); return true; }
                    if (left.IsNumeric && right.IsNumeric)
                    { result = SqlValue.FromReal(left.AsReal - right.AsReal); return true; }
                    break;
                case BinaryOp.Multiply:
                    if (left.Type == SqlType.Integer && right.Type == SqlType.Integer)
                    { result = SqlValue.FromInteger(left.AsInteger * right.AsInteger); return true; }
                    if (left.IsNumeric && right.IsNumeric)
                    { result = SqlValue.FromReal(left.AsReal * right.AsReal); return true; }
                    break;
                case BinaryOp.Divide:
                    if (right.IsNumeric && right.AsReal == 0.0)
                    {
                        result = SqlValue.Null;
                        return true;
                    }
                    if (left.Type == SqlType.Integer && right.Type == SqlType.Integer && right.AsInteger != 0)
                    { result = SqlValue.FromInteger(left.AsInteger / right.AsInteger); return true; }
                    if (left.IsNumeric && right.IsNumeric)
                    { result = SqlValue.FromReal(left.AsReal / right.AsReal); return true; }
                    break;
                case BinaryOp.Modulo:
                    if (right.IsNumeric && right.AsReal == 0.0)
                    {
                        result = SqlValue.Null;
                        return true;
                    }
                    if (left.Type == SqlType.Integer && right.Type == SqlType.Integer && right.AsInteger != 0)
                    { result = SqlValue.FromInteger(left.AsInteger % right.AsInteger); return true; }
                    break;
                case BinaryOp.Equal:
                    result = SqlValue.FromInteger(left.CompareTo(right) == 0 ? 1 : 0); return true;
                case BinaryOp.NotEqual:
                    result = SqlValue.FromInteger(left.CompareTo(right) != 0 ? 1 : 0); return true;
                case BinaryOp.Less:
                    result = SqlValue.FromInteger(left.CompareTo(right) < 0 ? 1 : 0); return true;
                case BinaryOp.LessOrEqual:
                    result = SqlValue.FromInteger(left.CompareTo(right) <= 0 ? 1 : 0); return true;
                case BinaryOp.Greater:
                    result = SqlValue.FromInteger(left.CompareTo(right) > 0 ? 1 : 0); return true;
                case BinaryOp.GreaterOrEqual:
                    result = SqlValue.FromInteger(left.CompareTo(right) >= 0 ? 1 : 0); return true;
                case BinaryOp.Like:
                    var text = left.AsText ?? left.ToString();
                    var pattern = right.AsText ?? right.ToString();
                    result = SqlValue.FromInteger(text.Contains(pattern, StringComparison.OrdinalIgnoreCase) ? 1 : 0);
                    return true;
                case BinaryOp.And:
                    var lAnd = left.AsReal != 0.0;
                    var rAnd = right.AsReal != 0.0;
                    result = SqlValue.FromInteger((lAnd && rAnd) ? 1 : 0);
                    return true;
                case BinaryOp.Or:
                    var lOr = left.AsReal != 0.0;
                    var rOr = right.AsReal != 0.0;
                    result = SqlValue.FromInteger((lOr || rOr) ? 1 : 0);
                    return true;
                default:
                    break;
            }
        }
        catch
        {
            return false;
        }
        return false;
    }

    public static Expr FoldConstants(Expr expr)
    {
        return expr switch
        {
            LiteralExpr or BooleanLiteralExpr => expr,
            UnaryExpr ue => FoldUnary(ue),
            BinaryExpr be => FoldBinary(be),
            FunctionExpr fe => FoldFunction(fe),
            CaseExpr ce => FoldCase(ce),
            InExpr ie => FoldIn(ie),
            IsNullExpr isn => FoldIsNull(isn),
            _ => expr,
        };
    }

    private static Expr FoldUnary(UnaryExpr ue)
    {
        var operand = FoldConstants(ue.Operand);
        if (TryEvaluateConstant(ue, out var cv))
            return new LiteralExpr(cv);
        return new UnaryExpr(ue.Op, operand);
    }

    private static Expr FoldBinary(BinaryExpr be)
    {
        var left = FoldConstants(be.Left);
        var right = FoldConstants(be.Right);
        var be2 = new BinaryExpr(left, be.Op, right);
        if (TryEvaluateConstant(be2, out var cv))
            return new LiteralExpr(cv);
        return be2;
    }

    private static Expr FoldFunction(FunctionExpr fe)
    {
        var args = fe.Arguments.Select(FoldConstants).ToList();
        var changed = false;
        for (int i = 0; i < args.Count; i++)
        {
            if (!ReferenceEquals(args[i], fe.Arguments[i])) { changed = true; break; }
        }
        return changed ? new FunctionExpr(fe.FunctionName, args, fe.IsDistinct) : fe;
    }

    private static Expr FoldCase(CaseExpr ce)
    {
        var operand = ce.Operand != null ? FoldConstants(ce.Operand) : null;
        var changed = operand != ce.Operand;
        var pairs = new List<(Expr When, Expr Then)>();
        foreach (var wt in ce.WhenThenPairs)
        {
            var w = FoldConstants(wt.When);
            var t = FoldConstants(wt.Then);
            pairs.Add((w, t));
            if (!ReferenceEquals(w, wt.When) || !ReferenceEquals(t, wt.Then)) changed = true;
        }
        var els = ce.ElseResult != null ? FoldConstants(ce.ElseResult) : null;
        if (els != ce.ElseResult) changed = true;
        return changed ? new CaseExpr(operand, pairs, els) : ce;
    }

    private static Expr FoldIn(InExpr ie)
    {
        var left = FoldConstants(ie.Left);
        var values = ie.Values.Select(FoldConstants).ToList();
        var changed = !ReferenceEquals(left, ie.Left) || values.Where((v, i) => !ReferenceEquals(v, ie.Values[i])).Any();
        return changed ? new InExpr(left, values, ie.Negated) : ie;
    }

    private static Expr FoldIsNull(IsNullExpr isn)
    {
        var op = FoldConstants(isn.Operand);
        if (TryEvaluateConstant(op, out var cv))
        {
            var isNull = cv.IsNull;
            var result = isn.Negated ? !isNull : isNull;
            return new BooleanLiteralExpr(result);
        }
        return ReferenceEquals(op, isn.Operand) ? isn : new IsNullExpr(op, isn.Negated);
    }
}