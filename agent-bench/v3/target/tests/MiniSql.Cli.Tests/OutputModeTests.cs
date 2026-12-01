using MiniSql.Cli;

namespace MiniSql.Cli.Tests;

public class OutputModeTests
{
    [Theory]
    [InlineData("list", OutputMode.List)]
    [InlineData("csv", OutputMode.Csv)]
    [InlineData("tsv", OutputMode.Tsv)]
    [InlineData("tabs", OutputMode.Tsv)]
    [InlineData("column", OutputMode.Column)]
    [InlineData("columns", OutputMode.Column)]
    [InlineData("box", OutputMode.Box)]
    [InlineData("table", OutputMode.Box)]
    [InlineData("json", OutputMode.Json)]
    [InlineData("markdown", OutputMode.Markdown)]
    [InlineData("md", OutputMode.Markdown)]
    [InlineData("insert", OutputMode.Insert)]
    [InlineData(" CSV ", OutputMode.Csv)]
    [InlineData("JSON", OutputMode.Json)]
    public void TryParse_ValidNames(string text, OutputMode expected)
    {
        var ok = OutputModeParser.TryParse(text, out var mode);
        Assert.True(ok);
        Assert.Equal(expected, mode);
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("   ")]
    [InlineData("xml")]
    [InlineData("nope")]
    public void TryParse_Invalid_ReturnsFalse(string? text)
    {
        var ok = OutputModeParser.TryParse(text, out var mode);
        Assert.False(ok);
        Assert.Equal(OutputMode.List, mode);
    }

    [Theory]
    [InlineData(OutputMode.List, "list")]
    [InlineData(OutputMode.Csv, "csv")]
    [InlineData(OutputMode.Tsv, "tsv")]
    [InlineData(OutputMode.Column, "column")]
    [InlineData(OutputMode.Box, "box")]
    [InlineData(OutputMode.Json, "json")]
    [InlineData(OutputMode.Markdown, "markdown")]
    [InlineData(OutputMode.Insert, "insert")]
    public void ToName_Canonical(OutputMode mode, string expected)
    {
        Assert.Equal(expected, OutputModeParser.ToName(mode));
    }
}
