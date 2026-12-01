using MiniSql.Core;

public class CoreTests
{
    [Fact]
    public void ValueOrderingFollowsStorageClasses()
    {
        var vals = new[] { SqlValue.FromBlob(new byte[] { 1 }), SqlValue.FromText("a"), SqlValue.FromReal(1.5), SqlValue.Null, SqlValue.FromInteger(2) };
        var sorted = vals.OrderBy(v => v).Select(v => v.Type).ToArray();
        Assert.Equal(new[] { SqlType.Null, SqlType.Real, SqlType.Integer, SqlType.Text, SqlType.Blob }, sorted);
        Assert.Equal(SqlValue.FromInteger(3), SqlValue.FromReal(3.0));
    }

    [Fact]
    public void LiteralsEscape()
    {
        Assert.Equal("'it''s'", SqlValue.FromText("it's").ToSqlLiteral());
        Assert.Equal("X'0AFF'", SqlValue.FromBlob(new byte[] { 0x0A, 0xFF }).ToSqlLiteral());
        Assert.Equal("1.0", SqlValue.FromReal(1).ToSqlLiteral());
    }

    [Fact]
    public void BinaryRoundTrip()
    {
        var w = new ByteWriter();
        w.WriteVarInt(-300); w.WriteValue(SqlValue.FromText("héllo")); w.WriteValue(SqlValue.Null); w.WriteUInt32(7);
        var r = new ByteReader(w.Span);
        Assert.Equal(-300, r.ReadVarInt());
        Assert.Equal("héllo", r.ReadValue().AsText);
        Assert.True(r.ReadValue().IsNull);
        Assert.Equal(7u, r.ReadUInt32());
        Assert.True(r.AtEnd);
    }

    [Fact]
    public void TruncatedInputIsCorrupt()
    {
        var ex = Assert.Throws<DbException>(() => { var r = new ByteReader(new byte[] { 0x80 }); r.ReadVarUInt(); });
        Assert.Equal(DbErrorCode.Corrupt, ex.Code);
    }

    [Fact]
    public void Crc32KnownValue() => Assert.Equal(0xCBF43926u, Crc32.Compute("123456789"u8));

    [Fact]
    public void Affinity()
    {
        Assert.Equal(TypeAffinity.Integer, TypeAffinityRules.FromDeclaredType("BIGINT"));
        Assert.Equal(TypeAffinity.Text, TypeAffinityRules.FromDeclaredType("varchar(20)"));
        Assert.Equal(TypeAffinity.Numeric, TypeAffinityRules.FromDeclaredType("DECIMAL(10,2)"));
    }
}
