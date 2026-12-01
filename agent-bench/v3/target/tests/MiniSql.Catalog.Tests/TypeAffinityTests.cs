using MiniSql.Catalog.Affinity;
using MiniSql.Core;

namespace MiniSql.Catalog.Tests;

public class TypeAffinityTests
{
    [Fact]
    public void ApplyInteger_IntegerValue_Unchanged()
    {
        var val = SqlValue.FromInteger(42);
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Integer);
        Assert.Equal(SqlValue.FromInteger(42), result);
    }

    [Fact]
    public void ApplyInteger_RealValue_Integral_Integer()
    {
        var val = SqlValue.FromReal(5.0);
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Integer);
        Assert.Equal(SqlValue.FromInteger(5), result);
    }

    [Fact]
    public void ApplyInteger_RealValue_NonIntegral_ReturnsOriginal()
    {
        var val = SqlValue.FromReal(3.7);
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Integer);
        Assert.Equal(val, result);
    }

    [Fact]
    public void ApplyInteger_RealValue_IntegerValued_Integer()
    {
        var val = SqlValue.FromReal(5.0);
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Integer);
        Assert.Equal(SqlValue.FromInteger(5), result);
    }

    [Fact]
    public void ApplyInteger_TextInteger_Integer()
    {
        var val = SqlValue.FromText("123");
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Integer);
        Assert.Equal(SqlValue.FromInteger(123), result);
    }

    [Fact]
    public void ApplyInteger_TextReal_ReturnsReal()
    {
        var val = SqlValue.FromText("1.5");
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Integer);
        Assert.Equal(SqlValue.FromReal(1.5), result);
    }

    [Fact]
    public void ApplyInteger_Null_ReturnsNull()
    {
        var val = SqlValue.Null;
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Integer);
        Assert.True(result.IsNull);
    }

    [Fact]
    public void ApplyInteger_Blob_Unchanged()
    {
        var val = SqlValue.FromText("blob");
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Integer);
        Assert.Equal(val, result);
    }

    [Fact]
    public void ApplyReal_RealValue_Unchanged()
    {
        var val = SqlValue.FromReal(3.14);
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Real);
        Assert.Equal(SqlValue.FromReal(3.14), result);
    }

    [Fact]
    public void ApplyReal_IntegerValue_IntegerToReal()
    {
        var val = SqlValue.FromInteger(42);
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Real);
        Assert.Equal(SqlValue.FromReal(42.0), result);
    }

    [Fact]
    public void ApplyReal_TextReal_ReturnsReal()
    {
        var val = SqlValue.FromText("2.5");
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Real);
        Assert.Equal(SqlValue.FromReal(2.5), result);
    }

    [Fact]
    public void ApplyReal_TextInteger_ReturnsReal()
    {
        var val = SqlValue.FromText("42");
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Real);
        Assert.Equal(SqlValue.FromReal(42.0), result);
    }

    [Fact]
    public void ApplyReal_Null_ReturnsNull()
    {
        var val = SqlValue.Null;
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Real);
        Assert.True(result.IsNull);
    }

    [Fact]
    public void ApplyReal_Blob_Unchanged()
    {
        var val = SqlValue.FromText("blob");
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Real);
        Assert.Equal(val, result);
    }

    [Fact]
    public void ApplyNumeric_IntegerValue_Unchanged()
    {
        var val = SqlValue.FromInteger(42);
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Numeric);
        Assert.Equal(SqlValue.FromInteger(42), result);
    }

    [Fact]
    public void ApplyNumeric_RealValue_IntegerValued_Integer()
    {
        var val = SqlValue.FromReal(5.0);
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Numeric);
        Assert.Equal(SqlValue.FromInteger(5), result);
    }

    [Fact]
    public void ApplyNumeric_TextInteger_Integer()
    {
        var val = SqlValue.FromText("123");
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Numeric);
        Assert.Equal(SqlValue.FromInteger(123), result);
    }

    [Fact]
    public void ApplyNumeric_TextReal_ReturnsReal()
    {
        var val = SqlValue.FromText("1.5");
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Numeric);
        Assert.Equal(SqlValue.FromReal(1.5), result);
    }

    [Fact]
    public void ApplyNumeric_Null_ReturnsNull()
    {
        var val = SqlValue.Null;
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Numeric);
        Assert.True(result.IsNull);
    }

    [Fact]
    public void ApplyNumeric_Blob_Unchanged()
    {
        var val = SqlValue.FromText("blob");
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Numeric);
        Assert.Equal(val, result);
    }

    [Fact]
    public void ApplyText_TextValue_Unchanged()
    {
        var val = SqlValue.FromText("hello");
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Text);
        Assert.Equal(SqlValue.FromText("hello"), result);
    }

    [Fact]
    public void ApplyText_IntegerValue_ToString()
    {
        var val = SqlValue.FromInteger(42);
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Text);
        Assert.Equal(SqlValue.FromText("42"), result);
    }

    [Fact]
    public void ApplyText_RealValue_ToString()
    {
        var val = SqlValue.FromReal(3.14);
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Text);
        Assert.Equal(SqlValue.FromText("3.14"), result);
    }

    [Fact]
    public void ApplyText_Null_ReturnsNull()
    {
        var val = SqlValue.Null;
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Text);
        Assert.True(result.IsNull);
    }

    [Fact]
    public void ApplyText_Blob_Unchanged()
    {
        var val = SqlValue.FromText("blob");
        var result = TypeAffinityApplier.Apply(val, TypeAffinity.Text);
        Assert.Equal(val, result);
    }
}
