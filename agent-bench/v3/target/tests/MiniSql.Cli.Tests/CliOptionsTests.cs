using MiniSql.Cli;

namespace MiniSql.Cli.Tests;

public class CliOptionsTests
{
    [Fact]
    public void Defaults_HasExpectedValues()
    {
        var opts = new CliOptions();
        Assert.Null(opts.DatabasePath);
        Assert.Null(opts.CommandText);
        Assert.Null(opts.ScriptPath);
        Assert.False(opts.ShowHelp);
        Assert.False(opts.ShowVersion);
        Assert.False(opts.Quiet);
        Assert.Equal(OutputMode.List, opts.Mode);
        Assert.False(opts.HeadersOn);
        Assert.Equal(string.Empty, opts.NullDisplay);
        Assert.Equal("|", opts.Separator);
    }

    [Fact]
    public void Parse_EmptyArgs_ReturnsDefaults()
    {
        var opts = CliOptionsParser.Parse(Array.Empty<string>());
        Assert.Null(opts.DatabasePath);
        Assert.False(opts.ShowHelp);
    }

    [Fact]
    public void Parse_Help_SetsShowHelp()
    {
        Assert.True(CliOptionsParser.Parse(new[] { "--help" }).ShowHelp);
        Assert.True(CliOptionsParser.Parse(new[] { "-h" }).ShowHelp);
    }

    [Fact]
    public void Parse_Version_SetsShowVersion()
    {
        Assert.True(CliOptionsParser.Parse(new[] { "--version" }).ShowVersion);
        Assert.True(CliOptionsParser.Parse(new[] { "-v" }).ShowVersion);
    }

    [Fact]
    public void Parse_DatabasePath_AsPositionalWithExtension()
    {
        var opts = CliOptionsParser.Parse(new[] { "mydata.db" });
        Assert.Equal("mydata.db", opts.DatabasePath);
    }

    [Fact]
    public void Parse_CommandText_SetsCommand()
    {
        var opts = CliOptionsParser.Parse(new[] { "-c", "SELECT 1;" });
        Assert.Equal("SELECT 1;", opts.CommandText);
    }

    [Fact]
    public void Parse_ScriptPath_SetsPath()
    {
        var opts = CliOptionsParser.Parse(new[] { "--file", "/path/script.sql" });
        Assert.Equal("/path/script.sql", opts.ScriptPath);
    }

    [Fact]
    public void Parse_OutputMode_ValidValue()
    {
        var opts = CliOptionsParser.Parse(new[] { "-m", "column" });
        Assert.Equal(OutputMode.Column, opts.Mode);
    }

    [Fact]
    public void Parse_Headers_SetsHeadersOn()
    {
        var opts = CliOptionsParser.Parse(new[] { "--headers", "off" });
        Assert.False(opts.HeadersOn);
        var opts2 = CliOptionsParser.Parse(new[] { "--headers", "on" });
        Assert.True(opts2.HeadersOn);
    }

    [Fact]
    public void Parse_Quiet_SetsQuiet()
    {
        var opts = CliOptionsParser.Parse(new[] { "--quiet" });
        Assert.True(opts.Quiet);
    }

    [Theory]
    [InlineData("true", true)]
    [InlineData("false", false)]
    [InlineData("on", true)]
    [InlineData("off", false)]
    [InlineData("1", true)]
    [InlineData("0", false)]
    [InlineData("yes", true)]
    [InlineData("no", false)]
    public void TryParseOnOff_Valid(string text, bool expected)
    {
        var ok = CliOptionsParser.TryParseOnOff(text, out var value);
        Assert.True(ok);
        Assert.Equal(expected, value);
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("maybe")]
    public void TryParseOnOff_Invalid(string? text)
    {
        var ok = CliOptionsParser.TryParseOnOff(text, out _);
        Assert.False(ok);
    }

    [Fact]
    public void Parse_PositionalSql_CollectsNonFlagArgs()
    {
        var opts = CliOptionsParser.Parse(new[] { "db.sqlite", "SELECT 1;", "INSERT INTO t VALUES(1);" });
        Assert.Equal("db.sqlite", opts.DatabasePath);
        Assert.Equal(new[] { "SELECT 1;", "INSERT INTO t VALUES(1);" }, opts.PositionalSql);
    }

    [Fact]
    public void HasErrors_True_WhenUnknownFlag()
    {
        var opts = CliOptionsParser.Parse(new[] { "--bogus-flag" });
        Assert.True(opts.HasErrors);
        Assert.Contains(opts.Errors, e => e.Contains("Unknown option"));
    }

    [Fact]
    public void HasErrors_False_WhenNoErrors()
    {
        var opts = CliOptionsParser.Parse(Array.Empty<string>());
        Assert.False(opts.HasErrors);
    }

    [Fact]
    public void Parse_NullValue_And_Separator()
    {
        var opts = CliOptionsParser.Parse(new[] { "--nullvalue", "NULL", "--separator", "," });
        Assert.Equal("NULL", opts.NullDisplay);
        Assert.Equal(",", opts.Separator);
    }

    [Fact]
    public void Parse_MissingValue_ProducesError()
    {
        var opts = CliOptionsParser.Parse(new[] { "-c" });
        Assert.True(opts.HasErrors);
        Assert.Contains(opts.Errors, e => e.Contains("Missing value for --command"));
    }
}
