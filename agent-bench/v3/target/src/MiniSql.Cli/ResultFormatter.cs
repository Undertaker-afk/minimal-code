using System.Globalization;
using System.Text;
using System.Text.Json;
using MiniSql.Core;

namespace MiniSql.Cli;

/// <summary>
/// Formats <see cref="QueryResult"/> instances according to the active <see cref="OutputMode"/>.
/// </summary>
public static class ResultFormatter
{
    /// <summary>
    /// Writes a query result to the given writer using the state's formatting preferences.
    /// </summary>
    public static void WriteResult(QueryResult result, ShellState state, TextWriter writer)
    {
        ArgumentNullException.ThrowIfNull(result);
        ArgumentNullException.ThrowIfNull(state);
        ArgumentNullException.ThrowIfNull(writer);

        if (result.Columns.Count == 0)
        {
            return;
        }

        switch (state.Mode)
        {
            case OutputMode.Csv:
                WriteCsv(result, state, writer);
                break;
            case OutputMode.Tsv:
                WriteTsv(result, state, writer);
                break;
            case OutputMode.Column:
                WriteColumn(result, state, writer);
                break;
            case OutputMode.Box:
                WriteBox(result, state, writer);
                break;
            case OutputMode.Json:
                WriteJson(result, state, writer);
                break;
            case OutputMode.Markdown:
                WriteMarkdown(result, state, writer);
                break;
            case OutputMode.Insert:
                WriteInsert(result, state, writer);
                break;
            case OutputMode.List:
            default:
                WriteList(result, state, writer);
                break;
        }
    }

    /// <summary>Formats a single value for display using the shell's NULL display and stable text rules.</summary>
    public static string FormatValue(SqlValue value, ShellState state)
    {
        if (value.IsNull)
        {
            return state.NullDisplay;
        }

        return value.Type switch
        {
            SqlType.Integer => value.AsInteger.ToString(CultureInfo.InvariantCulture),
            SqlType.Real => FormatRealDisplay(value.AsReal),
            SqlType.Text => value.AsText,
            SqlType.Blob => FormatBlobDisplay(value.AsBlob),
            _ => state.NullDisplay,
        };
    }

    /// <summary>Stable formatting for real numbers.</summary>
    private static string FormatRealDisplay(double value)
    {
        if (double.IsNaN(value))
        {
            return "NaN";
        }

        if (double.IsPositiveInfinity(value))
        {
            return "Infinity";
        }

        if (double.IsNegativeInfinity(value))
        {
            return "-Infinity";
        }

        // Like SqlValue.FormatReal: add ".0" when no dot/E and value is integral-looking.
        var text = value.ToString("R", CultureInfo.InvariantCulture);
        if (!text.Contains('.') && !text.ToUpperInvariant().Contains('E'))
        {
            text += ".0";
        }

        return text;
    }

    /// <summary>Formats a blob as X'...' hex literal text for display.</summary>
    private static string FormatBlobDisplay(ReadOnlySpan<byte> blob)
    {
        var sb = new StringBuilder(blob.Length * 2 + 3);
        sb.Append("X'");
        foreach (byte b in blob)
        {
            sb.Append(b.ToString("X2", CultureInfo.InvariantCulture));
        }

        sb.Append('\'');
        return sb.ToString();
    }

    /// <summary>Formats a query result in list mode (pipe-separated values, one row per line).</summary>
    private static void WriteList(QueryResult result, ShellState state, TextWriter writer)
    {
        var sep = state.ListSeparator;
        foreach (var row in result.Rows)
        {
            for (int i = 0; i < result.Columns.Count; i++)
            {
                if (i > 0) writer.Write(sep);
                writer.Write(FormatValue(row[i], state));
            }

            writer.WriteLine();
        }
    }

    /// <summary>Formats a query result in CSV mode (RFC 4180).</summary>
    private static void WriteCsv(QueryResult result, ShellState state, TextWriter writer)
    {
        if (state.HeadersOn)
        {
            WriteCsvRow(writer, result.Columns.Select(c => c.Name), rfc4180: true);
        }

        foreach (var row in result.Rows)
        {
            var fields = new string[result.Columns.Count];
            for (int i = 0; i < result.Columns.Count; i++)
            {
                fields[i] = FormatValue(row[i], state);
            }

            WriteCsvRow(writer, fields, rfc4180: true);
        }
    }

    /// <summary>Formats a query result in TSV mode (tab-separated values).</summary>
    private static void WriteTsv(QueryResult result, ShellState state, TextWriter writer)
    {
        if (state.HeadersOn)
        {
            WriteTsvRow(writer, result.Columns.Select(c => c.Name));
        }

        foreach (var row in result.Rows)
        {
            var fields = new string[result.Columns.Count];
            for (int i = 0; i < result.Columns.Count; i++)
            {
                fields[i] = FormatValue(row[i], state);
            }

            WriteTsvRow(writer, fields);
        }
    }

    private static void WriteTsvRow(TextWriter writer, IEnumerable<string> fields)
    {
        bool first = true;
        foreach (var field in fields)
        {
            if (!first) writer.Write('	');
            first = false;
            writer.Write(EscapeTsvField(field ?? string.Empty));
        }

        writer.WriteLine();
    }

    private static string EscapeTsvField(string field)
    {
        // TSV has no universal quoting standard; replace control separators with spaces
        // to keep rows single-line and column count stable.
        if (field.IndexOfAny(['\t', '\n', '\r']) < 0)
        {
            return field;
        }

        var sb = new StringBuilder(field.Length);
        foreach (char c in field)
        {
            sb.Append(c is '\t' or '\n' or '\r' ? ' ' : c);
        }

        return sb.ToString();
    }

    /// <summary>Writes a single delimited row; rfc4180 controls quoting rules.</summary>
    private static void WriteCsvRow(TextWriter writer, IEnumerable<string> fields, bool rfc4180)
    {
        bool first = true;
        foreach (var field in fields)
        {
            if (!first) writer.Write(',');
            first = false;
            writer.Write(EscapeCsvField(field, rfc4180));
        }

        writer.WriteLine();
    }

    /// <summary>Escapes a field for CSV output per RFC 4180 (quotes when needed, doubled double-quotes).</summary>
    private static string EscapeCsvField(string field, bool rfc4180)
    {
        bool needsQuote = rfc4180
            ? field.Contains(',') || field.Contains('"') || field.Contains('\n') || field.Contains('\r')
            : field.Contains(',') || field.Contains('"');

        if (!needsQuote) return field;

        var sb = new StringBuilder(field.Length + 2);
        sb.Append('"');
        foreach (char c in field)
        {
            if (c == '"')
            {
                sb.Append("\"\"");
            }
            else
            {
                sb.Append(c);
            }
        }

        sb.Append('"');
        return sb.ToString();
    }

    /// <summary>Formats a query result in column mode with aligned columns and computed widths.</summary>
    private static void WriteColumn(QueryResult result, ShellState state, TextWriter writer)
    {
        var widths = ComputeWidths(result, state, includeHeaders: state.HeadersOn);
        var sep = state.ColumnSeparator ?? "  ";

        if (state.HeadersOn)
        {
            WriteAlignedRow(writer, result.Columns.Select((c, i) => (c.Name, widths[i], isNumeric: IsNumericCol(result, i))), sep);
            WriteAlignedRow(writer, widths.Select(w => (new string('─', Math.Max(1, w)), w, isNumeric: false)), sep);
        }

        foreach (var row in result.Rows)
        {
            var cells = new (string text, int width, bool rightAlign)[result.Columns.Count];
            for (int i = 0; i < result.Columns.Count; i++)
            {
                cells[i] = (FormatValue(row[i], state), widths[i], IsNumericValue(row[i]));
            }

            WriteAlignedRow(writer, cells, sep);
        }
    }

    /// <summary>Formats a query result in box/table-drawing mode.</summary>
    private static void WriteBox(QueryResult result, ShellState state, TextWriter writer)
    {
        var widths = ComputeWidths(result, state, includeHeaders: true);
        WriteBoxBorder(writer, widths, '┌', '┬', '┐');
        WriteBoxRow(writer, result.Columns.Select(c => c.Name).ToArray(), widths, state, isHeader: true);
        WriteBoxBorder(writer, widths, '├', '┼', '┤');

        foreach (var row in result.Rows)
        {
            var cells = new string[result.Columns.Count];
            for (int i = 0; i < result.Columns.Count; i++)
            {
                cells[i] = FormatValue(row[i], state);
            }

            WriteBoxRow(writer, cells, widths, state, isHeader: false, rowValues: row);
        }

        WriteBoxBorder(writer, widths, '└', '┴', '┘');
    }

    /// <summary>Formats a query result in JSON mode.</summary>
    private static void WriteJson(QueryResult result, ShellState state, TextWriter writer)
    {
        using var ms = new MemoryStream();
        using (var json = new Utf8JsonWriter(ms, new JsonWriterOptions { Indented = false }))
        {
            json.WriteStartArray();
            foreach (var row in result.Rows)
            {
                json.WriteStartObject();
                for (int i = 0; i < result.Columns.Count; i++)
                {
                    var name = result.Columns[i].Name;
                    var value = row[i];
                    WriteJsonValue(json, name, value);
                }

                json.WriteEndObject();
            }

            json.WriteEndArray();
        }

        writer.WriteLine(Encoding.UTF8.GetString(ms.ToArray()));
    }

    /// <summary>Writes a single JSON object value for a column.</summary>
    private static void WriteJsonValue(Utf8JsonWriter json, string name, SqlValue value)
    {
        if (value.IsNull)
        {
            json.WriteNull(name);
            return;
        }

        switch (value.Type)
        {
            case SqlType.Integer:
                json.WriteNumber(name, value.AsInteger);
                break;
            case SqlType.Real:
                {
                    double d = value.AsReal;
                    if (double.IsNaN(d) || double.IsInfinity(d))
                    {
                        json.WriteString(name, FormatRealDisplay(d));
                    }
                    else
                    {
                        json.WriteNumber(name, d);
                    }

                    break;
                }
            case SqlType.Text:
                json.WriteString(name, value.AsText);
                break;
            case SqlType.Blob:
                {
                    var bytes = value.AsBlob.ToArray();
                    json.WriteString(name, Convert.ToBase64String(bytes));
                    break;
                }
            default:
                json.WriteNull(name);
                break;
        }
    }

    /// <summary>Formats a query result in Markdown mode.</summary>
    private static void WriteMarkdown(QueryResult result, ShellState state, TextWriter writer)
    {
        WriteMarkdownRow(writer, result.Columns.Select(c => EscapeMarkdown(c.Name)));
        WriteMarkdownRow(writer, result.Columns.Select((c, i) => IsNumericCol(result, i) ? "---:" : "---"));

        foreach (var row in result.Rows)
        {
            var cells = new string[result.Columns.Count];
            for (int i = 0; i < result.Columns.Count; i++)
            {
                cells[i] = EscapeMarkdown(FormatValue(row[i], state));
            }

            WriteMarkdownRow(writer, cells);
        }
    }

    /// <summary>Writes a markdown table row.</summary>
    private static void WriteMarkdownRow(TextWriter writer, IEnumerable<string> cells)
    {
        writer.Write('|');
        foreach (var cell in cells)
        {
            writer.Write(' ');
            writer.Write(cell ?? string.Empty);
            writer.Write(" |");
        }

        writer.WriteLine();
    }

    /// <summary>Escapes pipe and newline characters for Markdown output.</summary>
    private static string EscapeMarkdown(string text)
    {
        if (string.IsNullOrEmpty(text))
        {
            return string.Empty;
        }

        return text.Replace("|", "\\|").Replace("\r\n", "<br>").Replace("\n", "<br>").Replace("\r", "<br>");
    }

    /// <summary>Formats a query result in INSERT mode (generating INSERT statements).</summary>
    private static void WriteInsert(QueryResult result, ShellState state, TextWriter writer)
    {
        var table = SanitizeIdentifier(state.InsertTableName);
        var columns = string.Join(", ", result.Columns.Select(c => QuoteIdentifier(c.Name)));
        foreach (var row in result.Rows)
        {
            writer.Write("INSERT INTO ");
            writer.Write(table);
            writer.Write('(');
            writer.Write(columns);
            writer.Write(") VALUES(");
            for (int i = 0; i < result.Columns.Count; i++)
            {
                if (i > 0) writer.Write(", ");
                writer.Write(FormatSqlLiteral(row[i]));
            }

            writer.WriteLine(");");
        }
    }

    /// <summary>Formats a SqlValue for use as a SQL literal.</summary>
    public static string FormatSqlLiteral(SqlValue value)
    {
        if (value.IsNull)
        {
            return "NULL";
        }

        return value.Type switch
        {
            SqlType.Integer => value.AsInteger.ToString(CultureInfo.InvariantCulture),
            SqlType.Real => FormatRealDisplay(value.AsReal),
            SqlType.Text => QuoteSqlString(value.AsText),
            SqlType.Blob => FormatBlobDisplay(value.AsBlob),
            _ => "NULL",
        };
    }

    /// <summary>Quotes a SQL string literal with single-quote escaping ('' -> ").</summary>
    public static string QuoteSqlString(string value)
    {
        return "'" + (value ?? string.Empty).Replace("'", "''") + "'";
    }

    /// <summary>Quotes an identifier for SQL output (doubled double-quotes).</summary>
    public static string QuoteIdentifier(string identifier)
    {
        if (string.IsNullOrEmpty(identifier))
        {
            return "\"\"";
        }

        return "\"" + identifier.Replace("\"", "\"\"") + "\"";
    }

    private static string SanitizeIdentifier(string name)
    {
        if (string.IsNullOrWhiteSpace(name))
        {
            return "\"table\"";
        }

        return QuoteIdentifier(name.Trim());
    }

    // ----- Width / alignment helpers -----

    private static int[] ComputeWidths(QueryResult result, ShellState state, bool includeHeaders)
    {
        int count = result.Columns.Count;
        var widths = new int[count];
        for (int i = 0; i < count; i++)
        {
            // Respect explicit widths first.
            if (i < state.ColumnWidths.Count && state.ColumnWidths[i] > 0)
            {
                widths[i] = state.ColumnWidths[i];
                continue;
            }

            int w = includeHeaders ? MeasureText(result.Columns[i].Name) : 0;
            foreach (var row in result.Rows)
            {
                w = Math.Max(w, MeasureText(FormatValue(row[i], state)));
            }

            widths[i] = Math.Max(1, w);
        }

        // Ensure every slot has a minimum width of 1.
        for (int i = 0; i < count; i++)
        {
            if (widths[i] <= 0) widths[i] = 1;
        }

        return widths;
    }

    private static int MeasureText(string? text)
    {
        if (string.IsNullOrEmpty(text))
        {
            return 0;
        }

        int max = 0, lineLen = 0;
        foreach (char c in text)
        {
            if (c == '\n')
            {
                if (lineLen > max) max = lineLen;
                lineLen = 0;
            }
            else if (c != '\r')
            {
                lineLen++;
            }
        }

        if (lineLen > max) max = lineLen;
        return max;
    }

    private static bool IsNumericValue(SqlValue value) => value.Type == SqlType.Integer || value.Type == SqlType.Real;

    private static bool IsNumericCol(QueryResult result, int columnIndex)
    {
        foreach (var row in result.Rows)
        {
            var v = row[columnIndex];
            if (!v.IsNull && (v.Type == SqlType.Integer || v.Type == SqlType.Real))
            {
                return true;
            }
        }

        return false;
    }

    // ----- Box drawing helpers -----

    private static void WriteAlignedRow(TextWriter writer, IEnumerable<(string text, int width, bool rightAlign)> cells, string sep)
    {
        bool first = true;
        int idx = 0;
        int last = -1;
        var cellArr = cells as IList<(string text, int width, bool rightAlign)> ?? cells.ToList();
        last = cellArr.Count - 1;
        foreach (var (text, width, rightAlign) in cellArr)
        {
            if (!first) writer.Write(sep);
            first = false;

            var t = text ?? string.Empty;
            if (idx == last)
            {
                writer.Write(t);
            }
            else if (rightAlign)
            {
                writer.Write(t.PadLeft(width));
            }
            else
            {
                writer.Write(t.PadRight(width));
            }

            idx++;
        }

        writer.WriteLine();
    }

    // ----- Box drawing -----

    private static void WriteBoxBorder(TextWriter writer, int[] widths, char left, char mid, char right)
    {
        writer.Write(left);
        for (int i = 0; i < widths.Length; i++)
        {
            if (i > 0) writer.Write(mid);
            writer.Write(new string('─', widths[i] + 2));
        }

        writer.Write(right);
        writer.WriteLine();
    }

    private static void WriteBoxRow(TextWriter writer, string[] cells, int[] widths, ShellState state, bool isHeader, Row? rowValues = null)
    {
        writer.Write('│');
        for (int i = 0; i < widths.Length; i++)
        {
            writer.Write(' ');
            var text = i < cells.Length ? cells[i] ?? string.Empty : string.Empty;
            bool rightAlign = !isHeader && rowValues is not null && IsNumericValue(rowValues[i]);
            if (rightAlign)
            {
                writer.Write(text.PadLeft(widths[i]));
            }
            else
            {
                writer.Write(text.PadRight(widths[i]));
            }

            writer.Write(" │");
        }

        writer.WriteLine();
    }
}
