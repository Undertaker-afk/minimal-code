namespace MiniSql.Sql.Ast;

/// <summary>
/// Strongly typed AST visitor. Implementations typically extend <see cref="SqlAstVisitor{T}"/>
/// to inherit default traversal behavior.
/// </summary>
/// <typeparam name="T">Return type.</typeparam>
public interface ISqlAstVisitor<out T>
{
    // Expressions
    T VisitLiteralNull(LiteralNullExpr node);
    T VisitLiteralInteger(LiteralIntegerExpr node);
    T VisitLiteralReal(LiteralRealExpr node);
    T VisitLiteralString(LiteralStringExpr node);
    T VisitLiteralBlob(LiteralBlobExpr node);
    T VisitLiteralBool(LiteralBoolExpr node);
    T VisitCurrentTime(CurrentTimeExpr node);
    T VisitBindParam(BindParamExpr node);
    T VisitIdentifier(IdentifierExpr node);
    T VisitStar(StarExpr node);
    T VisitUnary(UnaryExpr node);
    T VisitBinary(BinaryExpr node);
    T VisitBetween(BetweenExpr node);
    T VisitInList(InListExpr node);
    T VisitInSelect(InSelectExpr node);
    T VisitInTable(InTableExpr node);
    T VisitLike(LikeExpr node);
    T VisitIsNull(IsNullExpr node);
    T VisitCase(CaseExpr node);
    T VisitCast(CastExpr node);
    T VisitCollate(CollateExpr node);
    T VisitFunctionCall(FunctionCallExpr node);
    T VisitExists(ExistsExpr node);
    T VisitSubquery(SubqueryExpr node);
    T VisitRaise(RaiseExpr node);

    // Statements
    T VisitSelectCore(SelectCore node);
    T VisitSelectStmt(SelectStmt node);
    T VisitInsertStmt(InsertStmt node);
    T VisitUpdateStmt(UpdateStmt node);
    T VisitDeleteStmt(DeleteStmt node);
    T VisitCreateTableStmt(CreateTableStmt node);
    T VisitCreateIndexStmt(CreateIndexStmt node);
    T VisitCreateViewStmt(CreateViewStmt node);
    T VisitDropStmt(DropStmt node);
    T VisitAlterTableStmt(AlterTableStmt node);
    T VisitBeginStmt(BeginStmt node);
    T VisitCommitStmt(CommitStmt node);
    T VisitRollbackStmt(RollbackStmt node);
    T VisitSavepointStmt(SavepointStmt node);
    T VisitReleaseStmt(ReleaseStmt node);
    T VisitPragmaStmt(PragmaStmt node);
    T VisitExplainStmt(ExplainStmt node);
}

/// <summary>
/// Base visitor with default traversal that visits children and returns <see cref="Default"/>.
/// </summary>
/// <typeparam name="T">Return type.</typeparam>
public abstract class SqlAstVisitor<T> : ISqlAstVisitor<T>
{
    /// <summary>Default value returned when no specific override is provided.</summary>
    protected abstract T Default { get; }

    /// <summary>Combines multiple child results; default returns <see cref="Default"/>.</summary>
    protected virtual T Aggregate(T acc, T next) => acc;

    /// <summary>Visits a node if non-null.</summary>
    protected T Visit(ISqlNode? node) => node is null ? Default : node.Accept(this);

    protected T VisitList<TNode>(IReadOnlyList<TNode>? nodes) where TNode : ISqlNode
    {
        if (nodes is null) return Default;
        var acc = Default;
        for (int i = 0; i < nodes.Count; i++)
            acc = Aggregate(acc, nodes[i].Accept(this));
        return acc;
    }

    protected T VisitExprList(IReadOnlyList<Expr>? nodes)
    {
        if (nodes is null) return Default;
        var acc = Default;
        for (int i = 0; i < nodes.Count; i++)
            acc = Aggregate(acc, nodes[i].Accept(this));
        return acc;
    }

    public virtual T VisitLiteralNull(LiteralNullExpr node) => Default;
    public virtual T VisitLiteralInteger(LiteralIntegerExpr node) => Default;
    public virtual T VisitLiteralReal(LiteralRealExpr node) => Default;
    public virtual T VisitLiteralString(LiteralStringExpr node) => Default;
    public virtual T VisitLiteralBlob(LiteralBlobExpr node) => Default;
    public virtual T VisitLiteralBool(LiteralBoolExpr node) => Default;
    public virtual T VisitCurrentTime(CurrentTimeExpr node) => Default;
    public virtual T VisitBindParam(BindParamExpr node) => Default;
    public virtual T VisitIdentifier(IdentifierExpr node) => Default;
    public virtual T VisitStar(StarExpr node) => Default;

    public virtual T VisitUnary(UnaryExpr node) => Visit(node.Operand);
    public virtual T VisitBinary(BinaryExpr node)
    {
        var a = Visit(node.Left);
        return Aggregate(a, Visit(node.Right));
    }

    public virtual T VisitBetween(BetweenExpr node)
    {
        var a = Visit(node.Operand);
        a = Aggregate(a, Visit(node.Low));
        return Aggregate(a, Visit(node.High));
    }

    public virtual T VisitInList(InListExpr node)
    {
        var a = Visit(node.Operand);
        return Aggregate(a, VisitExprList(node.Items));
    }

    public virtual T VisitInSelect(InSelectExpr node)
    {
        var a = Visit(node.Operand);
        return Aggregate(a, Visit(node.Select));
    }

    public virtual T VisitInTable(InTableExpr node) => Visit(node.Operand);

    public virtual T VisitLike(LikeExpr node)
    {
        var a = Visit(node.Operand);
        a = Aggregate(a, Visit(node.Pattern));
        return Aggregate(a, Visit(node.Escape));
    }

    public virtual T VisitIsNull(IsNullExpr node) => Visit(node.Operand);

    public virtual T VisitCase(CaseExpr node)
    {
        var a = Visit(node.Operand);
        if (node.Whens is not null)
        {
            foreach (var w in node.Whens)
            {
                a = Aggregate(a, Visit(w.WhenExpr));
                a = Aggregate(a, Visit(w.ThenExpr));
            }
        }
        return Aggregate(a, Visit(node.ElseExpr));
    }

    public virtual T VisitCast(CastExpr node) => Visit(node.Operand);
    public virtual T VisitCollate(CollateExpr node) => Visit(node.Operand);

    public virtual T VisitFunctionCall(FunctionCallExpr node)
    {
        var a = VisitExprList(node.Arguments);
        if (node.Over is not null)
        {
            a = Aggregate(a, VisitWindowSpec(node.Over));
        }
        return a;
    }

    public virtual T VisitExists(ExistsExpr node) => Visit(node.Select);
    public virtual T VisitSubquery(SubqueryExpr node) => Visit(node.Select);
    public virtual T VisitRaise(RaiseExpr node) => Default;

    public virtual T VisitSelectCore(SelectCore node)
    {
        var a = Default;
        if (node.Columns is not null)
        {
            foreach (var c in node.Columns)
                a = Aggregate(a, VisitResultColumn(c));
        }
        a = Aggregate(a, VisitTableSource(node.From));
        a = Aggregate(a, Visit(node.Where));
        a = Aggregate(a, VisitExprList(node.GroupBy));
        a = Aggregate(a, Visit(node.Having));
        if (node.Windows is not null)
        {
            foreach (var w in node.Windows)
                a = Aggregate(a, VisitWindowDef(w.Def));
        }
        if (node.Values is not null)
        {
            foreach (var row in node.Values.Rows)
                a = Aggregate(a, VisitExprList(row));
        }
        return a;
    }

    public virtual T VisitSelectStmt(SelectStmt node)
    {
        var a = VisitWithClause(node.With);
        a = Aggregate(a, Visit(node.Core));
        if (node.Compounds is not null)
        {
            foreach (var c in node.Compounds)
                a = Aggregate(a, Visit(c.Core));
        }
        a = Aggregate(a, VisitOrderingTerms(node.OrderBy));
        a = Aggregate(a, Visit(node.Limit));
        a = Aggregate(a, Visit(node.Offset));
        return a;
    }

    public virtual T VisitInsertStmt(InsertStmt node)
    {
        var a = VisitWithClause(node.With);
        a = Aggregate(a, Visit(node.Select));
        if (node.Values is not null)
        {
            foreach (var row in node.Values.Rows)
                a = Aggregate(a, VisitExprList(row));
        }
        if (node.Upsert is not null)
        {
            a = Aggregate(a, VisitUpsert(node.Upsert));
        }
        if (node.Returning is not null)
        {
            foreach (var c in node.Returning)
                a = Aggregate(a, VisitResultColumn(c));
        }
        return a;
    }

    public virtual T VisitUpdateStmt(UpdateStmt node)
    {
        var a = VisitWithClause(node.With);
        foreach (var asn in node.Assignments)
            a = Aggregate(a, Visit(asn.Expr));
        a = Aggregate(a, VisitTableSource(node.From));
        a = Aggregate(a, Visit(node.Where));
        if (node.Returning is not null)
        {
            foreach (var c in node.Returning)
                a = Aggregate(a, VisitResultColumn(c));
        }
        return a;
    }

    public virtual T VisitDeleteStmt(DeleteStmt node)
    {
        var a = VisitWithClause(node.With);
        a = Aggregate(a, Visit(node.Where));
        if (node.Returning is not null)
        {
            foreach (var c in node.Returning)
                a = Aggregate(a, VisitResultColumn(c));
        }
        return a;
    }

    public virtual T VisitCreateTableStmt(CreateTableStmt node)
    {
        var a = Default;
        if (node.Columns is not null)
        {
            foreach (var col in node.Columns)
                a = Aggregate(a, VisitColumnDef(col));
        }
        if (node.Constraints is not null)
        {
            foreach (var c in node.Constraints)
                a = Aggregate(a, VisitTableConstraint(c));
        }
        a = Aggregate(a, Visit(node.AsSelect));
        return a;
    }

    public virtual T VisitCreateIndexStmt(CreateIndexStmt node)
    {
        var a = Default;
        foreach (var col in node.Columns)
            a = Aggregate(a, Visit(col.Expr));
        return Aggregate(a, Visit(node.Where));
    }

    public virtual T VisitCreateViewStmt(CreateViewStmt node) => Visit(node.Select);

    public virtual T VisitDropStmt(DropStmt node) => Default;
    public virtual T VisitAlterTableStmt(AlterTableStmt node)
    {
        if (node.Action is AddColumnAction add)
            return VisitColumnDef(add.Column);
        return Default;
    }

    public virtual T VisitBeginStmt(BeginStmt node) => Default;
    public virtual T VisitCommitStmt(CommitStmt node) => Default;
    public virtual T VisitRollbackStmt(RollbackStmt node) => Default;
    public virtual T VisitSavepointStmt(SavepointStmt node) => Default;
    public virtual T VisitReleaseStmt(ReleaseStmt node) => Default;

    public virtual T VisitPragmaStmt(PragmaStmt node)
    {
        return node.Value switch
        {
            PragmaAssignValue a => Visit(a.Value),
            PragmaCallValue c => Visit(c.Value),
            _ => Default,
        };
    }

    public virtual T VisitExplainStmt(ExplainStmt node) => Visit(node.Inner);

    protected virtual T VisitResultColumn(ResultColumn column)
    {
        return column switch
        {
            ExprResultColumn e => Visit(e.Expr),
            StarResultColumn => Default,
            _ => Default,
        };
    }

    protected virtual T VisitTableSource(TableSource? source)
    {
        return source switch
        {
            null => Default,
            TableRef => Default,
            SubqueryTableSource s => Visit(s.Select),
            TableFunctionSource f => VisitExprList(f.Args),
            ParenTableSource p => VisitTableSource(p.Inner),
            JoinTableSource j => VisitJoin(j),
            _ => Default,
        };
    }

    protected virtual T VisitJoin(JoinTableSource j)
    {
        var a = VisitTableSource(j.Left);
        a = Aggregate(a, VisitTableSource(j.Right));
        if (j.Constraint is OnConstraint on)
            a = Aggregate(a, Visit(on.Expr));
        return a;
    }

    protected virtual T VisitWindowSpec(WindowSpec spec)
    {
        var a = VisitExprList(spec.PartitionBy);
        a = Aggregate(a, VisitOrderingTerms(spec.OrderBy));
        a = Aggregate(a, VisitFrameSpec(spec.Frame));
        return a;
    }

    protected virtual T VisitWindowDef(WindowDef def)
    {
        var a = VisitExprList(def.PartitionBy);
        a = Aggregate(a, VisitOrderingTerms(def.OrderBy));
        a = Aggregate(a, VisitFrameSpec(def.Frame));
        return a;
    }

    protected virtual T VisitFrameSpec(FrameSpec? frame)
    {
        if (frame is null) return Default;
        var a = VisitFrameBound(frame.Start);
        return Aggregate(a, VisitFrameBound(frame.End));
    }

    protected virtual T VisitFrameBound(FrameBound? bound)
    {
        return bound switch
        {
            ExprBound e => Visit(e.Expr),
            _ => Default,
        };
    }

    protected virtual T VisitOrderingTerms(IReadOnlyList<OrderingTerm>? terms)
    {
        if (terms is null) return Default;
        var a = Default;
        foreach (var t in terms) a = Aggregate(a, Visit(t.Expr));
        return a;
    }

    protected virtual T VisitWithClause(WithClause? with)
    {
        if (with is null) return Default;
        var a = Default;
        foreach (var cte in with.Ctes)
            a = Aggregate(a, Visit(cte.Select));
        return a;
    }

    protected virtual T VisitUpsert(UpsertClause upsert)
    {
        var a = Default;
        if (upsert.TargetColumns is not null)
        {
            foreach (var c in upsert.TargetColumns)
                a = Aggregate(a, Visit(c.Expr));
        }
        a = Aggregate(a, Visit(upsert.TargetWhere));
        if (upsert.Action is UpsertDoUpdate upd)
        {
            foreach (var asn in upd.Assignments)
                a = Aggregate(a, Visit(asn.Expr));
            a = Aggregate(a, Visit(upd.Where));
        }
        return a;
    }

    protected virtual T VisitColumnDef(ColumnDef col)
    {
        var a = Default;
        foreach (var c in col.Constraints)
            a = Aggregate(a, VisitColumnConstraint(c));
        return a;
    }

    protected virtual T VisitColumnConstraint(ColumnConstraint c)
    {
        return c switch
        {
            CheckColumnConstraint ck => Visit(ck.Expr),
            DefaultColumnConstraint d => Visit(d.Expr),
            ForeignKeyColumnConstraint => Default,
            GeneratedColumnConstraint g => Visit(g.Expr),
            PrimaryKeyColumnConstraint => Default,
            NotNullColumnConstraint => Default,
            UniqueColumnConstraint => Default,
            CollateColumnConstraint => Default,
            _ => Default,
        };
    }

    protected virtual T VisitTableConstraint(TableConstraint c)
    {
        return c switch
        {
            PrimaryKeyTableConstraint pk => VisitIndexedColumns(pk.Columns),
            UniqueTableConstraint uq => VisitIndexedColumns(uq.Columns),
            CheckTableConstraint ck => Visit(ck.Expr),
            ForeignKeyTableConstraint => Default,
            _ => Default,
        };
    }

    protected virtual T VisitIndexedColumns(IReadOnlyList<IndexedColumn> cols)
    {
        var a = Default;
        foreach (var c in cols) a = Aggregate(a, Visit(c.Expr));
        return a;
    }
}
