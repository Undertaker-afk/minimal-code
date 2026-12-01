using MiniSql.Core;

namespace MiniSql.Execution.Tables;

/// <summary>
/// Column definition for an in-memory table.
/// </summary>
public sealed class TableColumnDef
{
    /// <summary>Creates a column definition.</summary>
    public TableColumnDef(string name, SqlType? declaredType = null, TypeAffinity affinity = TypeAffinity.Blob, bool isPrimaryKey = false, bool isRowIdAlias = false)
    {
        Name = name ?? throw new ArgumentNullException(nameof(name));
        DeclaredType = declaredType;
        Affinity = affinity;
        IsPrimaryKey = isPrimaryKey;
        IsRowIdAlias = isRowIdAlias;
    }

    /// <summary>Column name.</summary>
    public string Name { get; }
    /// <summary>Declared SQL type, if any.</summary>
    public SqlType? DeclaredType { get; }
    /// <summary>Type affinity.</summary>
    public TypeAffinity Affinity { get; }
    /// <summary>Whether column is primary key.</summary>
    public bool IsPrimaryKey { get; }
    /// <summary>Whether column is an INTEGER PRIMARY KEY rowid alias.</summary>
    public bool IsRowIdAlias { get; }
}

/// <summary>
/// A stored table row with rowid.
/// </summary>
public sealed class TableRow
{
    /// <summary>Creates a stored table row.</summary>
    public TableRow(long rowId, SqlValue[] values)
    {
        RowId = rowId;
        Values = values ?? throw new ArgumentNullException(nameof(values));
    }

    /// <summary>The rowid.</summary>
    public long RowId { get; set; }

    /// <summary>Column values (excluding implicit rowid unless explicitly stored).</summary>
    public SqlValue[] Values { get; }

    /// <summary>Converts to a <see cref="Row"/>.</summary>
    public Row ToRow() => new(Values);

    /// <summary>Creates a copy.</summary>
    public TableRow Clone() => new(RowId, (SqlValue[])Values.Clone());
}

/// <summary>
/// Index key column descriptor.
/// </summary>
public sealed record IndexKeyColumn(int ColumnIndex, bool Descending = false, StringComparer? Collation = null);

/// <summary>
/// Immutable index key.
/// </summary>
public sealed class IndexKey : IEquatable<IndexKey>
{
    /// <summary>Creates an index key.</summary>
    public IndexKey(SqlValue[] values)
    {
        Values = values ?? throw new ArgumentNullException(nameof(values));
    }

    /// <summary>Key values.</summary>
    public SqlValue[] Values { get; }

    /// <inheritdoc />
    public bool Equals(IndexKey? other)
    {
        if (other is null || other.Values.Length != Values.Length) return false;
        for (int i = 0; i < Values.Length; i++)
        {
            if (!Values[i].Equals(other.Values[i])) return false;
        }
        return true;
    }

    /// <inheritdoc />
    public override bool Equals(object? obj) => Equals(obj as IndexKey);

    /// <inheritdoc />
    public override int GetHashCode()
    {
        var h = new HashCode();
        foreach (var v in Values) h.Add(v);
        return h.ToHashCode();
    }
}

/// <summary>
/// Comparer for index keys with optional per-column sort directions/collations.
/// </summary>
public sealed class IndexKeyComparer : IComparer<IndexKey>
{
    /// <summary>Singleton instance using ordinal text comparison per value and ascending order.</summary>
    public static readonly IndexKeyComparer Instance = new();

    /// <summary>Optional per-column sort directions/collations.</summary>
    public IReadOnlyList<IndexKeyColumn>? KeyColumns { get; init; }

    /// <inheritdoc />
    public int Compare(IndexKey? x, IndexKey? y)
    {
        if (ReferenceEquals(x, y)) return 0;
        if (x is null) return -1;
        if (y is null) return 1;
        int n = Math.Min(x.Values.Length, y.Values.Length);
        for (int i = 0; i < n; i++)
        {
            bool desc = KeyColumns is not null && i < KeyColumns.Count && KeyColumns[i].Descending;
            var cmp = SqlValue.Compare(x.Values[i], y.Values[i], KeyColumns is not null && i < KeyColumns.Count ? (KeyColumns[i].Collation ?? StringComparer.Ordinal) : StringComparer.Ordinal);
            if (desc) cmp = -cmp;
            if (cmp != 0) return cmp;
        }
        return x.Values.Length.CompareTo(y.Values.Length);
    }

    /// <summary>Creates a comparer for the given key columns.</summary>
    public static IComparer<IndexKey> Create(IReadOnlyList<IndexKeyColumn>? keyColumns)
    {
        if (keyColumns is null || keyColumns.Count == 0) return Instance;
        for (int i = 0; i < keyColumns.Count; i++)
        {
            if (keyColumns[i].Descending || keyColumns[i].Collation is not null) return new IndexKeyComparer { KeyColumns = keyColumns };
        }
        return Instance;
    }
}

/// <summary>
/// Sorted in-memory index mapping key to rowids.
/// </summary>
public sealed class InMemoryIndex
{
    private readonly SortedDictionary<IndexKey, List<long>> _map;

    /// <summary>Creates an index.</summary>
    public InMemoryIndex(string name, string tableName, IReadOnlyList<IndexKeyColumn> keyColumns, bool unique = false)
    {
        Name = name ?? throw new ArgumentNullException(nameof(name));
        TableName = tableName ?? throw new ArgumentNullException(nameof(tableName));
        KeyColumns = keyColumns ?? throw new ArgumentNullException(nameof(keyColumns));
        if (KeyColumns.Count == 0) throw new ArgumentException("Index requires at least one key column.", nameof(keyColumns));
        Unique = unique;
        _map = new SortedDictionary<IndexKey, List<long>>(IndexKeyComparer.Create(keyColumns));
    }

    /// <summary>Index name.</summary>
    public string Name { get; }
    /// <summary>Owning table name.</summary>
    public string TableName { get; }
    /// <summary>Key columns.</summary>
    public IReadOnlyList<IndexKeyColumn> KeyColumns { get; }
    /// <summary>Whether the index enforces uniqueness.</summary>
    public bool Unique { get; }

    /// <summary>Adds a key-rowid mapping.</summary>
    public void Add(IndexKey key, long rowId)
    {
        ArgumentNullException.ThrowIfNull(key);
        if (_map.TryGetValue(key, out var list))
        {
            if (Unique && list.Count > 0)
                throw DbException.Constraint($"UNIQUE constraint failed: index {Name}");
            for (int i = 0; i < list.Count; i++)
            {
                if (list[i] == rowId) return;
            }
            list.Add(rowId);
        }
        else
        {
            _map[key] = new List<long> { rowId };
        }
    }

    /// <summary>Removes a key-rowid mapping.</summary>
    public bool Remove(IndexKey key, long rowId)
    {
        ArgumentNullException.ThrowIfNull(key);
        if (!_map.TryGetValue(key, out var list)) return false;
        bool removed = list.Remove(rowId);
        if (list.Count == 0) _map.Remove(key);
        return removed;
    }

    /// <summary>Looks up rowids by exact key.</summary>
    public IReadOnlyList<long> Lookup(IndexKey key)
    {
        ArgumentNullException.ThrowIfNull(key);
        return _map.TryGetValue(key, out var list) ? list : Array.Empty<long>();
    }

    /// <summary>Scans a key range. Null lower/upper means unbounded on that side.</summary>
    public IEnumerable<(IndexKey Key, long RowId)> ScanRange(IndexKey? lower, bool lowerInclusive, IndexKey? upper, bool upperInclusive)
    {
        foreach (var kv in _map)
        {
            if (lower is not null)
            {
                int c = _map.Comparer.Compare(kv.Key, lower);
                if (c < 0 || (c == 0 && !lowerInclusive)) continue;
            }
            if (upper is not null)
            {
                int c = _map.Comparer.Compare(kv.Key, upper);
                if (c > 0 || (c == 0 && !upperInclusive)) continue;
            }
            var list = kv.Value;
            for (int i = 0; i < list.Count; i++) yield return (kv.Key, list[i]);
        }
    }

    /// <summary>Returns all entries in key order.</summary>
    public IEnumerable<(IndexKey Key, long RowId)> ScanAll()
    {
        foreach (var kv in _map)
        {
            for (int i = 0; i < kv.Value.Count; i++) yield return (kv.Key, kv.Value[i]);
        }
    }
}

/// <summary>
/// A simple in-memory table with rowids and optional indexes.
/// </summary>
public sealed class InMemoryTable
{
    private readonly Dictionary<long, TableRow> _rows = new();
    private readonly Dictionary<string, InMemoryIndex> _indexes = new(StringComparer.OrdinalIgnoreCase);
    private long _nextRowId = 1;

    /// <summary>Creates an in-memory table.</summary>
    public InMemoryTable(string name, IReadOnlyList<TableColumnDef> columns)
    {
        Name = name ?? throw new ArgumentNullException(nameof(name));
        Columns = columns ?? throw new ArgumentNullException(nameof(columns));
    }

    /// <summary>Table name.</summary>
    public string Name { get; }

    /// <summary>Column definitions.</summary>
    public IReadOnlyList<TableColumnDef> Columns { get; }

    /// <summary>Rows keyed by rowid.</summary>
    public IReadOnlyDictionary<long, TableRow> Rows => _rows;

    /// <summary>Indexes on the table.</summary>
    public IReadOnlyDictionary<string, InMemoryIndex> Indexes => _indexes;

    /// <summary>Number of rows.</summary>
    public int Count => _rows.Count;

    /// <summary>Gets the next rowid that would be assigned.</summary>
    public long NextRowId => _nextRowId;

    /// <summary>Allocates a new rowid.</summary>
    public long AllocateRowId()
    {
        long id = _nextRowId++;
        while (_rows.ContainsKey(id)) id = _nextRowId++;
        return id;
    }

    /// <summary>Sets next rowid counter (used by tests/import).</summary>
    public void SetNextRowId(long nextRowId)
    {
        if (nextRowId < 1) nextRowId = 1;
        _nextRowId = nextRowId;
    }

    /// <summary>Adds an index to the table and builds it from existing rows.</summary>
    public void AddIndex(InMemoryIndex index)
    {
        ArgumentNullException.ThrowIfNull(index);
        if (!string.Equals(index.TableName, Name, StringComparison.OrdinalIgnoreCase))
            throw new DbException(DbErrorCode.Misuse, $"Index {index.Name} belongs to table {index.TableName}, not {Name}.");
        if (_indexes.ContainsKey(index.Name))
            throw DbException.Constraint($"Index already exists: {index.Name}");
        foreach (var row in _rows.Values)
        {
            index.Add(MakeKey(index, row), row.RowId);
        }
        _indexes[index.Name] = index;
    }

    /// <summary>Creates and adds an index.</summary>
    public InMemoryIndex CreateIndex(string name, IReadOnlyList<IndexKeyColumn> keyColumns, bool unique = false)
    {
        var idx = new InMemoryIndex(name, Name, keyColumns, unique);
        AddIndex(idx);
        return idx;
    }

    /// <summary>Gets an index by name or null.</summary>
    public InMemoryIndex? GetIndex(string name)
    {
        return _indexes.TryGetValue(name, out var idx) ? idx : null;
    }

    /// <summary>Inserts a row, assigning a rowid if needed.</summary>
    public TableRow Insert(SqlValue[] values, long? explicitRowId = null)
    {
        if (values.Length != Columns.Count)
            throw new DbException(DbErrorCode.Constraint, $"Table {Name} expects {Columns.Count} columns but got {values.Length}.");

        long rowId = explicitRowId ?? AllocateRowId();
        if (_rows.ContainsKey(rowId))
            throw DbException.Constraint($"PRIMARY KEY constraint failed: {Name}.rowid");

        // Apply affinity and rowid alias.
        var stored = new SqlValue[values.Length];
        for (int i = 0; i < values.Length; i++)
        {
            stored[i] = Expressions.ExprCoercion.ApplyAffinity(values[i], Columns[i].Affinity);
            if (Columns[i].IsRowIdAlias)
            {
                if (stored[i].IsNull) stored[i] = SqlValue.FromInteger(rowId);
                else rowId = stored[i].AsInteger;
            }
        }

        if (explicitRowId.HasValue && _rows.ContainsKey(rowId))
            throw DbException.Constraint($"PRIMARY KEY constraint failed: {Name}.rowid");

        var row = new TableRow(rowId, stored);

        // Check unique indexes before mutating.
        foreach (var idx in _indexes.Values)
        {
            var key = MakeKey(idx, row);
            if (idx.Unique && idx.Lookup(key).Count > 0)
                throw DbException.Constraint($"UNIQUE constraint failed: index {idx.Name}");
        }

        _rows[rowId] = row;
        if (rowId >= _nextRowId) _nextRowId = rowId + 1;
        foreach (var idx in _indexes.Values)
        {
            idx.Add(MakeKey(idx, row), rowId);
        }
        return row;
    }

    /// <summary>Deletes a row by rowid.</summary>
    public bool Delete(long rowId)
    {
        if (!_rows.TryGetValue(rowId, out var row)) return false;
        foreach (var idx in _indexes.Values)
        {
            idx.Remove(MakeKey(idx, row), rowId);
        }
        _rows.Remove(rowId);
        return true;
    }

    /// <summary>Updates a row by rowid and returns the stored row.</summary>
    public TableRow? UpdateRow(long rowId, SqlValue[] newValues)
    {
        if (!_rows.TryGetValue(rowId, out var oldRow)) return null;
        if (newValues.Length != Columns.Count)
            throw new DbException(DbErrorCode.Constraint, $"Table {Name} expects {Columns.Count} columns but got {newValues.Length}.");

        var stored = new SqlValue[newValues.Length];
        long newRowId = rowId;
        for (int i = 0; i < newValues.Length; i++)
        {
            stored[i] = Expressions.ExprCoercion.ApplyAffinity(newValues[i], Columns[i].Affinity);
            if (Columns[i].IsRowIdAlias && !stored[i].IsNull)
            {
                newRowId = stored[i].AsInteger;
            }
        }

        if (newRowId != rowId && _rows.ContainsKey(newRowId))
            throw DbException.Constraint($"PRIMARY KEY constraint failed: {Name}.rowid");

        var newRow = new TableRow(newRowId, stored);

        // Check unique constraints (ignore same rowid).
        foreach (var idx in _indexes.Values)
        {
            var newKey = MakeKey(idx, newRow);
            if (idx.Unique)
            {
                var existing = idx.Lookup(newKey);
                if (existing.Any(r => r != rowId))
                    throw DbException.Constraint($"UNIQUE constraint failed: index {idx.Name}");
            }
        }

        foreach (var idx in _indexes.Values) idx.Remove(MakeKey(idx, oldRow), rowId);
        _rows.Remove(rowId);
        _rows[newRowId] = newRow;
        if (newRowId >= _nextRowId) _nextRowId = newRowId + 1;
        foreach (var idx in _indexes.Values) idx.Add(MakeKey(idx, newRow), newRowId);
        return newRow;
    }

    /// <summary>Updates a row by rowid.</summary>
    public bool Update(long rowId, SqlValue[] newValues) => UpdateRow(rowId, newValues) is not null;

    /// <summary>Gets a row by rowid.</summary>
    public TableRow? Get(long rowId) => _rows.TryGetValue(rowId, out var r) ? r : null;

    /// <summary>Gets a row by rowid (alias).</summary>
    public TableRow? GetRow(long rowId) => Get(rowId);

    /// <summary>Scans all rows in rowid order.</summary>
    public IEnumerable<TableRow> ScanAll()
    {
        foreach (var kv in _rows.OrderBy(k => k.Key)) yield return kv.Value;
    }

    /// <summary>Scans all rows in rowid order (alias).</summary>
    public IEnumerable<TableRow> Scan() => ScanAll();

    /// <summary>Returns the zero-based column index for the given name, or -1.</summary>
    public int GetColumnIndex(string name)
    {
        for (int i = 0; i < Columns.Count; i++)
        {
            if (string.Equals(Columns[i].Name, name, StringComparison.OrdinalIgnoreCase))
                return i;
        }
        return -1;
    }

    /// <summary>Returns the zero-based column index for the given name; throws if missing.</summary>
    public int GetRequiredColumnIndex(string name)
    {
        int idx = GetColumnIndex(name);
        if (idx < 0) throw DbException.NotFound("column", $"{Name}.{name}");
        return idx;
    }

    private static IndexKey MakeKey(InMemoryIndex index, TableRow row)
    {
        var vals = new SqlValue[index.KeyColumns.Count];
        for (int i = 0; i < index.KeyColumns.Count; i++)
        {
            int colIdx = index.KeyColumns[i].ColumnIndex;
            vals[i] = colIdx >= 0 && colIdx < row.Values.Length ? row.Values[colIdx] : SqlValue.Null;
        }
        return new IndexKey(vals);
    }
}

/// <summary>
/// In-memory store of named tables.
/// </summary>
public sealed class TableStore
{
    private readonly Dictionary<string, InMemoryTable> _tables = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>Tables in the store.</summary>
    public IReadOnlyDictionary<string, InMemoryTable> Tables => _tables;

    /// <summary>Creates a table.</summary>
    public InMemoryTable CreateTable(string name, IReadOnlyList<TableColumnDef> columns)
    {
        if (_tables.ContainsKey(name))
            throw DbException.Constraint($"Table already exists: {name}");
        var t = new InMemoryTable(name, columns);
        _tables[name] = t;
        return t;
    }

    /// <summary>Adds an existing table object.</summary>
    public void AddTable(InMemoryTable table)
    {
        ArgumentNullException.ThrowIfNull(table);
        if (_tables.ContainsKey(table.Name))
            throw DbException.Constraint($"Table already exists: {table.Name}");
        _tables[table.Name] = table;
    }

    /// <summary>Gets a table by name.</summary>
    public InMemoryTable GetTable(string name)
    {
        if (!_tables.TryGetValue(name, out var t)) throw DbException.NotFound("table", name);
        return t;
    }

    /// <summary>Tries to get a table by name.</summary>
    public bool TryGetTable(string name, out InMemoryTable? table) => _tables.TryGetValue(name, out table);

    /// <summary>Drops a table.</summary>
    public bool DropTable(string name) => _tables.Remove(name);

    /// <summary>Returns table names.</summary>
    public IReadOnlyList<string> TableNames() => _tables.Keys.OrderBy(k => k, StringComparer.OrdinalIgnoreCase).ToArray();
}