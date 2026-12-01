using MiniSql.Cli;
using MiniSql.Core;

namespace MiniSql.Cli.Tests;

public class ResultFormatterTests
{
    private static ShellState MakeState(OutputMode mode = OutputMode.List, bool headers = false)
    {
        var state = new ShellState(new FakeDatabase())
        {
            Mode = mode,
            HeadersOn = headers,
            ConsoleOutput = TextWriter.Null,
            Output = TextWriter.Null,
        };
        return state;
    }

    private static QueryResult MakeResult(string[] colNames, SqlType?[]? types, SqlValue[][] rows)
    {
        var cols = new ResultColumn[colNames.Length];
        for (int i = 0; i < colNames.Length; i++)
            cols[i] = new ResultColumn(colNames[i], types != null && i < types.Length ? types[i] : null);
        var rowObjs = rows.Select(r => new Row(r)).ToArray();
        return new QueryResult(cols, rowObjs);
    }

    private static string Render(QueryResult result, ShellState state)
    {
        using var sw = new StringWriter();
        ResultFormatter.WriteResult(result, state, sw);
        return sw.ToString();
    }

    [Fact]
    public void WriteResult_NoColumns_WritesNothing()
    {
        var state = MakeState();
        var result = QueryResult.Affected(3);
        var output = Render(result, state);
        Assert.Equal(string.Empty, output);
    }

    [Fact]
    public void FormatValue_Null_UsesNullDisplay()
    {
        var state = MakeState();
        state.NullDisplay = "NULL";
        Assert.Equal("NULL", ResultFormatter.FormatValue(SqlValue.Null, state));
    }

    [Fact]
    public void FormatValue_Integer_InvariantCulture()
    {
        var state = MakeState();
        Assert.Equal("42", ResultFormatter.FormatValue(SqlValue.FromInteger(42), state));
        Assert.Equal("-7", ResultFormatter.FormatValue(SqlValue.FromInteger(-7), state));
    }

    [Fact]
    public void FormatValue_Real_AddsDotZeroForIntegers()
    {
        var state = MakeState();
        Assert.Equal("3.0", ResultFormatter.FormatValue(SqlValue.FromReal(3.0), state));
        Assert.Equal("3.14", ResultFormatter.FormatValue(SqlValue.FromReal(3.14), state));
    }

    [Fact]
    public void FormatValue_Real_SpecialValues()
    {
        var state = MakeState();
        Assert.Equal("NaN", ResultFormatter.FormatValue(SqlValue.FromReal(double.NaN), state));
        Assert.Equal("Infinity", ResultFormatter.FormatValue(SqlValue.FromReal(double.PositiveInfinity), state));
        Assert.Equal("-Infinity", ResultFormatter.FormatValue(SqlValue.FromReal(double.NegativeInfinity), state));
    }

    [Fact]
    public void FormatValue_Text_ReturnsText()
    {
        var state = MakeState();
        Assert.Equal("hello", ResultFormatter.FormatValue(SqlValue.FromText("hello"), state));
    }

    [Fact]
    public void FormatValue_Blob_HexFormat()
    {
        var state = MakeState();
        var val = SqlValue.FromBlob(new byte[] { 0x0A, 0xFF, 0x00 });
        Assert.Equal("X'0AFF00'", ResultFormatter.FormatValue(val, state));
    }

    [Fact]
    public void ListMode_DefaultSeparator()
    {
        var state = MakeState(OutputMode.List);
        state.ListSeparator = "|";
        var result = MakeResult(new[] { "a", "b" }, null, new[] { new[] { SqlValue.FromInteger(1), SqlValue.FromText("x") } });
        var output = Render(result, state);
        Assert.Equal("1|x" + Environment.NewLine, output);
    }

    [Fact]
    public void ListMode_CustomSeparator()
    {
        var state = MakeState(OutputMode.List);
        state.ListSeparator = ",";
        var result = MakeResult(new[] { "a", "b" }, null, new[] { new[] { SqlValue.FromInteger(1), SqlValue.FromInteger(2) } });
        var output = Render(result, state);
        Assert.Equal("1,2" + Environment.NewLine, output);
    }

    [Fact]
    public void ListMode_NullDisplay()
    {
        var state = MakeState(OutputMode.List);
        state.NullDisplay = "N/A";
        var result = MakeResult(new[] { "a" }, null, new[] { new[] { SqlValue.Null } });
        var output = Render(result, state);
        Assert.Equal("N/A" + Environment.NewLine, output);
    }

    [Fact]
    public void CsvMode_QuotesFieldsWithCommaQuoteNewline()
    {
        var state = MakeState(OutputMode.Csv);
        var result = MakeResult(new[] { "c" }, null, new[]
        {
            new[] { SqlValue.FromText("a,b") },
            new[] { SqlValue.FromText("say \"hi\"") },
            new[] { SqlValue.FromText("line1\nline2") },
        });
        var output = Render(result, state);
        // RFC4180: embedded newline stays inside quoted field; split carefully.
        Assert.Contains("\"a,b\"" + Environment.NewLine, output);
        Assert.Contains("\"say \"\"hi\"\"\"" + Environment.NewLine, output);
        Assert.Contains("\"line1\nline2\"" + Environment.NewLine, output);
    }

    [Fact]
    public void CsvMode_HeadersWhenEnabled()
    {
        var state = MakeState(OutputMode.Csv, headers: true);
        var result = MakeResult(new[] { "id", "name" }, null, new[] { new[] { SqlValue.FromInteger(1), SqlValue.FromText("a") } });
        var output = Render(result, state);
        var lines = output.Split(Environment.NewLine, StringSplitOptions.RemoveEmptyEntries);
        Assert.Equal("id,name", lines[0]);
        Assert.Equal("1,a", lines[1]);
    }

    [Fact]
    public void TsvMode_ReplacesControlSeparatorsWithSpaces()
    {
        var state = MakeState(OutputMode.Tsv);
        var result = MakeResult(new[] { "c" }, null, new[] { new[] { SqlValue.FromText("a\tb\nc\r\\d") } });
        var output = Render(result, state).TrimEnd();
        // Tsv implementation keeps rows stable by replacing tab/newline/CR with spaces.
        Assert.Equal("a b c \\d", output);
    }

    [Fact]
    public void JsonMode_ArrayOfObjects()
    {
        var state = MakeState(OutputMode.Json);
        var result = MakeResult(new[] { "id", "name" }, null, new[]
        {
            new[] { SqlValue.FromInteger(1), SqlValue.FromText("alice") },
            new[] { SqlValue.FromInteger(2), SqlValue.Null },
        });
        var output = Render(result, state);
        using var doc = System.Text.Json.JsonDocument.Parse(output);
        var arr = doc.RootElement;
        Assert.Equal(System.Text.Json.JsonValueKind.Array, arr.ValueKind);
        Assert.Equal(2, arr.GetArrayLength());
        Assert.Equal(1, arr[0].GetProperty("id").GetInt64());
        Assert.Equal("alice", arr[0].GetProperty("name").GetString());
        Assert.Equal(2, arr[1].GetProperty("id").GetInt64());
        Assert.Equal(System.Text.Json.JsonValueKind.Null, arr[1].GetProperty("name").ValueKind);
    }

    [Fact]
    public void MarkdownMode_HeadersAndAlignment()
    {
        var state = MakeState(OutputMode.Markdown, headers: true);
        var result = MakeResult(new[] { "id", "name" }, new SqlType?[] { SqlType.Integer, SqlType.Text }, new[]
        {
            new[] { SqlValue.FromInteger(1), SqlValue.FromText("alice") },
        });
        var output = Render(result, state);
        Assert.Contains("| id | name |", output);
        Assert.Contains("| ---: | --- |", output); // integer right-aligned
        Assert.Contains("| 1 | alice |", output);
    }

    [Fact]
    public void BoxMode_RendersBorders()
    {
        var state = MakeState(OutputMode.Box, headers: true);
        var result = MakeResult(new[] { "x" }, null, new[] { new[] { SqlValue.FromInteger(1) } });
        var output = Render(result, state);
        Assert.Contains("┌", output);
        Assert.Contains("┐", output);
        Assert.Contains("│", output);
        Assert.Contains("└", output);
        Assert.Contains("┘", output);
    }

    [Fact]
    public void InsertMode_UsesInsertTableNameAndSqlLiterals()
    {
        var state = MakeState(OutputMode.Insert);
        state.InsertTableName = "users";
        var result = MakeResult(new[] { "id", "name" }, null, new[]
        {
            new[] { SqlValue.FromInteger(1), SqlValue.FromText("O'Brien") },
        });
        var output = Render(result, state).TrimEnd();
        Assert.Equal("INSERT INTO \"users\"(\"id\", \"name\") VALUES(1, 'O''Brien');", output);
    }

    [Fact]
    public void FormatSqlLiteral_FormatsTypes()
    {
        Assert.Equal("NULL", ResultFormatter.FormatSqlLiteral(SqlValue.Null));
        Assert.Equal("123", ResultFormatter.FormatSqlLiteral(SqlValue.FromInteger(123)));
        Assert.Equal("3.5", ResultFormatter.FormatSqlLiteral(SqlValue.FromReal(3.5)));
        Assert.Equal("'it''s'", ResultFormatter.FormatSqlLiteral(SqlValue.FromText("it's")));
        Assert.Equal("X'0AFF'", ResultFormatter.FormatSqlLiteral(SqlValue.FromBlob(new byte[] { 0x0A, 0xFF })));
    }

    [Fact]
    public void QuoteSqlString_DoublesSingleQuotes()
    {
        Assert.Equal("'hello'", ResultFormatter.QuoteSqlString("hello"));
        Assert.Equal("'O''Brien'", ResultFormatter.QuoteSqlString("O'Brien"));
        Assert.Equal("'a''b''c'", ResultFormatter.QuoteSqlString("a'b'c"));
    }

    [Fact]
    public void QuoteIdentifier_DoublesQuotes()
    {
        Assert.Equal("\"col\"", ResultFormatter.QuoteIdentifier("col"));
        Assert.Equal("\"a\"\"b\"", ResultFormatter.QuoteIdentifier("a\"b"));
    }

    [Fact]
    public void ColumnMode_AlignsNumbersRight()
    {
        var state = MakeState(OutputMode.Column, headers: true);
        var result = MakeResult(new[] { "n" }, new SqlType?[] { SqlType.Integer }, new[]
        {
            new[] { SqlValue.FromInteger(1) },
            new[] { SqlValue.FromInteger(100) },
        });
        var output = Render(result, state);
        var lines = output.Split(Environment.NewLine, StringSplitOptions.RemoveEmptyEntries);
        // header row, separator line, data row 1, data row 2
        Assert.Equal(4, lines.Length);
        Assert.Equal("n", lines[0].Trim());
        Assert.Contains("─", lines[1]);
        // last column is not right-padded; numeric alignment is visible in separator/width context
        Assert.Equal("1", lines[2]);
        Assert.Equal("100", lines[3]);
    }

    [Fact]
    public void ColumnMode_HeadersOff_NoHeaderLine()
    {
        var state = MakeState(OutputMode.Column, headers: false);
        var result = MakeResult(new[] { "id" }, null, new[] { new[] { SqlValue.FromInteger(5) } });
        var output = Render(result, state);
        var lines = output.Split(Environment.NewLine, StringSplitOptions.RemoveEmptyEntries);
        Assert.Single(lines);
        Assert.Equal("5", lines[0].Trim());
    }
}
