using System.Text;
using MiniSql.Core;

namespace MiniSql.Cli;

/// <summary>
/// Result of processing a dot-command.
/// </summary>
public sealed class DotCommandResult
{
    /// <summary>True when the input was recognized as a dot-command.</summary>
    public bool IsDotCommand { get; init; }

    /// <summary>True when the shell should exit.</summary>
    public bool ShouldQuit { get; init; }

    /// <summary>Optional error message; command already reported to output when present.</summary>
    public string? Error { get; init; }

    /// <summary>When set, the REPL should execute this file path as a script.</summary>
    public string? ReadFilePath { get; init; }

    /// <summary>When set, the REPL should import this CSV file path.</summary>
    public string? ImportFilePath { get; init; }

    /// <summary>Optional table name for .import; null means infer from file name.</summary>
    public string? ImportTableName { get; init; }

    /// <summary>When true, the REPL should produce a database dump.</summary>
    public bool DumpRequested { get; init; }

    /// <summary>Not a dot-command.</summary>
    public static DotCommandResult NotACommand { get; } = new() { IsDotCommand = false };

    /// <summary>Successful dot-command.</summary>
    public static DotCommandResult Ok(bool quit = false) => new() { IsDotCommand = true, ShouldQuit = quit };

    /// <summary>Dot-command that produced an error.</summary>
    public static DotCommandResult Fail(string message) => new() { IsDotCommand = true, Error = message };
}

/// <summary>
/// Parses and executes dot-commands for the MiniSql CLI shell.
/// </summary>
public static class DotCommands
{
    /// <summary>
    /// Processes a command line. Returns a result indicating whether it was a dot-command
    /// and any action the REPL must perform.
    /// </summary>
    public static DotCommandResult Process(string line, ShellState state, TextWriter output)
    {
        ArgumentNullException.ThrowIfNull(line);
        ArgumentNullException.ThrowIfNull(state);
        ArgumentNullException.ThrowIfNull(output);

        var trimmed = line.Trim();
        if (trimmed.Length == 0 || trimmed[0] != '.')
        {
            return DotCommandResult.NotACommand;
        }

        var args = SplitArgs(trimmed);
        if (args.Count == 0)
        {
            return DotCommandResult.NotACommand;
        }

        var cmd = args[0].ToLowerInvariant();
        try
        {
            return cmd switch
            {
                ".help" => Help(output),
                ".quit" or ".exit" => Quit(state),
                ".tables" => Tables(state, output),
                ".schema" => Schema(state, output, args),
                ".mode" => Mode(state, output, args),
                ".headers" => Headers(state, output, args),
                ".output" => Output(state, args),
                ".read" => Read(args),
                ".import" => Import(args),
                ".dump" => new DotCommandResult { IsDotCommand = true, DumpRequested = true },
                ".timer" => Timer(state, output, args),
                ".nullvalue" => NullValue(state, output, args),
                ".separator" => Separator(state, output, args),
                ".width" => Width(state, output, args),
                _ => Unknown(cmd, output),
            };
        }
        catch (Exception ex)
        {
            output.WriteLine($"Error: {ex.Message}");
            state.LastError = ex.Message;
            return DotCommandResult.Fail(ex.Message);
        }
    }

    private static DotCommandResult Help(TextWriter output)
    {
        output.WriteLine(".tables             List table names");
        output.WriteLine(".schema ?TABLE?     Show CREATE statements");
        output.WriteLine(".mode MODE          Set output mode: list csv tsv column box json markdown insert");
        output.WriteLine(".headers on|off     Show or hide column headers");
        output.WriteLine(".output [FILE]      Redirect output to FILE (or stdout when omitted)");
        output.WriteLine(".read FILE          Execute SQL from FILE");
        output.WriteLine(".import FILE TABLE  Import CSV FILE into TABLE");
        output.WriteLine(".dump               Dump database as SQL");
        output.WriteLine(".timer on|off       Show query elapsed time");
        output.WriteLine(".nullvalue TEXT     Display TEXT for NULL values");
        output.WriteLine(".separator COL ?ROW?  Set separators for list mode");
        output.WriteLine(".width N1 N2 ...    Set fixed column widths for column mode");
        output.WriteLine(".help               Show this help");
        output.WriteLine(".quit               Exit the shell");
        return DotCommandResult.Ok();
    }

    private static DotCommandResult Quit(ShellState state)
    {
        state.QuitRequested = true;
        return DotCommandResult.Ok(quit: true);
    }

    private static DotCommandResult Tables(ShellState state, TextWriter output)
    {
        var names = state.Database.TableNames();
        foreach (var name in names)
        {
            output.WriteLine(name);
        }

        return DotCommandResult.Ok();
    }

    private static DotCommandResult Schema(ShellState state, TextWriter output, List<string> args)
    {
        if (state.Database is not FakeDatabase fake)
        {
            output.WriteLine("Error: .schema is supported only for FakeDatabase in this CLI build.");
            return DotCommandResult.Fail("schema not supported");
        }

        if (args.Count >= 2)
        {
            var tableName = args[1];
            var schema = fake.GetSchema(tableName);
            if (schema is null)
            {
                output.WriteLine($"Error: no such table: {tableName}");
                return DotCommandResult.Fail("table not found");
            }

            output.WriteLine(schema);
            return DotCommandResult.Ok();
        }

        foreach (var name in fake.TableNames())
        {
            var schema = fake.GetSchema(name);
            if (schema is not null)
            {
                output.WriteLine(schema);
            }
        }

        return DotCommandResult.Ok();
    }

    private static DotCommandResult Mode(ShellState state, TextWriter output, List<string> args)
    {
        if (args.Count < 2)
        {
            output.WriteLine($"current mode: {OutputModeParser.ToName(state.Mode)}");
            return DotCommandResult.Ok();
        }

        if (!OutputModeParser.TryParse(args[1], out var mode))
        {
            output.WriteLine($"Error: unknown mode '{args[1]}'");
            return DotCommandResult.Fail("unknown mode");
        }

        state.Mode = mode;
        return DotCommandResult.Ok();
    }

    private static DotCommandResult Headers(ShellState state, TextWriter output, List<string> args)
    {
        if (args.Count < 2)
        {
            output.WriteLine(state.HeadersOn ? "headers: on" : "headers: off");
            return DotCommandResult.Ok();
        }

        if (!CliOptionsParser.TryParseOnOff(args[1], out var on))
        {
            output.WriteLine("Error: expected on or off");
            return DotCommandResult.Fail("invalid headers value");
        }

        state.HeadersOn = on;
        return DotCommandResult.Ok();
    }

    private static DotCommandResult Output(ShellState state, List<string> args)
    {
        if (args.Count < 2 || string.Equals(args[1], "stdout", StringComparison.OrdinalIgnoreCase) || string.Equals(args[1], "con", StringComparison.OrdinalIgnoreCase))
        {
            // Reset to console output. The REPL owns the canonical console writer;
            // we use Console.Out as the default target.
            if (args.Count < 2)
            {
                // No arg: report current destination to the active output.
                state.Output.WriteLine(state.OutputPath is null
                    ? "output: stdout"
                    : $"output: {state.OutputPath}");
                return DotCommandResult.Ok();
            }

            state.ResetOutput();
            return DotCommandResult.Ok();
        }

        var path = args[1];
        try
        {
            var fullPath = Path.GetFullPath(path);
            var dir = Path.GetDirectoryName(fullPath);
            if (!string.IsNullOrEmpty(dir))
            {
                Directory.CreateDirectory(dir);
            }

            var writer = new StreamWriter(fullPath, append: false, Encoding.UTF8) { AutoFlush = true };
            state.RedirectOutput(fullPath, writer);
            return DotCommandResult.Ok();
        }
        catch (Exception ex)
        {
            state.Output.WriteLine($"Error: cannot open output '{path}': {ex.Message}");
            return DotCommandResult.Fail(ex.Message);
        }
    }

    private static DotCommandResult Read(List<string> args)
    {
        if (args.Count < 2)
        {
            return DotCommandResult.Fail("usage: .read FILE");
        }

        return new DotCommandResult { IsDotCommand = true, ReadFilePath = args[1] };
    }

    private static DotCommandResult Import(List<string> args)
    {
        if (args.Count < 2)
        {
            return DotCommandResult.Fail("usage: .import FILE TABLE");
        }

        var file = args[1];
        string? table = args.Count >= 3 ? args[2] : null;
        return new DotCommandResult { IsDotCommand = true, ImportFilePath = file, ImportTableName = table };
    }

    private static DotCommandResult Timer(ShellState state, TextWriter output, List<string> args)
    {
        if (args.Count < 2)
        {
            output.WriteLine(state.TimerOn ? "timer: on" : "timer: off");
            return DotCommandResult.Ok();
        }

        if (!CliOptionsParser.TryParseOnOff(args[1], out var on))
        {
            output.WriteLine("Error: expected on or off");
            return DotCommandResult.Fail("invalid timer value");
        }

        state.TimerOn = on;
        return DotCommandResult.Ok();
    }

    private static DotCommandResult NullValue(ShellState state, TextWriter output, List<string> args)
    {
        if (args.Count < 2)
        {
            output.WriteLine($"nullvalue: {state.NullDisplay}");
            return DotCommandResult.Ok();
        }

        state.NullDisplay = args[1];
        return DotCommandResult.Ok();
    }

    private static DotCommandResult Separator(ShellState state, TextWriter output, List<string> args)
    {
        if (args.Count < 2)
        {
            output.WriteLine($"separator: '{state.ListSeparator}'");
            return DotCommandResult.Ok();
        }

        state.ListSeparator = args[1];
        if (args.Count >= 3)
        {
            // optional row separator reserved; accept and ignore for compatibility.
        }

        return DotCommandResult.Ok();
    }

    private static DotCommandResult Width(ShellState state, TextWriter output, List<string> args)
    {
        if (args.Count < 2)
        {
            output.WriteLine(state.ColumnWidths.Count == 0
                ? "widths: auto"
                : "widths: " + string.Join(" ", state.ColumnWidths));
            return DotCommandResult.Ok();
        }

        state.ColumnWidths.Clear();
        for (int i = 1; i < args.Count; i++)
        {
            if (!int.TryParse(args[i], out var w) || w < 0)
            {
                output.WriteLine($"Error: invalid width '{args[i]}'");
                state.ColumnWidths.Clear();
                return DotCommandResult.Fail("invalid width");
            }

            state.ColumnWidths.Add(w);
        }

        return DotCommandResult.Ok();
    }

    private static DotCommandResult Unknown(string cmd, TextWriter output)
    {
        output.WriteLine($"Error: unknown command: {cmd}");
        return DotCommandResult.Fail($"unknown command: {cmd}");
    }

    /// <summary>
    /// Splits a dot-command line into arguments. Supports single and double quotes.
    /// </summary>
    public static List<string> SplitArgs(string line)
    {
        var args = new List<string>();
        if (string.IsNullOrWhiteSpace(line))
        {
            return args;
        }

        var sb = new StringBuilder();
        bool inSingle = false;
        bool inDouble = false;
        for (int i = 0; i < line.Length; i++)
        {
            char c = line[i];
            if (inSingle)
            {
                if (c == '\'')
                {
                    inSingle = false;
                }
                else
                {
                    sb.Append(c);
                }

                continue;
            }

            if (inDouble)
            {
                if (c == '"')
                {
                    inDouble = false;
                }
                else
                {
                    sb.Append(c);
                }

                continue;
            }

            if (char.IsWhiteSpace(c))
            {
                if (sb.Length > 0)
                {
                    args.Add(sb.ToString());
                    sb.Clear();
                }

                continue;
            }

            if (c == '\'')
            {
                inSingle = true;
                continue;
            }

            if (c == '"')
            {
                inDouble = true;
                continue;
            }

            sb.Append(c);
        }

        if (sb.Length > 0)
        {
            args.Add(sb.ToString());
        }

        return args;
    }
}