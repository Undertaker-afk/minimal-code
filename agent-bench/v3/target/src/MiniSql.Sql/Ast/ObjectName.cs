namespace MiniSql.Sql.Ast;

/// <summary>Table-qualified name, e.g. db.schema.table or schema.table or table only.</summary>
public sealed record ObjectName
{
    public string? Catalog { get; }
    public string? Schema { get; }
    public string Table { get; }

    public ObjectName(string table) { Table = table; Catalog = null; Schema = null; }
    public ObjectName(string schema, string table) { Schema = schema; Table = table; Catalog = null; }
    public ObjectName(string catalog, string schema, string table) { Catalog = catalog; Schema = schema; Table = table; }

    public string ToDisplay()
    {
        if (Catalog != null && Schema != null)
            return $"{Catalog}.{Schema}.{Table}";
        if (Schema != null)
            return $"{Schema}.{Table}";
        return Table;
    }

    public override string ToString() => ToDisplay();
}
