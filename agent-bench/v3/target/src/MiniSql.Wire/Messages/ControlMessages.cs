using MiniSql.Core;

namespace MiniSql.Wire.Messages;

/// <summary>Server → Client: error response.</summary>
public sealed class ErrorMessage : WireMessage
{
    public override MessageType Type => MessageType.Error;

    public DbErrorCode Code { get; init; } = DbErrorCode.Error;
    public string Message { get; init; } = string.Empty;
    public string? Detail { get; init; }

    public override void Validate()
    {
        if (Message is null)
            throw new DbException(DbErrorCode.Protocol, "error message must not be null");
    }

    public override void EncodePayload(ByteWriter writer)
    {
        writer.WriteVarInt((int)Code);
        writer.WriteString(Message);
        writer.WriteByte((byte)(Detail is not null ? 1 : 0));
        if (Detail is not null)
            writer.WriteString(Detail);
    }

    public static ErrorMessage Decode(ReadOnlySpan<byte> payload)
    {
        var r = new ByteReader(payload);
        int codeRaw = checked((int)r.ReadVarInt());
        var code = Enum.IsDefined(typeof(DbErrorCode), codeRaw) ? (DbErrorCode)codeRaw : DbErrorCode.Error;
        string message = r.ReadString();
        byte hasDetail = r.ReadByte();
        string? detail = null;
        if (hasDetail == 1) detail = r.ReadString();
        else if (hasDetail != 0) throw new DbException(DbErrorCode.Protocol, "invalid error detail marker");
        if (!r.AtEnd) throw new DbException(DbErrorCode.Protocol, "error message has trailing bytes");
        return new ErrorMessage { Code = code, Message = message, Detail = detail };
    }

    public DbException ToException()
    {
        var msg = Detail is null ? Message : $"{Message}: {Detail}";
        return new DbException(Code, msg);
    }

    public static ErrorMessage FromException(Exception ex)
    {
        if (ex is DbException db)
            return new ErrorMessage { Code = db.Code, Message = db.Message };
        return new ErrorMessage { Code = DbErrorCode.Internal, Message = ex.Message };
    }
}

/// <summary>
/// Server → Client: ready for next command. Status indicates transaction state.
/// </summary>
public sealed class ReadyMessage : WireMessage
{
    public override MessageType Type => MessageType.Ready;

    /// <summary>'I' idle, 'T' in transaction, 'E' failed transaction.</summary>
    public char TransactionStatus { get; init; } = 'I';

    public override void Validate()
    {
        if (TransactionStatus is not ('I' or 'T' or 'E'))
            throw new DbException(DbErrorCode.Protocol, "invalid ready transaction status");
    }

    public override void EncodePayload(ByteWriter writer)
    {
        writer.WriteByte((byte)TransactionStatus);
    }

    public static ReadyMessage Decode(ReadOnlySpan<byte> payload)
    {
        var r = new ByteReader(payload);
        char status = (char)r.ReadByte();
        if (!r.AtEnd) throw new DbException(DbErrorCode.Protocol, "ready message has trailing bytes");
        return new ReadyMessage { TransactionStatus = status };
    }
}

/// <summary>Client → Server: terminate session cleanly.</summary>
public sealed class TerminateMessage : WireMessage
{
    public override MessageType Type => MessageType.Terminate;

    public override void EncodePayload(ByteWriter writer) { }

    public static TerminateMessage Decode(ReadOnlySpan<byte> payload)
    {
        if (payload.Length != 0)
            throw new DbException(DbErrorCode.Protocol, "terminate must have empty payload");
        return new TerminateMessage();
    }
}
