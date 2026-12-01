namespace MiniSql.Core;

/// <summary>Time source; components must take an IClock instead of calling DateTime.Now.</summary>
public interface IClock
{
    /// <summary>Milliseconds since the Unix epoch (UTC).</summary>
    long NowMillis { get; }
}

public sealed class SystemClock : IClock
{
    public static readonly SystemClock Instance = new();
    public long NowMillis => DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
}

/// <summary>Manually advanced clock for tests.</summary>
public sealed class FixedClock : IClock
{
    public FixedClock(long start = 0) { NowMillis = start; }
    public long NowMillis { get; private set; }
    public void Advance(long ms) => NowMillis += ms;
    public void Set(long ms) => NowMillis = ms;
}
