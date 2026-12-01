namespace MiniSql.Planner.ExpressionTree;

/// <summary>
/// A column reference in an expression, identified by table name and column name.
/// Either or both may be null for unqualified or cross-table references.
/// </summary>
public sealed class ColumnRef
{
    /// <summary>The table name this column belongs to, or null for unqualified.</summary>
    public readonly string? TableName;
    /// <summary>The column name.</summary>
    public readonly string ColumnName;

    public ColumnRef(string columnName) { ColumnName = columnName; TableName = null; }
    public ColumnRef(string tableName, string columnName) { TableName = tableName; ColumnName = columnName; }

    public override bool Equals(object? obj) => obj is ColumnRef cr && TableName == cr.TableName && ColumnName == cr.ColumnName;
    public override int GetHashCode() => HashCode.Combine(TableName, ColumnName);
    public override string ToString() => TableName != null ? $"{TableName}.{ColumnName}" : ColumnName;
}