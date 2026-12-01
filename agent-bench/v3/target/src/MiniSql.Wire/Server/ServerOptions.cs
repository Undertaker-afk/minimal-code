namespace MiniSql.Wire.Server;

/// <summary>
/// Options controlling wire server behavior.
/// </summary>
public sealed class ServerOptions
{
    /// <summary>Maximum frame payload size accepted from clients.</summary>
    public int MaxMessageBytes { get; init; } = WireConstants.DefaultMaxMessageBytes;

    /// <summary>
    /// Optional shared secret for authentication. When null or empty, authentication is skipped
    /// (AuthOk sent immediately after Startup) - useful for embedded/trusted scenarios.
    /// </summary>
    public string? Password { get; init; }

    /// <summary>Optional required username. When set, Startup.User must match.</summary>
    public string? RequiredUser { get; init; }

    /// <summary>Optional required database name. When set, Startup.Database must match.</summary>
    public string? RequiredDatabase { get; init; }

    /// <summary>Auth challenge timeout. Not enforced as a hard timer in stream-only sessions, but exposed for hosts.</summary>
    public TimeSpan AuthTimeout { get; init; } = TimeSpan.FromMilliseconds(WireConstants.DefaultAuthTimeoutMs);

    /// <summary>Validates option values.</summary>
    public void Validate()
    {
        if (MaxMessageBytes <= 0 || MaxMessageBytes > WireConstants.HardMaxMessageBytes)
            throw new ArgumentOutOfRangeException(nameof(MaxMessageBytes));
        if (AuthTimeout <= TimeSpan.Zero)
            throw new ArgumentOutOfRangeException(nameof(AuthTimeout));
    }
}
