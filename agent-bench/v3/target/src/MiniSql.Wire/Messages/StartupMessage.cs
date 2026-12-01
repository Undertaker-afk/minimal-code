using MiniSql.Core;

namespace MiniSql.Wire.Messages;

/// <summary>
/// Client startup message: protocol version, username, database name, optional parameters.
/// </summary>
public sealed class StartupMessage : WireMessage
{
    public override MessageType Type => MessageType.Startup;

    public int ProtocolVersion { get; init; } = WireConstants.ProtocolVersion;
    public string User { get; init; } = string.Empty;
    public string Database { get; init; } = string.Empty;

    /// <summary>Optional key-value parameters (application name, etc.).</summary>
    public IReadOnlyDictionary<string, string> Parameters { get; init; } = new Dictionary<string, string>();

    public override void Validate()
    {
        if (ProtocolVersion <= 0)
            throw new DbException(DbErrorCode.Protocol, "startup protocol version must be positive");
        if (User is null)
            throw new DbException(DbErrorCode.Protocol, "startup user must not be null");
        if (Database is null)
            throw new DbException(DbErrorCode.Protocol, "startup database must not be null");
        foreach (var kv in Parameters)
        {
            if (string.IsNullOrWhiteSpace(kv.Key))
                throw new DbException(DbErrorCode.Protocol, "startup parameter key must not be empty");
        }
    }

    public override void EncodePayload(ByteWriter writer)
    {
        writer.WriteVarInt(ProtocolVersion);
        writer.WriteString(User);
        writer.WriteString(Database);
        writer.WriteVarUInt((ulong)Parameters.Count);
        foreach (var kv in Parameters.OrderBy(k => k.Key, StringComparer.Ordinal))
        {
            writer.WriteString(kv.Key);
            writer.WriteString(kv.Value);
        }
    }

    public static StartupMessage Decode(ReadOnlySpan<byte> payload)
    {
        var r = new ByteReader(payload);
        int version = checked((int)r.ReadVarInt());
        string user = r.ReadString();
        string db = r.ReadString();
        int count = checked((int)r.ReadVarUInt());
        if (count < 0) throw DbException.Corrupt("negative parameter count");
        var dict = new Dictionary<string, string>(count, StringComparer.Ordinal);
        for (int i = 0; i < count; i++)
        {
            string k = r.ReadString();
            string v = r.ReadString();
            dict[k] = v;
        }
        if (!r.AtEnd)
            throw new DbException(DbErrorCode.Protocol, "startup message has trailing bytes");
        return new StartupMessage { ProtocolVersion = version, User = user, Database = db, Parameters = dict };
    }
}
