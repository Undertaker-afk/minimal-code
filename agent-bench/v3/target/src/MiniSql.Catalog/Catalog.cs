using MiniSql.Catalog.Schema;
using MiniSql.Core;

namespace MiniSql.Catalog;

/// <summary>
/// In-memory schema catalog for MiniSql. Stores tables, indexes, views, and triggers with
/// case-insensitive name lookup, schema versioning, DDL validation, ALTER TABLE support,
/// and foreign-key/constraint helpers.
/// </summary>
public sealed class Catalog
{
    private readonly Dictionary<string, TableDef> _tables = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, IndexDef> _indexes = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, ViewDef> _views = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, TriggerDef> _triggers = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>Schema version number, incremented on every successful schema change.</summary>
    public int SchemaVersion { get; internal set; }

    /// <summary>SQLite-compatible schema cookie, incremented on every successful schema change.</summary>
    public int SchemaCookie => SchemaVersion;

    /// <summary>All table definitions in insertion order.</summary>
    public IReadOnlyCollection<TableDef> Tables => _tables.Values;

    /// <summary>All index definitions known to the catalog, including table-owned indexes.</summary>
    public IReadOnlyCollection<IndexDef> Indexes => _indexes.Values;

    /// <summary>All view definitions.</summary>
    public IReadOnlyCollection<ViewDef> Views => _views.Values;

    /// <summary>All trigger definitions.</summary>
    public IReadOnlyCollection<TriggerDef> Triggers => _triggers.Values;

    /// <summary>Returns table names in case-preserved form.</summary>
    public IReadOnlyList<string> TableNames() => _tables.Values.Select(t => t.Name).ToArray();

    /// <summary>Gets a table by name.</summary>
    public TableDef GetTable(string name)
    {
        if (TryGetTable(name, out var table)) return table!;
        throw DbException.NotFound("table", name);
    }

    /// <summary>Tries to get a table by name.</summary>
    public bool TryGetTable(string name, out TableDef? table)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        return _tables.TryGetValue(name, out table);
    }

    /// <summary>Returns true when a table exists.</summary>
    public bool HasTable(string name) => !string.IsNullOrWhiteSpace(name) && _tables.ContainsKey(name);

    /// <summary>Returns true when a view exists.</summary>
    public bool HasView(string name) => !string.IsNullOrWhiteSpace(name) && _views.ContainsKey(name);

    /// <summary>Returns true when a trigger exists.</summary>
    public bool HasTrigger(string name) => !string.IsNullOrWhiteSpace(name) && _triggers.ContainsKey(name);

    /// <summary>Gets an index by name.</summary>
    public IndexDef GetIndex(string name)
    {
        if (TryGetIndex(name, out var index)) return index!;
        throw DbException.NotFound("index", name);
    }

    /// <summary>Tries to get an index by name.</summary>
    public bool TryGetIndex(string name, out IndexDef? index)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        return _indexes.TryGetValue(name, out index);
    }

    /// <summary>Gets a view by name.</summary>
    public ViewDef GetView(string name)
    {
        if (TryGetView(name, out var view)) return view!;
        throw DbException.NotFound("view", name);
    }

    /// <summary>Tries to get a view by name.</summary>
    public bool TryGetView(string name, out ViewDef? view)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        return _views.TryGetValue(name, out view);
    }

    /// <summary>Gets a trigger by name.</summary>
    public TriggerDef GetTrigger(string name)
    {
        if (TryGetTrigger(name, out var trigger)) return trigger!;
        throw DbException.NotFound("trigger", name);
    }

    /// <summary>Tries to get a trigger by name.</summary>
    public bool TryGetTrigger(string name, out TriggerDef? trigger)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        return _triggers.TryGetValue(name, out trigger);
    }

    /// <summary>Returns true if any schema object with the name exists.</summary>
    public bool HasObject(string name)
    {
        if (string.IsNullOrWhiteSpace(name)) return false;
        return _tables.ContainsKey(name) || _indexes.ContainsKey(name) || _views.ContainsKey(name) || _triggers.ContainsKey(name);
    }

    /// <summary>Creates and registers a table definition.</summary>
    public TableDef CreateTable(TableDef table, bool ifNotExists = false)
    {
        ArgumentNullException.ThrowIfNull(table);
        if (HasObject(table.Name))
        {
            if (ifNotExists && _tables.ContainsKey(table.Name)) return _tables[table.Name];
            throw DbException.Constraint($"object '{table.Name}' already exists");
        }

        ValidateTableDefinition(table);

        // Clone to isolate catalog from caller mutation.
        var stored = table.Clone();
        stored.Name = table.Name;
        _tables.Add(stored.Name, stored);
        foreach (var idx in stored.Indexes)
        {
            ValidateIndexDefinition(idx, stored);
            RegisterIndex(idx);
        }

        // Auto-create implicit unique indexes for UNIQUE columns that are not already covered.
        EnsureImplicitUniqueIndexes(stored);

        SchemaVersion++;
        return stored;
    }

    /// <summary>Drops a table and its dependent indexes/triggers.</summary>
    public bool DropTable(string name, bool ifExists = false)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        if (!_tables.TryGetValue(name, out var table))
        {
            if (ifExists) return false;
            throw DbException.NotFound("table", name);
        }

        // Remove dependent triggers.
        var triggerNames = _triggers.Values.Where(t => string.Equals(t.TableName, table.Name, StringComparison.OrdinalIgnoreCase)).Select(t => t.Name).ToArray();
        foreach (var tn in triggerNames) _triggers.Remove(tn);

        // Remove indexes.
        var indexNames = _indexes.Values.Where(i => string.Equals(i.TableName, table.Name, StringComparison.OrdinalIgnoreCase)).Select(i => i.Name).ToArray();
        foreach (var idx in indexNames)
        {
            _indexes.Remove(idx);
            table.RemoveIndex(idx);
        }

        _tables.Remove(table.Name);
        SchemaVersion++;
        return true;
    }

    /// <summary>Registers a stand-alone index on an existing table.</summary>
    public IndexDef CreateIndex(IndexDef index, bool ifNotExists = false)
    {
        ArgumentNullException.ThrowIfNull(index);
        if (HasObject(index.Name))
        {
            if (ifNotExists && _indexes.ContainsKey(index.Name)) return _indexes[index.Name];
            throw DbException.Constraint($"object '{index.Name}' already exists");
        }

        var table = GetTable(index.TableName);
        ValidateIndexDefinition(index, table);

        var stored = index.Clone();
        stored.TableName = table.Name;
        table.AddIndex(stored);
        RegisterIndex(stored);
        SchemaVersion++;
        return stored;
    }

    /// <summary>Drops an index.</summary>
    public bool DropIndex(string name, bool ifExists = false)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        if (!_indexes.TryGetValue(name, out var index))
        {
            if (ifExists) return false;
            throw DbException.NotFound("index", name);
        }
        if (index.IsImplicit)
            throw DbException.Constraint($"cannot drop implicit index '{index.Name}'");

        if (_tables.TryGetValue(index.TableName, out var table))
            table.RemoveIndex(index.Name);
        _indexes.Remove(index.Name);
        SchemaVersion++;
        return true;
    }

    /// <summary>Registers a view.</summary>
    public ViewDef CreateView(ViewDef view, bool ifNotExists = false)
    {
        ArgumentNullException.ThrowIfNull(view);
        if (HasObject(view.Name))
        {
            if (ifNotExists && _views.ContainsKey(view.Name)) return _views[view.Name];
            throw DbException.Constraint($"object '{view.Name}' already exists");
        }
        var stored = view.Clone();
        _views.Add(stored.Name, stored);
        SchemaVersion++;
        return stored;
    }

    /// <summary>Drops a view.</summary>
    public bool DropView(string name, bool ifExists = false)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        if (!_views.TryGetValue(name, out var view))
        {
            if (ifExists) return false;
            throw DbException.NotFound("view", name);
        }
        _views.Remove(view.Name);
        // Remove dependent triggers? SQLite drops dependent triggers with view; be conservative.
        var deps = _triggers.Values.Where(t => string.Equals(t.TableName, view.Name, StringComparison.OrdinalIgnoreCase)).Select(t => t.Name).ToArray();
        foreach (var d in deps) _triggers.Remove(d);
        SchemaVersion++;
        return true;
    }

    /// <summary>Registers a trigger.</summary>
    public TriggerDef CreateTrigger(TriggerDef trigger, bool ifNotExists = false)
    {
        ArgumentNullException.ThrowIfNull(trigger);
        if (HasObject(trigger.Name))
        {
            if (ifNotExists && _triggers.ContainsKey(trigger.Name)) return _triggers[trigger.Name];
            throw DbException.Constraint($"object '{trigger.Name}' already exists");
        }
        if (!HasTable(trigger.TableName) && !HasView(trigger.TableName))
            throw DbException.NotFound("table/view", trigger.TableName);

        var stored = trigger.Clone();
        // Normalize table name case to actual object name.
        if (TryGetTable(stored.TableName, out var t)) stored.RenameTable(t!.Name);
        else if (TryGetView(stored.TableName, out var v)) stored.RenameTable(v!.Name);
        _triggers.Add(stored.Name, stored);
        SchemaVersion++;
        return stored;
    }

    /// <summary>Drops a trigger.</summary>
    public bool DropTrigger(string name, bool ifExists = false)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        if (!_triggers.TryGetValue(name, out var trigger))
        {
            if (ifExists) return false;
            throw DbException.NotFound("trigger", name);
        }
        _triggers.Remove(trigger.Name);
        SchemaVersion++;
        return true;
    }

    /// <summary>Renames a table and updates dependent schema objects.</summary>
    public void RenameTable(string oldName, string newName)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(oldName);
        ArgumentException.ThrowIfNullOrWhiteSpace(newName);
        var table = GetTable(oldName);
        if (!string.Equals(oldName, newName, StringComparison.OrdinalIgnoreCase) && HasObject(newName))
            throw DbException.Constraint($"object '{newName}' already exists");

        _tables.Remove(table.Name);

        // Update index registry keys and table names.
        var tableIndexes = _indexes.Values.Where(i => string.Equals(i.TableName, table.Name, StringComparison.OrdinalIgnoreCase)).ToArray();
        foreach (var idx in tableIndexes)
        {
            _indexes.Remove(idx.Name);
            idx.RenameTable(newName);
        }

        table.RenameTo(newName);
        _tables.Add(table.Name, table);

        foreach (var idx in tableIndexes)
            _indexes.Add(idx.Name, idx);

        // Update triggers targeting the table.
        foreach (var trig in _triggers.Values)
        {
            if (string.Equals(trig.TableName, oldName, StringComparison.OrdinalIgnoreCase))
                trig.RenameTable(newName);
        }

        // Update foreign keys in other tables that reference this table.
        foreach (var other in _tables.Values)
        {
            bool touched = false;
            for (int i = 0; i < other.ForeignKeys.Count; i++)
            {
                var fk = other.ForeignKeys[i];
                if (string.Equals(fk.ParentTable, oldName, StringComparison.OrdinalIgnoreCase))
                {
                    ReplaceTableForeignKey(other, i, new ForeignKeyConstraint(fk.Columns.ToArray(), newName, fk.ParentColumns.ToArray(), fk.OnDelete, fk.OnUpdate, fk.Name));
                    touched = true;
                }
            }
            for (int c = 0; c < other.Columns.Count; c++)
            {
                var col = other.Columns[c];
                var fk = col.ForeignKey;
                if (fk is not null && string.Equals(fk.ParentTable, oldName, StringComparison.OrdinalIgnoreCase))
                {
                    ReplaceColumnForeignKey(other, c, new ForeignKeyConstraint(fk.Columns.ToArray(), newName, fk.ParentColumns.ToArray(), fk.OnDelete, fk.OnUpdate, fk.Name));
                    touched = true;
                }
            }
            if (touched) { /* table mutated in place */ }
        }

        SchemaVersion++;
    }

    /// <summary>Renames a column on a table and updates dependent indexes/views/triggers/checks/FKs.</summary>
    public void RenameColumn(string tableName, string oldColumnName, string newColumnName)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(newColumnName);
        var table = GetTable(tableName);
        var col = table.GetColumn(oldColumnName);
        if (!string.Equals(oldColumnName, newColumnName, StringComparison.OrdinalIgnoreCase) && table.HasColumn(newColumnName))
            throw DbException.Constraint($"duplicate column name: {newColumnName}");

        table.RenameColumn(oldColumnName, newColumnName);

        // Update indexes in registry (they are same objects owned by table).
        SyncTableIndexes(table);

        // Update view SQL references conservatively.
        foreach (var view in _views.Values)
            view.RenameColumnReference(oldColumnName, newColumnName);

        // Update triggers on this table that mention the column in SQL text.
        foreach (var trig in _triggers.Values)
        {
            if (string.Equals(trig.TableName, table.Name, StringComparison.OrdinalIgnoreCase))
                trig.RenameColumnReference(oldColumnName, newColumnName);
        }

        // Update foreign keys in other tables that reference this table+column as parent.
        foreach (var other in _tables.Values)
        {
            UpdateForeignKeyParentColumnReferences(other, table.Name, oldColumnName, newColumnName);
        }

        SchemaVersion++;
    }

    /// <summary>Adds a column to an existing table.</summary>
    public ColumnDef AddColumn(string tableName, ColumnDef column)
    {
        var table = GetTable(tableName);
        table.AddColumn(column);
        SchemaVersion++;
        return table.GetColumn(column.Name);
    }

    /// <summary>Drops a column from an existing table.</summary>
    public bool DropColumn(string tableName, string columnName)
    {
        var table = GetTable(tableName);
        bool removed = table.DropColumn(columnName);
        if (!removed) return false;
        SyncTableIndexes(table);
        SchemaVersion++;
        return true;
    }

    /// <summary>Validates a table definition without adding it.</summary>
    public void ValidateTableDefinition(TableDef table)
    {
        ArgumentNullException.ThrowIfNull(table);
        ArgumentException.ThrowIfNullOrWhiteSpace(table.Name);

        // Column name uniqueness
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var c in table.Columns)
        {
            if (!seen.Add(c.Name)) throw DbException.Constraint($"duplicate column name: {c.Name}");
        }

        // Primary key validation
        var pkOrdinals = new HashSet<int>();
        foreach (var i in table.PrimaryKeyColumns)
        {
            if (i < 0 || i >= table.Columns.Count) throw DbException.Constraint($"primary key column ordinal out of range in table '{table.Name}'");
            if (!pkOrdinals.Add(i)) throw DbException.Constraint($"duplicate primary key column in table '{table.Name}'");
        }

        int pkColumnFlagCount = table.Columns.Count(c => c.IsPrimaryKey);
        if (pkColumnFlagCount > 0 && table.PrimaryKeyColumns.Count == 0)
            throw DbException.Constraint($"table '{table.Name}' has primary key columns but no primary key ordinals");

        // Only one AUTOINCREMENT and only on INTEGER PK.
        var autoCols = table.Columns.Where(c => c.IsAutoIncrement).ToArray();
        if (autoCols.Length > 1) throw DbException.Constraint($"table '{table.Name}' has more than one AUTOINCREMENT column");
        if (autoCols.Length == 1)
        {
            var auto = autoCols[0];
            if (table.PrimaryKeyColumns.Count != 1 || table.PrimaryKeyColumns[0] != auto.Ordinal)
                throw DbException.Constraint("AUTOINCREMENT is only allowed on an INTEGER PRIMARY KEY");
            if (auto.Affinity != TypeAffinity.Integer)
                throw DbException.Constraint("AUTOINCREMENT column must have INTEGER affinity");
        }

        // Table-level FK columns must exist.
        foreach (var fk in table.ForeignKeys)
            ValidateForeignKeyShape(table, fk);
        foreach (var col in table.Columns)
        {
            if (col.ForeignKey is not null)
                ValidateForeignKeyShape(table, col.ForeignKey);
        }

        // Indexes declared on table.
        var indexNames = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var idx in table.Indexes)
        {
            if (!indexNames.Add(idx.Name)) throw DbException.Constraint($"duplicate index name '{idx.Name}' on table '{table.Name}'");
            ValidateIndexDefinition(idx, table);
        }
    }

    /// <summary>Validates an index definition against a table.</summary>
    public void ValidateIndexDefinition(IndexDef index, TableDef table)
    {
        ArgumentNullException.ThrowIfNull(index);
        ArgumentNullException.ThrowIfNull(table);
        if (!string.Equals(index.TableName, table.Name, StringComparison.OrdinalIgnoreCase))
            throw DbException.Misuse($"Index '{index.Name}' targets table '{index.TableName}', not '{table.Name}'.");
        if (index.Columns.Count == 0) throw DbException.Constraint($"index '{index.Name}' must have at least one column");
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var ic in index.Columns)
        {
            if (!table.HasColumn(ic.ColumnName))
                throw DbException.NotFound("column", $"{table.Name}.{ic.ColumnName}");
            // Duplicate column in same index is odd but not fatal in SQLite; reject for clarity.
            if (!seen.Add(ic.ColumnName))
                throw DbException.Constraint($"duplicate column '{ic.ColumnName}' in index '{index.Name}'");
        }
    }

    private void ValidateForeignKeyShape(TableDef table, ForeignKeyConstraint fk)
    {
        foreach (var c in fk.Columns)
        {
            if (!table.HasColumn(c))
                throw DbException.NotFound("column", $"{table.Name}.{c}");
        }
        if (fk.ParentColumns.Count > 0 && fk.ParentColumns.Count != fk.Columns.Count)
            throw DbException.Constraint($"FOREIGN KEY column count mismatch in table '{table.Name}'");
    }

    private void RegisterIndex(IndexDef index)
    {
        // Index names are global in SQLite schema namespace.
        if (HasObject(index.Name) && !_indexes.ContainsKey(index.Name))
            throw DbException.Constraint($"object '{index.Name}' already exists");
        _indexes[index.Name] = index;
    }

    private void SyncTableIndexes(TableDef table)
    {
        // Remove stale index registrations for table, then re-add current ones.
        var stale = _indexes.Values.Where(i => string.Equals(i.TableName, table.Name, StringComparison.OrdinalIgnoreCase)).Select(i => i.Name).ToArray();
        foreach (var n in stale) _indexes.Remove(n);
        foreach (var idx in table.Indexes) _indexes[idx.Name] = idx;
    }

    private void EnsureImplicitUniqueIndexes(TableDef table)
    {
        foreach (var col in table.Columns)
        {
            if (!col.IsUnique) continue;
            bool covered = table.Indexes.Any(i => i.IsUnique && i.Columns.Count == 1 && string.Equals(i.Columns[0].ColumnName, col.Name, StringComparison.OrdinalIgnoreCase));
            if (covered) continue;
            string idxName = GenerateImplicitName("sqlite_autoindex", table.Name, col.Name);
            var idx = new IndexDef(idxName, table.Name, [new IndexColumn(col.Name)], isUnique: true, isImplicit: true);
            table.AddIndex(idx);
            RegisterIndex(idx);
        }

        // Implicit PK index for composite PK or non-rowid-like cases is not modeled as a separate btree here,
        // but uniqueness is enforced through ConstraintChecker.BuildUniqueKeySets.
    }

    private string GenerateImplicitName(string prefix, string tableName, string suffix)
    {
        string baseName = $"{prefix}_{tableName}_{suffix}";
        string name = baseName;
        int n = 1;
        while (HasObject(name))
        {
            name = $"{baseName}_{n++}";
        }
        return name;
    }

    private static void ReplaceTableForeignKey(TableDef table, int index, ForeignKeyConstraint fk)
    {
        var fks = table.ForeignKeys.ToList();
        fks[index] = fk;
        table.ReplaceForeignKeys(fks);
    }

    private static void ReplaceColumnForeignKey(TableDef table, int columnOrdinal, ForeignKeyConstraint fk)
    {
        table.ReplaceColumnForeignKey(columnOrdinal, fk);
    }

    private static void UpdateForeignKeyParentColumnReferences(TableDef table, string parentTable, string oldColumnName, string newColumnName)
    {
        bool changed = false;
        var fks = table.ForeignKeys.ToList();
        for (int i = 0; i < fks.Count; i++)
        {
            var fk = fks[i];
            if (!string.Equals(fk.ParentTable, parentTable, StringComparison.OrdinalIgnoreCase)) continue;
            var parentCols = fk.ParentColumns.ToArray();
            bool fkChanged = false;
            for (int p = 0; p < parentCols.Length; p++)
            {
                if (string.Equals(parentCols[p], oldColumnName, StringComparison.OrdinalIgnoreCase))
                {
                    parentCols[p] = newColumnName;
                    fkChanged = true;
                }
            }
            if (fkChanged)
            {
                fks[i] = new ForeignKeyConstraint(fk.Columns.ToArray(), fk.ParentTable, parentCols, fk.OnDelete, fk.OnUpdate, fk.Name);
                changed = true;
            }
        }
        if (changed) table.ReplaceForeignKeys(fks);

        for (int c = 0; c < table.Columns.Count; c++)
        {
            var fk = table.Columns[c].ForeignKey;
            if (fk is null || !string.Equals(fk.ParentTable, parentTable, StringComparison.OrdinalIgnoreCase)) continue;
            var parentCols = fk.ParentColumns.ToArray();
            bool fkChanged = false;
            for (int p = 0; p < parentCols.Length; p++)
            {
                if (string.Equals(parentCols[p], oldColumnName, StringComparison.OrdinalIgnoreCase))
                {
                    parentCols[p] = newColumnName;
                    fkChanged = true;
                }
            }
            if (fkChanged)
                table.ReplaceColumnForeignKey(c, new ForeignKeyConstraint(fk.Columns.ToArray(), fk.ParentTable, parentCols, fk.OnDelete, fk.OnUpdate, fk.Name));
        }
    }

    /// <summary>Creates an in-memory FK parent snapshot for all tables or selected tables.</summary>
    public Validation.ForeignKeyParentSnapshot BuildForeignKeySnapshot(Func<string, IEnumerable<IReadOnlyList<SqlValue>>>? tableRowsProvider = null)
    {
        var snapshot = new Validation.ForeignKeyParentSnapshot();
        foreach (var table in _tables.Values)
        {
            var keyCols = table.PrimaryKeyColumns.Count > 0
                ? table.PrimaryKeyColumns.Select(i => table.Columns[i].Name).ToArray()
                : table.Columns.Select(c => c.Name).ToArray();
            var rows = tableRowsProvider?.Invoke(table.Name) ?? Array.Empty<IReadOnlyList<SqlValue>>();
            snapshot.AddTable(table.Name, keyCols, rows);
        }
        return snapshot;
    }
}
