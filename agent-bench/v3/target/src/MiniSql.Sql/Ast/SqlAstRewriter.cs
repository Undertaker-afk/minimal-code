namespace MiniSql.Sql.Ast;

/// <summary>
/// Base AST rewriter. Override Visit* methods to transform nodes. Default implementation
/// rewrites children and rebuilds nodes only when a child changes.
/// </summary>
public abstract class SqlAstRewriter : ISqlAstVisitor<ISqlNode>
{
    protected virtual Expr VisitExpr(Expr expr) => (Expr)expr.Accept(this);
    protected virtual Stmt VisitStmt(Stmt stmt) => (Stmt)stmt.Accept(this);

    protected virtual Expr? VisitExprOrNull(Expr? expr) => expr is null ? null : VisitExpr(expr);

    protected virtual IReadOnlyList<Expr>? VisitExprList(IReadOnlyList<Expr>? list)
    {
        if (list is null) return null;
        List<Expr>? copy = null;
        for (int i = 0; i < list.Count; i++)
        {
            var old = list[i];
            var nw = VisitExpr(old);
            if (copy is not null) copy.Add(nw);
            else if (!ReferenceEquals(old, nw))
            {
                copy = new List<Expr>(list.Count);
                for (int j = 0; j < i; j++) copy.Add(list[j]);
                copy.Add(nw);
            }
        }
        return copy ?? list;
    }

    public virtual ISqlNode VisitLiteralNull(LiteralNullExpr node) => node;
    public virtual ISqlNode VisitLiteralInteger(LiteralIntegerExpr node) => node;
    public virtual ISqlNode VisitLiteralReal(LiteralRealExpr node) => node;
    public virtual ISqlNode VisitLiteralString(LiteralStringExpr node) => node;
    public virtual ISqlNode VisitLiteralBlob(LiteralBlobExpr node) => node;
    public virtual ISqlNode VisitLiteralBool(LiteralBoolExpr node) => node;
    public virtual ISqlNode VisitCurrentTime(CurrentTimeExpr node) => node;
    public virtual ISqlNode VisitBindParam(BindParamExpr node) => node;
    public virtual ISqlNode VisitIdentifier(IdentifierExpr node) => node;
    public virtual ISqlNode VisitStar(StarExpr node) => node;

    public virtual ISqlNode VisitUnary(UnaryExpr node)
    {
        var o = VisitExpr(node.Operand);
        return ReferenceEquals(o, node.Operand) ? node : node with { Operand = o };
    }

    public virtual ISqlNode VisitBinary(BinaryExpr node)
    {
        var l = VisitExpr(node.Left);
        var r = VisitExpr(node.Right);
        return ReferenceEquals(l, node.Left) && ReferenceEquals(r, node.Right) ? node : node with { Left = l, Right = r };
    }

    public virtual ISqlNode VisitBetween(BetweenExpr node)
    {
        var o = VisitExpr(node.Operand);
        var lo = VisitExpr(node.Low);
        var hi = VisitExpr(node.High);
        return ReferenceEquals(o, node.Operand) && ReferenceEquals(lo, node.Low) && ReferenceEquals(hi, node.High)
            ? node : node with { Operand = o, Low = lo, High = hi };
    }

    public virtual ISqlNode VisitInList(InListExpr node)
    {
        var o = VisitExpr(node.Operand);
        var items = VisitExprList(node.Items)!;
        return ReferenceEquals(o, node.Operand) && ReferenceEquals(items, node.Items) ? node : node with { Operand = o, Items = items };
    }

    public virtual ISqlNode VisitInSelect(InSelectExpr node)
    {
        var o = VisitExpr(node.Operand);
        var s = (SelectStmt)VisitStmt(node.Select);
        return ReferenceEquals(o, node.Operand) && ReferenceEquals(s, node.Select) ? node : node with { Operand = o, Select = s };
    }

    public virtual ISqlNode VisitInTable(InTableExpr node)
    {
        var o = VisitExpr(node.Operand);
        return ReferenceEquals(o, node.Operand) ? node : node with { Operand = o };
    }

    public virtual ISqlNode VisitLike(LikeExpr node)
    {
        var o = VisitExpr(node.Operand);
        var p = VisitExpr(node.Pattern);
        var e = VisitExprOrNull(node.Escape);
        return ReferenceEquals(o, node.Operand) && ReferenceEquals(p, node.Pattern) && ReferenceEquals(e, node.Escape)
            ? node : node with { Operand = o, Pattern = p, Escape = e };
    }

    public virtual ISqlNode VisitIsNull(IsNullExpr node)
    {
        var o = VisitExpr(node.Operand);
        return ReferenceEquals(o, node.Operand) ? node : node with { Operand = o };
    }

    public virtual ISqlNode VisitCase(CaseExpr node)
    {
        var op = VisitExprOrNull(node.Operand);
        List<CaseWhen>? whens = null;
        for (int i = 0; i < node.Whens.Count; i++)
        {
            var w = node.Whens[i];
            var we = VisitExpr(w.WhenExpr);
            var te = VisitExpr(w.ThenExpr);
            if (whens is not null) whens.Add(ReferenceEquals(we, w.WhenExpr) && ReferenceEquals(te, w.ThenExpr) ? w : new CaseWhen(we, te));
            else if (!ReferenceEquals(we, w.WhenExpr) || !ReferenceEquals(te, w.ThenExpr))
            {
                whens = new List<CaseWhen>(node.Whens.Count);
                for (int j = 0; j < i; j++) whens.Add(node.Whens[j]);
                whens.Add(new CaseWhen(we, te));
            }
        }
        var els = VisitExprOrNull(node.ElseExpr);
        var newWhens = whens ?? node.Whens;
        return ReferenceEquals(op, node.Operand) && ReferenceEquals(newWhens, node.Whens) && ReferenceEquals(els, node.ElseExpr)
            ? node : node with { Operand = op, Whens = newWhens, ElseExpr = els };
    }

    public virtual ISqlNode VisitCast(CastExpr node)
    {
        var o = VisitExpr(node.Operand);
        return ReferenceEquals(o, node.Operand) ? node : node with { Operand = o };
    }

    public virtual ISqlNode VisitCollate(CollateExpr node)
    {
        var o = VisitExpr(node.Operand);
        return ReferenceEquals(o, node.Operand) ? node : node with { Operand = o };
    }

    public virtual ISqlNode VisitFunctionCall(FunctionCallExpr node)
    {
        var args = VisitExprList(node.Arguments)!;
        var over = node.Over is null ? null : VisitWindowSpec(node.Over);
        return ReferenceEquals(args, node.Arguments) && ReferenceEquals(over, node.Over) ? node : node with { Arguments = args, Over = over };
    }

    public virtual ISqlNode VisitExists(ExistsExpr node)
    {
        var s = (SelectStmt)VisitStmt(node.Select);
        return ReferenceEquals(s, node.Select) ? node : node with { Select = s };
    }

    public virtual ISqlNode VisitSubquery(SubqueryExpr node)
    {
        var s = (SelectStmt)VisitStmt(node.Select);
        return ReferenceEquals(s, node.Select) ? node : node with { Select = s };
    }

    public virtual ISqlNode VisitRaise(RaiseExpr node) => node;

    public virtual ISqlNode VisitSelectCore(SelectCore node)
    {
        var cols = VisitResultColumns(node.Columns);
        var from = VisitTableSource(node.From);
        var where = VisitExprOrNull(node.Where);
        var groupBy = VisitExprList(node.GroupBy);
        var having = VisitExprOrNull(node.Having);
        var windows = VisitNamedWindows(node.Windows);
        var values = VisitValues(node.Values);
        if (ReferenceEquals(cols, node.Columns) && ReferenceEquals(from, node.From) && ReferenceEquals(where, node.Where)
            && ReferenceEquals(groupBy, node.GroupBy) && ReferenceEquals(having, node.Having)
            && ReferenceEquals(windows, node.Windows) && ReferenceEquals(values, node.Values))
            return node;
        return node with { Columns = cols, From = from, Where = where, GroupBy = groupBy, Having = having, Windows = windows, Values = values };
    }

    public virtual ISqlNode VisitSelectStmt(SelectStmt node)
    {
        var with = VisitWith(node.With);
        var core = (SelectCore)VisitSelectCore(node.Core);
        var compounds = VisitCompounds(node.Compounds);
        var orderBy = VisitOrderBy(node.OrderBy);
        var limit = VisitExprOrNull(node.Limit);
        var offset = VisitExprOrNull(node.Offset);
        if (ReferenceEquals(with, node.With) && ReferenceEquals(core, node.Core) && ReferenceEquals(compounds, node.Compounds)
            && ReferenceEquals(orderBy, node.OrderBy) && ReferenceEquals(limit, node.Limit) && ReferenceEquals(offset, node.Offset))
            return node;
        return node with { With = with, Core = core, Compounds = compounds, OrderBy = orderBy, Limit = limit, Offset = offset };
    }

    public virtual ISqlNode VisitInsertStmt(InsertStmt node)
    {
        var with = VisitWith(node.With);
        var select = node.Select is null ? null : (SelectStmt)VisitStmt(node.Select);
        var values = VisitValues(node.Values);
        var upsert = VisitUpsert(node.Upsert);
        var returning = VisitResultColumns(node.Returning);
        if (ReferenceEquals(with, node.With) && ReferenceEquals(select, node.Select) && ReferenceEquals(values, node.Values)
            && ReferenceEquals(upsert, node.Upsert) && ReferenceEquals(returning, node.Returning))
            return node;
        return node with { With = with, Select = select, Values = values, Upsert = upsert, Returning = returning };
    }

    public virtual ISqlNode VisitUpdateStmt(UpdateStmt node)
    {
        var with = VisitWith(node.With);
        var assignments = VisitAssignments(node.Assignments)!;
        var from = VisitTableSource(node.From);
        var where = VisitExprOrNull(node.Where);
        var returning = VisitResultColumns(node.Returning);
        if (ReferenceEquals(with, node.With) && ReferenceEquals(assignments, node.Assignments) && ReferenceEquals(from, node.From)
            && ReferenceEquals(where, node.Where) && ReferenceEquals(returning, node.Returning))
            return node;
        return node with { With = with, Assignments = assignments, From = from, Where = where, Returning = returning };
    }

    public virtual ISqlNode VisitDeleteStmt(DeleteStmt node)
    {
        var with = VisitWith(node.With);
        var where = VisitExprOrNull(node.Where);
        var returning = VisitResultColumns(node.Returning);
        if (ReferenceEquals(with, node.With) && ReferenceEquals(where, node.Where) && ReferenceEquals(returning, node.Returning))
            return node;
        return node with { With = with, Where = where, Returning = returning };
    }

    public virtual ISqlNode VisitCreateTableStmt(CreateTableStmt node)
    {
        var cols = VisitColumnDefs(node.Columns);
        var constraints = VisitTableConstraints(node.Constraints);
        var asSelect = node.AsSelect is null ? null : (SelectStmt)VisitStmt(node.AsSelect);
        if (ReferenceEquals(cols, node.Columns) && ReferenceEquals(constraints, node.Constraints) && ReferenceEquals(asSelect, node.AsSelect))
            return node;
        return node with { Columns = cols, Constraints = constraints, AsSelect = asSelect };
    }

    public virtual ISqlNode VisitCreateIndexStmt(CreateIndexStmt node)
    {
        var cols = VisitIndexedColumns(node.Columns)!;
        var where = VisitExprOrNull(node.Where);
        if (ReferenceEquals(cols, node.Columns) && ReferenceEquals(where, node.Where)) return node;
        return node with { Columns = cols, Where = where };
    }

    public virtual ISqlNode VisitCreateViewStmt(CreateViewStmt node)
    {
        var sel = (SelectStmt)VisitStmt(node.Select);
        return ReferenceEquals(sel, node.Select) ? node : node with { Select = sel };
    }

    public virtual ISqlNode VisitDropStmt(DropStmt node) => node;

    public virtual ISqlNode VisitAlterTableStmt(AlterTableStmt node)
    {
        if (node.Action is AddColumnAction add)
        {
            var col = VisitColumnDef(add.Column);
            return ReferenceEquals(col, add.Column) ? node : node with { Action = new AddColumnAction(col) };
        }
        return node;
    }

    public virtual ISqlNode VisitBeginStmt(BeginStmt node) => node;
    public virtual ISqlNode VisitCommitStmt(CommitStmt node) => node;
    public virtual ISqlNode VisitRollbackStmt(RollbackStmt node) => node;
    public virtual ISqlNode VisitSavepointStmt(SavepointStmt node) => node;
    public virtual ISqlNode VisitReleaseStmt(ReleaseStmt node) => node;

    public virtual ISqlNode VisitPragmaStmt(PragmaStmt node)
    {
        if (node.Value is PragmaAssignValue a)
        {
            var v = VisitExpr(a.Value);
            return ReferenceEquals(v, a.Value) ? node : node with { Value = new PragmaAssignValue(v) };
        }
        if (node.Value is PragmaCallValue c)
        {
            var v = VisitExpr(c.Value);
            return ReferenceEquals(v, c.Value) ? node : node with { Value = new PragmaCallValue(v) };
        }
        return node;
    }

    public virtual ISqlNode VisitExplainStmt(ExplainStmt node)
    {
        var inner = VisitStmt(node.Inner);
        return ReferenceEquals(inner, node.Inner) ? node : node with { Inner = inner };
    }

    protected virtual WithClause? VisitWith(WithClause? with)
    {
        if (with is null) return null;
        List<Cte>? copy = null;
        for (int i = 0; i < with.Ctes.Count; i++)
        {
            var c = with.Ctes[i];
            var sel = (SelectCore)VisitSelectCore(c.Select);
            if (copy is not null) copy.Add(ReferenceEquals(sel, c.Select) ? c : c with { Select = sel });
            else if (!ReferenceEquals(sel, c.Select))
            {
                copy = new List<Cte>(with.Ctes.Count);
                for (int j = 0; j < i; j++) copy.Add(with.Ctes[j]);
                copy.Add(c with { Select = sel });
            }
        }
        return copy is null ? with : with with { Ctes = copy };
    }

    protected virtual IReadOnlyList<CompoundBranch> VisitCompounds(IReadOnlyList<CompoundBranch> branches)
    {
        List<CompoundBranch>? copy = null;
        for (int i = 0; i < branches.Count; i++)
        {
            var b = branches[i];
            var core = (SelectCore)VisitSelectCore(b.Core);
            if (copy is not null) copy.Add(ReferenceEquals(core, b.Core) ? b : b with { Core = core });
            else if (!ReferenceEquals(core, b.Core))
            {
                copy = new List<CompoundBranch>(branches.Count);
                for (int j = 0; j < i; j++) copy.Add(branches[j]);
                copy.Add(b with { Core = core });
            }
        }
        return copy ?? branches;
    }

    protected virtual IReadOnlyList<OrderingTerm>? VisitOrderBy(IReadOnlyList<OrderingTerm>? terms)
    {
        if (terms is null) return null;
        List<OrderingTerm>? copy = null;
        for (int i = 0; i < terms.Count; i++)
        {
            var t = terms[i];
            var e = VisitExpr(t.Expr);
            if (copy is not null) copy.Add(ReferenceEquals(e, t.Expr) ? t : t with { Expr = e });
            else if (!ReferenceEquals(e, t.Expr))
            {
                copy = new List<OrderingTerm>(terms.Count);
                for (int j = 0; j < i; j++) copy.Add(terms[j]);
                copy.Add(t with { Expr = e });
            }
        }
        return copy ?? terms;
    }

    protected virtual IReadOnlyList<ResultColumn>? VisitResultColumns(IReadOnlyList<ResultColumn>? cols)
    {
        if (cols is null) return null;
        List<ResultColumn>? copy = null;
        for (int i = 0; i < cols.Count; i++)
        {
            var c = cols[i];
            ResultColumn nc = c switch
            {
                ExprResultColumn e => ReferenceEquals(VisitExpr(e.Expr), e.Expr) ? e : e with { Expr = VisitExpr(e.Expr) },
                _ => c,
            };
            // avoid double eval
            if (c is ExprResultColumn er)
            {
                var ne = VisitExpr(er.Expr);
                nc = ReferenceEquals(ne, er.Expr) ? er : er with { Expr = ne };
            }
            if (copy is not null) copy.Add(nc);
            else if (!ReferenceEquals(nc, c))
            {
                copy = new List<ResultColumn>(cols.Count);
                for (int j = 0; j < i; j++) copy.Add(cols[j]);
                copy.Add(nc);
            }
        }
        return copy ?? cols;
    }

    protected virtual TableSource? VisitTableSource(TableSource? source)
    {
        if (source is null) return null;
        return source switch
        {
            TableRef => source,
            SubqueryTableSource s => VisitSubqueryTableSource(s),
            TableFunctionSource f => VisitTableFunctionSource(f),
            ParenTableSource p => VisitParenTableSource(p),
            JoinTableSource j => VisitJoinTableSource(j),
            _ => source,
        };
    }

    protected virtual TableSource VisitSubqueryTableSource(SubqueryTableSource s)
    {
        var sel = (SelectStmt)VisitStmt(s.Select);
        return ReferenceEquals(sel, s.Select) ? s : s with { Select = sel };
    }

    protected virtual TableSource VisitTableFunctionSource(TableFunctionSource f)
    {
        var args = VisitExprList(f.Args)!;
        return ReferenceEquals(args, f.Args) ? f : f with { Args = args };
    }

    protected virtual TableSource VisitParenTableSource(ParenTableSource p)
    {
        var inner = VisitTableSource(p.Inner)!;
        return ReferenceEquals(inner, p.Inner) ? p : p with { Inner = inner };
    }

    protected virtual TableSource VisitJoinTableSource(JoinTableSource j)
    {
        var left = VisitTableSource(j.Left)!;
        var right = VisitTableSource(j.Right)!;
        var constraint = VisitJoinConstraint(j.Constraint);
        if (ReferenceEquals(left, j.Left) && ReferenceEquals(right, j.Right) && ReferenceEquals(constraint, j.Constraint)) return j;
        return j with { Left = left, Right = right, Constraint = constraint };
    }

    protected virtual JoinConstraint? VisitJoinConstraint(JoinConstraint? c)
    {
        if (c is OnConstraint on)
        {
            var e = VisitExpr(on.Expr);
            return ReferenceEquals(e, on.Expr) ? c : new OnConstraint(e);
        }
        return c;
    }

    protected virtual ValuesClause? VisitValues(ValuesClause? values)
    {
        if (values is null) return null;
        List<IReadOnlyList<Expr>>? copy = null;
        for (int i = 0; i < values.Rows.Count; i++)
        {
            var row = values.Rows[i];
            var nr = VisitExprList(row)!;
            if (copy is not null) copy.Add(nr);
            else if (!ReferenceEquals(nr, row))
            {
                copy = new List<IReadOnlyList<Expr>>(values.Rows.Count);
                for (int j = 0; j < i; j++) copy.Add(values.Rows[j]);
                copy.Add(nr);
            }
        }
        return copy is null ? values : new ValuesClause(copy);
    }

    protected virtual IReadOnlyList<NamedWindow>? VisitNamedWindows(IReadOnlyList<NamedWindow>? windows)
    {
        if (windows is null) return null;
        List<NamedWindow>? copy = null;
        for (int i = 0; i < windows.Count; i++)
        {
            var w = windows[i];
            var def = VisitWindowDef(w.Def);
            if (copy is not null) copy.Add(ReferenceEquals(def, w.Def) ? w : w with { Def = def });
            else if (!ReferenceEquals(def, w.Def))
            {
                copy = new List<NamedWindow>(windows.Count);
                for (int j = 0; j < i; j++) copy.Add(windows[j]);
                copy.Add(w with { Def = def });
            }
        }
        return copy ?? windows;
    }

    protected virtual WindowSpec VisitWindowSpec(WindowSpec spec)
    {
        var pb = VisitExprList(spec.PartitionBy);
        var ob = VisitOrderBy(spec.OrderBy);
        var frame = VisitFrameSpec(spec.Frame);
        if (ReferenceEquals(pb, spec.PartitionBy) && ReferenceEquals(ob, spec.OrderBy) && ReferenceEquals(frame, spec.Frame)) return spec;
        return spec with { PartitionBy = pb, OrderBy = ob, Frame = frame };
    }

    protected virtual WindowDef VisitWindowDef(WindowDef def)
    {
        var pb = VisitExprList(def.PartitionBy);
        var ob = VisitOrderBy(def.OrderBy);
        var frame = VisitFrameSpec(def.Frame);
        if (ReferenceEquals(pb, def.PartitionBy) && ReferenceEquals(ob, def.OrderBy) && ReferenceEquals(frame, def.Frame)) return def;
        return def with { PartitionBy = pb, OrderBy = ob, Frame = frame };
    }

    protected virtual FrameSpec? VisitFrameSpec(FrameSpec? frame)
    {
        if (frame is null) return null;
        var start = VisitFrameBound(frame.Start);
        var end = frame.End is null ? null : VisitFrameBound(frame.End);
        if (ReferenceEquals(start, frame.Start) && ReferenceEquals(end, frame.End)) return frame;
        return frame with { Start = start, End = end };
    }

    protected virtual FrameBound VisitFrameBound(FrameBound bound)
    {
        if (bound is ExprBound eb)
        {
            var e = VisitExpr(eb.Expr);
            return ReferenceEquals(e, eb.Expr) ? bound : eb with { Expr = e };
        }
        return bound;
    }

    protected virtual UpsertClause? VisitUpsert(UpsertClause? upsert)
    {
        if (upsert is null) return null;
        var targetCols = VisitIndexedColumns(upsert.TargetColumns);
        var where = VisitExprOrNull(upsert.TargetWhere);
        var action = upsert.Action;
        if (action is UpsertDoUpdate upd)
        {
            var assigns = VisitAssignments(upd.Assignments)!;
            var uw = VisitExprOrNull(upd.Where);
            if (!ReferenceEquals(assigns, upd.Assignments) || !ReferenceEquals(uw, upd.Where))
                action = new UpsertDoUpdate(assigns, uw);
        }
        if (ReferenceEquals(targetCols, upsert.TargetColumns) && ReferenceEquals(where, upsert.TargetWhere) && ReferenceEquals(action, upsert.Action))
            return upsert;
        return upsert with { TargetColumns = targetCols, TargetWhere = where, Action = action };
    }

    protected virtual IReadOnlyList<Assignment>? VisitAssignments(IReadOnlyList<Assignment>? assigns)
    {
        if (assigns is null) return null;
        List<Assignment>? copy = null;
        for (int i = 0; i < assigns.Count; i++)
        {
            var a = assigns[i];
            var e = VisitExpr(a.Expr);
            if (copy is not null) copy.Add(ReferenceEquals(e, a.Expr) ? a : a with { Expr = e });
            else if (!ReferenceEquals(e, a.Expr))
            {
                copy = new List<Assignment>(assigns.Count);
                for (int j = 0; j < i; j++) copy.Add(assigns[j]);
                copy.Add(a with { Expr = e });
            }
        }
        return copy ?? assigns;
    }

    protected virtual IReadOnlyList<ColumnDef>? VisitColumnDefs(IReadOnlyList<ColumnDef>? cols)
    {
        if (cols is null) return null;
        List<ColumnDef>? copy = null;
        for (int i = 0; i < cols.Count; i++)
        {
            var c = cols[i];
            var nc = VisitColumnDef(c);
            if (copy is not null) copy.Add(nc);
            else if (!ReferenceEquals(nc, c))
            {
                copy = new List<ColumnDef>(cols.Count);
                for (int j = 0; j < i; j++) copy.Add(cols[j]);
                copy.Add(nc);
            }
        }
        return copy ?? cols;
    }

    protected virtual ColumnDef VisitColumnDef(ColumnDef col)
    {
        List<ColumnConstraint>? copy = null;
        for (int i = 0; i < col.Constraints.Count; i++)
        {
            var c = col.Constraints[i];
            var nc = VisitColumnConstraint(c);
            if (copy is not null) copy.Add(nc);
            else if (!ReferenceEquals(nc, c))
            {
                copy = new List<ColumnConstraint>(col.Constraints.Count);
                for (int j = 0; j < i; j++) copy.Add(col.Constraints[j]);
                copy.Add(nc);
            }
        }
        return copy is null ? col : col with { Constraints = copy };
    }

    protected virtual ColumnConstraint VisitColumnConstraint(ColumnConstraint c)
    {
        return c switch
        {
            CheckColumnConstraint ck => ReferenceEquals(VisitExpr(ck.Expr), ck.Expr) ? c : ck with { Expr = VisitExpr(ck.Expr) },
            DefaultColumnConstraint d => ReferenceEquals(VisitExpr(d.Expr), d.Expr) ? c : d with { Expr = VisitExpr(d.Expr) },
            GeneratedColumnConstraint g => ReferenceEquals(VisitExpr(g.Expr), g.Expr) ? c : g with { Expr = VisitExpr(g.Expr) },
            _ => c,
        };
    }

    protected virtual IReadOnlyList<TableConstraint>? VisitTableConstraints(IReadOnlyList<TableConstraint>? constraints)
    {
        if (constraints is null) return null;
        List<TableConstraint>? copy = null;
        for (int i = 0; i < constraints.Count; i++)
        {
            var c = constraints[i];
            var nc = VisitTableConstraint(c);
            if (copy is not null) copy.Add(nc);
            else if (!ReferenceEquals(nc, c))
            {
                copy = new List<TableConstraint>(constraints.Count);
                for (int j = 0; j < i; j++) copy.Add(constraints[j]);
                copy.Add(nc);
            }
        }
        return copy ?? constraints;
    }

    protected virtual TableConstraint VisitTableConstraint(TableConstraint c)
    {
        return c switch
        {
            PrimaryKeyTableConstraint pk => VisitPkTable(pk),
            UniqueTableConstraint uq => VisitUqTable(uq),
            CheckTableConstraint ck => ReferenceEquals(VisitExpr(ck.Expr), ck.Expr) ? c : ck with { Expr = VisitExpr(ck.Expr) },
            _ => c,
        };
    }

    private TableConstraint VisitPkTable(PrimaryKeyTableConstraint pk)
    {
        var cols = VisitIndexedColumns(pk.Columns)!;
        return ReferenceEquals(cols, pk.Columns) ? pk : pk with { Columns = cols };
    }

    private TableConstraint VisitUqTable(UniqueTableConstraint uq)
    {
        var cols = VisitIndexedColumns(uq.Columns)!;
        return ReferenceEquals(cols, uq.Columns) ? uq : uq with { Columns = cols };
    }

    protected virtual IReadOnlyList<IndexedColumn>? VisitIndexedColumns(IReadOnlyList<IndexedColumn>? cols)
    {
        if (cols is null) return null;
        List<IndexedColumn>? copy = null;
        for (int i = 0; i < cols.Count; i++)
        {
            var c = cols[i];
            var e = VisitExpr(c.Expr);
            if (copy is not null) copy.Add(ReferenceEquals(e, c.Expr) ? c : c with { Expr = e });
            else if (!ReferenceEquals(e, c.Expr))
            {
                copy = new List<IndexedColumn>(cols.Count);
                for (int j = 0; j < i; j++) copy.Add(cols[j]);
                copy.Add(c with { Expr = e });
            }
        }
        return copy ?? cols;
    }
}
