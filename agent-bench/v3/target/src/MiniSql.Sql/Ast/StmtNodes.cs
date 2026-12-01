namespace MiniSql.Sql.Ast;

/// <summary>Qualified object name: schema.name or just name.</summary>
public sealed record QualifiedName(string? Schema, string Name)
{
    public override string ToString() => Schema is null ? Name : $"{Schema}.{Name}";
}

/// <summary>Common table expression: name [(cols)] AS (select) [MATERIALIZED|NOT MATERIALIZED].</summary>
public sealed record Cte(string Name, IReadOnlyList<string>? Columns, SelectCore Select, CteMaterialization Materialization);

/// <summary>CTE materialization hint.</summary>
public enum CteMaterialization
{
    Default,
    Materialized,
    NotMaterialized,
}

/// <summary>WITH clause.</summary>
public sealed record WithClause(bool Recursive, IReadOnlyList<Cte> Ctes);

/// <summary>ORDER BY item.</summary>
public sealed record OrderingTerm(Expr Expr, SortOrder Order, NullsOrder Nulls);

/// <summary>Sort direction.</summary>
public enum SortOrder
{
    Asc,
    Desc,
}

/// <summary>NULLS FIRST/LAST ordering.</summary>
public enum NullsOrder
{
    Default,
    First,
    Last,
}

/// <summary>Result column in a SELECT list.</summary>
public abstract record ResultColumn;

/// <summary>expr [AS alias].</summary>
public sealed record ExprResultColumn(Expr Expr, string? Alias) : ResultColumn;

/// <summary>* or table.*</summary>
public sealed record StarResultColumn(string? Table) : ResultColumn;

/// <summary>Table source in FROM clause.</summary>
public abstract record TableSource;

/// <summary>Named table, optionally schema-qualified, optionally aliased, optionally indexed.</summary>
public sealed record TableRef(QualifiedName Name, string? Alias, IndexHint? IndexHint) : TableSource;

/// <summary>Subquery in FROM, optionally aliased with column aliases.</summary>
public sealed record SubqueryTableSource(SelectStmt Select, string? Alias, IReadOnlyList<string>? ColumnAliases) : TableSource;

/// <summary>Table-valued function in FROM.</summary>
public sealed record TableFunctionSource(string Name, IReadOnlyList<Expr> Args, string? Alias) : TableSource;

/// <summary>Parenthesized join or table source group.</summary>
public sealed record ParenTableSource(TableSource Inner) : TableSource;

/// <summary>Join of two table sources.</summary>
public sealed record JoinTableSource(TableSource Left, JoinOperator Op, TableSource Right, JoinConstraint? Constraint) : TableSource;

/// <summary>Join operator.</summary>
public enum JoinOperator
{
    Inner,
    Left,
    Right,
    Full,
    Cross,
    NaturalInner,
    NaturalLeft,
    NaturalRight,
    NaturalFull,
    NaturalCross,
}

/// <summary>Join constraint (ON or USING).</summary>
public abstract record JoinConstraint;

/// <summary>ON expr.</summary>
public sealed record OnConstraint(Expr Expr) : JoinConstraint;

/// <summary>USING (cols).</summary>
public sealed record UsingConstraint(IReadOnlyList<string> Columns) : JoinConstraint;

/// <summary>INDEXED BY name / NOT INDEXED hint.</summary>
public sealed record IndexHint(string? IndexName, bool NotIndexed);

/// <summary>SELECT core (single select, no compound operator at this level).</summary>
public sealed record SelectCore : ISqlNode
{
    public SourceSpan Span { get; init; }
    public bool Distinct { get; init; }
    public bool All { get; init; }
    public IReadOnlyList<ResultColumn> Columns { get; init; } = Array.Empty<ResultColumn>();
    public TableSource? From { get; init; }
    public Expr? Where { get; init; }
    public IReadOnlyList<Expr>? GroupBy { get; init; }
    public Expr? Having { get; init; }
    public IReadOnlyList<NamedWindow>? Windows { get; init; }
    public ValuesClause? Values { get; init; }

    public T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitSelectCore(this);
}

/// <summary>VALUES (...), (...).</summary>
public sealed record ValuesClause(IReadOnlyList<IReadOnlyList<Expr>> Rows);

/// <summary>Named window definition in WINDOW clause.</summary>
public sealed record NamedWindow(string Name, WindowDef Def);

/// <summary>Window definition details.</summary>
public sealed record WindowDef(string? BaseName, IReadOnlyList<Expr>? PartitionBy, IReadOnlyList<OrderingTerm>? OrderBy, FrameSpec? Frame);

/// <summary>Window frame spec.</summary>
public sealed record FrameSpec(FrameType Type, FrameBound Start, FrameBound? End, FrameExclude? Exclude);

/// <summary>Frame type.</summary>
public enum FrameType
{
    Rows,
    Range,
    Groups,
}

/// <summary>Frame exclude.</summary>
public enum FrameExclude
{
    NoOthers,
    CurrentRow,
    Group,
    Ties,
}

/// <summary>Frame bound.</summary>
public abstract record FrameBound;

/// <summary>UNBOUNDED PRECEDING/FOLLOWING.</summary>
public sealed record UnboundedBound(bool Preceding) : FrameBound;

/// <summary>CURRENT ROW.</summary>
public sealed record CurrentRowBound : FrameBound;

/// <summary>expr PRECEDING/FOLLOWING.</summary>
public sealed record ExprBound(Expr Expr, bool Preceding) : FrameBound;

/// <summary>Window spec used in OVER(...).</summary>
public sealed record WindowSpec(string? Name, IReadOnlyList<Expr>? PartitionBy, IReadOnlyList<OrderingTerm>? OrderBy, FrameSpec? Frame);

/// <summary>Compound SELECT operator.</summary>
public enum CompoundOp
{
    Union,
    UnionAll,
    Intersect,
    Except,
}

/// <summary>Compound branch: op + core.</summary>
public sealed record CompoundBranch(CompoundOp Op, SelectCore Core);

/// <summary>Full SELECT statement with CTE, compounds, ORDER BY, LIMIT/OFFSET.</summary>
public sealed record SelectStmt : Stmt
{
    public WithClause? With { get; init; }
    public SelectCore Core { get; init; } = default!;
    public IReadOnlyList<CompoundBranch> Compounds { get; init; } = Array.Empty<CompoundBranch>();
    public IReadOnlyList<OrderingTerm>? OrderBy { get; init; }
    public Expr? Limit { get; init; }
    public Expr? Offset { get; init; }
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitSelectStmt(this);
}

/// <summary>INSERT statement.</summary>
public sealed record InsertStmt : Stmt
{
    public WithClause? With { get; init; }
    public InsertVerb Verb { get; init; }
    public QualifiedName Table { get; init; } = default!;
    public string? Alias { get; init; }
    public IReadOnlyList<string>? Columns { get; init; }
    public SelectStmt? Select { get; init; }
    public ValuesClause? Values { get; init; }
    public bool DefaultValues { get; init; }
    public UpsertClause? Upsert { get; init; }
    public IReadOnlyList<ResultColumn>? Returning { get; init; }
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitInsertStmt(this);
}

/// <summary>INSERT verb.</summary>
public enum InsertVerb
{
    Insert,
    Replace,
    InsertOrReplace,
    InsertOrRollback,
    InsertOrAbort,
    InsertOrFail,
    InsertOrIgnore,
}

/// <summary>ON CONFLICT upsert clause.</summary>
public sealed record UpsertClause(IReadOnlyList<IndexedColumn>? TargetColumns, Expr? TargetWhere, UpsertAction Action);

/// <summary>Indexed column in ON CONFLICT target or index definition.</summary>
public sealed record IndexedColumn(Expr Expr, string? Collation, SortOrder Order);

/// <summary>Upsert action.</summary>
public abstract record UpsertAction;

/// <summary>DO NOTHING.</summary>
public sealed record UpsertDoNothing : UpsertAction;

/// <summary>DO UPDATE SET ... [WHERE ...]</summary>
public sealed record UpsertDoUpdate(IReadOnlyList<Assignment> Assignments, Expr? Where) : UpsertAction;

/// <summary>column = expr assignment.</summary>
public sealed record Assignment(IReadOnlyList<string> ColumnNames, Expr Expr);

/// <summary>UPDATE statement.</summary>
public sealed record UpdateStmt : Stmt
{
    public WithClause? With { get; init; }
    public UpdateVerb Verb { get; init; }
    public QualifiedTableName Table { get; init; } = default!;
    public IReadOnlyList<Assignment> Assignments { get; init; } = Array.Empty<Assignment>();
    public TableSource? From { get; init; }
    public Expr? Where { get; init; }
    public IReadOnlyList<ResultColumn>? Returning { get; init; }
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitUpdateStmt(this);
}

/// <summary>UPDATE verb with conflict resolution.</summary>
public enum UpdateVerb
{
    Update,
    UpdateOrRollback,
    UpdateOrAbort,
    UpdateOrReplace,
    UpdateOrFail,
    UpdateOrIgnore,
}

/// <summary>Qualified table name with optional alias and index hint.</summary>
public sealed record QualifiedTableName(QualifiedName Name, string? Alias, IndexHint? IndexHint);

/// <summary>DELETE statement.</summary>
public sealed record DeleteStmt : Stmt
{
    public WithClause? With { get; init; }
    public QualifiedTableName Table { get; init; } = default!;
    public Expr? Where { get; init; }
    public IReadOnlyList<ResultColumn>? Returning { get; init; }
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitDeleteStmt(this);
}

/// <summary>CREATE TABLE statement.</summary>
public sealed record CreateTableStmt : Stmt
{
    public bool Temporary { get; init; }
    public bool IfNotExists { get; init; }
    public QualifiedName Name { get; init; } = default!;
    public IReadOnlyList<ColumnDef>? Columns { get; init; }
    public IReadOnlyList<TableConstraint>? Constraints { get; init; }
    public SelectStmt? AsSelect { get; init; }
    public bool WithoutRowId { get; init; }
    public bool Strict { get; init; }
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitCreateTableStmt(this);
}

/// <summary>Column definition in CREATE TABLE.</summary>
public sealed record ColumnDef(string Name, TypeName? TypeName, IReadOnlyList<ColumnConstraint> Constraints);

/// <summary>Column constraint base.</summary>
public abstract record ColumnConstraint(string? Name);

/// <summary>PRIMARY KEY column constraint.</summary>
public sealed record PrimaryKeyColumnConstraint(string? Name, SortOrder Order, ConflictAction Conflict, bool AutoIncrement) : ColumnConstraint(Name);

/// <summary>NOT NULL column constraint.</summary>
public sealed record NotNullColumnConstraint(string? Name, ConflictAction Conflict) : ColumnConstraint(Name);

/// <summary>UNIQUE column constraint.</summary>
public sealed record UniqueColumnConstraint(string? Name, ConflictAction Conflict) : ColumnConstraint(Name);

/// <summary>CHECK column constraint.</summary>
public sealed record CheckColumnConstraint(string? Name, Expr Expr) : ColumnConstraint(Name);

/// <summary>DEFAULT column constraint.</summary>
public sealed record DefaultColumnConstraint(string? Name, Expr Expr) : ColumnConstraint(Name);

/// <summary>COLLATE column constraint.</summary>
public sealed record CollateColumnConstraint(string? Name, string Collation) : ColumnConstraint(Name);

/// <summary>REFERENCES column constraint (foreign key).</summary>
public sealed record ForeignKeyColumnConstraint(string? Name, ForeignKeyClause Clause) : ColumnConstraint(Name);

/// <summary>GENERATED ALWAYS AS column constraint.</summary>
public sealed record GeneratedColumnConstraint(string? Name, Expr Expr, GeneratedStorage Storage) : ColumnConstraint(Name);

/// <summary>Generated column storage.</summary>
public enum GeneratedStorage
{
    Virtual,
    Stored,
}

/// <summary>Table constraint base.</summary>
public abstract record TableConstraint(string? Name);

/// <summary>PRIMARY KEY table constraint.</summary>
public sealed record PrimaryKeyTableConstraint(string? Name, IReadOnlyList<IndexedColumn> Columns, ConflictAction Conflict) : TableConstraint(Name);

/// <summary>UNIQUE table constraint.</summary>
public sealed record UniqueTableConstraint(string? Name, IReadOnlyList<IndexedColumn> Columns, ConflictAction Conflict) : TableConstraint(Name);

/// <summary>CHECK table constraint.</summary>
public sealed record CheckTableConstraint(string? Name, Expr Expr) : TableConstraint(Name);

/// <summary>FOREIGN KEY table constraint.</summary>
public sealed record ForeignKeyTableConstraint(string? Name, IReadOnlyList<string> Columns, ForeignKeyClause Clause) : TableConstraint(Name);

/// <summary>Foreign key clause details.</summary>
public sealed record ForeignKeyClause(string ForeignTable, IReadOnlyList<string>? ForeignColumns, IReadOnlyList<ForeignKeyAction> Actions, ForeignKeyMatch? Match, ForeignKeyDeferrable? Deferrable);

/// <summary>ON DELETE/UPDATE action.</summary>
public sealed record ForeignKeyAction(ForeignKeyTrigger Trigger, ForeignKeyActionType Action);

/// <summary>FK trigger.</summary>
public enum ForeignKeyTrigger
{
    OnDelete,
    OnUpdate,
}

/// <summary>FK action type.</summary>
public enum ForeignKeyActionType
{
    SetNull,
    SetDefault,
    Cascade,
    Restrict,
    NoAction,
}

/// <summary>MATCH type.</summary>
public enum ForeignKeyMatch
{
    Simple,
    Full,
    Partial,
}

/// <summary>Deferrable mode.</summary>
public sealed record ForeignKeyDeferrable(bool NotDeferrable, bool? InitiallyDeferred);

/// <summary>Conflict resolution action.</summary>
public enum ConflictAction
{
    Default,
    Rollback,
    Abort,
    Fail,
    Ignore,
    Replace,
}

/// <summary>CREATE INDEX statement.</summary>
public sealed record CreateIndexStmt : Stmt
{
    public bool Unique { get; init; }
    public bool IfNotExists { get; init; }
    public QualifiedName Name { get; init; } = default!;
    public QualifiedName Table { get; init; } = default!;
    public IReadOnlyList<IndexedColumn> Columns { get; init; } = Array.Empty<IndexedColumn>();
    public Expr? Where { get; init; }
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitCreateIndexStmt(this);
}

/// <summary>CREATE VIEW statement.</summary>
public sealed record CreateViewStmt : Stmt
{
    public bool Temporary { get; init; }
    public bool IfNotExists { get; init; }
    public QualifiedName Name { get; init; } = default!;
    public IReadOnlyList<string>? ColumnNames { get; init; }
    public SelectStmt Select { get; init; } = default!;
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitCreateViewStmt(this);
}

/// <summary>DROP statement (TABLE/INDEX/VIEW).</summary>
public sealed record DropStmt : Stmt
{
    public DropObjectKind Kind { get; init; }
    public bool IfExists { get; init; }
    public QualifiedName Name { get; init; } = default!;
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitDropStmt(this);
}

/// <summary>Object kind for DROP.</summary>
public enum DropObjectKind
{
    Table,
    View,
    Index,
    Trigger,
}

/// <summary>ALTER TABLE statement.</summary>
public sealed record AlterTableStmt : Stmt
{
    public QualifiedName Name { get; init; } = default!;
    public AlterTableAction Action { get; init; } = default!;
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitAlterTableStmt(this);
}

/// <summary>ALTER TABLE action base.</summary>
public abstract record AlterTableAction;

/// <summary>RENAME TO.</summary>
public sealed record RenameTableAction(string NewName) : AlterTableAction;

/// <summary>RENAME COLUMN old TO new.</summary>
public sealed record RenameColumnAction(string OldName, string NewName) : AlterTableAction;

/// <summary>ADD [COLUMN] column-def.</summary>
public sealed record AddColumnAction(ColumnDef Column) : AlterTableAction;

/// <summary>DROP [COLUMN] column.</summary>
public sealed record DropColumnAction(string ColumnName) : AlterTableAction;

/// <summary>BEGIN statement.</summary>
public sealed record BeginStmt : Stmt
{
    public TransactionMode Mode { get; init; }
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitBeginStmt(this);
}

/// <summary>Transaction mode.</summary>
public enum TransactionMode
{
    Default,
    Deferred,
    Immediate,
    Exclusive,
}

/// <summary>COMMIT/END statement.</summary>
public sealed record CommitStmt : Stmt
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitCommitStmt(this);
}

/// <summary>ROLLBACK statement, optionally to savepoint.</summary>
public sealed record RollbackStmt : Stmt
{
    public string? SavepointName { get; init; }
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitRollbackStmt(this);
}

/// <summary>SAVEPOINT statement.</summary>
public sealed record SavepointStmt : Stmt
{
    public string Name { get; init; } = default!;
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitSavepointStmt(this);
}

/// <summary>RELEASE statement.</summary>
public sealed record ReleaseStmt : Stmt
{
    public string Name { get; init; } = default!;
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitReleaseStmt(this);
}

/// <summary>PRAGMA statement.</summary>
public sealed record PragmaStmt : Stmt
{
    public QualifiedName Name { get; init; } = default!;
    public PragmaValue? Value { get; init; }
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitPragmaStmt(this);
}

/// <summary>PRAGMA value (assignment or call).</summary>
public abstract record PragmaValue;

/// <summary>PRAGMA name = value.</summary>
public sealed record PragmaAssignValue(Expr Value) : PragmaValue;

/// <summary>PRAGMA name(value).</summary>
public sealed record PragmaCallValue(Expr Value) : PragmaValue;

/// <summary>EXPLAIN [QUERY PLAN] statement.</summary>
public sealed record ExplainStmt : Stmt
{
    public bool QueryPlan { get; init; }
    public Stmt Inner { get; init; } = default!;
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitExplainStmt(this);
}
