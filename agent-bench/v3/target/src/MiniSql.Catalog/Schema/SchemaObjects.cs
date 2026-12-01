using MiniSql.Core;

namespace MiniSql.Catalog.Schema;

/// <summary>Sort order for index columns.</summary>
public enum SortOrder : byte
{
    /// <summary>Ascending order.</summary>
    Asc = 0,
    /// <summary>Descending order.</summary>
    Desc = 1,
}

/// <summary>A column reference inside an index definition.</summary>
public sealed class IndexColumn
{
    /// <summary>Referenced column name.</summary>
    public string ColumnName { get; }

    /// <summary>Sort order.</summary>
    public SortOrder Order { get; }

    /// <summary>Optional collation override for this index column.</summary>
    public CatalogCollation? Collation { get; }

    /// <summary>Creates an index column reference.</summary>
    public IndexColumn(string columnName, SortOrder order = SortOrder.Asc, CatalogCollation? collation = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(columnName);
        ColumnName = columnName;
        Order = order;
        Collation = collation;
    }

    /// <inheritdoc />
    public override string ToString() => Collation is null ? $"{ColumnName} {Order}" : $"{ColumnName} COLLATE {Collation} {Order}";
}

/// <summary>Index definition attached to a table.</summary>
public sealed class IndexDef
{
    /// <summary>Index name.</summary>
    public string Name { get; internal set; }

    /// <summary>Owning table name.</summary>
    public string TableName { get; internal set; }

    /// <summary>Indexed columns.</summary>
    public IReadOnlyList<IndexColumn> Columns { get; private set; }

    /// <summary>True when the index enforces uniqueness.</summary>
    public bool IsUnique { get; }

    /// <summary>True when the index was created implicitly (e.g. for PRIMARY KEY/UNIQUE).</summary>
    public bool IsImplicit { get; internal set; }

    /// <summary>Optional partial-index predicate text (stored, not enforced in this in-memory engine).</summary>
    public string? WhereExpression { get; }

    /// <summary>Creates an index definition.</summary>
    public IndexDef(string name, string tableName, IReadOnlyList<IndexColumn> columns, bool isUnique = false, bool isImplicit = false, string? whereExpression = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        ArgumentException.ThrowIfNullOrWhiteSpace(tableName);
        if (columns is null || columns.Count == 0) throw new ArgumentException("Index must have at least one column.", nameof(columns));
        Name = name;
        TableName = tableName;
        Columns = columns.ToArray();
        IsUnique = isUnique;
        IsImplicit = isImplicit;
        WhereExpression = whereExpression;
    }

    /// <summary>Creates a copy for catalog updates.</summary>
    public IndexDef Clone() => new(Name, TableName, Columns.Select(c => new IndexColumn(c.ColumnName, c.Order, c.Collation)).ToArray(), IsUnique, IsImplicit, WhereExpression);

    internal void RenameTable(string newTableName) => TableName = newTableName;

    internal void RenameColumn(string oldName, string newName)
    {
        var cols = Columns.Select(c => string.Equals(c.ColumnName, oldName, StringComparison.OrdinalIgnoreCase)
            ? new IndexColumn(newName, c.Order, c.Collation)
            : c).ToArray();
        Columns = cols;
    }

    internal bool ReferencesColumn(string columnName) => Columns.Any(c => string.Equals(c.ColumnName, columnName, StringComparison.OrdinalIgnoreCase));

    /// <inheritdoc />
    public override string ToString() => $"{(IsUnique ? "UNIQUE " : "")}INDEX {Name} ON {TableName}({string.Join(", ", Columns.Select(c => c.ColumnName))})";
}

/// <summary>View definition.</summary>
public sealed class ViewDef
{
    /// <summary>View name.</summary>
    public string Name { get; internal set; }

    /// <summary>SQL SELECT text defining the view.</summary>
    public string Sql { get; internal set; }

    /// <summary>Column names projected by the view, if known.</summary>
    public IReadOnlyList<string> ColumnNames { get; private set; }

    /// <summary>Creates a view definition.</summary>
    public ViewDef(string name, string sql, IReadOnlyList<string>? columnNames = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        ArgumentException.ThrowIfNullOrWhiteSpace(sql);
        Name = name;
        Sql = sql;
        ColumnNames = columnNames?.ToArray() ?? Array.Empty<string>();
    }

    /// <summary>Creates a copy.</summary>
    public ViewDef Clone() => new(Name, Sql, ColumnNames.ToArray());

    internal void RenameColumnReference(string oldName, string newName)
    {
        Sql = Checks.CheckExpression.TryRenameIdentifier(Sql, oldName, newName);
        ColumnNames = ColumnNames.Select(c => string.Equals(c, oldName, StringComparison.OrdinalIgnoreCase) ? newName : c).ToArray();
    }

    /// <inheritdoc />
    public override string ToString() => $"VIEW {Name} AS {Sql}";
}

/// <summary>Trigger timing.</summary>
public enum TriggerTiming : byte
{
    /// <summary>Before the DML operation.</summary>
    Before = 0,
    /// <summary>After the DML operation.</summary>
    After = 1,
    /// <summary>Instead of the DML operation (views).</summary>
    InsteadOf = 2,
}

/// <summary>Trigger event kind.</summary>
public enum TriggerEvent : byte
{
    /// <summary>INSERT event.</summary>
    Insert = 0,
    /// <summary>UPDATE event.</summary>
    Update = 1,
    /// <summary>DELETE event.</summary>
    Delete = 2,
}

/// <summary>Trigger definition stored in the catalog.</summary>
public sealed class TriggerDef
{
    /// <summary>Trigger name.</summary>
    public string Name { get; internal set; }

    /// <summary>Target table name.</summary>
    public string TableName { get; internal set; }

    /// <summary>Trigger timing.</summary>
    public TriggerTiming Timing { get; }

    /// <summary>Trigger event.</summary>
    public TriggerEvent Event { get; }

    /// <summary>Columns for UPDATE OF triggers; empty means all columns.</summary>
    public IReadOnlyList<string> UpdateColumns { get; private set; }

    /// <summary>FOR EACH ROW flag.</summary>
    public bool ForEachRow { get; }

    /// <summary>Optional WHEN predicate text.</summary>
    public string? WhenExpression { get; private set; }

    /// <summary>Trigger body SQL text.</summary>
    public string BodySql { get; private set; }

    /// <summary>Creates a trigger definition.</summary>
    public TriggerDef(
        string name,
        string tableName,
        TriggerTiming timing,
        TriggerEvent @event,
        string bodySql,
        IReadOnlyList<string>? updateColumns = null,
        bool forEachRow = true,
        string? whenExpression = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        ArgumentException.ThrowIfNullOrWhiteSpace(tableName);
        ArgumentException.ThrowIfNullOrWhiteSpace(bodySql);
        Name = name;
        TableName = tableName;
        Timing = timing;
        Event = @event;
        BodySql = bodySql;
        UpdateColumns = updateColumns?.ToArray() ?? Array.Empty<string>();
        ForEachRow = forEachRow;
        WhenExpression = whenExpression;
    }

    /// <summary>Creates a copy.</summary>
    public TriggerDef Clone() => new(Name, TableName, Timing, Event, BodySql, UpdateColumns.ToArray(), ForEachRow, WhenExpression);

    internal void RenameTable(string newTableName) => TableName = newTableName;

    internal void RenameColumnReference(string oldName, string newName)
    {
        UpdateColumns = UpdateColumns.Select(c => string.Equals(c, oldName, StringComparison.OrdinalIgnoreCase) ? newName : c).ToArray();
        if (WhenExpression is not null) WhenExpression = Checks.CheckExpression.TryRenameIdentifier(WhenExpression, oldName, newName);
        BodySql = Checks.CheckExpression.TryRenameIdentifier(BodySql, oldName, newName);
    }

    /// <inheritdoc />
    public override string ToString() => $"TRIGGER {Name} {Timing} {Event} ON {TableName}";
}

/// <summary>Table definition in the catalog.</summary>
public sealed class TableDef
{
    private readonly List<ColumnDef> _columns;
    private readonly List<IndexDef> _indexes;
    private readonly List<CheckConstraint> _tableChecks;
    private readonly List<ForeignKeyConstraint> _foreignKeys;

    /// <summary>Table name.</summary>
    public string Name { get; internal set; }

    /// <summary>Optional schema/database qualifier (e.g. main/temp).</summary>
    public string SchemaName { get; }

    /// <summary>True for WITHOUT ROWID tables (metadata only in this engine).</summary>
    public bool WithoutRowId { get; }

    /// <summary>True for strict tables (metadata only).</summary>
    public bool IsStrict { get; }

    /// <summary>Optional explicit table primary key name.</summary>
    public string? PrimaryKeyName { get; private set; }

    /// <summary>Table columns in ordinal order.</summary>
    public IReadOnlyList<ColumnDef> Columns => _columns;

    /// <summary>Indexes defined on this table, including implicit ones.</summary>
    public IReadOnlyList<IndexDef> Indexes => _indexes;

    /// <summary>Table-level CHECK constraints.</summary>
    public IReadOnlyList<CheckConstraint> TableChecks => _tableChecks;

    /// <summary>Table-level FOREIGN KEY constraints.</summary>
    public IReadOnlyList<ForeignKeyConstraint> ForeignKeys => _foreignKeys;

    /// <summary>Column ordinals composing the primary key; empty if none.</summary>
    public IReadOnlyList<int> PrimaryKeyColumns { get; private set; }

    /// <summary>AUTOINCREMENT counter state for INTEGER PRIMARY KEY AUTOINCREMENT tables.</summary>
    public long AutoIncrementCounter { get; internal set; }

    /// <summary>Creates a table definition.</summary>
    public TableDef(
        string name,
        IEnumerable<ColumnDef> columns,
        IEnumerable<CheckConstraint>? tableChecks = null,
        IEnumerable<ForeignKeyConstraint>? foreignKeys = null,
        string? primaryKeyName = null,
        IReadOnlyList<string>? primaryKeyColumns = null,
        string schemaName = "main",
        bool withoutRowId = false,
        bool isStrict = false)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        ArgumentNullException.ThrowIfNull(columns);
        Name = name;
        SchemaName = string.IsNullOrWhiteSpace(schemaName) ? "main" : schemaName;
        WithoutRowId = withoutRowId;
        IsStrict = isStrict;
        _columns = columns.Select(c => c.Clone()).ToList();
        if (_columns.Count == 0) throw new ArgumentException("Table must have at least one column.", nameof(columns));
        for (int i = 0; i < _columns.Count; i++) _columns[i].Ordinal = i;
        EnsureUniqueColumnNames(_columns.Select(c => c.Name));

        _tableChecks = tableChecks?.ToList() ?? new List<CheckConstraint>();
        _foreignKeys = foreignKeys?.ToList() ?? new List<ForeignKeyConstraint>();
        _indexes = new List<IndexDef>();
        PrimaryKeyColumns = Array.Empty<int>();
        PrimaryKeyName = primaryKeyName;

        ApplyPrimaryKey(primaryKeyColumns, primaryKeyName);
    }

    /// <summary>Gets a column by name (case-insensitive).</summary>
    public ColumnDef GetColumn(string name)
    {
        var col = TryGetColumn(name);
        if (col is null) throw DbException.NotFound("column", $"{Name}.{name}");
        return col;
    }

    /// <summary>Tries to get a column by name (case-insensitive).</summary>
    public ColumnDef? TryGetColumn(string name)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        return _columns.FirstOrDefault(c => string.Equals(c.Name, name, StringComparison.OrdinalIgnoreCase));
    }

    /// <summary>Returns true if the table contains the column.</summary>
    public bool HasColumn(string name) => TryGetColumn(name) is not null;

    /// <summary>Adds an index definition to the table.</summary>
    public void AddIndex(IndexDef index)
    {
        ArgumentNullException.ThrowIfNull(index);
        if (!string.Equals(index.TableName, Name, StringComparison.OrdinalIgnoreCase))
            throw DbException.Misuse($"Index '{index.Name}' targets table '{index.TableName}', not '{Name}'.");
        ValidateIndexColumns(index);
        if (_indexes.Any(i => string.Equals(i.Name, index.Name, StringComparison.OrdinalIgnoreCase)))
            throw DbException.Constraint($"index '{index.Name}' already exists on table '{Name}'");
        index.TableName = Name;
        _indexes.Add(index);
    }

    /// <summary>Removes an index by name.</summary>
    public bool RemoveIndex(string name)
    {
        int idx = _indexes.FindIndex(i => string.Equals(i.Name, name, StringComparison.OrdinalIgnoreCase));
        if (idx < 0) return false;
        _indexes.RemoveAt(idx);
        return true;
    }

    /// <summary>Finds an index by name.</summary>
    public IndexDef? FindIndex(string name) => _indexes.FirstOrDefault(i => string.Equals(i.Name, name, StringComparison.OrdinalIgnoreCase));

    /// <summary>Creates a deep clone of the table definition.</summary>
    public TableDef Clone()
    {
        var copy = new TableDef(Name, _columns.Select(c => c.Clone()), _tableChecks.Select(CloneCheck), _foreignKeys.Select(CloneFk), PrimaryKeyName, PrimaryKeyColumns.Select(i => _columns[i].Name).ToArray(), SchemaName, WithoutRowId, IsStrict)
        {
            AutoIncrementCounter = AutoIncrementCounter,
        };
        foreach (var idx in _indexes)
            copy._indexes.Add(idx.Clone());
        return copy;
    }

    internal void RenameTo(string newName)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(newName);
        Name = newName;
        foreach (var idx in _indexes) idx.RenameTable(newName);
    }

    internal void RenameColumn(string oldName, string newName)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(oldName);
        ArgumentException.ThrowIfNullOrWhiteSpace(newName);
        var col = GetColumn(oldName);
        if (!string.Equals(oldName, newName, StringComparison.OrdinalIgnoreCase) && HasColumn(newName))
            throw DbException.Constraint($"duplicate column name: {newName}");
        int ordinal = col.Ordinal;
        var replacement = new ColumnDef(newName, col.DeclaredTypeName, col.NotNull, col.IsPrimaryKey, col.IsAutoIncrement, col.IsUnique, col.HasDefault, col.DefaultValue, col.Collation,
            col.Check is null ? null : new CheckConstraint(Checks.CheckExpression.TryRenameIdentifier(col.Check.ExpressionText, oldName, newName), col.Check.Name),
            col.ForeignKey is null ? null : RenameForeignKeyColumn(col.ForeignKey, oldName, newName))
        {
            Ordinal = ordinal,
        };
        _columns[ordinal] = replacement;
        for (int i = 0; i < _tableChecks.Count; i++)
        {
            var ck = _tableChecks[i];
            _tableChecks[i] = new CheckConstraint(Checks.CheckExpression.TryRenameIdentifier(ck.ExpressionText, oldName, newName), ck.Name);
        }
        for (int i = 0; i < _foreignKeys.Count; i++)
        {
            _foreignKeys[i] = RenameForeignKeyColumn(_foreignKeys[i], oldName, newName);
        }
        foreach (var idx in _indexes) idx.RenameColumn(oldName, newName);
    }

    internal void AddColumn(ColumnDef column)
    {
        ArgumentNullException.ThrowIfNull(column);
        if (HasColumn(column.Name)) throw DbException.Constraint($"duplicate column name: {column.Name}");
        if (column.IsPrimaryKey || column.IsUnique)
            throw DbException.Constraint("Cannot ADD COLUMN with PRIMARY KEY or UNIQUE in this engine; create an index instead.");
        if (column.NotNull && !column.HasDefault && !column.DefaultValue.IsNullOrDefaultForAddColumn())
        {
            // NOT NULL without default is allowed only on empty-table semantics; catalog allows definition but caller should enforce.
        }
        var clone = column.Clone();
        clone.Ordinal = _columns.Count;
        _columns.Add(clone);
    }

    internal bool DropColumn(string columnName)
    {
        var col = TryGetColumn(columnName);
        if (col is null) return false;
        if (_columns.Count <= 1) throw DbException.Constraint("Cannot drop the last column of a table.");
        if (PrimaryKeyColumns.Contains(col.Ordinal)) throw DbException.Constraint($"Cannot drop PRIMARY KEY column '{col.Name}'.");
        if (_foreignKeys.Any(fk => fk.Columns.Any(c => string.Equals(c, columnName, StringComparison.OrdinalIgnoreCase))))
            throw DbException.Constraint($"Cannot drop column '{col.Name}' referenced by a FOREIGN KEY.");
        if (_columns.Any(c => c.ForeignKey is not null && c.ForeignKey.Columns.Any(x => string.Equals(x, columnName, StringComparison.OrdinalIgnoreCase))))
            throw DbException.Constraint($"Cannot drop column '{col.Name}' referenced by a FOREIGN KEY.");

        // Remove indexes referencing the column.
        _indexes.RemoveAll(i => i.ReferencesColumn(columnName));
        // Rebuild table checks and foreign keys if they reference column - simple engine: reject if referenced.
        for (int i = _tableChecks.Count - 1; i >= 0; i--)
        {
            // If check mentions identifier, best-effort: reject to be safe.
            if (MentionsIdentifier(_tableChecks[i].ExpressionText, columnName))
                throw DbException.Constraint($"Cannot drop column '{col.Name}' referenced by CHECK constraint.");
        }

        int removedOrdinal = col.Ordinal;
        _columns.RemoveAt(removedOrdinal);
        for (int i = 0; i < _columns.Count; i++) _columns[i].Ordinal = i;
        RecomputePrimaryKeyOrdinals();
        return true;
    }

    private void ApplyPrimaryKey(IReadOnlyList<string>? primaryKeyColumns, string? primaryKeyName)
    {
        var pkCols = new List<int>();

        if (primaryKeyColumns is not null && primaryKeyColumns.Count > 0)
        {
            foreach (var name in primaryKeyColumns)
                pkCols.Add(GetColumn(name).Ordinal);
        }

        for (int i = 0; i < _columns.Count; i++)
        {
            if (_columns[i].IsPrimaryKey && !pkCols.Contains(i)) pkCols.Add(i);
        }

        if (pkCols.Count == 0)
        {
            PrimaryKeyColumns = Array.Empty<int>();
            return;
        }

        // Ensure uniqueness of PK column set, preserve order of explicit PK list, append column-level PKs.
        var distinct = new List<int>();
        foreach (var i in pkCols) if (!distinct.Contains(i)) distinct.Add(i);
        pkCols = distinct;

        PrimaryKeyColumns = pkCols.ToArray();
        PrimaryKeyName = primaryKeyName;
        foreach (var i in pkCols)
        {
            var c = _columns[i];
            c.IsPrimaryKey = true;
            c.NotNull = true;
        }

        int autoCount = _columns.Count(c => c.IsAutoIncrement);
        if (autoCount > 1) throw DbException.Constraint($"table '{Name}' has more than one AUTOINCREMENT column");
        if (autoCount == 1)
        {
            var autoCol = _columns.First(c => c.IsAutoIncrement);
            if (PrimaryKeyColumns.Count != 1 || PrimaryKeyColumns[0] != autoCol.Ordinal)
                throw DbException.Constraint("AUTOINCREMENT is only allowed on an INTEGER PRIMARY KEY");
            if (autoCol.Affinity != TypeAffinity.Integer)
                throw DbException.Constraint("AUTOINCREMENT column must have INTEGER affinity");
        }
    }

    private void RecomputePrimaryKeyOrdinals()
    {
        // Recompute from column flags by scanning current columns marked primary.
        var pk = new List<int>();
        for (int i = 0; i < _columns.Count; i++) if (_columns[i].IsPrimaryKey) pk.Add(i);
        PrimaryKeyColumns = pk.ToArray();
    }

    private void ValidateIndexColumns(IndexDef index)
    {
        foreach (var c in index.Columns)
        {
            if (!HasColumn(c.ColumnName))
                throw DbException.NotFound("column", $"{Name}.{c.ColumnName}");
        }
    }

    private static void EnsureUniqueColumnNames(IEnumerable<string> names)
    {
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var n in names)
        {
            if (!seen.Add(n)) throw DbException.Constraint($"duplicate column name: {n}");
        }
    }

    private static CheckConstraint CloneCheck(CheckConstraint c) => new(c.ExpressionText, c.Name);
    private static ForeignKeyConstraint CloneFk(ForeignKeyConstraint fk) => new(fk.Columns.ToArray(), fk.ParentTable, fk.ParentColumns.ToArray(), fk.OnDelete, fk.OnUpdate, fk.Name);

    private static ForeignKeyConstraint RenameForeignKeyColumn(ForeignKeyConstraint fk, string oldName, string newName)
    {
        var cols = fk.Columns.Select(c => string.Equals(c, oldName, StringComparison.OrdinalIgnoreCase) ? newName : c).ToArray();
        var parents = fk.ParentColumns.ToArray();
        return new ForeignKeyConstraint(cols, fk.ParentTable, parents, fk.OnDelete, fk.OnUpdate, fk.Name);
    }

    private static bool MentionsIdentifier(string expressionText, string identifier)
    {
        // Conservative: tokenize bare identifiers and quoted identifiers.
        int i = 0;
        while (i < expressionText.Length)
        {
            char ch = expressionText[i];
            if (ch == '\'')
            {
                i++;
                while (i < expressionText.Length)
                {
                    if (expressionText[i] == '\'')
                    {
                        i++;
                        if (i < expressionText.Length && expressionText[i] == '\'') { i++; continue; }
                        break;
                    }
                    i++;
                }
                continue;
            }
            if (ch == '"')
            {
                i++;
                var sb = new System.Text.StringBuilder();
                while (i < expressionText.Length)
                {
                    if (expressionText[i] == '"')
                    {
                        i++;
                        if (i < expressionText.Length && expressionText[i] == '"') { sb.Append('"'); i++; continue; }
                        break;
                    }
                    sb.Append(expressionText[i]);
                    i++;
                }
                if (string.Equals(sb.ToString(), identifier, StringComparison.OrdinalIgnoreCase)) return true;
                continue;
            }
            if (char.IsLetter(ch) || ch == '_')
            {
                int start = i;
                i++;
                while (i < expressionText.Length && (char.IsLetterOrDigit(expressionText[i]) || expressionText[i] == '_')) i++;
                var tok = expressionText[start..i];
                if (string.Equals(tok, identifier, StringComparison.OrdinalIgnoreCase)) return true;
                continue;
            }
            i++;
        }
        return false;
    }

    /// <summary>Adds a table-level CHECK constraint.</summary>
    public void AddTableCheck(CheckConstraint check)
    {
        ArgumentNullException.ThrowIfNull(check);
        _tableChecks.Add(new CheckConstraint(check.ExpressionText, check.Name));
    }

    /// <summary>Adds a table-level foreign key constraint.</summary>
    public void AddForeignKey(ForeignKeyConstraint fk)
    {
        ArgumentNullException.ThrowIfNull(fk);
        ValidateForeignKeyShape(fk);
        _foreignKeys.Add(CloneFk(fk));
    }

    /// <summary>Replaces table-level foreign keys (catalog-internal).</summary>
    internal void ReplaceForeignKeys(IEnumerable<ForeignKeyConstraint> foreignKeys)
    {
        ArgumentNullException.ThrowIfNull(foreignKeys);
        _foreignKeys.Clear();
        foreach (var fk in foreignKeys)
        {
            ValidateForeignKeyShape(fk);
            _foreignKeys.Add(CloneFk(fk));
        }
    }

    /// <summary>Replaces a column-level foreign key.</summary>
    internal void ReplaceColumnForeignKey(int columnOrdinal, ForeignKeyConstraint? fk)
    {
        if (columnOrdinal < 0 || columnOrdinal >= _columns.Count) throw new ArgumentOutOfRangeException(nameof(columnOrdinal));
        var col = _columns[columnOrdinal];
        if (fk is not null) ValidateForeignKeyShape(fk);
        _columns[columnOrdinal] = new ColumnDef(col.Name, col.DeclaredTypeName, col.NotNull, col.IsPrimaryKey, col.IsAutoIncrement, col.IsUnique, col.HasDefault, col.DefaultValue, col.Collation,
            col.Check is null ? null : new CheckConstraint(col.Check.ExpressionText, col.Check.Name),
            fk is null ? null : CloneFk(fk))
        {
            Ordinal = col.Ordinal,
        };
    }

    private void ValidateForeignKeyShape(ForeignKeyConstraint fk)
    {
        if (fk.Columns.Count == 0) throw DbException.Constraint($"FOREIGN KEY on table '{Name}' must have at least one column");
        foreach (var c in fk.Columns)
        {
            if (!HasColumn(c)) throw DbException.NotFound("column", $"{Name}.{c}");
        }
        if (fk.ParentColumns.Count > 0 && fk.ParentColumns.Count != fk.Columns.Count)
            throw DbException.Constraint($"FOREIGN KEY column count mismatch in table '{Name}'");
    }
}

internal static class SqlValueExtensions
{
    public static bool IsNullOrDefaultForAddColumn(this SqlValue? value) => !value.HasValue || value.Value.IsNull;
}
