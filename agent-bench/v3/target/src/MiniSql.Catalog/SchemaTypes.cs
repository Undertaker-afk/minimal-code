using MiniSql.Core;

namespace MiniSql.Catalog.Schema;

/// <summary>SQLite-like foreign key action.</summary>
public enum ForeignKeyAction : byte
{
    /// <summary>No action (checked at statement/transaction end in full engines; checked at operation here).</summary>
    NoAction = 0,
    /// <summary>Reject the change when children exist.</summary>
    Restrict = 1,
    /// <summary>Propagate the change to children.</summary>
    Cascade = 2,
    /// <summary>Set child FK columns to NULL.</summary>
    SetNull = 3,
    /// <summary>Set child FK columns to their default value.</summary>
    SetDefault = 4,
}

/// <summary>Supported built-in collation names.</summary>
public enum CatalogCollation : byte
{
    /// <summary>Byte-wise ordinal comparison.</summary>
    Binary = 0,
    /// <summary>Case-insensitive ordinal comparison for ASCII/Unicode case folding via invariant upper.</summary>
    NoCase = 1,
    /// <summary>Ignore trailing spaces before comparison.</summary>
    RTrim = 2,
}

/// <summary>Descriptor for a CHECK constraint attached to a column or table.</summary>
public sealed class CheckConstraint
{
    /// <summary>Optional constraint name.</summary>
    public string? Name { get; }

    /// <summary>Original expression text.</summary>
    public string ExpressionText { get; }

    /// <summary>Compiled evaluator for the expression.</summary>
    public Checks.CheckExpression Expression { get; }

    /// <summary>Creates a CHECK constraint from expression text.</summary>
    public CheckConstraint(string expressionText, string? name = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(expressionText);
        Name = name;
        ExpressionText = expressionText;
        Expression = Checks.CheckExpression.Parse(expressionText);
    }

    /// <inheritdoc />
    public override string ToString() => Name is null ? $"CHECK({ExpressionText})" : $"CONSTRAINT {Name} CHECK({ExpressionText})";
}

/// <summary>Descriptor for a FOREIGN KEY reference.</summary>
public sealed class ForeignKeyConstraint
{
    /// <summary>Optional constraint name.</summary>
    public string? Name { get; }

    /// <summary>Child column names in this table.</summary>
    public IReadOnlyList<string> Columns { get; }

    /// <summary>Referenced parent table name.</summary>
    public string ParentTable { get; }

    /// <summary>Referenced parent column names; empty means parent primary key.</summary>
    public IReadOnlyList<string> ParentColumns { get; }

    /// <summary>Action when a referenced parent row is deleted.</summary>
    public ForeignKeyAction OnDelete { get; }

    /// <summary>Action when a referenced parent key is updated.</summary>
    public ForeignKeyAction OnUpdate { get; }

    /// <summary>Creates a foreign key constraint descriptor.</summary>
    public ForeignKeyConstraint(
        IReadOnlyList<string> columns,
        string parentTable,
        IReadOnlyList<string>? parentColumns = null,
        ForeignKeyAction onDelete = ForeignKeyAction.NoAction,
        ForeignKeyAction onUpdate = ForeignKeyAction.NoAction,
        string? name = null)
    {
        if (columns is null || columns.Count == 0) throw new ArgumentException("FOREIGN KEY requires at least one column.", nameof(columns));
        ArgumentException.ThrowIfNullOrWhiteSpace(parentTable);
        Columns = columns.ToArray();
        ParentTable = parentTable;
        ParentColumns = parentColumns?.ToArray() ?? Array.Empty<string>();
        OnDelete = onDelete;
        OnUpdate = onUpdate;
        Name = name;
    }

    /// <inheritdoc />
    public override string ToString() => $"FOREIGN KEY({string.Join(",", Columns)}) REFERENCES {ParentTable}";
}

/// <summary>Column definition in a table schema.</summary>
public sealed class ColumnDef
{
    /// <summary>Column name (original case preserved).</summary>
    public string Name { get; }

    /// <summary>Declared type name as written in DDL.</summary>
    public string? DeclaredTypeName { get; }

    /// <summary>Declared type affinity.</summary>
    public TypeAffinity Affinity { get; }

    /// <summary>True when the column is NOT NULL.</summary>
    public bool NotNull { get; internal set; }

    /// <summary>True when the column is part of the table primary key.</summary>
    public bool IsPrimaryKey { get; internal set; }

    /// <summary>True when the column is an INTEGER PRIMARY KEY AUTOINCREMENT alias.</summary>
    public bool IsAutoIncrement { get; internal set; }

    /// <summary>True when the column has an explicit UNIQUE constraint.</summary>
    public bool IsUnique { get; internal set; }

    /// <summary>Default value; <c>null</c> means no explicit default (SQL NULL on omitted insert).</summary>
    public SqlValue? DefaultValue { get; }

    /// <summary>True when a DEFAULT clause was present, even if the default is SQL NULL.</summary>
    public bool HasDefault { get; }

    /// <summary>Collation used for text comparisons involving this column.</summary>
    public CatalogCollation Collation { get; }

    /// <summary>Optional column-level CHECK constraint.</summary>
    public CheckConstraint? Check { get; }

    /// <summary>Optional column-level foreign key reference.</summary>
    public ForeignKeyConstraint? ForeignKey { get; }

    /// <summary>Ordinal position in the table; set by <see cref="TableDef"/>.</summary>
    public int Ordinal { get; internal set; }

    /// <summary>Creates a column definition.</summary>
    public ColumnDef(
        string name,
        string? declaredTypeName = null,
        bool notNull = false,
        bool isPrimaryKey = false,
        bool isAutoIncrement = false,
        bool isUnique = false,
        bool hasDefault = false,
        SqlValue? defaultValue = null,
        CatalogCollation collation = CatalogCollation.Binary,
        CheckConstraint? check = null,
        ForeignKeyConstraint? foreignKey = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(name);
        if (isAutoIncrement && !isPrimaryKey)
            throw new ArgumentException("AUTOINCREMENT requires PRIMARY KEY.", nameof(isAutoIncrement));
        Name = name;
        DeclaredTypeName = declaredTypeName;
        Affinity = TypeAffinityRules.FromDeclaredType(declaredTypeName);
        NotNull = notNull || isPrimaryKey;
        IsPrimaryKey = isPrimaryKey;
        IsAutoIncrement = isAutoIncrement;
        IsUnique = isUnique;
        HasDefault = hasDefault;
        DefaultValue = hasDefault ? (defaultValue ?? SqlValue.Null) : null;
        Collation = collation;
        Check = check;
        ForeignKey = foreignKey;
    }

    /// <summary>Creates a mutable copy for ALTER TABLE operations.</summary>
    public ColumnDef Clone() => new(
        Name,
        DeclaredTypeName,
        NotNull,
        IsPrimaryKey,
        IsAutoIncrement,
        IsUnique,
        HasDefault,
        DefaultValue,
        Collation,
        Check,
        ForeignKey)
    {
        Ordinal = Ordinal,
    };

    /// <inheritdoc />
    public override string ToString() => $"{Name} {DeclaredTypeName ?? "BLOB"}";
}
