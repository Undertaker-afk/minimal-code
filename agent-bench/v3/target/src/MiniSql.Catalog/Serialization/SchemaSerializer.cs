using System.Text;
using MiniSql.Catalog.Schema;
using MiniSql.Core;

namespace MiniSql.Catalog.Serialization;

/// <summary>
/// Serializes a <see cref="Catalog"/> to sqlite_schema-like rows and to a compact binary payload.
/// </summary>
/// <remarks>
/// <para>
/// The sqlite_schema shape mirrors SQLite's system table:
/// <c>(type TEXT, name TEXT, tbl_name TEXT, rootpage INTEGER, sql TEXT)</c>.
/// </para>
/// <para>
/// The binary format is a small, versioned envelope written with <see cref="ByteWriter"/> so that
/// catalog snapshots can be persisted or transported deterministically.
/// </para>
/// </remarks>
public static class SchemaSerializer
{
    private const uint Magic = 0x4D534341; // "MSCA"
    private const ushort FormatVersion = 1;

    /// <summary>
    /// Builds sqlite_schema-like rows for all catalog objects in deterministic order:
    /// tables by name, then indexes, views, and triggers by name.
    /// </summary>
    public static IReadOnlyList<Row> ToSqliteSchemaRows(Catalog catalog)
    {
        ArgumentNullException.ThrowIfNull(catalog);
        var rows = new List<Row>();

        foreach (var table in catalog.Tables.OrderBy(t => t.Name, StringComparer.OrdinalIgnoreCase))
        {
            rows.Add(MakeSchemaRow("table", table.Name, table.Name, 0, BuildCreateTableSql(table)));
            foreach (var index in table.Indexes
                         .Where(i => !i.IsImplicit)
                         .OrderBy(i => i.Name, StringComparer.OrdinalIgnoreCase))
            {
                rows.Add(MakeSchemaRow("index", index.Name, table.Name, 0, BuildCreateIndexSql(index)));
            }
        }

        foreach (var view in catalog.Views.OrderBy(v => v.Name, StringComparer.OrdinalIgnoreCase))
            rows.Add(MakeSchemaRow("view", view.Name, view.Name, 0, BuildCreateViewSql(view)));

        foreach (var trigger in catalog.Triggers.OrderBy(t => t.Name, StringComparer.OrdinalIgnoreCase))
            rows.Add(MakeSchemaRow("trigger", trigger.Name, trigger.TableName, 0, BuildCreateTriggerSql(trigger)));

        return rows;
    }

    /// <summary>Returns the canonical sqlite_schema column names.</summary>
    public static IReadOnlyList<string> SqliteSchemaColumns { get; } =
        ["type", "name", "tbl_name", "rootpage", "sql"];

    /// <summary>
    /// Serializes the catalog to a compact binary payload using <see cref="ByteWriter"/>.
    /// </summary>
    public static byte[] WriteBinary(Catalog catalog)
    {
        ArgumentNullException.ThrowIfNull(catalog);
        var w = new ByteWriter(1024);
        w.WriteUInt32(Magic);
        w.WriteUInt16(FormatVersion);
        w.WriteUInt16(0); // flags/reserved
        w.WriteVarUInt((ulong)catalog.SchemaVersion);

        var tables = catalog.Tables.OrderBy(t => t.Name, StringComparer.OrdinalIgnoreCase).ToArray();
        w.WriteVarUInt((ulong)tables.Length);
        foreach (var table in tables)
            WriteTable(w, table);

        var views = catalog.Views.OrderBy(v => v.Name, StringComparer.OrdinalIgnoreCase).ToArray();
        w.WriteVarUInt((ulong)views.Length);
        foreach (var view in views)
        {
            w.WriteString(view.Name);
            w.WriteString(view.Sql);
            w.WriteVarUInt((ulong)view.ColumnNames.Count);
            foreach (var c in view.ColumnNames) w.WriteString(c);
        }

        var triggers = catalog.Triggers.OrderBy(t => t.Name, StringComparer.OrdinalIgnoreCase).ToArray();
        w.WriteVarUInt((ulong)triggers.Length);
        foreach (var trigger in triggers)
        {
            w.WriteString(trigger.Name);
            w.WriteString(trigger.TableName);
            w.WriteString(trigger.BodySql);
            w.WriteByte((byte)trigger.Timing);
            w.WriteByte((byte)trigger.Event);
            w.WriteByte(trigger.ForEachRow ? (byte)1 : (byte)0);
            w.WriteString(trigger.WhenExpression ?? string.Empty);
            w.WriteVarUInt((ulong)trigger.UpdateColumns.Count);
            foreach (var uc in trigger.UpdateColumns) w.WriteString(uc);
        }

        return w.ToArray();
    }

    /// <summary>
    /// Reads a binary catalog payload produced by <see cref="WriteBinary"/>.
    /// </summary>
    public static Catalog ReadBinary(ReadOnlySpan<byte> payload)
    {
        var r = new ByteReader(payload);
        uint magic = r.ReadUInt32();
        if (magic != Magic)
            throw DbException.Corrupt($"Invalid catalog payload magic: 0x{magic:X8}.");
        ushort version = r.ReadUInt16();
        if (version != FormatVersion)
            throw DbException.Corrupt($"Unsupported catalog payload version {version}.");
        _ = r.ReadUInt16(); // reserved
        int schemaVersion = checked((int)r.ReadVarUInt());

        var catalog = new Catalog();
        int tableCount = checked((int)r.ReadVarUInt());
        for (int i = 0; i < tableCount; i++)
        {
            var table = ReadTable(ref r);
            catalog.CreateTable(table);
        }

        int viewCount = checked((int)r.ReadVarUInt());
        for (int i = 0; i < viewCount; i++)
        {
            var name = r.ReadString();
            var sql = r.ReadString();
            int cn = checked((int)r.ReadVarUInt());
            var cols = new string[cn];
            for (int c = 0; c < cn; c++) cols[c] = r.ReadString();
            catalog.CreateView(new ViewDef(name, sql, cols));
        }

        int triggerCount = checked((int)r.ReadVarUInt());
        for (int i = 0; i < triggerCount; i++)
        {
            var name = r.ReadString();
            var tableName = r.ReadString();
            var bodySql = r.ReadString();
            var timing = (TriggerTiming)r.ReadByte();
            var evt = (TriggerEvent)r.ReadByte();
            bool forEachRow = r.ReadByte() != 0;
            string when = r.ReadString();
            int ucCount = checked((int)r.ReadVarUInt());
            var updateCols = new string[ucCount];
            for (int u = 0; u < ucCount; u++) updateCols[u] = r.ReadString();
            catalog.CreateTrigger(new TriggerDef(
                name,
                tableName,
                timing,
                evt,
                bodySql,
                updateCols,
                forEachRow,
                string.IsNullOrEmpty(when) ? null : when));
        }

        catalog.SetSchemaVersion(schemaVersion);
        return catalog;
    }

    /// <summary>Sets the schema version/cookie for round-trip restoration. Use with care.</summary>
    public static void SetSchemaVersion(this Catalog catalog, int version)
    {
        ArgumentNullException.ThrowIfNull(catalog);
        if (version < 0) throw new ArgumentOutOfRangeException(nameof(version));
        catalog.SchemaVersion = version;
    }

    /// <summary>Builds a CREATE TABLE SQL statement for a table definition.</summary>
    public static string BuildCreateTableSql(TableDef table)
    {
        ArgumentNullException.ThrowIfNull(table);
        var sb = new StringBuilder();
        sb.Append("CREATE TABLE ").Append(QuoteIdentifier(table.Name)).Append(" (");

        bool first = true;
        foreach (var col in table.Columns)
        {
            if (!first) sb.Append(", ");
            first = false;
            AppendColumnSql(sb, col, table);
        }

        if (table.PrimaryKeyColumns.Count > 1)
        {
            sb.Append(", PRIMARY KEY (");
            sb.AppendJoin(", ", table.PrimaryKeyColumns.Select(i => QuoteIdentifier(table.Columns[i].Name)));
            sb.Append(')');
        }

        foreach (var fk in table.ForeignKeys)
        {
            sb.Append(", ");
            AppendTableForeignKeySql(sb, fk);
        }

        foreach (var check in table.TableChecks)
        {
            sb.Append(", ");
            if (!string.IsNullOrWhiteSpace(check.Name))
                sb.Append("CONSTRAINT ").Append(QuoteIdentifier(check.Name!)).Append(' ');
            sb.Append("CHECK (").Append(check.ExpressionText).Append(')');
        }

        sb.Append(')');
        return sb.ToString();
    }

    /// <summary>Builds a CREATE INDEX SQL statement.</summary>
    public static string BuildCreateIndexSql(IndexDef index)
    {
        ArgumentNullException.ThrowIfNull(index);
        var sb = new StringBuilder();
        sb.Append("CREATE ");
        if (index.IsUnique) sb.Append("UNIQUE ");
        sb.Append("INDEX ").Append(QuoteIdentifier(index.Name));
        sb.Append(" ON ").Append(QuoteIdentifier(index.TableName)).Append(" (");
        sb.AppendJoin(", ", index.Columns.Select(c =>
        {
            var s = QuoteIdentifier(c.ColumnName);
            if (c.Collation.HasValue) s += " COLLATE " + c.Collation.Value.ToString().ToUpperInvariant();
            if (c.Order == SortOrder.Desc) s += " DESC";
            return s;
        }));
        sb.Append(')');
        if (!string.IsNullOrWhiteSpace(index.WhereExpression))
            sb.Append(" WHERE ").Append(index.WhereExpression);
        return sb.ToString();
    }

    /// <summary>Builds a CREATE VIEW SQL statement.</summary>
    public static string BuildCreateViewSql(ViewDef view)
    {
        ArgumentNullException.ThrowIfNull(view);
        var sql = view.Sql.Trim();
        if (sql.StartsWith("CREATE ", StringComparison.OrdinalIgnoreCase))
            return sql;
        return $"CREATE VIEW {QuoteIdentifier(view.Name)} AS {sql}";
    }

    /// <summary>Builds a CREATE TRIGGER SQL statement.</summary>
    public static string BuildCreateTriggerSql(TriggerDef trigger)
    {
        ArgumentNullException.ThrowIfNull(trigger);
        var sql = trigger.BodySql.Trim();
        if (sql.StartsWith("CREATE ", StringComparison.OrdinalIgnoreCase))
            return sql;
        var sb = new StringBuilder();
        sb.Append("CREATE TRIGGER ").Append(QuoteIdentifier(trigger.Name)).Append(' ');
        sb.Append(trigger.Timing switch
        {
            TriggerTiming.Before => "BEFORE ",
            TriggerTiming.After => "AFTER ",
            TriggerTiming.InsteadOf => "INSTEAD OF ",
            _ => "AFTER ",
        });
        sb.Append(trigger.Event.ToString().ToUpperInvariant());
        if (trigger.Event == TriggerEvent.Update && trigger.UpdateColumns.Count > 0)
            sb.Append(" OF ").AppendJoin(", ", trigger.UpdateColumns.Select(QuoteIdentifier));
        sb.Append(" ON ").Append(QuoteIdentifier(trigger.TableName));
        if (trigger.ForEachRow) sb.Append(" FOR EACH ROW");
        if (!string.IsNullOrWhiteSpace(trigger.WhenExpression))
            sb.Append(" WHEN ").Append(trigger.WhenExpression);
        sb.Append(" BEGIN ").Append(sql).Append(" END");
        return sb.ToString();
    }

    private static Row MakeSchemaRow(string type, string name, string tblName, int rootPage, string sql)
    {
        return new Row([
            SqlValue.FromText(type),
            SqlValue.FromText(name),
            SqlValue.FromText(tblName),
            SqlValue.FromInteger(rootPage),
            SqlValue.FromText(sql),
        ]);
    }

    private static void AppendColumnSql(StringBuilder sb, ColumnDef col, TableDef table)
    {
        sb.Append(QuoteIdentifier(col.Name));
        if (!string.IsNullOrWhiteSpace(col.DeclaredTypeName))
            sb.Append(' ').Append(col.DeclaredTypeName);

        bool inlinePk = col.IsPrimaryKey && table.PrimaryKeyColumns.Count == 1 && table.PrimaryKeyColumns[0] == col.Ordinal;
        if (inlinePk)
        {
            sb.Append(" PRIMARY KEY");
            if (col.IsAutoIncrement) sb.Append(" AUTOINCREMENT");
        }
        if (col.NotNull && !inlinePk) sb.Append(" NOT NULL");
        if (col.IsUnique && !inlinePk) sb.Append(" UNIQUE");
        if (col.HasDefault)
        {
            sb.Append(" DEFAULT ");
            sb.Append(FormatDefault(col.DefaultValue ?? SqlValue.Null));
        }
        if (col.Collation != CatalogCollation.Binary)
            sb.Append(" COLLATE ").Append(col.Collation.ToString().ToUpperInvariant());
        if (col.Check is not null)
        {
            sb.Append(" CHECK (").Append(col.Check.ExpressionText).Append(')');
        }
        if (col.ForeignKey is not null)
        {
            sb.Append(" REFERENCES ").Append(QuoteIdentifier(col.ForeignKey.ParentTable));
            if (col.ForeignKey.ParentColumns.Count > 0)
            {
                sb.Append(" (");
                sb.AppendJoin(", ", col.ForeignKey.ParentColumns.Select(QuoteIdentifier));
                sb.Append(')');
            }
            AppendForeignKeyAction(sb, "ON DELETE", col.ForeignKey.OnDelete);
            AppendForeignKeyAction(sb, "ON UPDATE", col.ForeignKey.OnUpdate);
        }
    }

    private static void AppendTableForeignKeySql(StringBuilder sb, ForeignKeyConstraint fk)
    {
        if (!string.IsNullOrWhiteSpace(fk.Name))
            sb.Append("CONSTRAINT ").Append(QuoteIdentifier(fk.Name!)).Append(' ');
        sb.Append("FOREIGN KEY (");
        sb.AppendJoin(", ", fk.Columns.Select(QuoteIdentifier));
        sb.Append(") REFERENCES ").Append(QuoteIdentifier(fk.ParentTable));
        if (fk.ParentColumns.Count > 0)
        {
            sb.Append(" (");
            sb.AppendJoin(", ", fk.ParentColumns.Select(QuoteIdentifier));
            sb.Append(')');
        }
        AppendForeignKeyAction(sb, "ON DELETE", fk.OnDelete);
        AppendForeignKeyAction(sb, "ON UPDATE", fk.OnUpdate);
    }

    private static void AppendForeignKeyAction(StringBuilder sb, string clause, ForeignKeyAction action)
    {
        var text = action switch
        {
            ForeignKeyAction.NoAction => null,
            ForeignKeyAction.Restrict => "RESTRICT",
            ForeignKeyAction.Cascade => "CASCADE",
            ForeignKeyAction.SetNull => "SET NULL",
            ForeignKeyAction.SetDefault => "SET DEFAULT",
            _ => null,
        };
        if (text is not null)
            sb.Append(' ').Append(clause).Append(' ').Append(text);
    }

    private static string FormatDefault(SqlValue value)
    {
        if (value.IsNull) return "NULL";
        return value.Type switch
        {
            SqlType.Integer => value.AsInteger.ToString(System.Globalization.CultureInfo.InvariantCulture),
            SqlType.Real => SqlValue.FormatReal(value.AsReal),
            SqlType.Text => value.ToSqlLiteral(),
            SqlType.Blob => value.ToSqlLiteral(),
            _ => "NULL",
        };
    }

    private static void WriteTable(ByteWriter w, TableDef table)
    {
        w.WriteString(table.Name);
        w.WriteByte(table.WithoutRowId ? (byte)1 : (byte)0);
        w.WriteVarUInt((ulong)table.AutoIncrementCounter);

        w.WriteVarUInt((ulong)table.Columns.Count);
        foreach (var col in table.Columns)
            WriteColumn(w, col);

        w.WriteVarUInt((ulong)table.PrimaryKeyColumns.Count);
        foreach (var pk in table.PrimaryKeyColumns)
            w.WriteVarUInt((ulong)pk);
        w.WriteString(table.PrimaryKeyName ?? string.Empty);

        w.WriteVarUInt((ulong)table.TableChecks.Count);
        foreach (var check in table.TableChecks)
            WriteCheck(w, check);

        w.WriteVarUInt((ulong)table.ForeignKeys.Count);
        foreach (var fk in table.ForeignKeys)
            WriteForeignKey(w, fk);

        var indexes = table.Indexes.OrderBy(i => i.Name, StringComparer.OrdinalIgnoreCase).ToArray();
        w.WriteVarUInt((ulong)indexes.Length);
        foreach (var index in indexes)
            WriteIndex(w, index);
    }

    private static TableDef ReadTable(ref ByteReader r)
    {
        string name = r.ReadString();
        bool withoutRowId = r.ReadByte() != 0;
        long autoInc = checked((long)r.ReadVarUInt());

        int colCount = checked((int)r.ReadVarUInt());
        var columns = new List<ColumnDef>(colCount);
        for (int i = 0; i < colCount; i++)
            columns.Add(ReadColumn(ref r));

        int pkCount = checked((int)r.ReadVarUInt());
        var pkCols = new List<string>(pkCount);
        for (int i = 0; i < pkCount; i++)
        {
            int ord = checked((int)r.ReadVarUInt());
            if (ord >= 0 && ord < columns.Count) pkCols.Add(columns[ord].Name);
        }
        string pkName = r.ReadString();
        if (string.IsNullOrEmpty(pkName)) pkName = null!;

        int checkCount = checked((int)r.ReadVarUInt());
        var checks = new List<CheckConstraint>(checkCount);
        for (int i = 0; i < checkCount; i++)
            checks.Add(ReadCheck(ref r));

        int fkCount = checked((int)r.ReadVarUInt());
        var fks = new List<ForeignKeyConstraint>(fkCount);
        for (int i = 0; i < fkCount; i++)
            fks.Add(ReadForeignKey(ref r));

        var table = new TableDef(
                name,
                columns,
                checks,
                fks,
                string.IsNullOrEmpty(pkName) ? null : pkName,
                pkCols,
                "main",
                withoutRowId,
                false);
        table.AutoIncrementCounter = autoInc;

        int idxCount = checked((int)r.ReadVarUInt());
        for (int i = 0; i < idxCount; i++)
        {
            var idx = ReadIndex(ref r);
            table.AddIndex(idx);
        }

        return table;
    }

    private static void WriteColumn(ByteWriter w, ColumnDef col)
    {
        w.WriteString(col.Name);
        w.WriteString(col.DeclaredTypeName ?? string.Empty);
        w.WriteByte(col.NotNull ? (byte)1 : (byte)0);
        w.WriteByte(col.IsPrimaryKey ? (byte)1 : (byte)0);
        w.WriteByte(col.IsAutoIncrement ? (byte)1 : (byte)0);
        w.WriteByte(col.IsUnique ? (byte)1 : (byte)0);
        w.WriteByte(col.HasDefault ? (byte)1 : (byte)0);
        if (col.HasDefault)
            w.WriteValue(col.DefaultValue ?? SqlValue.Null);
        w.WriteByte((byte)col.Collation);
        w.WriteByte(col.Check is not null ? (byte)1 : (byte)0);
        if (col.Check is not null) WriteCheck(w, col.Check);
        w.WriteByte(col.ForeignKey is not null ? (byte)1 : (byte)0);
        if (col.ForeignKey is not null) WriteForeignKey(w, col.ForeignKey);
    }

    private static ColumnDef ReadColumn(ref ByteReader r)
    {
        string name = r.ReadString();
        string declaredType = r.ReadString();
        bool notNull = r.ReadByte() != 0;
        bool isPk = r.ReadByte() != 0;
        bool autoInc = r.ReadByte() != 0;
        bool isUnique = r.ReadByte() != 0;
        bool hasDefault = r.ReadByte() != 0;
        SqlValue? defaultValue = hasDefault ? r.ReadValue() : null;
        var collation = (CatalogCollation)r.ReadByte();
        CheckConstraint? check = r.ReadByte() != 0 ? ReadCheck(ref r) : null;
        ForeignKeyConstraint? fk = r.ReadByte() != 0 ? ReadForeignKey(ref r) : null;
        return new ColumnDef(name, string.IsNullOrEmpty(declaredType) ? null : declaredType, notNull, isPk, autoInc, isUnique, hasDefault, defaultValue, collation, check, fk);
    }

    private static void WriteCheck(ByteWriter w, CheckConstraint check)
    {
        w.WriteString(check.Name ?? string.Empty);
        w.WriteString(check.ExpressionText);
    }

    private static CheckConstraint ReadCheck(ref ByteReader r)
    {
        string name = r.ReadString();
        string expr = r.ReadString();
        return new CheckConstraint(expr, string.IsNullOrEmpty(name) ? null : name);
    }

    private static void WriteForeignKey(ByteWriter w, ForeignKeyConstraint fk)
    {
        w.WriteString(fk.Name ?? string.Empty);
        w.WriteVarUInt((ulong)fk.Columns.Count);
        foreach (var c in fk.Columns) w.WriteString(c);
        w.WriteString(fk.ParentTable);
        w.WriteVarUInt((ulong)fk.ParentColumns.Count);
        foreach (var c in fk.ParentColumns) w.WriteString(c);
        w.WriteByte((byte)fk.OnDelete);
        w.WriteByte((byte)fk.OnUpdate);
    }

    private static ForeignKeyConstraint ReadForeignKey(ref ByteReader r)
    {
        string name = r.ReadString();
        int colCount = checked((int)r.ReadVarUInt());
        var cols = new string[colCount];
        for (int i = 0; i < colCount; i++) cols[i] = r.ReadString();
        string parentTable = r.ReadString();
        int pCount = checked((int)r.ReadVarUInt());
        var pCols = new string[pCount];
        for (int i = 0; i < pCount; i++) pCols[i] = r.ReadString();
        var onDelete = (ForeignKeyAction)r.ReadByte();
        var onUpdate = (ForeignKeyAction)r.ReadByte();
        return new ForeignKeyConstraint(cols, parentTable, pCols, onDelete, onUpdate, string.IsNullOrEmpty(name) ? null : name);
    }

    private static void WriteIndex(ByteWriter w, IndexDef index)
    {
        w.WriteString(index.Name);
        w.WriteString(index.TableName);
        w.WriteByte(index.IsUnique ? (byte)1 : (byte)0);
        w.WriteByte(index.IsImplicit ? (byte)1 : (byte)0);
        w.WriteString(index.WhereExpression ?? string.Empty);
        w.WriteVarUInt((ulong)index.Columns.Count);
        foreach (var c in index.Columns)
        {
            w.WriteString(c.ColumnName);
            w.WriteByte((byte)c.Order);
            w.WriteByte(c.Collation.HasValue ? (byte)1 : (byte)0);
            if (c.Collation.HasValue) w.WriteByte((byte)c.Collation.Value);
        }
    }

    private static IndexDef ReadIndex(ref ByteReader r)
    {
        string name = r.ReadString();
        string tableName = r.ReadString();
        bool isUnique = r.ReadByte() != 0;
        bool isImplicit = r.ReadByte() != 0;
        string where = r.ReadString();
        int colCount = checked((int)r.ReadVarUInt());
        var cols = new List<IndexColumn>(colCount);
        for (int i = 0; i < colCount; i++)
        {
            string colName = r.ReadString();
            var order = (SortOrder)r.ReadByte();
            CatalogCollation? collation = r.ReadByte() != 0 ? (CatalogCollation)r.ReadByte() : null;
            cols.Add(new IndexColumn(colName, order, collation));
        }
        return new IndexDef(name, tableName, cols, isUnique, isImplicit, string.IsNullOrEmpty(where) ? null : where);
    }

    /// <summary>Quotes an identifier for SQL emission.</summary>
    public static string QuoteIdentifier(string identifier)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(identifier);
        return "\"" + identifier.Replace("\"", "\"\"") + "\"";
    }
}
