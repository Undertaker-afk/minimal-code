using System.Globalization;
using System.Text;
using MiniSql.Sql.Ast;

namespace MiniSql.Sql;

/// <summary>
/// Pretty-printer for MiniSql AST nodes. Produces deterministic, parseable SQL.
/// Round-trip contract target: parse(print(ast)) is structurally equal to ast.
/// </summary>
public sealed class SqlPrinter : ISqlAstVisitor<string>
{
    private readonly SqlPrinterOptions _options;

    public SqlPrinter() : this(SqlPrinterOptions.Default) { }

    public SqlPrinter(SqlPrinterOptions options)
    {
        _options = options ?? SqlPrinterOptions.Default;
    }

    public static string Print(ISqlNode node) => new SqlPrinter().PrintNode(node);
    public static string Print(ISqlNode node, SqlPrinterOptions options) => new SqlPrinter(options).PrintNode(node);

    public string PrintNode(ISqlNode node) => node.Accept(this);

    // ───────────────────────── helpers ─────────────────────────

    private static string Q(string name)
    {
        if (string.IsNullOrEmpty(name)) return "\"\"";
        var sb = new StringBuilder(name.Length + 2);
        sb.Append('"');
        for (int i = 0; i < name.Length; i++)
        {
            char ch = name[i];
            if (ch == '"') sb.Append("\"\"");
            else sb.Append(ch);
        }
        sb.Append('"');
        return sb.ToString();
    }

    private static string QuoteString(string value)
    {
        var sb = new StringBuilder(value.Length + 2);
        sb.Append('\'');
        for (int i = 0; i < value.Length; i++)
        {
            char ch = value[i];
            if (ch == '\'') sb.Append("''");
            else sb.Append(ch);
        }
        sb.Append('\'');
        return sb.ToString();
    }

    private static string Join<T>(IReadOnlyList<T> items, Func<T, string> fmt, string sep = ", ")
    {
        var sb = new StringBuilder();
        for (int i = 0; i < items.Count; i++)
        {
            if (i > 0) sb.Append(sep);
            sb.Append(fmt(items[i]));
        }
        return sb.ToString();
    }

    private static string JoinStrings(IReadOnlyList<string> items, string sep = ", ")
    {
        var sb = new StringBuilder();
        for (int i = 0; i < items.Count; i++)
        {
            if (i > 0) sb.Append(sep);
            sb.Append(items[i]);
        }
        return sb.ToString();
    }

    private static bool IsSimpleExpr(Expr expr)
    {
        return expr is LiteralNullExpr
            or LiteralIntegerExpr
            or LiteralRealExpr
            or LiteralStringExpr
            or LiteralBlobExpr
            or LiteralBoolExpr
            or BindParamExpr
            or IdentifierExpr
            or StarExpr
            or FunctionCallExpr
            or CastExpr
            or ExistsExpr
            or SubqueryExpr
            or CaseExpr
            or RaiseExpr
            or CurrentTimeExpr;
    }

    private string P(Expr expr)
    {
        if (IsSimpleExpr(expr)) return expr.Accept(this);
        return "(" + expr.Accept(this) + ")";
    }

    // ───────────────────────── expressions ─────────────────────────

    public string VisitLiteralNull(LiteralNullExpr node) => "NULL";

    public string VisitLiteralInteger(LiteralIntegerExpr node)
    {
        if (node.RawText is not null) return node.RawText;
        return node.Value.ToString(CultureInfo.InvariantCulture);
    }

    public string VisitLiteralReal(LiteralRealExpr node)
    {
        if (node.RawText is not null) return node.RawText;
        var text = node.Value.ToString("G17", CultureInfo.InvariantCulture);
        if (text.IndexOf('.') < 0 && text.IndexOf('E') < 0 && text.IndexOf('e') < 0)
            text += ".0";
        return text;
    }

    public string VisitLiteralString(LiteralStringExpr node) => QuoteString(node.Value);

    public string VisitLiteralBlob(LiteralBlobExpr node)
    {
        var sb = new StringBuilder(node.Hex.Length + 3);
        sb.Append("X'");
        sb.Append(node.Hex);
        sb.Append('\'');
        return sb.ToString();
    }

    public string VisitLiteralBool(LiteralBoolExpr node) => node.Value ? "TRUE" : "FALSE";

    public string VisitCurrentTime(CurrentTimeExpr node) => node.Keyword;

    public string VisitBindParam(BindParamExpr node) => node.Name;

    public string VisitIdentifier(IdentifierExpr node)
    {
        if (node.Table is null) return Q(node.Name);
        return Q(node.Table) + "." + Q(node.Name);
    }

    public string VisitStar(StarExpr node)
    {
        if (node.Table is null) return "*";
        return Q(node.Table) + ".*";
    }

    public string VisitUnary(UnaryExpr node)
    {
        return node.Op switch
        {
            UnaryOp.Not => "NOT " + P(node.Operand),
            UnaryOp.Negate => "-" + P(node.Operand),
            UnaryOp.Plus => "+" + P(node.Operand),
            UnaryOp.BitNot => "~" + P(node.Operand),
            _ => "-" + P(node.Operand),
        };
    }

    private static string BinOpText(BinaryOp op) => op switch
    {
        BinaryOp.Or => "OR",
        BinaryOp.And => "AND",
        BinaryOp.Equal => "=",
        BinaryOp.NotEqual => "<>",
        BinaryOp.Is => "IS",
        BinaryOp.IsNot => "IS NOT",
        BinaryOp.Less => "<",
        BinaryOp.LessEqual => "<=",
        BinaryOp.Greater => ">",
        BinaryOp.GreaterEqual => ">=",
        BinaryOp.BitAnd => "&",
        BinaryOp.BitOr => "|",
        BinaryOp.ShiftLeft => "<<",
        BinaryOp.ShiftRight => ">>",
        BinaryOp.Add => "+",
        BinaryOp.Subtract => "-",
        BinaryOp.Multiply => "*",
        BinaryOp.Divide => "/",
        BinaryOp.Modulo => "%",
        BinaryOp.Concat => "||",
        _ => op.ToString().ToUpperInvariant(),
    };

    public string VisitBinary(BinaryExpr node)
    {
        return P(node.Left) + " " + BinOpText(node.Op) + " " + P(node.Right);
    }

    public string VisitBetween(BetweenExpr node)
    {
        var not = node.Not ? " NOT" : "";
        return P(node.Operand) + not + " BETWEEN " + P(node.Low) + " AND " + P(node.High);
    }

    public string VisitInList(InListExpr node)
    {
        var not = node.Not ? " NOT" : "";
        return P(node.Operand) + not + " IN (" + Join(node.Items, e => e.Accept(this)) + ")";
    }

    public string VisitInSelect(InSelectExpr node)
    {
        var not = node.Not ? " NOT" : "";
        return P(node.Operand) + not + " IN (" + node.Select.Accept(this) + ")";
    }

    public string VisitInTable(InTableExpr node)
    {
        var not = node.Not ? " NOT" : "";
        return P(node.Operand) + not + " IN " + PrintQualifiedName(node.Table);
    }

    private static string LikeOpText(LikeOp op) => op switch
    {
        LikeOp.Like => "LIKE",
        LikeOp.Glob => "GLOB",
        LikeOp.Regexp => "REGEXP",
        LikeOp.Match => "MATCH",
        _ => "LIKE",
    };

    public string VisitLike(LikeExpr node)
    {
        var not = node.Not ? " NOT" : "";
        var sb = new StringBuilder();
        sb.Append(P(node.Operand));
        sb.Append(not);
        sb.Append(' ');
        sb.Append(LikeOpText(node.Op));
        sb.Append(' ');
        sb.Append(P(node.Pattern));
        if (node.Escape is not null)
        {
            sb.Append(" ESCAPE ");
            sb.Append(P(node.Escape));
        }
        return sb.ToString();
    }

    public string VisitIsNull(IsNullExpr node)
    {
        return P(node.Operand) + (node.Not ? " IS NOT NULL" : " IS NULL");
    }

    public string VisitCase(CaseExpr node)
    {
        var sb = new StringBuilder();
        sb.Append("CASE");
        if (node.Operand is not null)
        {
            sb.Append(' ');
            sb.Append(P(node.Operand));
        }
        for (int i = 0; i < node.Whens.Count; i++)
        {
            var w = node.Whens[i];
            sb.Append(" WHEN ");
            sb.Append(w.WhenExpr.Accept(this));
            sb.Append(" THEN ");
            sb.Append(w.ThenExpr.Accept(this));
        }
        if (node.ElseExpr is not null)
        {
            sb.Append(" ELSE ");
            sb.Append(node.ElseExpr.Accept(this));
        }
        sb.Append(" END");
        return sb.ToString();
    }

    public string VisitCast(CastExpr node)
    {
        return "CAST(" + node.Operand.Accept(this) + " AS " + PrintTypeName(node.TypeName) + ")";
    }

    public string VisitCollate(CollateExpr node)
    {
        return P(node.Operand) + " COLLATE " + Q(node.Collation);
    }

    public string VisitFunctionCall(FunctionCallExpr node)
    {
        var sb = new StringBuilder();
        sb.Append(Q(node.Name));
        sb.Append('(');
        if (node.StarArg)
        {
            sb.Append('*');
        }
        else
        {
            if (node.Distinct) sb.Append("DISTINCT ");
            sb.Append(Join(node.Arguments, e => e.Accept(this)));
        }
        sb.Append(')');
        if (node.Over is not null)
        {
            sb.Append(" OVER ");
            sb.Append(PrintWindowSpec(node.Over));
        }
        return sb.ToString();
    }

    public string VisitExists(ExistsExpr node)
    {
        var prefix = node.Not ? "NOT EXISTS (" : "EXISTS (";
        return prefix + node.Select.Accept(this) + ")";
    }

    public string VisitSubquery(SubqueryExpr node)
    {
        return "(" + node.Select.Accept(this) + ")";
    }

    private static string RaiseActionText(RaiseAction action) => action switch
    {
        RaiseAction.Ignore => "IGNORE",
        RaiseAction.Rollback => "ROLLBACK",
        RaiseAction.Abort => "ABORT",
        RaiseAction.Fail => "FAIL",
        _ => "ABORT",
    };

    public string VisitRaise(RaiseExpr node)
    {
        var sb = new StringBuilder();
        sb.Append("RAISE(");
        sb.Append(RaiseActionText(node.Action));
        if (node.Message is not null)
        {
            sb.Append(", ");
            sb.Append(QuoteString(node.Message));
        }
        sb.Append(')');
        return sb.ToString();
    }

    // ───────────────────────── names/types ─────────────────────────

    private static string PrintQualifiedName(QualifiedName name)
    {
        if (name.Schema is null) return Q(name.Name);
        return Q(name.Schema) + "." + Q(name.Name);
    }

    private static string PrintTypeName(TypeName type)
    {
        var sb = new StringBuilder();
        sb.Append(type.Name);
        if (type.Arg1 is not null)
        {
            sb.Append('(');
            sb.Append(type.Arg1.Value.ToString(CultureInfo.InvariantCulture));
            if (type.Arg2 is not null)
            {
                sb.Append(',');
                sb.Append(type.Arg2.Value.ToString(CultureInfo.InvariantCulture));
            }
            sb.Append(')');
        }
        return sb.ToString();
    }

    // ───────────────────────── window/frame ─────────────────────────

    private static string SortOrderText(SortOrder order) => order == SortOrder.Desc ? "DESC" : "ASC";

    private static string NullsOrderText(NullsOrder nulls) => nulls switch
    {
        NullsOrder.First => " NULLS FIRST",
        NullsOrder.Last => " NULLS LAST",
        _ => "",
    };

    private string PrintOrderingTerm(OrderingTerm term)
    {
        return term.Expr.Accept(this) + " " + SortOrderText(term.Order) + NullsOrderText(term.Nulls);
    }

    private string PrintFrameBound(FrameBound bound)
    {
        return bound switch
        {
            UnboundedBound u => u.Preceding ? "UNBOUNDED PRECEDING" : "UNBOUNDED FOLLOWING",
            CurrentRowBound => "CURRENT ROW",
            ExprBound e => e.Expr.Accept(this) + (e.Preceding ? " PRECEDING" : " FOLLOWING"),
            _ => "CURRENT ROW",
        };
    }

    private static string FrameTypeText(FrameType type) => type switch
    {
        FrameType.Rows => "ROWS",
        FrameType.Range => "RANGE",
        FrameType.Groups => "GROUPS",
        _ => "ROWS",
    };

    private static string FrameExcludeText(FrameExclude exclude) => exclude switch
    {
        FrameExclude.NoOthers => "EXCLUDE NO OTHERS",
        FrameExclude.CurrentRow => "EXCLUDE CURRENT ROW",
        FrameExclude.Group => "EXCLUDE GROUP",
        FrameExclude.Ties => "EXCLUDE TIES",
        _ => "EXCLUDE NO OTHERS",
    };

    private string PrintFrameSpec(FrameSpec frame)
    {
        var sb = new StringBuilder();
        sb.Append(FrameTypeText(frame.Type));
        sb.Append(' ');
        if (frame.End is not null)
        {
            sb.Append("BETWEEN ");
            sb.Append(PrintFrameBound(frame.Start));
            sb.Append(" AND ");
            sb.Append(PrintFrameBound(frame.End));
        }
        else
        {
            sb.Append(PrintFrameBound(frame.Start));
        }
        if (frame.Exclude is not null)
        {
            sb.Append(' ');
            sb.Append(FrameExcludeText(frame.Exclude.Value));
        }
        return sb.ToString();
    }

    private string PrintWindowSpec(WindowSpec spec)
    {
        var sb = new StringBuilder();
        sb.Append('(');
        bool first = true;
        if (spec.Name is not null)
        {
            sb.Append(Q(spec.Name));
            first = false;
        }
        if (spec.PartitionBy is { Count: > 0 })
        {
            if (!first) sb.Append(' ');
            sb.Append("PARTITION BY ");
            sb.Append(Join(spec.PartitionBy, e => e.Accept(this)));
            first = false;
        }
        if (spec.OrderBy is { Count: > 0 })
        {
            if (!first) sb.Append(' ');
            sb.Append("ORDER BY ");
            sb.Append(Join(spec.OrderBy, PrintOrderingTerm));
            first = false;
        }
        if (spec.Frame is not null)
        {
            if (!first) sb.Append(' ');
            sb.Append(PrintFrameSpec(spec.Frame));
        }
        sb.Append(')');
        return sb.ToString();
    }

    private string PrintWindowDef(WindowDef def)
    {
        var sb = new StringBuilder();
        sb.Append('(');
        bool first = true;
        if (def.BaseName is not null)
        {
            sb.Append(Q(def.BaseName));
            first = false;
        }
        if (def.PartitionBy is { Count: > 0 })
        {
            if (!first) sb.Append(' ');
            sb.Append("PARTITION BY ");
            sb.Append(Join(def.PartitionBy, e => e.Accept(this)));
            first = false;
        }
        if (def.OrderBy is { Count: > 0 })
        {
            if (!first) sb.Append(' ');
            sb.Append("ORDER BY ");
            sb.Append(Join(def.OrderBy, PrintOrderingTerm));
            first = false;
        }
        if (def.Frame is not null)
        {
            if (!first) sb.Append(' ');
            sb.Append(PrintFrameSpec(def.Frame));
        }
        sb.Append(')');
        return sb.ToString();
    }

    // ───────────────────────── table sources ─────────────────────────

    private string PrintTableSource(TableSource source)
    {
        return source switch
        {
            TableRef t => PrintTableRef(t),
            SubqueryTableSource s => PrintSubqueryTableSource(s),
            TableFunctionSource f => PrintTableFunctionSource(f),
            ParenTableSource p => "(" + PrintTableSource(p.Inner) + ")",
            JoinTableSource j => PrintJoin(j),
            _ => source.ToString() ?? "",
        };
    }

    private static string PrintIndexHint(IndexHint? hint)
    {
        if (hint is null) return "";
        if (hint.NotIndexed) return " NOT INDEXED";
        if (hint.IndexName is not null) return " INDEXED BY " + Q(hint.IndexName);
        return "";
    }

    private string PrintTableRef(TableRef node)
    {
        var sb = new StringBuilder();
        sb.Append(PrintQualifiedName(node.Name));
        if (node.Alias is not null)
        {
            sb.Append(" AS ");
            sb.Append(Q(node.Alias));
        }
        sb.Append(PrintIndexHint(node.IndexHint));
        return sb.ToString();
    }

    private string PrintSubqueryTableSource(SubqueryTableSource node)
    {
        var sb = new StringBuilder();
        sb.Append('(');
        sb.Append(node.Select.Accept(this));
        sb.Append(')');
        if (node.Alias is not null)
        {
            sb.Append(" AS ");
            sb.Append(Q(node.Alias));
            if (node.ColumnAliases is { Count: > 0 })
            {
                sb.Append('(');
                sb.Append(JoinStrings(node.ColumnAliases, ", "));
                sb.Append(')');
            }
        }
        return sb.ToString();
    }

    private string PrintTableFunctionSource(TableFunctionSource node)
    {
        var sb = new StringBuilder();
        sb.Append(Q(node.Name));
        sb.Append('(');
        sb.Append(Join(node.Args, e => e.Accept(this)));
        sb.Append(')');
        if (node.Alias is not null)
        {
            sb.Append(" AS ");
            sb.Append(Q(node.Alias));
        }
        return sb.ToString();
    }

    private static string JoinOpText(JoinOperator op) => op switch
    {
        JoinOperator.Inner => "INNER JOIN",
        JoinOperator.Left => "LEFT JOIN",
        JoinOperator.Right => "RIGHT JOIN",
        JoinOperator.Full => "FULL JOIN",
        JoinOperator.Cross => "CROSS JOIN",
        JoinOperator.NaturalInner => "NATURAL INNER JOIN",
        JoinOperator.NaturalLeft => "NATURAL LEFT JOIN",
        JoinOperator.NaturalRight => "NATURAL RIGHT JOIN",
        JoinOperator.NaturalFull => "NATURAL FULL JOIN",
        JoinOperator.NaturalCross => "NATURAL CROSS JOIN",
        _ => "JOIN",
    };

    private string PrintJoin(JoinTableSource j)
    {
        var sb = new StringBuilder();
        sb.Append(PrintTableSource(j.Left));
        sb.Append(' ');
        sb.Append(JoinOpText(j.Op));
        sb.Append(' ');
        sb.Append(PrintTableSource(j.Right));
        if (j.Constraint is OnConstraint on)
        {
            sb.Append(" ON ");
            sb.Append(on.Expr.Accept(this));
        }
        else if (j.Constraint is UsingConstraint us)
        {
            sb.Append(" USING (");
            sb.Append(Join(us.Columns, Q));
            sb.Append(')');
        }
        return sb.ToString();
    }

    // ───────────────────────── result columns ─────────────────────────

    private string PrintResultColumn(ResultColumn c)
    {
        return c switch
        {
            StarResultColumn s => s.Table is null ? "*" : Q(s.Table) + ".*",
            ExprResultColumn e => PrintExprResultColumn(e),
            _ => c.ToString() ?? "*",
        };
    }

    private string PrintExprResultColumn(ExprResultColumn e)
    {
        var sb = new StringBuilder();
        sb.Append(e.Expr.Accept(this));
        if (e.Alias is not null)
        {
            sb.Append(" AS ");
            sb.Append(Q(e.Alias));
        }
        return sb.ToString();
    }

    // ───────────────────────── statements: SELECT ─────────────────────────

    public string VisitSelectCore(SelectCore node)
    {
        if (node.Values is { Rows.Count: > 0 } v)
        {
            return PrintValuesClause(v);
        }

        var sb = new StringBuilder();
        sb.Append("SELECT ");
        if (node.Distinct) sb.Append("DISTINCT ");
        if (node.All) sb.Append("ALL ");
        sb.Append(Join(node.Columns, PrintResultColumn));
        if (node.From is not null)
        {
            sb.Append(" FROM ");
            sb.Append(PrintTableSource(node.From));
        }
        if (node.Where is not null)
        {
            sb.Append(" WHERE ");
            sb.Append(node.Where.Accept(this));
        }
        if (node.GroupBy is { Count: > 0 })
        {
            sb.Append(" GROUP BY ");
            sb.Append(Join(node.GroupBy, e => e.Accept(this)));
            if (node.Having is not null)
            {
                sb.Append(" HAVING ");
                sb.Append(node.Having.Accept(this));
            }
        }
        if (node.Windows is { Count: > 0 })
        {
            sb.Append(" WINDOW ");
            sb.Append(Join(node.Windows, w => Q(w.Name) + " AS " + PrintWindowDef(w.Def)));
        }
        return sb.ToString();
    }

    private string PrintValuesClause(ValuesClause v)
    {
        var sb = new StringBuilder();
        sb.Append("VALUES ");
        for (int i = 0; i < v.Rows.Count; i++)
        {
            if (i > 0) sb.Append(", ");
            sb.Append('(');
            sb.Append(Join(v.Rows[i], e => e.Accept(this)));
            sb.Append(')');
        }
        return sb.ToString();
    }

    private static string CompoundOpText(CompoundOp op) => op switch
    {
        CompoundOp.Union => "UNION",
        CompoundOp.UnionAll => "UNION ALL",
        CompoundOp.Intersect => "INTERSECT",
        CompoundOp.Except => "EXCEPT",
        _ => "UNION",
    };

    public string VisitSelectStmt(SelectStmt node)
    {
        var sb = new StringBuilder();
        if (node.With is not null)
        {
            sb.Append(PrintWith(node.With));
            sb.Append(' ');
        }
        sb.Append(node.Core.Accept(this));
        for (int i = 0; i < node.Compounds.Count; i++)
        {
            var c = node.Compounds[i];
            sb.Append(' ');
            sb.Append(CompoundOpText(c.Op));
            sb.Append(' ');
            sb.Append(c.Core.Accept(this));
        }
        if (node.OrderBy is { Count: > 0 })
        {
            sb.Append(" ORDER BY ");
            sb.Append(Join(node.OrderBy, PrintOrderingTerm));
        }
        if (node.Limit is not null)
        {
            sb.Append(" LIMIT ");
            sb.Append(node.Limit.Accept(this));
            if (node.Offset is not null)
            {
                sb.Append(" OFFSET ");
                sb.Append(node.Offset.Accept(this));
            }
        }
        return sb.ToString();
    }

    private string PrintWith(WithClause with)
    {
        var sb = new StringBuilder();
        sb.Append(with.Recursive ? "WITH RECURSIVE " : "WITH ");
        for (int i = 0; i < with.Ctes.Count; i++)
        {
            if (i > 0) sb.Append(", ");
            sb.Append(PrintCte(with.Ctes[i]));
        }
        return sb.ToString();
    }

    private string PrintCte(Cte cte)
    {
        var sb = new StringBuilder();
        sb.Append(Q(cte.Name));
        if (cte.Columns is { Count: > 0 })
        {
            sb.Append('(');
            sb.Append(Join(cte.Columns, Q));
            sb.Append(')');
        }
        sb.Append(" AS ");
        if (cte.Materialization == CteMaterialization.Materialized) sb.Append("MATERIALIZED ");
        else if (cte.Materialization == CteMaterialization.NotMaterialized) sb.Append("NOT MATERIALIZED ");
        sb.Append('(');
        sb.Append(cte.Select.Accept(this));
        sb.Append(')');
        return sb.ToString();
    }

    // ───────────────────────── statements: INSERT ─────────────────────────

    private static string InsertVerbText(InsertVerb verb) => verb switch
    {
        InsertVerb.Insert => "INSERT",
        InsertVerb.Replace => "REPLACE",
        InsertVerb.InsertOrReplace => "INSERT OR REPLACE",
        InsertVerb.InsertOrRollback => "INSERT OR ROLLBACK",
        InsertVerb.InsertOrAbort => "INSERT OR ABORT",
        InsertVerb.InsertOrFail => "INSERT OR FAIL",
        InsertVerb.InsertOrIgnore => "INSERT OR IGNORE",
        _ => "INSERT",
    };

    public string VisitInsertStmt(InsertStmt node)
    {
        var sb = new StringBuilder();
        if (node.With is not null)
        {
            sb.Append(PrintWith(node.With));
            sb.Append(' ');
        }
        sb.Append(InsertVerbText(node.Verb));
        sb.Append(" INTO ");
        sb.Append(PrintQualifiedName(node.Table));
        if (node.Alias is not null)
        {
            sb.Append(" AS ");
            sb.Append(Q(node.Alias));
        }
        if (node.Columns is { Count: > 0 })
        {
            sb.Append('(');
            sb.Append(Join(node.Columns, Q));
            sb.Append(')');
        }
        if (node.DefaultValues)
        {
            sb.Append(" DEFAULT VALUES");
        }
        else if (node.Select is not null)
        {
            sb.Append(' ');
            sb.Append(node.Select.Accept(this));
        }
        else if (node.Values is not null)
        {
            sb.Append(' ');
            sb.Append(PrintValuesClause(node.Values));
        }
        if (node.Upsert is not null)
        {
            sb.Append(' ');
            sb.Append(PrintUpsert(node.Upsert));
        }
        if (node.Returning is { Count: > 0 })
        {
            sb.Append(" RETURNING ");
            sb.Append(Join(node.Returning, PrintResultColumn));
        }
        return sb.ToString();
    }

    private string PrintUpsert(UpsertClause upsert)
    {
        var sb = new StringBuilder();
        sb.Append("ON CONFLICT");
        if (upsert.TargetColumns is { Count: > 0 })
        {
            sb.Append('(');
            sb.Append(Join(upsert.TargetColumns, PrintIndexedColumn));
            sb.Append(')');
            if (upsert.TargetWhere is not null)
            {
                sb.Append(" WHERE ");
                sb.Append(upsert.TargetWhere.Accept(this));
            }
        }
        sb.Append(" DO ");
        sb.Append(PrintUpsertAction(upsert.Action));
        return sb.ToString();
    }

    private string PrintIndexedColumn(IndexedColumn col)
    {
        var sb = new StringBuilder();
        sb.Append(col.Expr.Accept(this));
        if (col.Collation is not null)
        {
            sb.Append(" COLLATE ");
            sb.Append(Q(col.Collation));
        }
        if (col.Order == SortOrder.Desc) sb.Append(" DESC");
        else if (col.Order == SortOrder.Asc) { /* default, omit */ }
        return sb.ToString();
    }

    private string PrintUpsertAction(UpsertAction action)
    {
        return action switch
        {
            UpsertDoNothing => "NOTHING",
            UpsertDoUpdate upd => PrintUpsertDoUpdate(upd),
            _ => "NOTHING",
        };
    }

    private string PrintUpsertDoUpdate(UpsertDoUpdate upd)
    {
        var sb = new StringBuilder();
        sb.Append("UPDATE SET ");
        sb.Append(Join(upd.Assignments, PrintAssignment));
        if (upd.Where is not null)
        {
            sb.Append(" WHERE ");
            sb.Append(upd.Where.Accept(this));
        }
        return sb.ToString();
    }

    private string PrintAssignment(Assignment a)
    {
        var sb = new StringBuilder();
        if (a.ColumnNames.Count == 1)
        {
            sb.Append(Q(a.ColumnNames[0]));
        }
        else
        {
            sb.Append('(');
            sb.Append(Join(a.ColumnNames, Q));
            sb.Append(')');
        }
        sb.Append(" = ");
        sb.Append(a.Expr.Accept(this));
        return sb.ToString();
    }

    // ───────────────────────── statements: UPDATE ─────────────────────────

    private static string UpdateVerbText(UpdateVerb verb) => verb switch
    {
        UpdateVerb.Update => "UPDATE",
        UpdateVerb.UpdateOrRollback => "UPDATE OR ROLLBACK",
        UpdateVerb.UpdateOrAbort => "UPDATE OR ABORT",
        UpdateVerb.UpdateOrReplace => "UPDATE OR REPLACE",
        UpdateVerb.UpdateOrFail => "UPDATE OR FAIL",
        UpdateVerb.UpdateOrIgnore => "UPDATE OR IGNORE",
        _ => "UPDATE",
    };

    public string VisitUpdateStmt(UpdateStmt node)
    {
        var sb = new StringBuilder();
        if (node.With is not null)
        {
            sb.Append(PrintWith(node.With));
            sb.Append(' ');
        }
        sb.Append(UpdateVerbText(node.Verb));
        sb.Append(' ');
        sb.Append(PrintQualifiedTableName(node.Table));
        sb.Append(" SET ");
        sb.Append(Join(node.Assignments, PrintAssignment));
        if (node.From is not null)
        {
            sb.Append(" FROM ");
            sb.Append(PrintTableSource(node.From));
        }
        if (node.Where is not null)
        {
            sb.Append(" WHERE ");
            sb.Append(node.Where.Accept(this));
        }
        if (node.Returning is { Count: > 0 })
        {
            sb.Append(" RETURNING ");
            sb.Append(Join(node.Returning, PrintResultColumn));
        }
        return sb.ToString();
    }

    private static string PrintQualifiedTableName(QualifiedTableName table)
    {
        var sb = new StringBuilder();
        sb.Append(PrintQualifiedName(table.Name));
        if (table.Alias is not null)
        {
            sb.Append(" AS ");
            sb.Append(Q(table.Alias));
        }
        sb.Append(PrintIndexHint(table.IndexHint));
        return sb.ToString();
    }

    // ───────────────────────── statements: DELETE ─────────────────────────

    public string VisitDeleteStmt(DeleteStmt node)
    {
        var sb = new StringBuilder();
        if (node.With is not null)
        {
            sb.Append(PrintWith(node.With));
            sb.Append(' ');
        }
        sb.Append("DELETE FROM ");
        sb.Append(PrintQualifiedTableName(node.Table));
        if (node.Where is not null)
        {
            sb.Append(" WHERE ");
            sb.Append(node.Where.Accept(this));
        }
        if (node.Returning is { Count: > 0 })
        {
            sb.Append(" RETURNING ");
            sb.Append(Join(node.Returning, PrintResultColumn));
        }
        return sb.ToString();
    }

    // ───────────────────────── statements: CREATE TABLE ─────────────────────────

    public string VisitCreateTableStmt(CreateTableStmt node)
    {
        var sb = new StringBuilder();
        sb.Append("CREATE ");
        if (node.Temporary) sb.Append("TEMPORARY ");
        sb.Append("TABLE ");
        if (node.IfNotExists) sb.Append("IF NOT EXISTS ");
        sb.Append(PrintQualifiedName(node.Name));
        if (node.AsSelect is not null)
        {
            sb.Append(" AS ");
            sb.Append(node.AsSelect.Accept(this));
            return sb.ToString();
        }
        sb.Append(" (");
        bool first = true;
        if (node.Columns is not null)
        {
            for (int i = 0; i < node.Columns.Count; i++)
            {
                if (!first) sb.Append(", ");
                sb.Append(PrintColumnDef(node.Columns[i]));
                first = false;
            }
        }
        if (node.Constraints is not null)
        {
            for (int i = 0; i < node.Constraints.Count; i++)
            {
                if (!first) sb.Append(", ");
                sb.Append(PrintTableConstraint(node.Constraints[i]));
                first = false;
            }
        }
        sb.Append(')');
        if (node.WithoutRowId) sb.Append(" WITHOUT ROWID");
        if (node.Strict) sb.Append(" STRICT");
        return sb.ToString();
    }

    private string PrintColumnDef(ColumnDef col)
    {
        var sb = new StringBuilder();
        sb.Append(Q(col.Name));
        if (col.TypeName is not null)
        {
            sb.Append(' ');
            sb.Append(PrintTypeName(col.TypeName));
        }
        if (col.Constraints is not null)
        {
            for (int i = 0; i < col.Constraints.Count; i++)
            {
                sb.Append(' ');
                sb.Append(PrintColumnConstraint(col.Constraints[i]));
            }
        }
        return sb.ToString();
    }

    private string PrintColumnConstraint(ColumnConstraint c)
    {
        var sb = new StringBuilder();
        if (c.Name is not null)
        {
            sb.Append("CONSTRAINT ");
            sb.Append(Q(c.Name));
            sb.Append(' ');
        }
        switch (c)
        {
            case PrimaryKeyColumnConstraint pk:
                sb.Append("PRIMARY KEY");
                if (pk.Order == SortOrder.Desc) sb.Append(" DESC");
                if (pk.Conflict != ConflictAction.Default) { sb.Append(" ON CONFLICT "); sb.Append(ConflictActionText(pk.Conflict)); }
                if (pk.AutoIncrement) sb.Append(" AUTOINCREMENT");
                break;
            case NotNullColumnConstraint nn:
                sb.Append("NOT NULL");
                if (nn.Conflict != ConflictAction.Default) { sb.Append(" ON CONFLICT "); sb.Append(ConflictActionText(nn.Conflict)); }
                break;
            case UniqueColumnConstraint uq:
                sb.Append("UNIQUE");
                if (uq.Conflict != ConflictAction.Default) { sb.Append(" ON CONFLICT "); sb.Append(ConflictActionText(uq.Conflict)); }
                break;
            case CheckColumnConstraint ck:
                sb.Append("CHECK (");
                sb.Append(ck.Expr.Accept(this));
                sb.Append(')');
                break;
            case DefaultColumnConstraint d:
                sb.Append("DEFAULT ");
                if (d.Expr is LiteralStringExpr or LiteralIntegerExpr or LiteralRealExpr or LiteralBlobExpr or LiteralNullExpr or LiteralBoolExpr or CurrentTimeExpr or BindParamExpr)
                    sb.Append(d.Expr.Accept(this));
                else
                    sb.Append("(" + d.Expr.Accept(this) + ")");
                break;
            case CollateColumnConstraint co:
                sb.Append("COLLATE ");
                sb.Append(Q(co.Collation));
                break;
            case ForeignKeyColumnConstraint fk:
                sb.Append(PrintForeignKeyClause(fk.Clause));
                break;
            case GeneratedColumnConstraint g:
                sb.Append("AS (");
                sb.Append(g.Expr.Accept(this));
                sb.Append(')');
                sb.Append(g.Storage == GeneratedStorage.Stored ? " STORED" : " VIRTUAL");
                break;
            default:
                sb.Append("/*unknown-constraint*/");
                break;
        }
        return sb.ToString();
    }

    private string PrintForeignKeyClause(ForeignKeyClause fk)
    {
        var sb = new StringBuilder();
        sb.Append("REFERENCES ");
        sb.Append(Q(fk.ForeignTable));
        if (fk.ForeignColumns is { Count: > 0 })
        {
            sb.Append('(');
            sb.Append(Join(fk.ForeignColumns, Q));
            sb.Append(')');
        }
        if (fk.Actions is not null)
        {
            for (int i = 0; i < fk.Actions.Count; i++)
            {
                var act = fk.Actions[i];
                sb.Append(act.Trigger == ForeignKeyTrigger.OnDelete ? " ON DELETE " : " ON UPDATE ");
                sb.Append(ForeignKeyActionTypeText(act.Action));
            }
        }
        if (fk.Match is not null)
        {
            sb.Append(" MATCH ");
            sb.Append(ForeignKeyMatchText(fk.Match.Value));
        }
        if (fk.Deferrable is not null)
        {
            sb.Append(fk.Deferrable.NotDeferrable ? " NOT DEFERRABLE" : " DEFERRABLE");
            if (fk.Deferrable.InitiallyDeferred is not null)
            {
                sb.Append(fk.Deferrable.InitiallyDeferred.Value ? " INITIALLY DEFERRED" : " INITIALLY IMMEDIATE");
            }
        }
        return sb.ToString();
    }

    private static string ConflictActionText(ConflictAction action) => action switch
    {
        ConflictAction.Rollback => "ROLLBACK",
        ConflictAction.Abort => "ABORT",
        ConflictAction.Fail => "FAIL",
        ConflictAction.Ignore => "IGNORE",
        ConflictAction.Replace => "REPLACE",
        _ => "ABORT",
    };

    private static string ForeignKeyActionTypeText(ForeignKeyActionType action) => action switch
    {
        ForeignKeyActionType.SetNull => "SET NULL",
        ForeignKeyActionType.SetDefault => "SET DEFAULT",
        ForeignKeyActionType.Cascade => "CASCADE",
        ForeignKeyActionType.Restrict => "RESTRICT",
        ForeignKeyActionType.NoAction => "NO ACTION",
        _ => "NO ACTION",
    };

    private static string ForeignKeyMatchText(ForeignKeyMatch match) => match switch
    {
        ForeignKeyMatch.Simple => "SIMPLE",
        ForeignKeyMatch.Full => "FULL",
        ForeignKeyMatch.Partial => "PARTIAL",
        _ => "SIMPLE",
    };

    private string PrintTableConstraint(TableConstraint c)
    {
        var sb = new StringBuilder();
        if (c.Name is not null)
        {
            sb.Append("CONSTRAINT ");
            sb.Append(Q(c.Name));
            sb.Append(' ');
        }
        switch (c)
        {
            case PrimaryKeyTableConstraint pk:
                sb.Append("PRIMARY KEY (");
                sb.Append(Join(pk.Columns, PrintIndexedColumn));
                sb.Append(')');
                if (pk.Conflict != ConflictAction.Default) { sb.Append(" ON CONFLICT "); sb.Append(ConflictActionText(pk.Conflict)); }
                break;
            case UniqueTableConstraint uq:
                sb.Append("UNIQUE (");
                sb.Append(Join(uq.Columns, PrintIndexedColumn));
                sb.Append(')');
                if (uq.Conflict != ConflictAction.Default) { sb.Append(" ON CONFLICT "); sb.Append(ConflictActionText(uq.Conflict)); }
                break;
            case CheckTableConstraint ck:
                sb.Append("CHECK (");
                sb.Append(ck.Expr.Accept(this));
                sb.Append(')');
                break;
            case ForeignKeyTableConstraint fk:
                sb.Append("FOREIGN KEY (");
                sb.Append(Join(fk.Columns, Q));
                sb.Append(") ");
                sb.Append(PrintForeignKeyClause(fk.Clause));
                break;
            default:
                sb.Append("/*unknown-table-constraint*/");
                break;
        }
        return sb.ToString();
    }

    // ───────────────────────── statements: CREATE INDEX/VIEW/DROP/ALTER ─────────────────────────

    public string VisitCreateIndexStmt(CreateIndexStmt node)
    {
        var sb = new StringBuilder();
        sb.Append("CREATE ");
        if (node.Unique) sb.Append("UNIQUE ");
        sb.Append("INDEX ");
        if (node.IfNotExists) sb.Append("IF NOT EXISTS ");
        sb.Append(PrintQualifiedName(node.Name));
        sb.Append(" ON ");
        sb.Append(PrintQualifiedName(node.Table));
        sb.Append(" (");
        sb.Append(Join(node.Columns, PrintIndexedColumn));
        sb.Append(')');
        if (node.Where is not null)
        {
            sb.Append(" WHERE ");
            sb.Append(node.Where.Accept(this));
        }
        return sb.ToString();
    }

    public string VisitCreateViewStmt(CreateViewStmt node)
    {
        var sb = new StringBuilder();
        sb.Append("CREATE ");
        if (node.Temporary) sb.Append("TEMPORARY ");
        sb.Append("VIEW ");
        if (node.IfNotExists) sb.Append("IF NOT EXISTS ");
        sb.Append(PrintQualifiedName(node.Name));
        if (node.ColumnNames is { Count: > 0 })
        {
            sb.Append('(');
            sb.Append(Join(node.ColumnNames, Q));
            sb.Append(')');
        }
        sb.Append(" AS ");
        sb.Append(node.Select.Accept(this));
        return sb.ToString();
    }

    public string VisitDropStmt(DropStmt node)
    {
        var sb = new StringBuilder();
        sb.Append("DROP ");
        sb.Append(node.Kind.ToString().ToUpperInvariant());
        sb.Append(' ');
        if (node.IfExists) sb.Append("IF EXISTS ");
        sb.Append(PrintQualifiedName(node.Name));
        return sb.ToString();
    }

    public string VisitAlterTableStmt(AlterTableStmt node)
    {
        var sb = new StringBuilder();
        sb.Append("ALTER TABLE ");
        sb.Append(PrintQualifiedName(node.Name));
        sb.Append(' ');
        switch (node.Action)
        {
            case RenameTableAction rt:
                sb.Append("RENAME TO ");
                sb.Append(Q(rt.NewName));
                break;
            case RenameColumnAction rc:
                sb.Append("RENAME COLUMN ");
                sb.Append(Q(rc.OldName));
                sb.Append(" TO ");
                sb.Append(Q(rc.NewName));
                break;
            case AddColumnAction ac:
                sb.Append("ADD COLUMN ");
                sb.Append(PrintColumnDef(ac.Column));
                break;
            case DropColumnAction dc:
                sb.Append("DROP COLUMN ");
                sb.Append(Q(dc.ColumnName));
                break;
            default:
                sb.Append("/*unknown-alter*/");
                break;
        }
        return sb.ToString();
    }

    // ───────────────────────── statements: tx/savepoint/pragma/explain ─────────────────────────

    public string VisitBeginStmt(BeginStmt node)
    {
        if (node.Mode == TransactionMode.Default) return "BEGIN";
        if (node.Mode == TransactionMode.Immediate) return "BEGIN IMMEDIATE";
        if (node.Mode == TransactionMode.Exclusive) return "BEGIN EXCLUSIVE";
        return "BEGIN";
    }

    public string VisitCommitStmt(CommitStmt node) => "COMMIT";

    public string VisitRollbackStmt(RollbackStmt node)
    {
        if (node.SavepointName is null) return "ROLLBACK";
        return "ROLLBACK TO SAVEPOINT " + Q(node.SavepointName);
    }

    public string VisitSavepointStmt(SavepointStmt node) => "SAVEPOINT " + Q(node.Name);

    public string VisitReleaseStmt(ReleaseStmt node) => "RELEASE SAVEPOINT " + Q(node.Name);

    public string VisitPragmaStmt(PragmaStmt node)
    {
        var sb = new StringBuilder();
        sb.Append("PRAGMA ");
        sb.Append(PrintQualifiedName(node.Name));
        switch (node.Value)
        {
            case PragmaAssignValue a:
                sb.Append(" = ");
                sb.Append(a.Value.Accept(this));
                break;
            case PragmaCallValue c:
                sb.Append('(');
                sb.Append(c.Value.Accept(this));
                sb.Append(')');
                break;
        }
        return sb.ToString();
    }

    public string VisitExplainStmt(ExplainStmt node)
    {
        var sb = new StringBuilder();
        sb.Append(node.QueryPlan ? "EXPLAIN QUERY PLAN " : "EXPLAIN ");
        sb.Append(node.Inner.Accept(this));
        return sb.ToString();
    }
}
