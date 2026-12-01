using MiniSql.Core;

namespace MiniSql.Wire.Server;

/// <summary>
/// Server-side state for a prepared statement.
/// </summary>
internal sealed class PreparedStatement
{
    public PreparedStatement(string name, string sql)
    {
        Name = name;
        Sql = sql;
    }

    public string Name { get; }
    public string Sql { get; }
}

/// <summary>
/// Server-side state for a bound portal (prepared statement + parameters).
/// </summary>
internal sealed class Portal
{
    public Portal(string name, string statementName, string sql, IReadOnlyList<SqlValue> parameters)
    {
        Name = name;
        StatementName = statementName;
        Sql = sql;
        Parameters = parameters;
    }

    public string Name { get; }
    public string StatementName { get; }
    public string Sql { get; }
    public IReadOnlyList<SqlValue> Parameters { get; }
}
