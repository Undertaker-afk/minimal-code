namespace MiniSql.Wire.Client;

/// <summary>
/// Configuration for <see cref="WireClient"/>.
/// </summary>
public sealed class WireClientOptions
{
    /// <summary>Maximum frame payload size accepted from the server.</summary>
    public int MaxMessageBytes { get; init; } = WireConstants.DefaultMaxMessageBytes;

    /// <summary>Receive timeout in milliseconds. 0 means infinite.</summary>
    public int ReceiveTimeoutMs { get; init; } = WireConstants.DefaultReceiveTimeoutMs;

    /// <summary>Send timeout in milliseconds. 0 means infinite.</summary>
    public int SendTimeoutMs { get; init; } = WireConstants.DefaultReceiveTimeoutMs;

    /// <summary>Username sent in Startup.</summary>
    public string User { get; init; } = string.Empty;

    /// <summary>Database name sent in Startup.</summary>
    public string Database { get; init; } = string.Empty;

    /// <summary>Password used for HMAC challenge-response authentication. Null/empty skips auth proof.</summary>
    public string? Password { get; init; }

    /// <summary>Optional startup parameters.</summary>
    public IReadOnlyDictionary<string, string> Parameters { get; init; } = new Dictionary<string, string>();

    /// <summary>Validates option values.</summary>
    public void Validate()
    {
        if (MaxMessageBytes <= 0 || MaxMessageBytes > WireConstants.HardMaxMessageBytes)
            throw new ArgumentOutOfRangeException(nameof(MaxMessageBytes));
        if (ReceiveTimeoutMs < 0) throw new ArgumentOutOfRangeException(nameof(ReceiveTimeoutMs));
        if (SendTimeoutMs < 0) throw new ArgumentOutOfRangeException(nameof(SendTimeoutMs));
        if (User is null) throw new ArgumentNullException(nameof(User));
        if (Database is null) throw new ArgumentNullException(nameof(Database));
    }
}
