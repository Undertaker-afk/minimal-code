using MiniSql.Core;
using MiniSql.Wire.Encoding;
using MiniSql.Wire.Messages;
using Xunit;

namespace MiniSql.Wire.Tests;

public class FramingTests
{
    [Fact]
    public void Roundtrip_QueryMessage()
    {
        var msg = new QueryMessage { Sql = "SELECT 1" };
        var bytes = msg.Encode();
        var decoded = Decode(bytes);
        var q = Assert.IsType<QueryMessage>(decoded);
        Assert.Equal("SELECT 1", q.Sql);
    }

    [Fact]
    public void Roundtrip_StartupMessage()
    {
        var msg = new StartupMessage
        {
            ProtocolVersion = 1,
            User = "alice",
            Database = "testdb",
            Parameters = new Dictionary<string, string> { ["app"] = "mini", ["k"] = "v" },
        };
        var decoded = Assert.IsType<StartupMessage>(Decode(msg.Encode()));
        Assert.Equal(1, decoded.ProtocolVersion);
        Assert.Equal("alice", decoded.User);
        Assert.Equal("testdb", decoded.Database);
        Assert.Equal("mini", decoded.Parameters["app"]);
        Assert.Equal("v", decoded.Parameters["k"]);
    }

    [Fact]
    public void Roundtrip_AuthMessages()
    {
        var salt = Enumerable.Range(0, 32).Select(i => (byte)i).ToArray();
        var challenge = Assert.IsType<AuthChallengeMessage>(Decode(new AuthChallengeMessage { Salt = salt }.Encode()));
        Assert.Equal(salt, challenge.Salt);

        var proof = Enumerable.Range(10, 32).Select(i => (byte)i).ToArray();
        var resp = Assert.IsType<AuthResponseMessage>(Decode(new AuthResponseMessage { Proof = proof }.Encode()));
        Assert.Equal(proof, resp.Proof);

        Assert.IsType<AuthOkMessage>(Decode(new AuthOkMessage().Encode()));
    }

    [Fact]
    public void Roundtrip_PrepareBindExecuteDescribe()
    {
        var prep = Assert.IsType<PrepareMessage>(Decode(new PrepareMessage { StatementName = "s1", Sql = "SELECT ?" }.Encode()));
        Assert.Equal("s1", prep.StatementName);
        Assert.Equal("SELECT ?", prep.Sql);

        var bind = Assert.IsType<BindMessage>(Decode(new BindMessage
        {
            PortalName = "p1",
            StatementName = "s1",
            Parameters = new SqlValue[] { SqlValue.FromInteger(42), SqlValue.FromText("hi"), SqlValue.Null },
        }.Encode()));
        Assert.Equal("p1", bind.PortalName);
        Assert.Equal("s1", bind.StatementName);
        Assert.Equal(3, bind.Parameters.Count);
        Assert.Equal(42L, bind.Parameters[0].AsInteger);
        Assert.Equal("hi", bind.Parameters[1].AsText);
        Assert.True(bind.Parameters[2].IsNull);

        var exec = Assert.IsType<ExecuteMessage>(Decode(new ExecuteMessage { PortalName = "p1", MaxRows = 10 }.Encode()));
        Assert.Equal("p1", exec.PortalName);
        Assert.Equal(10, exec.MaxRows);

        var desc = Assert.IsType<DescribeMessage>(Decode(new DescribeMessage { Target = 'S', Name = "s1" }.Encode()));
        Assert.Equal('S', desc.Target);
        Assert.Equal("s1", desc.Name);
    }

    [Fact]
    public void Roundtrip_ResultMessages()
    {
        var rd = Assert.IsType<RowDescriptionMessage>(Decode(new RowDescriptionMessage
        {
            Columns = new[] { new ResultColumn("id", SqlType.Integer), new ResultColumn("name", SqlType.Text), new ResultColumn("x", null) },
        }.Encode()));
        Assert.Equal(3, rd.Columns.Count);
        Assert.Equal("id", rd.Columns[0].Name);
        Assert.Equal(SqlType.Integer, rd.Columns[0].DeclaredType);
        Assert.Null(rd.Columns[2].DeclaredType);

        var dr = Assert.IsType<DataRowMessage>(Decode(new DataRowMessage
        {
            Values = new SqlValue[] { SqlValue.FromInteger(1), SqlValue.FromReal(3.5), SqlValue.FromText("ok"), SqlValue.FromBlob(new byte[] { 1, 2 }), SqlValue.Null },
        }.Encode()));
        Assert.Equal(5, dr.Values.Count);
        Assert.Equal(1L, dr.Values[0].AsInteger);
        Assert.Equal(3.5, dr.Values[1].AsReal);
        Assert.Equal("ok", dr.Values[2].AsText);
        Assert.Equal(new byte[] { 1, 2 }, dr.Values[3].AsBlob.ToArray());
        Assert.True(dr.Values[4].IsNull);

        var cc = Assert.IsType<CommandCompleteMessage>(Decode(new CommandCompleteMessage { Tag = "INSERT 1", RowsAffected = 1, LastInsertRowId = 7 }.Encode()));
        Assert.Equal("INSERT 1", cc.Tag);
        Assert.Equal(1, cc.RowsAffected);
        Assert.Equal(7, cc.LastInsertRowId);
    }

    [Fact]
    public void Roundtrip_ControlMessages()
    {
        var err = Assert.IsType<ErrorMessage>(Decode(new ErrorMessage { Code = DbErrorCode.Syntax, Message = "bad", Detail = "near x" }.Encode()));
        Assert.Equal(DbErrorCode.Syntax, err.Code);
        Assert.Equal("bad", err.Message);
        Assert.Equal("near x", err.Detail);

        var ready = Assert.IsType<ReadyMessage>(Decode(new ReadyMessage { TransactionStatus = 'T' }.Encode()));
        Assert.Equal('T', ready.TransactionStatus);

        Assert.IsType<TerminateMessage>(Decode(new TerminateMessage().Encode()));
    }

    [Fact]
    public void Framer_Roundtrip_OverMemoryStream()
    {
        using var ms = new MemoryStream();
        var framer = new WireFramer(ms);
        framer.WriteMessage(new QueryMessage { Sql = "SELECT 42" });
        framer.WriteMessage(new ReadyMessage { TransactionStatus = 'I' });
        ms.Position = 0;

        var reader = new WireFramer(ms);
        var m1 = Assert.IsType<QueryMessage>(reader.ReadMessage());
        var m2 = Assert.IsType<ReadyMessage>(reader.ReadMessage());
        Assert.Equal("SELECT 42", m1.Sql);
        Assert.Equal('I', m2.TransactionStatus);
        Assert.Null(reader.ReadMessage());
    }

    [Fact]
    public void Framer_RejectsOversizedFrame()
    {
        var bytes = new byte[5];
        // total length = 1 (type) + payload 100
        int total = 101;
        bytes[0] = (byte)(total >> 24);
        bytes[1] = (byte)(total >> 16);
        bytes[2] = (byte)(total >> 8);
        bytes[3] = (byte)total;
        bytes[4] = (byte)MessageType.Query;
        using var ms = new MemoryStream(bytes);
        var framer = new WireFramer(ms, maxPayloadBytes: 16);
        var ex = Assert.Throws<DbException>(() => framer.ReadMessage());
        Assert.Equal(DbErrorCode.TooBig, ex.Code);
    }

    [Fact]
    public void Framer_RejectsZeroLength()
    {
        using var ms = new MemoryStream(new byte[] { 0, 0, 0, 0 });
        var framer = new WireFramer(ms);
        var ex = Assert.Throws<DbException>(() => framer.ReadMessage());
        Assert.Equal(DbErrorCode.Corrupt, ex.Code);
    }

    [Fact]
    public void Framer_EofMidFrame_ThrowsCorrupt()
    {
        using var ms = new MemoryStream(new byte[] { 5, 0, 0, 0, (byte)MessageType.Query, 1, 2 });
        var framer = new WireFramer(ms);
        var ex = Assert.Throws<DbException>(() => framer.ReadMessage());
        Assert.Equal(DbErrorCode.Corrupt, ex.Code);
    }

    [Fact]
    public void Framer_UnknownType_ThrowsProtocol()
    {
        var payload = Array.Empty<byte>();
        using var ms = new MemoryStream();
        ms.Write(new byte[] { 1, 0, 0, 0, (byte)'?' });
        ms.Position = 0;
        var framer = new WireFramer(ms);
        var ex = Assert.Throws<DbException>(() => framer.ReadMessage());
        Assert.Equal(DbErrorCode.Protocol, ex.Code);
    }

    [Fact]
    public void Message_Encode_RespectsMaxPayload()
    {
        var bigSql = new string('x', 200);
        var msg = new QueryMessage { Sql = bigSql };
        var ex = Assert.Throws<DbException>(() => msg.Encode(maxPayloadBytes: 32));
        Assert.Equal(DbErrorCode.TooBig, ex.Code);
    }

    [Fact]
    public void Decode_InvalidDescribeTarget_ThrowsProtocol()
    {
        var msg = new DescribeMessage { Target = 'X', Name = "x" };
        // EncodePayload does not validate Target; Validate does. WireMessage.Decode calls Validate.
        var ex = Assert.Throws<DbException>(() => Decode(msg.Encode()));
        Assert.Equal(DbErrorCode.Protocol, ex.Code);
    }

    [Fact]
    public void Decode_InvalidReadyStatus_ThrowsProtocol()
    {
        var msg = new ReadyMessage { TransactionStatus = 'X' };
        var ex = Assert.Throws<DbException>(() => Decode(msg.Encode()));
        Assert.Equal(DbErrorCode.Protocol, ex.Code);
    }

    [Fact]
    public void Decode_TrailingBytes_ThrowsProtocol()
    {
        // Build a valid AuthOk frame then append extra byte.
        var ok = new AuthOkMessage().Encode();
        var extended = new byte[ok.Length + 1];
        Buffer.BlockCopy(ok, 0, extended, 0, ok.Length);
        // Fix length field (+1)
        int total = BitConverter.ToInt32(extended, 0); // little-endian length prefix
        total++;
        extended[0] = (byte)total;
        extended[1] = (byte)(total >> 8);
        extended[2] = (byte)(total >> 16);
        extended[3] = (byte)(total >> 24);
        extended[^1] = 0xFF;
        var ex = Assert.Throws<DbException>(() => Decode(extended));
        Assert.Equal(DbErrorCode.Protocol, ex.Code);
    }

    [Fact]
    public void Startup_RejectsBadVersion()
    {
        using var ms = new MemoryStream();
        var w = new ByteWriter();
        w.WriteVarUInt(0); // bad version
        w.WriteString("u");
        w.WriteString("d");
        w.WriteUInt16(0);
        var payload = w.ToArray();
        var ex = Assert.Throws<DbException>(() => WireMessage.Decode(MessageType.Startup, payload));
        Assert.Equal(DbErrorCode.Protocol, ex.Code);
    }

    [Fact]
    public void Bind_Roundtrip_AllSqlValueKinds()
    {
        var blob = new byte[] { 0, 1, 2, 255 };
        var bind = new BindMessage
        {
            PortalName = "",
            StatementName = "s",
            Parameters = new SqlValue[]
            {
                SqlValue.Null,
                SqlValue.FromInteger(-123),
                SqlValue.FromReal(Math.PI),
                SqlValue.FromText("hello"),
                SqlValue.FromBlob(blob),
            },
        };
        var decoded = Assert.IsType<BindMessage>(Decode(bind.Encode()));
        Assert.Equal(5, decoded.Parameters.Count);
        Assert.True(decoded.Parameters[0].IsNull);
        Assert.Equal(-123L, decoded.Parameters[1].AsInteger);
        Assert.Equal(Math.PI, decoded.Parameters[2].AsReal);
        Assert.Equal("hello", decoded.Parameters[3].AsText);
        Assert.Equal(blob, decoded.Parameters[4].AsBlob.ToArray());
    }

    private static WireMessage Decode(byte[] frame)
    {
        Assert.True(frame.Length >= 5);
        int total = BitConverter.ToInt32(frame, 0); // little-endian length prefix
        var type = (MessageType)frame[4];
        var payload = frame.AsSpan(5, total - 1).ToArray();
        return WireMessage.Decode(type, payload);
    }
}
