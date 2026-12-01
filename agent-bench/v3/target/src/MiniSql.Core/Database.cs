namespace MiniSql.Core;

/// <summary>Column metadata of a result set.</summary>
public sealed record ResultColumn(string Name, SqlType? DeclaredType = null);

/// <summary>A fully materialised query result.</summary>
public sealed class QueryResult
{
    public QueryResult(IReadOnlyList<ResultColumn> columns, IReadOnlyList<Row> rows, long rowsAffected = 0, long? lastInsertRowId = null)
    {
        Columns = columns; Rows = rows; RowsAffected = rowsAffected; LastInsertRowId = lastInsertRowId;
    }

    public IReadOnlyList<ResultColumn> Columns { get; }
    public IReadOnlyList<Row> Rows { get; }
    public long RowsAffected { get; }
    public long? LastInsertRowId { get; }

    public static QueryResult Affected(long n, long? lastId = null) => new(Array.Empty<ResultColumn>(), Array.Empty<Row>(), n, lastId);
}

/// <summary>
/// Minimal database facade used by front-ends (CLI, wire server). Engines implement it; front-ends
/// must only depend on this interface so they can be tested with a fake.
/// </summary>
public interface IDatabase : IDisposable
{
    QueryResult Execute(string sql, IReadOnlyList<SqlValue>? parameters = null);
    bool InTransaction { get; }
    IReadOnlyList<string> TableNames();
}
