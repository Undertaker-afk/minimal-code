namespace MiniSql.Wire;

/// <summary>
/// Protocol-wide constants and limits for the MiniSql wire protocol.
/// </summary>
public static class WireConstants
{
    /// <summary>Current wire protocol version.</summary>
    public const int ProtocolVersion = 1;

    /// <summary>Maximum payload size in bytes (16 MiB default).</summary>
    public const int DefaultMaxMessageBytes = 16 * 1024 * 1024;

    /// <summary>Minimum valid frame: 4-byte length + 1-byte type.</summary>
    public const int FrameHeaderSize = 5;

    /// <summary>Maximum allowed message size hard cap (64 MiB).</summary>
    public const int HardMaxMessageBytes = 64 * 1024 * 1024;

    /// <summary>Default server auth timeout in milliseconds.</summary>
    public const int DefaultAuthTimeoutMs = 10_000;

    /// <summary>Default client receive timeout in milliseconds (0 = infinite).</summary>
    public const int DefaultReceiveTimeoutMs = 30_000;

    /// <summary>Salt length in bytes for HMAC-SHA256 challenge.</summary>
    public const int AuthSaltLength = 32;

    /// <summary>Proof length in bytes for HMAC-SHA256 authentication.</summary>
    public const int AuthProofLength = 32;
}
