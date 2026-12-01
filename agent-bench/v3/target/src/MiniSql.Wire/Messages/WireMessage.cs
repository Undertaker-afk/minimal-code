using MiniSql.Core;

namespace MiniSql.Wire.Messages;

/// <summary>
/// Base type for all wire messages. Concrete message types carry typed payloads.
/// </summary>
public abstract class WireMessage
{
    /// <summary>The wire message type code.</summary>
    public abstract MessageType Type { get; }

    /// <summary>Encodes the message payload into the writer (excluding frame header).</summary>
    public abstract void EncodePayload(ByteWriter writer);

    /// <summary>Validates message invariants; throws <see cref="DbException"/> on invalid data.</summary>
    public virtual void Validate() { }

    /// <summary>Encodes this message as a complete frame: [length:uint32][type:byte][payload].</summary>
    public byte[] Encode(int maxPayloadBytes = WireConstants.DefaultMaxMessageBytes)
    {
        Validate();
        var payload = new ByteWriter(64);
        EncodePayload(payload);
        if (payload.Length > maxPayloadBytes)
        {
            throw new DbException(DbErrorCode.TooBig,
                $"message payload {payload.Length} exceeds max {maxPayloadBytes}");
        }

        // Frame: uint32 total length including type byte, then type, then payload.
        var frame = new ByteWriter(payload.Length + WireConstants.FrameHeaderSize);
        uint total = (uint)(1 + payload.Length);
        frame.WriteUInt32(total);
        frame.WriteByte((byte)Type);
        frame.WriteBytes(payload.Span);
        return frame.ToArray();
    }

    /// <summary>
    /// Decodes a message from a payload span given its type.
    /// Throws <see cref="DbException"/> with Protocol/Corrupt on malformed input.
    /// </summary>
    public static WireMessage Decode(MessageType type, ReadOnlySpan<byte> payload)
    {
        WireMessage msg = type switch
        {
            MessageType.Startup => StartupMessage.Decode(payload),
            MessageType.AuthChallenge => AuthChallengeMessage.Decode(payload),
            MessageType.AuthResponse => AuthResponseMessage.Decode(payload),
            MessageType.AuthOk => AuthOkMessage.Decode(payload),
            MessageType.Query => QueryMessage.Decode(payload),
            MessageType.Prepare => PrepareMessage.Decode(payload),
            MessageType.Bind => BindMessage.Decode(payload),
            MessageType.Execute => ExecuteMessage.Decode(payload),
            MessageType.Describe => DescribeMessage.Decode(payload),
            MessageType.RowDescription => RowDescriptionMessage.Decode(payload),
            MessageType.DataRow => DataRowMessage.Decode(payload),
            MessageType.CommandComplete => CommandCompleteMessage.Decode(payload),
            MessageType.Error => ErrorMessage.Decode(payload),
            MessageType.Ready => ReadyMessage.Decode(payload),
            MessageType.Terminate => TerminateMessage.Decode(payload),
            _ => throw new DbException(DbErrorCode.Protocol, $"unknown message type 0x{(byte)type:X2}"),
        };
        msg.Validate();
        return msg;
    }
}
