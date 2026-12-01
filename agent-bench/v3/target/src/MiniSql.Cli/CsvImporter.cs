using System.Globalization;
using System.Linq;
using System.Text;
using MiniSql.Core;

namespace MiniSql.Cli;

/// <summary>
/// Options controlling CSV import behavior.
/// </summary>
public sealed class CsvImportOptions
{
    /// <summary>Field separator character; default comma.</summary>
    public char Separator { get; init; } = ',';

    /// <summary>When true, the first row is treated as a header row naming columns.</summary>
    public bool HasHeader { get; init; } = true;

    /// <summary>Optional table name override. When null, inferred by the caller.</summary>
    public string? TableName { get; init; }

    /// <summary>When true, an existing table is kept and rows are appended; otherwise CREATE is issued when needed.</summary>
    public bool Append { get; init; } = true;

    /// <summary>String value treated as SQL NULL during import.</summary>
    public string? NullValue { get; init; }
}

/// <summary>
/// Result of a CSV import operation.
/// </summary>
public sealed class CsvImportResult
{
    /// <summary>Number of imported data rows.</summary>
    public int RowsImported { get; init; }

    /// <summary>Table name rows were imported into.</summary>
    public required string TableName { get; init; }

    /// <summary>Column names used for the import.</summary>
    public required IReadOnlyList<string> Columns { get; init; }
}

/// <summary>
/// Reads CSV data with RFC 4180-style quoting and imports it into an <see cref="IDatabase"/>.
/// </summary>
public static class CsvImporter
{
    /// <summary>
    /// Imports CSV content from a <see cref="TextReader"/> into the database.
    /// Creates the target table when it does not exist.
    /// </summary>
    public static CsvImportResult Import(TextReader reader, IDatabase database, CsvImportOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(reader);
        ArgumentNullException.ThrowIfNull(database);
        options ??= new CsvImportOptions();

        var rows = ReadAllRows(reader, options.Separator);
        if (rows.Count == 0)
        {
            var emptyName = options.TableName ?? "import";
            EnsureTable(database, emptyName, ["column1"]);
            return new CsvImportResult { RowsImported = 0, TableName = emptyName, Columns = ["column1"] };
        }

        IReadOnlyList<string> columns;
        int dataStart;
        if (options.HasHeader)
        {
            columns = NormalizeHeaders(rows[0]);
            dataStart = 1;
        }
        else
        {
            int colCount = rows[0].Count;
            var generated = new string[colCount];
            for (int i = 0; i < colCount; i++) generated[i] = $"column{i + 1}";
            columns = generated;
            dataStart = 0;
        }

        var tableName = options.TableName ?? "import";
        if (!TableExists(database, tableName))
        {
            EnsureTable(database, tableName, columns);
        }

        int imported = 0;
        for (int i = dataStart; i < rows.Count; i++)
        {
            var row = rows[i];
            if (IsEmptyRow(row)) continue;
            InsertRow(database, tableName, columns, row, options.NullValue);
            imported++;
        }

        return new CsvImportResult { RowsImported = imported, TableName = tableName, Columns = columns };
    }

    /// <summary>
    /// Imports a CSV file from disk.
    /// </summary>
    public static CsvImportResult ImportFile(string path, IDatabase database, CsvImportOptions? options = null)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(path);
        ArgumentNullException.ThrowIfNull(database);
        options ??= new CsvImportOptions();
        var tableName = options.TableName ?? InferTableName(path);
        var effective = new CsvImportOptions
        {
            Separator = options.Separator,
            HasHeader = options.HasHeader,
            TableName = tableName,
            Append = options.Append,
            NullValue = options.NullValue,
        };
        using var reader = new StreamReader(path, Encoding.UTF8, detectEncodingFromByteOrderMarks: true);
        return Import(reader, database, effective);
    }

    /// <summary>Infers a table name from a file path.</summary>
    public static string InferTableName(string path)
    {
        var name = Path.GetFileNameWithoutExtension(path);
        if (string.IsNullOrWhiteSpace(name)) return "import";
        // Keep it simple and SQL-safe-ish; replace non-ident chars with underscores.
        var sb = new StringBuilder(name.Length);
        for (int i = 0; i < name.Length; i++)
        {
            char c = name[i];
            sb.Append(char.IsLetterOrDigit(c) || c == '_' ? c : '_');
        }

        var result = sb.ToString().Trim('_');
        if (result.Length == 0) result = "import";
        if (char.IsDigit(result[0])) result = "_" + result;
        return result;
    }

    /// <summary>Parses all CSV rows from a reader.</summary>
    public static List<List<string>> ReadAllRows(TextReader reader, char separator = ',')
    {
        ArgumentNullException.ThrowIfNull(reader);
        var rows = new List<List<string>>();
        var fields = new List<string>();
        var field = new StringBuilder();
        bool inQuotes = false;
        bool fieldStarted = false;

        int ch;
        while ((ch = reader.Read()) >= 0)
        {
            char c = (char)ch;
            if (inQuotes)
            {
                if (c == '"')
                {
                    int next = reader.Peek();
                    if (next == '"')
                    {
                        reader.Read();
                        field.Append('"');
                    }
                    else
                    {
                        inQuotes = false;
                    }
                }
                else
                {
                    field.Append(c);
                }

                continue;
            }

            if (c == '"')
            {
                if (!fieldStarted)
                {
                    inQuotes = true;
                    fieldStarted = true;
                }
                else
                {
                    // Quote in middle of unquoted field - treat as literal for leniency.
                    field.Append(c);
                }

                continue;
            }

            if (c == separator)
            {
                fields.Add(field.ToString());
                field.Clear();
                fieldStarted = false;
                continue;
            }

            if (c == '\r')
            {
                int next = reader.Peek();
                if (next == '\n') reader.Read();
                fields.Add(field.ToString());
                field.Clear();
                fieldStarted = false;
                rows.Add(fields);
                fields = new List<string>();
                continue;
            }

            if (c == '\n')
            {
                fields.Add(field.ToString());
                field.Clear();
                fieldStarted = false;
                rows.Add(fields);
                fields = new List<string>();
                continue;
            }

            field.Append(c);
            fieldStarted = true;
        }

        // Final field/row.
        if (fieldStarted || fields.Count > 0 || field.Length > 0)
        {
            fields.Add(field.ToString());
            rows.Add(fields);
        }

        return rows;
    }

    private static IReadOnlyList<string> NormalizeHeaders(List<string> headerRow)
    {
        var result = new string[headerRow.Count];
        var seen = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
        for (int i = 0; i < headerRow.Count; i++)
        {
            var name = headerRow[i]?.Trim() ?? string.Empty;
            if (name.Length == 0) name = $"column{i + 1}";
            if (seen.TryGetValue(name, out var count))
            {
                count++;
                seen[name] = count;
                name = $"{name}_{count}";
            }
            else
            {
                seen[name] = 1;
            }

            result[i] = name;
        }

        return result;
    }

    private static bool IsEmptyRow(List<string> row)
    {
        for (int i = 0; i < row.Count; i++)
        {
            if (!string.IsNullOrEmpty(row[i])) return false;
        }

        return true;
    }

    private static bool TableExists(IDatabase database, string tableName)
    {
        var names = database.TableNames();
        for (int i = 0; i < names.Count; i++)
        {
            if (string.Equals(names[i], tableName, StringComparison.OrdinalIgnoreCase))
            {
                return true;
            }
        }

        return false;
    }

    private static void EnsureTable(IDatabase database, string tableName, IReadOnlyList<string> columns)
    {
        var cols = string.Join(", ", columns.Select(c => $"{QuoteIdent(c)} TEXT"));
        var sql = $"CREATE TABLE IF NOT EXISTS {QuoteIdent(tableName)} ({cols});";
        database.Execute(sql);
    }

    private static void InsertRow(IDatabase database, string tableName, IReadOnlyList<string> columns, List<string> row, string? nullValue)
    {
        var values = new List<string>(columns.Count);
        for (int i = 0; i < columns.Count; i++)
        {
            var raw = i < row.Count ? row[i] : string.Empty;
            if (nullValue is not null && string.Equals(raw, nullValue, StringComparison.Ordinal))
            {
                values.Add("NULL");
            }
            else if (raw.Length == 0)
            {
                values.Add("''");
            }
            else
            {
                values.Add(QuoteString(raw));
            }
        }

        var cols = string.Join(", ", columns.Select(QuoteIdent));
        var vals = string.Join(", ", values);
        database.Execute($"INSERT INTO {QuoteIdent(tableName)} ({cols}) VALUES ({vals});");
    }

    private static string QuoteIdent(string ident) => "\"" + ident.Replace("\"", "\"\"") + "\"";
    private static string QuoteString(string value) => "'" + value.Replace("'", "''") + "'";
}
