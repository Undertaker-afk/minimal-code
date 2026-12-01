using System.Globalization;
using System.Linq;
using System.Text;
using MiniSql.Core;

namespace MiniSql.Cli;

/// <summary>
/// Options controlling SQL dump generation.
/// </summary>
public sealed class DumpOptions
{
    /// <summary>When true, emit BEGIN TRANSACTION / COMMIT around the dump.</summary>
    public bool WrapInTransaction { get; init; } = true;

    /// <summary>When true, emit DROP TABLE IF EXISTS before each CREATE.</summary>
    public bool IncludeDrop { get; init; } = true;

    /// <summary>When true, emit CREATE TABLE statements.</summary>
    public bool IncludeSchema { get; init; } = true;

    /// <summary>When true, emit INSERT statements for table rows.</summary>
    public bool IncludeData { get; init; } = true;

    /// <summary>Optional table name filter; when set, only this table is dumped.</summary>
    public string? TableName { get; init; }
}

/// <summary>
/// Generates re-loadable SQL dumps from a MiniSql database.
/// </summary>
public static class DumpGenerator
{
    /// <summary>
    /// Writes a SQL dump to <paramref name="writer"/>.
    /// </summary>
    public static void Dump(IDatabase database, TextWriter writer, DumpOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(database);
        ArgumentNullException.ThrowIfNull(writer);
        options ??= new DumpOptions();

        var tableNames = ResolveTableNames(database, options.TableName);
        writer.WriteLine("PRAGMA foreign_keys=OFF;");
        if (options.WrapInTransaction)
        {
            writer.WriteLine("BEGIN TRANSACTION;");
        }

        foreach (var table in tableNames)
        {
            DumpTable(database, writer, table, options);
        }

        if (options.WrapInTransaction)
        {
            writer.WriteLine("COMMIT;");
        }
    }

    /// <summary>
    /// Returns a SQL dump as a string.
    /// </summary>
    public static string DumpToString(IDatabase database, DumpOptions? options = null)
    {
        using var sw = new StringWriter();
        Dump(database, sw, options);
        return sw.ToString();
    }

    private static IReadOnlyList<string> ResolveTableNames(IDatabase database, string? tableName)
    {
        var all = database.TableNames();
        if (string.IsNullOrWhiteSpace(tableName))
        {
            return all;
        }

        foreach (var name in all)
        {
            if (string.Equals(name, tableName, StringComparison.OrdinalIgnoreCase))
            {
                return [name];
            }
        }

        return [];
    }

    private static void DumpTable(IDatabase database, TextWriter writer, string tableName, DumpOptions options)
    {
        if (options.IncludeSchema)
        {
            if (options.IncludeDrop)
            {
                writer.WriteLine($"DROP TABLE IF EXISTS {QuoteIdent(tableName)};");
            }

            var createSql = GetCreateSql(database, tableName);
            if (!string.IsNullOrWhiteSpace(createSql))
            {
                writer.WriteLine(EnsureSemicolon(createSql));
            }
        }

        if (!options.IncludeData)
        {
            return;
        }

        var rows = GetRows(database, tableName, out var columns);
        if (columns.Count == 0)
        {
            return;
        }

        var colList = string.Join(", ", columns.Select(QuoteIdent));
        foreach (var row in rows)
        {
            var values = new string[columns.Count];
            for (int i = 0; i < columns.Count; i++)
            {
                values[i] = i < row.Count ? FormatLiteral(row[i]) : "NULL";
            }

            writer.WriteLine($"INSERT INTO {QuoteIdent(tableName)} ({colList}) VALUES ({string.Join(", ", values)});");
        }
    }

    private static string? GetCreateSql(IDatabase database, string tableName)
    {
        if (database is FakeDatabase fake)
        {
            return fake.GetSchema(tableName);
        }

        // Generic fallback: query sqlite_master-like schema if supported; otherwise synthesize.
        try
        {
            var result = database.Execute($"SELECT sql FROM sqlite_master WHERE type='table' AND name='{EscapeString(tableName)}';");
            if (result.Rows.Count > 0 && !result.Rows[0][0].IsNull)
            {
                return result.Rows[0][0].AsText;
            }
        }
        catch
        {
            // Ignore; fall back to synthesized schema.
        }

        try
        {
            var result = database.Execute($"SELECT * FROM {QuoteIdent(tableName)} LIMIT 0;");
            if (result.Columns.Count > 0)
            {
                var cols = string.Join(", ", result.Columns.Select(c => $"{QuoteIdent(c.Name)} TEXT"));
                return $"CREATE TABLE {QuoteIdent(tableName)} ({cols})";
            }
        }
        catch
        {
            // Ignore.
        }

        return null;
    }

    private static IReadOnlyList<Row> GetRows(IDatabase database, string tableName, out IReadOnlyList<string> columns)
    {
        if (database is FakeDatabase fake)
        {
            var cols = fake.GetTableColumns(tableName);
            var rows = fake.GetTableRows(tableName);
            if (cols is not null && rows is not null)
            {
                columns = cols.Select(c => c.Name).ToArray();
                return rows;
            }
        }

        try
        {
            var result = database.Execute($"SELECT * FROM {QuoteIdent(tableName)};");
            columns = result.Columns.Select(c => c.Name).ToArray();
            return result.Rows;
        }
        catch
        {
            columns = [];
            return [];
        }
    }

    /// <summary>Formats a SqlValue as a SQL literal.</summary>
    public static string FormatLiteral(SqlValue value)
    {
        if (value.IsNull) return "NULL";
        return value.Type switch
        {
            SqlType.Integer => value.AsInteger.ToString(CultureInfo.InvariantCulture),
            SqlType.Real => FormatRealLiteral(value.AsReal),
            SqlType.Text => "'" + value.AsText.Replace("'", "''") + "'",
            SqlType.Blob => "X'" + Convert.ToHexString(value.AsBlob) + "'",
            _ => "NULL",
        };
    }

    private static string FormatRealLiteral(double value)
    {
        if (double.IsNaN(value) || double.IsInfinity(value)) return "NULL";
        // Ensure round-trip style but keep it readable.
        var text = value.ToString("G17", CultureInfo.InvariantCulture);
        if (text.IndexOfAny(['.', 'E', 'e']) < 0)
        {
            text += ".0";
        }

        return text;
    }

    private static string QuoteIdent(string ident) => "\"" + ident.Replace("\"", "\"\"") + "\"";
    private static string EscapeString(string value) => value.Replace("'", "''");

    private static string EnsureSemicolon(string sql)
    {
        var trimmed = sql.TrimEnd();
        return trimmed.EndsWith(';') ? trimmed : trimmed + ";";
    }
}
