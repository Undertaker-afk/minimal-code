using System.Text;

namespace MiniSql.Planner.ExpressionTree;

/// <summary>
/// Formats expressions into a readable string representation for EXPLAIN output.
/// </summary>
public static class ExprFormatter
{
    public static string Format(Expr expr)
    {
        var sb = new StringBuilder();
        FormatExpr(expr, sb);
        return sb.ToString();
    }

    public static string FormatList(IReadOnlyList<Expr> exprs, string separator = ", ")
    {
        var sb = new StringBuilder();
        for (int i = 0; i < exprs.Count; i++)
        {
            if (i > 0) sb.Append(separator);
            if (exprs[i] != null)
                FormatExpr(exprs[i], sb);
            else
                sb.Append("*");
        }
        return sb.ToString();
    }

    private static void FormatExpr(Expr expr, StringBuilder sb)
    {
        switch (expr)
        {
            case LiteralExpr lit:
                sb.Append(lit.Value.ToString());
                break;
            case BooleanLiteralExpr blit:
                sb.Append(blit.Value ? "TRUE" : "FALSE");
                break;
            case ColumnExpr col:
                if (!string.IsNullOrEmpty(col.Column.TableName))
                    sb.Append(col.Column.TableName).Append('.');
                sb.Append(col.Column.ColumnName);
                break;
            case ParameterExpr p:
                sb.Append('$').Append(p.Index);
                break;
            case UnaryExpr u:
                sb.Append(u.Op switch
                {
                    UnaryOp.Minus => "-(",
                    UnaryOp.Not => "NOT (",
                    UnaryOp.Plus => "+(",
                    _ => "("
                });
                FormatExpr(u.Operand, sb);
                sb.Append(')');
                break;
            case BinaryExpr b:
                sb.Append('(');
                FormatExpr(b.Left, sb);
                sb.Append(' ').Append(BinaryOpToString(b.Op)).Append(' ');
                FormatExpr(b.Right, sb);
                sb.Append(')');
                break;
            case FunctionExpr f:
                sb.Append(f.FunctionName).Append('(');
                if (f.IsDistinct) sb.Append("DISTINCT ");
                for (int i = 0; i < f.Arguments.Count; i++)
                {
                    if (i > 0) sb.Append(", ");
                    FormatExpr(f.Arguments[i], sb);
                }
                sb.Append(')');
                break;
            case CaseExpr c:
                sb.Append("CASE");
                if (c.Operand != null)
                {
                    sb.Append(' ');
                    FormatExpr(c.Operand, sb);
                }
                foreach (var (w, t) in c.WhenThenPairs)
                {
                    sb.Append(" WHEN ");
                    FormatExpr(w, sb);
                    sb.Append(" THEN ");
                    FormatExpr(t, sb);
                }
                if (c.ElseResult != null)
                {
                    sb.Append(" ELSE ");
                    FormatExpr(c.ElseResult, sb);
                }
                sb.Append(" END");
                break;
            case InExpr ie:
                FormatExpr(ie.Left, sb);
                sb.Append(ie.Negated ? " NOT IN (" : " IN (");
                for (int i = 0; i < ie.Values.Count; i++)
                {
                    if (i > 0) sb.Append(", ");
                    FormatExpr(ie.Values[i], sb);
                }
                sb.Append(')');
                break;
            case IsNullExpr isn:
                FormatExpr(isn.Operand, sb);
                sb.Append(isn.Negated ? " IS NOT NULL" : " IS NULL");
                break;
            default:
                sb.Append(expr.ToString());
                break;
        }
    }

    private static string BinaryOpToString(BinaryOp op) => op switch
    {
        BinaryOp.Add => "+",
        BinaryOp.Subtract => "-",
        BinaryOp.Multiply => "*",
        BinaryOp.Divide => "/",
        BinaryOp.Modulo => "%",
        BinaryOp.Equal => "=",
        BinaryOp.NotEqual => "!=",
        BinaryOp.Less => "<",
        BinaryOp.LessOrEqual => "<=",
        BinaryOp.Greater => ">",
        BinaryOp.GreaterOrEqual => ">=",
        BinaryOp.And => "AND",
        BinaryOp.Or => "OR",
        BinaryOp.Like => "LIKE",
        BinaryOp.Glob => "GLOB",
        _ => op.ToString()
    };
}