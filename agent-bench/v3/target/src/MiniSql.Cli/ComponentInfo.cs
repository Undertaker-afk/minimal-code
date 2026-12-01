namespace MiniSql.Cli;

/// <summary>
/// <para>
/// MiniSql.Cli is the command-line shell front-end for MiniSql. It provides a
/// testable REPL, dot-command processor, SQL statement splitter, output formatters,
/// CSV import/dump utilities, command history, argument parsing, and a small in-memory
/// fake database used by tests.
/// </para>
/// <para>Module overview:</para>
/// <list type="bullet">
/// <item><description><c>CliOptions</c> / <c>CliOptionsParser</c> — parses executable arguments (--help, --version, --db, script/file, SQL).</description></item>
/// <item><description><c>ShellState</c> — mutable session state: database, output mode, headers, separators, widths, null display, timer, output sink.</description></item>
/// <item><description><c>OutputMode</c> and formatters in <c>Formatting/</c> — list, csv (RFC 4180), tsv, column, box/table, json, markdown, insert rendering.</description></item>
/// <item><description><c>StatementSplitter</c> — splits input into SQL statements while respecting quotes, line/block comments, and BEGIN...END trigger bodies; reports continuation state for multi-line REPL input.</description></item>
/// <item><description><c>DotCommands/</c> — parser and executor for .tables, .schema, .mode, .headers, .output, .read, .import, .dump, .timer, .help, .quit, .nullvalue, .separator, .width.</description></item>
/// <item><description><c>Csv</c> — RFC-4180 CSV reader/importer with header detection and SQL value inference.</description></item>
/// <item><description><c>DumpGenerator</c> — emits re-loadable SQL dumps (schema + data as INSERT statements, wrapped in a transaction).</description></item>
/// <item><description><c>CommandHistory</c> — in-memory command history with prefix/substring search and bounded capacity.</description></item>
/// <item><description><c>ReplEngine</c> — interactive/non-interactive loop over <see cref="TextReader"/>/<see cref="TextWriter"/> with continuation prompts and script reading.</description></item>
/// <item><description><c>FakeDatabase</c> — in-memory <see cref="MiniSql.Core.IDatabase"/> for tests, supporting basic SQL subset, schema introspection, and deterministic behavior.</description></item>
/// <item><description><c>Program</c> — process entry point wiring console IO, options, and REPL.</description></item>
/// </list>
/// </summary>
public static class ComponentInfo
{
    /// <summary>Human-readable component name.</summary>
    public const string Name = "MiniSql.Cli";

    /// <summary>Short component description.</summary>
    public const string Description = "Command-line shell for MiniSql with REPL, dot-commands, formatters, CSV import/dump, and testable IO.";
}
