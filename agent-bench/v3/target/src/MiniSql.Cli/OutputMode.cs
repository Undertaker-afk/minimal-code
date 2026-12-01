namespace MiniSql.Cli;

/// <summary>
/// Output rendering mode for query result sets.
/// </summary>
public enum OutputMode
{
    /// <summary>Pipe-separated values, one row per line (SQLite list mode).</summary>
    List = 0,

    /// <summary>RFC 4180 comma-separated values.</summary>
    Csv = 1,

    /// <summary>Tab-separated values.</summary>
    Tsv = 2,

    /// <summary>Aligned columns with computed widths.</summary>
    Column = 3,

    /// <summary>Unicode/ASCII box-drawing table.</summary>
    Box = 4,

    /// <summary>JSON array of objects.</summary>
    Json = 5,

    /// <summary>Markdown table.</summary>
    Markdown = 6,

    /// <summary>SQL INSERT statements.</summary>
    Insert = 7,
}

/// <summary>
/// Parses and formats <see cref="OutputMode"/> names accepted by the shell.
/// </summary>
public static class OutputModeParser
{
    /// <summary>
    /// Attempts to parse a mode name. Accepted names are case-insensitive:
    /// list, csv, tsv, tabs, column, columns, box, table, json, markdown, md, insert.
    /// </summary>
    public static bool TryParse(string? text, out OutputMode mode)
    {
        mode = OutputMode.List;
        if (string.IsNullOrWhiteSpace(text))
        {
            return false;
        }

        switch (text.Trim().ToLowerInvariant())
        {
            case "list":
                mode = OutputMode.List;
                return true;
            case "csv":
                mode = OutputMode.Csv;
                return true;
            case "tsv":
            case "tabs":
                mode = OutputMode.Tsv;
                return true;
            case "column":
            case "columns":
                mode = OutputMode.Column;
                return true;
            case "box":
            case "table":
                mode = OutputMode.Box;
                return true;
            case "json":
                mode = OutputMode.Json;
                return true;
            case "markdown":
            case "md":
                mode = OutputMode.Markdown;
                return true;
            case "insert":
                mode = OutputMode.Insert;
                return true;
            default:
                return false;
        }
    }

    /// <summary>Returns the canonical shell name for a mode.</summary>
    public static string ToName(OutputMode mode) => mode switch
    {
        OutputMode.List => "list",
        OutputMode.Csv => "csv",
        OutputMode.Tsv => "tsv",
        OutputMode.Column => "column",
        OutputMode.Box => "box",
        OutputMode.Json => "json",
        OutputMode.Markdown => "markdown",
        OutputMode.Insert => "insert",
        _ => mode.ToString().ToLowerInvariant(),
    };
}
