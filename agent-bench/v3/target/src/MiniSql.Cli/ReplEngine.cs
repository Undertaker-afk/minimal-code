using System.Diagnostics;
using System.Text;
using MiniSql.Core;

namespace MiniSql.Cli;

/// <summary>
/// Configuration for the REPL engine.
/// </summary>
public sealed class ReplOptions
{
    /// <summary>Primary prompt shown for a new statement.</summary>
    public string Prompt { get; init; } = "minisql> ";

    /// <summary>Continuation prompt shown for incomplete multi-line input.</summary>
    public string ContinuationPrompt { get; init; } = "   ...> ";

    /// <summary>When true, echo each input line to output (useful for scripts).</summary>
    public bool Echo { get; init; }

    /// <summary>When true, stop execution on the first error.</summary>
    public bool BailOnError { get; init; }

    /// <summary>When true, show the welcome banner in interactive mode.</summary>
    public bool ShowBanner { get; init; } = true;
}

/// <summary>
/// Result of running the REPL or executing a script/command batch.
/// </summary>
public sealed class ReplRunResult
{
    /// <summary>Total statements/commands attempted.</summary>
    public int StatementsExecuted { get; init; }

    /// <summary>Total statements that produced errors.</summary>
    public int Errors { get; init; }

    /// <summary>True when execution ended due to .quit/.exit.</summary>
    public bool QuitRequested { get; init; }
}

/// <summary>
/// Testable REPL and batch execution engine for the MiniSql CLI.
/// </summary>
public sealed class ReplEngine
{
    private readonly ShellState _state;
    private readonly ReplOptions _options;
    private readonly TextReader _input;
    private readonly TextWriter _output;
    private readonly TextWriter _error;

    /// <summary>Creates a REPL engine.</summary>
    public ReplEngine(ShellState state, TextReader input, TextWriter output, TextWriter? error = null, ReplOptions? options = null)
    {
        _state = state ?? throw new ArgumentNullException(nameof(state));
        _input = input ?? throw new ArgumentNullException(nameof(input));
        _output = output ?? throw new ArgumentNullException(nameof(output));
        _error = error ?? output;
        _options = options ?? new ReplOptions();

        // Wire shell output to the engine's console output by default.
        _state.ConsoleOutput = _output;
        if (ReferenceEquals(_state.Output, TextWriter.Null))
        {
            _state.Output = _output;
        }
    }

    /// <summary>The shell state used by this engine.</summary>
    public ShellState State => _state;

    /// <summary>Runs an interactive REPL loop until EOF or .quit.</summary>
    public ReplRunResult RunInteractive()
    {
        if (_options.ShowBanner)
        {
            WriteBanner();
        }

        return RunLoop(interactive: true);
    }

    /// <summary>Executes all statements from a text reader (script/pipe mode).</summary>
    public ReplRunResult RunScript(TextReader reader, string? sourceName = null)
    {
        ArgumentNullException.ThrowIfNull(reader);
        return ExecuteReader(reader, interactive: false, sourceName: sourceName);
    }

    /// <summary>Executes a single command string (may contain multiple statements).</summary>
    public ReplRunResult ExecuteCommand(string commandText)
    {
        ArgumentNullException.ThrowIfNull(commandText);
        using var reader = new StringReader(commandText);
        return ExecuteReader(reader, interactive: false, sourceName: "-c");
    }

    /// <summary>Executes a script file from disk.</summary>
    public ReplRunResult ExecuteFile(string path)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(path);
        if (!File.Exists(path))
        {
            WriteError($"cannot open file: {path}");
            _state.LastError = $"cannot open file: {path}";
            return new ReplRunResult { Errors = 1 };
        }

        using var reader = new StreamReader(path, Encoding.UTF8, detectEncodingFromByteOrderMarks: true);
        return ExecuteReader(reader, interactive: false, sourceName: path);
    }

    private ReplRunResult RunLoop(bool interactive)
    {
        return ExecuteReader(_input, interactive, sourceName: interactive ? "<stdin>" : null);
    }

    private ReplRunResult ExecuteReader(TextReader reader, bool interactive, string? sourceName)
    {
        int executed = 0;
        int errors = 0;
        var buffer = new StringBuilder();

        while (!_state.QuitRequested)
        {
            if (interactive)
            {
                _state.Output.Flush();
                _output.Write(buffer.Length == 0 ? _options.Prompt : _options.ContinuationPrompt);
                _output.Flush();
            }

            var line = reader.ReadLine();
            if (line is null)
            {
                // EOF. If there's a pending statement, try to execute it.
                if (buffer.Length > 0)
                {
                    var pending = buffer.ToString();
                    buffer.Clear();
                    var (e, err, quit) = ExecuteInput(pending, sourceName);
                    executed += e;
                    errors += err;
                    if (quit) break;
                    if (errors > 0 && _options.BailOnError) break;
                }

                break;
            }

            if (_options.Echo)
            {
                _state.Output.WriteLine(line);
            }

            if (buffer.Length > 0)
            {
                buffer.Append('\n');
            }

            buffer.Append(line);

            var inputText = buffer.ToString();

            // Fast path: dot-command on a fresh buffer.
            if (buffer.Length == line.Length)
            {
                var trimmed = line.Trim();
                if (trimmed.StartsWith('.'))
                {
                    buffer.Clear();
                    var dotResult = ProcessDotCommand(trimmed);
                    if (dotResult.IsDotCommand)
                    {
                        executed++;
                        if (dotResult.Error is not null) errors++;
                        if (dotResult.ShouldQuit || _state.QuitRequested) break;
                        if (errors > 0 && _options.BailOnError) break;
                        continue;
                    }
                }
            }

            // Check if we have complete statements.
            if (StatementSplitter.NeedsContinuation(inputText))
            {
                continue;
            }

            buffer.Clear();
            var (execCount, errCount, quitRequested) = ExecuteInput(inputText, sourceName);
            executed += execCount;
            errors += errCount;
            if (quitRequested || _state.QuitRequested) break;
            if (errors > 0 && _options.BailOnError) break;
        }

        return new ReplRunResult
        {
            StatementsExecuted = executed,
            Errors = errors,
            QuitRequested = _state.QuitRequested,
        };
    }

    private (int executed, int errors, bool quit) ExecuteInput(string input, string? sourceName)
    {
        int executed = 0;
        int errors = 0;
        IReadOnlyList<SqlStatement> statements;
        string remainder;
        try
        {
            statements = StatementSplitter.Split(input, out remainder);
        }
        catch (Exception ex)
        {
            WriteError($"parse error: {ex.Message}");
            _state.LastError = ex.Message;
            return (0, 1, false);
        }

        foreach (var stmt in statements)
        {
            var text = stmt.Text.Trim();
            if (text.Length == 0) continue;

            if (text.StartsWith('.'))
            {
                var dot = ProcessDotCommand(text);
                executed++;
                if (dot.Error is not null) errors++;
                if (dot.ShouldQuit || _state.QuitRequested) return (executed, errors, true);
                if (errors > 0 && _options.BailOnError) return (executed, errors, false);
                continue;
            }

            var ok = ExecuteSql(text);
            executed++;
            if (!ok)
            {
                errors++;
                if (_options.BailOnError) return (executed, errors, false);
            }
        }

        if (!string.IsNullOrWhiteSpace(remainder))
        {
            var trimmed = remainder.Trim();
            if (trimmed.StartsWith('.'))
            {
                var dot = ProcessDotCommand(trimmed);
                executed++;
                if (dot.Error is not null) errors++;
                if (dot.ShouldQuit || _state.QuitRequested) return (executed, errors, true);
            }
            else
            {
                var ok = ExecuteSql(trimmed);
                executed++;
                if (!ok) errors++;
            }
        }

        return (executed, errors, _state.QuitRequested);
    }

    private bool ExecuteSql(string sql)
    {
        var sw = Stopwatch.StartNew();
        try
        {
            var result = _state.Database.Execute(sql);
            sw.Stop();
            _state.LastError = null;
            ResultFormatter.WriteResult(result, _state, _state.Output);
            if (_state.TimerOn)
            {
                _state.Output.WriteLine($"Time: {sw.Elapsed.TotalMilliseconds:F3} ms");
            }

            return true;
        }
        catch (Exception ex)
        {
            sw.Stop();
            _state.LastError = ex.Message;
            var message = ex is DbException dbEx ? dbEx.Message : ex.Message;
            WriteError(message);
            if (_state.TimerOn)
            {
                _state.Output.WriteLine($"Time: {sw.Elapsed.TotalMilliseconds:F3} ms");
            }

            return false;
        }
    }

    private DotCommandResult ProcessDotCommand(string line)
    {
        var result = DotCommands.Process(line, _state, _state.Output);
        if (!result.IsDotCommand)
        {
            // Should not happen for lines starting with '.', but handle defensively.
            var err = $"unknown command: {line.Trim()}";
            WriteError(err);
            _state.LastError = err;
            return DotCommandResult.Fail(err);
        }

        if (result.Error is not null)
        {
            _state.LastError = result.Error;
            return result;
        }

        if (result.ReadFilePath is not null)
        {
            var run = ExecuteFile(result.ReadFilePath);
            if (run.Errors > 0)
            {
                return DotCommandResult.Fail(_state.LastError ?? "read failed");
            }

            return result;
        }

        if (result.ImportFilePath is not null)
        {
            return ExecuteImport(result.ImportFilePath, result.ImportTableName);
        }

        if (result.DumpRequested)
        {
            return ExecuteDump();
        }

        return result;
    }

    private DotCommandResult ExecuteImport(string filePath, string? tableName)
    {
        try
        {
            var options = new CsvImportOptions
            {
                TableName = string.IsNullOrWhiteSpace(tableName) ? null : tableName,
                HasHeader = true,
            };
            var importResult = CsvImporter.ImportFile(filePath, _state.Database, options);
            _state.Output.WriteLine($"Imported {importResult.RowsImported} row(s) into {importResult.TableName}.");
            return DotCommandResult.Ok();
        }
        catch (Exception ex)
        {
            WriteError($"import failed: {ex.Message}");
            _state.LastError = ex.Message;
            return DotCommandResult.Fail(ex.Message);
        }
    }

    private DotCommandResult ExecuteDump()
    {
        try
        {
            DumpGenerator.Dump(_state.Database, _state.Output);
            return DotCommandResult.Ok();
        }
        catch (Exception ex)
        {
            WriteError($"dump failed: {ex.Message}");
            _state.LastError = ex.Message;
            return DotCommandResult.Fail(ex.Message);
        }
    }

    private void WriteBanner()
    {
        _output.WriteLine("MiniSql CLI");
        _output.WriteLine("Type .help for usage hints.");
    }

    private void WriteError(string message)
    {
        _error.WriteLine($"Error: {message}");
    }
}
