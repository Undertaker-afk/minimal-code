using MiniSql.Catalog.Affinity;
using MiniSql.Catalog.Collations;
using MiniSql.Catalog.Schema;
using MiniSql.Core;

namespace MiniSql.Catalog.Validation;

/// <summary>Result of applying affinity and defaults to a row before constraint validation.</summary>
public sealed class CoercedRow
{
    /// <summary>Values in table column order after defaults and affinity coercion.</summary>
    public SqlValue[] Values { get; }

    /// <summary>Creates a coerced row.</summary>
    public CoercedRow(SqlValue[] values)
    {
        ArgumentNullException.ThrowIfNull(values);
        Values = values;
    }
}

/// <summary>
/// In-memory unique key set for a single unique/primary key constraint.
/// </summary>
public sealed class UniqueKeySet
{
    private readonly HashSet<Key> _keys;
    private readonly CatalogCollation[] _collations;

    /// <summary>Constraint/index name for diagnostics.</summary>
    public string Name { get; }

    /// <summary>Column ordinals participating in the key.</summary>
    public IReadOnlyList<int> ColumnOrdinals { get; }

    /// <summary>True for PRIMARY KEY (NULLs not allowed in any component).</summary>
    public bool IsPrimaryKey { get; }

    /// <summary>Creates a unique key set.</summary>
    public UniqueKeySet(string name, IReadOnlyList<int> columnOrdinals, IReadOnlyList<CatalogCollation>? collations = null, bool isPrimaryKey = false)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        ArgumentNullException.ThrowIfNull(columnOrdinals);
        if (columnOrdinals.Count == 0) throw new ArgumentException("Key must have at least one column.", nameof(columnOrdinals));
        Name = name;
        ColumnOrdinals = columnOrdinals.ToArray();
        _collations = new CatalogCollation[ColumnOrdinals.Count];
        for (int i = 0; i < ColumnOrdinals.Count; i++)
            _collations[i] = collations is not null && i < collations.Count ? collations[i] : CatalogCollation.Binary;
        IsPrimaryKey = isPrimaryKey;
        _keys = new HashSet<Key>(new KeyComparer(_collations));
    }

    /// <summary>Number of keys stored.</summary>
    public int Count => _keys.Count;

    /// <summary>Checks whether the row's key conflicts with an existing key. NULLs in any unique column make the key non-conflicting (SQLite behavior).</summary>
    public bool ContainsConflict(IReadOnlyList<SqlValue> rowValues)
    {
        if (!TryBuildKey(rowValues, out var key)) return false;
        return _keys.Contains(key);
    }

    /// <summary>Adds a row key. Returns false if it conflicts.</summary>
    public bool TryAdd(IReadOnlyList<SqlValue> rowValues)
    {
        if (!TryBuildKey(rowValues, out var key)) return true;
        return _keys.Add(key);
    }

    /// <summary>Removes a row key if present.</summary>
    public bool Remove(IReadOnlyList<SqlValue> rowValues)
    {
        if (!TryBuildKey(rowValues, out var key)) return false;
        return _keys.Remove(key);
    }

    /// <summary>Clears all keys.</summary>
    public void Clear() => _keys.Clear();

    private bool TryBuildKey(IReadOnlyList<SqlValue> rowValues, out Key key)
    {
        var vals = new SqlValue[ColumnOrdinals.Count];
        for (int i = 0; i < ColumnOrdinals.Count; i++)
        {
            var v = rowValues[ColumnOrdinals[i]];
            if (v.IsNull)
            {
                key = default;
                return false; // any NULL => no uniqueness conflict in SQLite
            }
            vals[i] = v;
        }
        key = new Key(vals);
        return true;
    }

    private readonly struct Key
    {
        public readonly SqlValue[] Values;
        public Key(SqlValue[] values) { Values = values; }
    }

    private sealed class KeyComparer : IEqualityComparer<Key>
    {
        private readonly CatalogCollation[] _collations;
        public KeyComparer(CatalogCollation[] collations) { _collations = collations; }
        public bool Equals(Key x, Key y)
        {
            if (x.Values.Length != y.Values.Length) return false;
            for (int i = 0; i < x.Values.Length; i++)
            {
                if (!CollationRegistry.EqualsValues(x.Values[i], y.Values[i], _collations[i])) return false;
            }
            return true;
        }
        public int GetHashCode(Key obj)
        {
            var h = new HashCode();
            for (int i = 0; i < obj.Values.Length; i++)
                h.Add(CollationRegistry.GetHashCodeValue(obj.Values[i], _collations[i]));
            return h.ToHashCode();
        }
    }
}

/// <summary>
/// In-memory snapshot of parent rows for foreign key validation.
/// </summary>
public sealed class ForeignKeyParentSnapshot
{
    private readonly Dictionary<string, TableSnapshot> _tables = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>Adds or replaces a parent table snapshot.</summary>
    public void AddTable(string tableName, IReadOnlyList<string> keyColumnNames, IEnumerable<IReadOnlyList<SqlValue>> rows)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(tableName);
        ArgumentNullException.ThrowIfNull(keyColumnNames);
        ArgumentNullException.ThrowIfNull(rows);
        var snap = new TableSnapshot(keyColumnNames.ToArray());
        foreach (var row in rows) snap.AddRow(row);
        _tables[tableName] = snap;
    }

    /// <summary>Adds an empty table with the given key columns.</summary>
    public void AddEmptyTable(string tableName, IReadOnlyList<string> keyColumnNames)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(tableName);
        ArgumentNullException.ThrowIfNull(keyColumnNames);
        _tables[tableName] = new TableSnapshot(keyColumnNames.ToArray());
    }

    /// <summary>Checks whether the parent table contains a matching key.</summary>
    public bool ContainsKey(string tableName, IReadOnlyList<string> keyColumnNames, IReadOnlyList<SqlValue> keyValues)
    {
        if (!_tables.TryGetValue(tableName, out var snap))
            throw DbException.NotFound("table", tableName);
        return snap.Contains(keyColumnNames, keyValues);
    }

    /// <summary>Returns true if the snapshot has the named table.</summary>
    public bool HasTable(string tableName) => _tables.ContainsKey(tableName);

    private sealed class TableSnapshot
    {
        private readonly string[] _keyColumns;
        private readonly HashSet<RowKey> _keys = new(new RowKeyComparer());

        public TableSnapshot(string[] keyColumns)
        {
            _keyColumns = keyColumns;
        }

        public void AddRow(IReadOnlyList<SqlValue> row)
        {
            // row is in keyColumnNames order as passed by caller? No - caller passes full rows or key-only rows.
            // We support two modes: if row.Count == keyColumns.Length, treat as key values in key order.
            if (row.Count == _keyColumns.Length)
            {
                if (HasNull(row)) return;
                _keys.Add(new RowKey(row.Select(v => v).ToArray()));
            }
        }

        public bool Contains(IReadOnlyList<string> keyColumnNames, IReadOnlyList<SqlValue> keyValues)
        {
            // We assume snapshot was built with the same key column order; verify names match case-insensitively.
            if (keyColumnNames.Count != _keyColumns.Length)
            {
                // Fallback: compare by values only when lengths match requested key.
                if (keyColumnNames.Count != keyValues.Count) return false;
            }
            if (keyValues.Any(v => v.IsNull)) return true; // NULL in FK component => no FK violation in SQLite
            if (keyColumnNames.Count != _keyColumns.Length) return false;
            for (int i = 0; i < keyColumnNames.Count; i++)
            {
                if (!string.Equals(keyColumnNames[i], _keyColumns[i], StringComparison.OrdinalIgnoreCase))
                {
                    // Different key shape; conservative: scan not supported, treat as not found.
                    return false;
                }
            }
            return _keys.Contains(new RowKey(keyValues.Select(v => v).ToArray()));
        }

        private static bool HasNull(IReadOnlyList<SqlValue> values)
        {
            for (int i = 0; i < values.Count; i++) if (values[i].IsNull) return true;
            return false;
        }

        private readonly struct RowKey
        {
            public readonly SqlValue[] Values;
            public RowKey(SqlValue[] values) { Values = values; }
        }

        private sealed class RowKeyComparer : IEqualityComparer<RowKey>
        {
            public bool Equals(RowKey x, RowKey y)
            {
                if (x.Values.Length != y.Values.Length) return false;
                for (int i = 0; i < x.Values.Length; i++)
                {
                    if (!ValuesEqual(x.Values[i], y.Values[i])) return false;
                }
                return true;
            }

            public int GetHashCode(RowKey obj)
            {
                var h = new HashCode();
                foreach (var v in obj.Values)
                {
                    h.Add(v.Type);
                    if (v.IsNumeric) h.Add(v.AsReal);
                    else if (v.Type == SqlType.Text) h.Add(v.AsText, StringComparer.Ordinal);
                    else if (v.Type == SqlType.Blob) h.Add(v.AsBlob.Length);
                }
                return h.ToHashCode();
            }

            private static bool ValuesEqual(SqlValue a, SqlValue b)
            {
                if (a.IsNull && b.IsNull) return true;
                if (a.IsNull || b.IsNull) return false;
                if (a.IsNumeric && b.IsNumeric) return a.AsReal.CompareTo(b.AsReal) == 0;
                return a.CompareTo(b) == 0;
            }
        }
    }
}

/// <summary>
/// Validates and coerces rows against table schema constraints.
/// </summary>
public static class ConstraintChecker
{
    /// <summary>
    /// Applies defaults and type affinity to an input row (sparse or full). Missing trailing columns get defaults/NULL.
    /// </summary>
    public static CoercedRow CoerceRow(TableDef table, IReadOnlyList<SqlValue> inputValues)
    {
        ArgumentNullException.ThrowIfNull(table);
        ArgumentNullException.ThrowIfNull(inputValues);
        if (inputValues.Count > table.Columns.Count)
            throw DbException.Constraint($"table '{table.Name}' has {table.Columns.Count} columns but {inputValues.Count} values were supplied");

        var values = new SqlValue[table.Columns.Count];
        for (int i = 0; i < table.Columns.Count; i++)
        {
            SqlValue v = i < inputValues.Count ? inputValues[i] : GetDefault(table.Columns[i]);
            v = TypeAffinityApplier.Apply(v, table.Columns[i].Affinity);
            values[i] = v;
        }
        return new CoercedRow(values);
    }

    /// <summary>
    /// Applies defaults/affinity and assigns an AUTOINCREMENT/rowid value when needed.
    /// </summary>
    public static CoercedRow CoerceInsertRow(TableDef table, IReadOnlyList<SqlValue> inputValues, Func<long>? nextAutoIncrement = null)
    {
        var coerced = CoerceRow(table, inputValues);
        if (table.PrimaryKeyColumns.Count == 1)
        {
            var pkCol = table.Columns[table.PrimaryKeyColumns[0]];
            if (pkCol.IsAutoIncrement)
            {
                var v = coerced.Values[pkCol.Ordinal];
                if (v.IsNull)
                {
                    long next = nextAutoIncrement?.Invoke() ?? ++table.AutoIncrementCounter;
                    if (next > table.AutoIncrementCounter) table.AutoIncrementCounter = next;
                    coerced.Values[pkCol.Ordinal] = SqlValue.FromInteger(next);
                }
                else if (v.Type == SqlType.Integer)
                {
                    if (v.AsInteger > table.AutoIncrementCounter) table.AutoIncrementCounter = v.AsInteger;
                }
            }
        }
        return coerced;
    }

    /// <summary>Returns the default value for a column (explicit default or NULL).</summary>
    public static SqlValue GetDefault(ColumnDef column)
    {
        ArgumentNullException.ThrowIfNull(column);
        return column.HasDefault ? (column.DefaultValue ?? SqlValue.Null) : SqlValue.Null;
    }

    /// <summary>Validates NOT NULL, CHECK, and column-level constraints for a row. Does not check uniqueness or FK.</summary>
    public static void ValidateRowConstraints(TableDef table, IReadOnlyList<SqlValue> values)
    {
        ArgumentNullException.ThrowIfNull(table);
        ArgumentNullException.ThrowIfNull(values);
        if (values.Count != table.Columns.Count)
            throw DbException.Constraint($"row width mismatch for table '{table.Name}': expected {table.Columns.Count}, got {values.Count}");

        for (int i = 0; i < table.Columns.Count; i++)
        {
            var col = table.Columns[i];
            var v = values[i];
            if (col.NotNull && v.IsNull)
                throw DbException.Constraint($"NOT NULL constraint failed: {table.Name}.{col.Name}");

            if (col.Check is not null)
            {
                var ok = col.Check.Expression.Evaluate(new Dictionary<string, SqlValue>(StringComparer.OrdinalIgnoreCase)
                {
                    [col.Name] = v,
                    // also provide whole row context by name
                }.WithRow(table, values), StringComparer.OrdinalIgnoreCase);
                // CHECK passes if result is TRUE or NULL (SQLite rule)
                if (ok == false)
                    throw DbException.Constraint($"CHECK constraint failed: {table.Name}.{col.Name}: {col.Check.ExpressionText}");
            }
        }

        foreach (var check in table.TableChecks)
        {
            var ok = check.Expression.Evaluate(BuildRowDictionary(table, values), StringComparer.OrdinalIgnoreCase);
            if (ok == false)
            {
                string label = check.Name is null ? check.ExpressionText : check.Name;
                throw DbException.Constraint($"CHECK constraint failed: {table.Name}: {label}");
            }
        }
    }

    /// <summary>Validates uniqueness against provided key sets. Key sets should include PK and all unique indexes/constraints.</summary>
    public static void ValidateUniqueness(TableDef table, IReadOnlyList<SqlValue> values, IEnumerable<UniqueKeySet> uniqueKeySets)
    {
        ArgumentNullException.ThrowIfNull(table);
        ArgumentNullException.ThrowIfNull(values);
        ArgumentNullException.ThrowIfNull(uniqueKeySets);

        foreach (var keySet in uniqueKeySets)
        {
            if (keySet.ContainsConflict(values))
            {
                var cols = string.Join(", ", keySet.ColumnOrdinals.Select(o => table.Columns[o].Name));
                string kind = keySet.IsPrimaryKey ? "PRIMARY KEY" : "UNIQUE";
                throw DbException.Constraint($"{kind} constraint failed: {table.Name}({cols})");
            }
        }
    }

    /// <summary>Validates foreign keys for a row against in-memory parent snapshots.</summary>
    public static void ValidateForeignKeys(TableDef table, IReadOnlyList<SqlValue> values, ForeignKeyParentSnapshot parentSnapshot)
    {
        ArgumentNullException.ThrowIfNull(table);
        ArgumentNullException.ThrowIfNull(values);
        ArgumentNullException.ThrowIfNull(parentSnapshot);

        foreach (var fk in EnumerateForeignKeys(table))
        {
            ValidateForeignKey(table, values, fk, parentSnapshot);
        }
    }

    /// <summary>Enumerates all foreign keys declared on a table (table-level and column-level).</summary>
    public static IEnumerable<ForeignKeyConstraint> EnumerateForeignKeys(TableDef table)
    {
        ArgumentNullException.ThrowIfNull(table);
        foreach (var fk in table.ForeignKeys) yield return fk;
        foreach (var col in table.Columns)
        {
            if (col.ForeignKey is not null) yield return col.ForeignKey;
        }
    }

    /// <summary>Validates a single foreign key constraint.</summary>
    public static void ValidateForeignKey(TableDef table, IReadOnlyList<SqlValue> values, ForeignKeyConstraint fk, ForeignKeyParentSnapshot parentSnapshot)
    {
        ArgumentNullException.ThrowIfNull(fk);
        ArgumentNullException.ThrowIfNull(parentSnapshot);

        var childValues = new SqlValue[fk.Columns.Count];
        for (int i = 0; i < fk.Columns.Count; i++)
        {
            var col = table.GetColumn(fk.Columns[i]);
            childValues[i] = values[col.Ordinal];
        }

        // If any FK component is NULL, SQLite does not require a parent match.
        if (childValues.Any(v => v.IsNull)) return;

        var parentColumns = fk.ParentColumns.Count > 0 ? fk.ParentColumns : ResolveParentPrimaryKeyColumns(parentSnapshot, fk.ParentTable, fk.Columns.Count);
        if (parentColumns.Count != childValues.Length)
            throw DbException.Constraint($"FOREIGN KEY mismatch: {table.Name}({string.Join(",", fk.Columns)}) references {fk.ParentTable}");

        if (!parentSnapshot.HasTable(fk.ParentTable))
            throw DbException.NotFound("table", fk.ParentTable);

        if (!parentSnapshot.ContainsKey(fk.ParentTable, parentColumns, childValues))
        {
            throw DbException.Constraint(
                $"FOREIGN KEY constraint failed: {table.Name}({string.Join(",", fk.Columns)}) -> {fk.ParentTable}({string.Join(",", parentColumns)})");
        }
    }

    /// <summary>Builds unique key sets for a table (PK + unique indexes + unique columns).</summary>
    public static List<UniqueKeySet> BuildUniqueKeySets(TableDef table)
    {
        ArgumentNullException.ThrowIfNull(table);
        var sets = new List<UniqueKeySet>();
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        if (table.PrimaryKeyColumns.Count > 0)
        {
            var cols = table.PrimaryKeyColumns.ToArray();
            var collations = cols.Select(o => table.Columns[o].Collation).ToArray();
            string name = table.PrimaryKeyName ?? $"pk_{table.Name}";
            sets.Add(new UniqueKeySet(name, cols, collations, isPrimaryKey: true));
            seen.Add(KeySignature(cols));
        }

        foreach (var col in table.Columns)
        {
            if (col.IsUnique)
            {
                var cols = new[] { col.Ordinal };
                var sig = KeySignature(cols);
                if (seen.Add(sig))
                    sets.Add(new UniqueKeySet($"uq_{table.Name}_{col.Name}", cols, new[] { col.Collation }, isPrimaryKey: false));
            }
        }

        foreach (var idx in table.Indexes)
        {
            if (!idx.IsUnique) continue;
            var cols = idx.Columns.Select(c => table.GetColumn(c.ColumnName).Ordinal).ToArray();
            var sig = KeySignature(cols);
            if (seen.Add(sig))
            {
                var collations = idx.Columns.Select((c, i) =>
                {
                    if (c.Collation.HasValue) return c.Collation.Value;
                    return table.Columns[cols[i]].Collation;
                }).ToArray();
                sets.Add(new UniqueKeySet(idx.Name, cols, collations, isPrimaryKey: false));
            }
        }

        return sets;
    }

    /// <summary>Builds a case-insensitive name-to-value dictionary for CHECK evaluation.</summary>
    public static Dictionary<string, SqlValue> BuildRowDictionary(TableDef table, IReadOnlyList<SqlValue> values)
    {
        var dict = new Dictionary<string, SqlValue>(StringComparer.OrdinalIgnoreCase);
        for (int i = 0; i < table.Columns.Count && i < values.Count; i++)
            dict[table.Columns[i].Name] = values[i];
        return dict;
    }

    private static IReadOnlyList<string> ResolveParentPrimaryKeyColumns(ForeignKeyParentSnapshot snapshot, string parentTable, int expectedCount)
    {
        // Without catalog context we cannot infer PK column names; caller should provide explicit parent columns.
        // Return empty to trigger mismatch error with clear message.
        return Array.Empty<string>();
    }

    private static string KeySignature(IReadOnlyList<int> cols) => string.Join(",", cols);
}

internal static class DictionaryExtensions
{
    public static Dictionary<string, SqlValue> WithRow(this Dictionary<string, SqlValue> dict, TableDef table, IReadOnlyList<SqlValue> values)
    {
        for (int i = 0; i < table.Columns.Count && i < values.Count; i++)
            dict[table.Columns[i].Name] = values[i];
        return dict;
    }
}
