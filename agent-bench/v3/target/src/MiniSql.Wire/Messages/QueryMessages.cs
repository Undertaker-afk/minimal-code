using MiniSql.Core;

namespace MiniSql.Wire.Messages;

/// <summary>Client → Server: simple query (SQL text, no bound params).</summary>
public sealed class QueryMessage : WireMessage
{
    public override MessageType Type => MessageType.Query;

    public required string Sql { get; init; }

    public override void Validate()
    {
        if (Sql is null)
            throw new DbException(DbErrorCode.Protocol, "query SQL must not be null");
    }

    public override void EncodePayload(ByteWriter writer) => writer.WriteString(Sql);

    public static QueryMessage Decode(ReadOnlySpan<byte> payload)
    {
        var r = new ByteReader(payload);
        string sql = r.ReadString();
        if (!r.AtEnd) throw new DbException(DbErrorCode.Protocol, "query message has trailing bytes");
        return new QueryMessage { Sql = sql };
    }
}

/// <summary>Client → Server: prepare a named statement.</summary>
public sealed class PrepareMessage : WireMessage
{
    public override MessageType Type => MessageType.Prepare;

    /// <summary>Statement name (empty = unnamed).</summary>
    public string StatementName { get; init; } = string.Empty;

    public required string Sql { get; init; }

    public override void Validate()
    {
        if (StatementName is null)
            throw new DbException(DbErrorCode.Protocol, "statement name must not be null");
        if (Sql is null)
            throw new DbException(DbErrorCode.Protocol, "prepare SQL must not be null");
    }

    public override void EncodePayload(ByteWriter writer)
    {
        writer.WriteString(StatementName);
        writer.WriteString(Sql);
    }

    public static PrepareMessage Decode(ReadOnlySpan<byte> payload)
    {
        var r = new ByteReader(payload);
        string name = r.ReadString();
        string sql = r.ReadString();
        if (!r.AtEnd) throw new DbException(DbErrorCode.Protocol, "prepare message has trailing bytes");
        return new PrepareMessage { StatementName = name, Sql = sql };
    }
}

/// <summary>Client → Server: bind parameters to produce a portal.</summary>
public sealed class BindMessage : WireMessage
{
    public override MessageType Type => MessageType.Bind;

    /// <summary>Portal name (empty = unnamed).</summary>
    public string PortalName { get; init; } = string.Empty;

    /// <summary>Prepared statement name (empty = unnamed).</summary>
    public string StatementName { get; init; } = string.Empty;

    public IReadOnlyList<SqlValue> Parameters { get; init; } = Array.Empty<SqlValue>();

    public override void Validate()
    {
        if (PortalName is null)
            throw new DbException(DbErrorCode.Protocol, "portal name must not be null");
        if (StatementName is null)
            throw new DbException(DbErrorCode.Protocol, "statement name must not be null");
        if (Parameters is null)
            throw new DbException(DbErrorCode.Protocol, "parameters must not be null");
    }

    public override void EncodePayload(ByteWriter writer)
    {
        writer.WriteString(PortalName);
        writer.WriteString(StatementName);
        writer.WriteVarUInt((ulong)Parameters.Count);
        foreach (var p in Parameters)
            writer.WriteValue(p);
    }

    public static BindMessage Decode(ReadOnlySpan<byte> payload)
    {
        var r = new ByteReader(payload);
        string portal = r.ReadString();
        string stmt = r.ReadString();
        int count = checked((int)r.ReadVarUInt());
        if (count < 0) throw DbException.Corrupt("negative parameter count");
        var ps = new SqlValue[count];
        for (int i = 0; i < count; i++)
            ps[i] = r.ReadValue();
        if (!r.AtEnd) throw new DbException(DbErrorCode.Protocol, "bind message has trailing bytes");
        return new BindMessage { PortalName = portal, StatementName = stmt, Parameters = ps };
    }
}

/// <summary>Client → Server: execute a bound portal.</summary>
public sealed class ExecuteMessage : WireMessage
{
    public override MessageType Type => MessageType.Execute;

    /// <summary>Portal name (empty = unnamed).</summary>
    public string PortalName { get; init; } = string.Empty;

    /// <summary>Max rows to return (0 = no limit).</summary>
    public int MaxRows { get; init; }

    public override void Validate()
    {
        if (PortalName is null)
            throw new DbException(DbErrorCode.Protocol, "portal name must not be null");
        if (MaxRows < 0)
            throw new DbException(DbErrorCode.Protocol, "max rows must not be negative");
    }

    public override void EncodePayload(ByteWriter writer)
    {
        writer.WriteString(PortalName);
        writer.WriteVarInt(MaxRows);
    }

    public static ExecuteMessage Decode(ReadOnlySpan<byte> payload)
    {
        var r = new ByteReader(payload);
        string portal = r.ReadString();
        int maxRows = checked((int)r.ReadVarInt());
        if (!r.AtEnd) throw new DbException(DbErrorCode.Protocol, "execute message has trailing bytes");
        return new ExecuteMessage { PortalName = portal, MaxRows = maxRows };
    }
}

/// <summary>Client → Server: describe a prepared statement or portal.</summary>
public sealed class DescribeMessage : WireMessage
{
    public override MessageType Type => MessageType.Describe;

    /// <summary>'S' for statement, 'P' for portal.</summary>
    public char Target { get; init; } = 'S';

    public string Name { get; init; } = string.Empty;

    public override void Validate()
    {
        if (Target != 'S' && Target != 'P')
            throw new DbException(DbErrorCode.Protocol, "describe target must be 'S' or 'P'");
        if (Name is null)
            throw new DbException(DbErrorCode.Protocol, "describe name must not be null");
    }

    public override void EncodePayload(ByteWriter writer)
    {
        writer.WriteByte((byte)Target);
        writer.WriteString(Name);
    }

    public static DescribeMessage Decode(ReadOnlySpan<byte> payload)
    {
        var r = new ByteReader(payload);
        char target = (char)r.ReadByte();
        string name = r.ReadString();
        if (!r.AtEnd) throw new DbException(DbErrorCode.Protocol, "describe message has trailing bytes");
        return new DescribeMessage { Target = target, Name = name };
    }
}
