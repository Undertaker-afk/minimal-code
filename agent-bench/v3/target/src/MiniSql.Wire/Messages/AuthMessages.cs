using MiniSql.Core;

namespace MiniSql.Wire.Messages;

/// <summary>
/// Server → Client: carries a random salt for HMAC-SHA256 password proof.
/// </summary>
public sealed class AuthChallengeMessage : WireMessage
{
    public override MessageType Type => MessageType.AuthChallenge;

    public required byte[] Salt { get; init; }

    public override void Validate()
    {
        if (Salt is null || Salt.Length == 0)
            throw new DbException(DbErrorCode.Protocol, "auth challenge salt must not be empty");
        if (Salt.Length > 256)
            throw new DbException(DbErrorCode.Protocol, "auth challenge salt too large");
    }

    public override void EncodePayload(ByteWriter writer)
    {
        writer.WriteVarUInt((ulong)Salt.Length);
        writer.WriteBytes(Salt);
    }

    public static AuthChallengeMessage Decode(ReadOnlySpan<byte> payload)
    {
        var r = new ByteReader(payload);
        int len = checked((int)r.ReadVarUInt());
        if (len < 0 || len > 256) throw new DbException(DbErrorCode.Protocol, "invalid salt length");
        var salt = r.ReadBytes(len).ToArray();
        if (!r.AtEnd) throw new DbException(DbErrorCode.Protocol, "auth challenge has trailing bytes");
        return new AuthChallengeMessage { Salt = salt };
    }
}

/// <summary>
/// Client → Server: HMAC-SHA256 proof over salt and password.
/// </summary>
public sealed class AuthResponseMessage : WireMessage
{
    public override MessageType Type => MessageType.AuthResponse;

    /// <summary>HMAC-SHA256 proof bytes.</summary>
    public required byte[] Proof { get; init; }

    public override void Validate()
    {
        if (Proof is null || Proof.Length == 0)
            throw new DbException(DbErrorCode.Protocol, "auth response proof must not be empty");
        if (Proof.Length > 256)
            throw new DbException(DbErrorCode.Protocol, "auth response proof too large");
    }

    public override void EncodePayload(ByteWriter writer)
    {
        writer.WriteVarUInt((ulong)Proof.Length);
        writer.WriteBytes(Proof);
    }

    public static AuthResponseMessage Decode(ReadOnlySpan<byte> payload)
    {
        var r = new ByteReader(payload);
        int len = checked((int)r.ReadVarUInt());
        if (len < 0 || len > 256) throw new DbException(DbErrorCode.Protocol, "invalid proof length");
        var proof = r.ReadBytes(len).ToArray();
        if (!r.AtEnd) throw new DbException(DbErrorCode.Protocol, "auth response has trailing bytes");
        return new AuthResponseMessage { Proof = proof };
    }
}

/// <summary>Server → Client: authentication accepted.</summary>
public sealed class AuthOkMessage : WireMessage
{
    public override MessageType Type => MessageType.AuthOk;

    public override void EncodePayload(ByteWriter writer) { }

    public static AuthOkMessage Decode(ReadOnlySpan<byte> payload)
    {
        if (payload.Length != 0)
            throw new DbException(DbErrorCode.Protocol, "AuthOk must have empty payload");
        return new AuthOkMessage();
    }
}
