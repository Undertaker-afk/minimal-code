using MiniSql.Core;

namespace MiniSql.Wire.Messages;

/// <summary>Server → Client: column metadata for a result set.</summary>
public sealed class RowDescriptionMessage : WireMessage
{
    public override MessageType Type => MessageType.RowDescription;

    public IReadOnlyList<ResultColumn> Columns { get; init; } = Array.Empty<ResultColumn>();

    public override void Validate()
    {
        if (Columns is null)
            throw new DbException(DbErrorCode.Protocol, "columns must not be null");
        foreach (var c in Columns)
        {
            if (c is null) throw new DbException(DbErrorCode.Protocol, "column must not be null");
            if (c.Name is null) throw new DbException(DbErrorCode.Protocol, "column name must not be null");
        }
    }

    public override void EncodePayload(ByteWriter writer)
    {
        writer.WriteVarUInt((ulong)Columns.Count);
        foreach (var c in Columns)
        {
            writer.WriteString(c.Name);
            byte hasType = (byte)(c.DeclaredType.HasValue ? 1 : 0);
            writer.WriteByte(hasType);
            if (c.DeclaredType.HasValue)
                writer.WriteByte((byte)c.DeclaredType.Value);
        }
    }

    public static RowDescriptionMessage Decode(ReadOnlySpan<byte> payload)
    {
        var r = new ByteReader(payload);
        int count = checked((int)r.ReadVarUInt());
        if (count < 0) throw DbException.Corrupt("negative column count");
        var cols = new ResultColumn[count];
        for (int i = 0; i < count; i++)
        {
            string name = r.ReadString();
            byte hasType = r.ReadByte();
            SqlType? declared = null;
            if (hasType == 1)
            {
                var t = (SqlType)r.ReadByte();
                declared = Enum.IsDefined(t) ? t : null;
            }
            else if (hasType != 0)
            {
                throw new DbException(DbErrorCode.Protocol, "invalid column type marker");
            }
            cols[i] = new ResultColumn(name, declared);
        }
        if (!r.AtEnd) throw new DbException(DbErrorCode.Protocol, "row description has trailing bytes");
        return new RowDescriptionMessage { Columns = cols };
    }
}

/// <summary>Server → Client: one data row.</summary>
public sealed class DataRowMessage : WireMessage
{
    public override MessageType Type => MessageType.DataRow;

    public IReadOnlyList<SqlValue> Values { get; init; } = Array.Empty<SqlValue>();

    public override void Validate()
    {
        if (Values is null)
            throw new DbException(DbErrorCode.Protocol, "row values must not be null");
    }

    public override void EncodePayload(ByteWriter writer)
    {
        writer.WriteVarUInt((ulong)Values.Count);
        foreach (var v in Values)
            writer.WriteValue(v);
    }

    public static DataRowMessage Decode(ReadOnlySpan<byte> payload)
    {
        var r = new ByteReader(payload);
        int count = checked((int)r.ReadVarUInt());
        if (count < 0) throw DbException.Corrupt("negative value count");
        var vals = new SqlValue[count];
        for (int i = 0; i < count; i++)
            vals[i] = r.ReadValue();
        if (!r.AtEnd) throw new DbException(DbErrorCode.Protocol, "data row has trailing bytes");
        return new DataRowMessage { Values = vals };
    }
}

/// <summary>Server → Client: command completion tag.</summary>
public sealed class CommandCompleteMessage : WireMessage
{
    public override MessageType Type => MessageType.CommandComplete;

    /// <summary>A textual tag like "SELECT 3", "INSERT 0 1", "OK".</summary>
    public string Tag { get; init; } = "OK";

    public long RowsAffected { get; init; }
    public long? LastInsertRowId { get; init; }

    public override void Validate()
    {
        if (Tag is null)
            throw new DbException(DbErrorCode.Protocol, "command tag must not be null");
    }

    public override void EncodePayload(ByteWriter writer)
    {
        writer.WriteString(Tag);
        writer.WriteVarInt(RowsAffected);
        writer.WriteByte((byte)(LastInsertRowId.HasValue ? 1 : 0));
        if (LastInsertRowId.HasValue)
            writer.WriteVarInt(LastInsertRowId.Value);
    }

    public static CommandCompleteMessage Decode(ReadOnlySpan<byte> payload)
    {
        var r = new ByteReader(payload);
        string tag = r.ReadString();
        long affected = r.ReadVarInt();
        byte hasLast = r.ReadByte();
        long? lastId = null;
        if (hasLast == 1) lastId = r.ReadVarInt();
        else if (hasLast != 0) throw new DbException(DbErrorCode.Protocol, "invalid last-insert marker");
        if (!r.AtEnd) throw new DbException(DbErrorCode.Protocol, "command complete has trailing bytes");
        return new CommandCompleteMessage { Tag = tag, RowsAffected = affected, LastInsertRowId = lastId };
    }
}
