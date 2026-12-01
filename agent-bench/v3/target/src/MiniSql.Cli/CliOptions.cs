namespace MiniSql.Cli;

/// <summary>
/// Parsed command-line options for the MiniSql CLI executable.
/// </summary>
public sealed class CliOptions
{
    /// <summary>Database path; null means in-memory fake/default database.</summary>
    public string? DatabasePath { get; set; }

    /// <summary>SQL command to execute directly (-c/--command).</summary>
    public string? CommandText { get; set; }

    /// <summary>Script file to execute (-f/--file).</summary>
    public string? ScriptPath { get; set; }

    /// <summary>When true, print help and exit.</summary>
    public bool ShowHelp { get; set; }

    /// <summary>When true, print version and exit.</summary>
    public bool ShowVersion { get; set; }

    /// <summary>When true, suppress startup banner in interactive mode.</summary>
    public bool Quiet { get; set; }

    /// <summary>Initial output mode.</summary>
    public OutputMode Mode { get; set; } = OutputMode.List;

    /// <summary>Whether headers are enabled initially.</summary>
    public bool HeadersOn { get; set; }

    /// <summary>Initial null display string.</summary>
    public string NullDisplay { get; set; } = string.Empty;

    /// <summary>Initial list separator.</summary>
    public string Separator { get; set; } = "|";

    /// <summary>Positional SQL to execute after options, if any.</summary>
    public List<string> PositionalSql { get; } = new();

    /// <summary>Parse errors collected by <see cref="CliOptionsParser"/>.</summary>
    public List<string> Errors { get; } = new();

    /// <summary>Indicates whether parsing produced errors.</summary>
    public bool HasErrors => Errors.Count > 0;
}

/// <summary>
/// Parses CLI arguments into <see cref="CliOptions"/>.
/// </summary>
public static class CliOptionsParser
{
    /// <summary>CLI version string reported by --version.</summary>
    public const string Version = "MiniSql.Cli 0.1.0";

    /// <summary>Usage text reported by --help.</summary>
    public static string HelpText =>
        """
        MiniSql.Cli - embedded SQL shell

        Usage:
          minisql [options] [database] [sql...]

        Options:
          -h, --help              Show this help text and exit.
          -v, --version           Show version and exit.
          -q, --quiet             Suppress startup banner.
          -c, --command <sql>     Execute SQL command text and exit.
          -f, --file <path>       Execute SQL/script file.
          -m, --mode <mode>       Initial output mode (list,csv,tsv,column,box,json,markdown,insert).
          --headers <on|off>      Enable or disable headers.
          --nullvalue <text>      Display text for NULL values.
          --separator <text>      Separator for list mode.

        Dot-commands are available in interactive mode. Use .help inside the shell.
        """;

    /// <summary>Parses args into options. Unknown flags are recorded as errors.</summary>
    public static CliOptions Parse(IReadOnlyList<string> args)
    {
        ArgumentNullException.ThrowIfNull(args);
        var options = new CliOptions();

        for (int i = 0; i < args.Count; i++)
        {
            var arg = args[i];
            if (string.IsNullOrEmpty(arg))
            {
                continue;
            }

            if (arg is "-h" or "--help")
            {
                options.ShowHelp = true;
                continue;
            }

            if (arg is "-v" or "--version")
            {
                options.ShowVersion = true;
                continue;
            }

            if (arg is "-q" or "--quiet")
            {
                options.Quiet = true;
                continue;
            }

            if (arg is "-c" or "--command")
            {
                if (!TryReadValue(args, ref i, out var value))
                {
                    options.Errors.Add("Missing value for --command.");
                }
                else
                {
                    options.CommandText = value;
                }

                continue;
            }

            if (arg is "-f" or "--file")
            {
                if (!TryReadValue(args, ref i, out var value))
                {
                    options.Errors.Add("Missing value for --file.");
                }
                else
                {
                    options.ScriptPath = value;
                }

                continue;
            }

            if (arg is "-m" or "--mode")
            {
                if (!TryReadValue(args, ref i, out var value))
                {
                    options.Errors.Add("Missing value for --mode.");
                }
                else if (OutputModeParser.TryParse(value, out var mode))
                {
                    options.Mode = mode;
                }
                else
                {
                    options.Errors.Add($"Unknown output mode '{value}'.");
                }

                continue;
            }

            if (arg == "--headers")
            {
                if (!TryReadValue(args, ref i, out var value))
                {
                    options.Errors.Add("Missing value for --headers.");
                }
                else if (TryParseOnOff(value, out var on))
                {
                    options.HeadersOn = on;
                }
                else
                {
                    options.Errors.Add("Expected on/off for --headers.");
                }

                continue;
            }

            if (arg == "--nullvalue")
            {
                if (!TryReadValue(args, ref i, out var value))
                {
                    options.Errors.Add("Missing value for --nullvalue.");
                }
                else
                {
                    options.NullDisplay = value;
                }

                continue;
            }

            if (arg == "--separator")
            {
                if (!TryReadValue(args, ref i, out var value))
                {
                    options.Errors.Add("Missing value for --separator.");
                }
                else
                {
                    options.Separator = value;
                }

                continue;
            }

            if (arg.StartsWith('-'))
            {
                options.Errors.Add($"Unknown option '{arg}'.");
                continue;
            }

            if (options.DatabasePath is null && LooksLikeDatabasePath(arg) && options.CommandText is null && options.ScriptPath is null)
            {
                options.DatabasePath = arg;
            }
            else
            {
                options.PositionalSql.Add(arg);
            }
        }

        return options;
    }

    private static bool LooksLikeDatabasePath(string arg)
    {
        if (arg.Equals(":memory:", StringComparison.OrdinalIgnoreCase))
        {
            return true;
        }

        if (arg.EndsWith(".db", StringComparison.OrdinalIgnoreCase) ||
            arg.EndsWith(".sqlite", StringComparison.OrdinalIgnoreCase) ||
            arg.EndsWith(".sqlite3", StringComparison.OrdinalIgnoreCase) ||
            arg.EndsWith(".minisql", StringComparison.OrdinalIgnoreCase))
        {
            return true;
        }

        return !arg.Contains(' ') && !arg.Contains(';') && arg.IndexOfAny(['(', ')', '\'', '"']) < 0 && arg.Contains('/');
    }

    private static bool TryReadValue(IReadOnlyList<string> args, ref int index, out string value)
    {
        if (index + 1 < args.Count)
        {
            index++;
            value = args[index];
            return true;
        }

        value = string.Empty;
        return false;
    }

    /// <summary>Parses on/off/true/false/1/0.</summary>
    public static bool TryParseOnOff(string? text, out bool value)
    {
        value = false;
        if (string.IsNullOrWhiteSpace(text))
        {
            return false;
        }

        switch (text.Trim().ToLowerInvariant())
        {
            case "on":
            case "true":
            case "1":
            case "yes":
                value = true;
                return true;
            case "off":
            case "false":
            case "0":
            case "no":
                value = false;
                return true;
            default:
                return false;
        }
    }
}
