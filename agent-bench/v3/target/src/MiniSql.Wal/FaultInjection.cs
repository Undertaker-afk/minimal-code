using MiniSql.Core;

namespace MiniSql.Wal;

/// <summary>
/// Fault kind injected by <see cref="FaultInjectionStream"/>.
/// </summary>
public enum WalFaultKind
{
    /// <summary>No fault.</summary>
    None = 0,
    /// <summary>Truncate writes after a byte limit, simulating torn write / power loss.</summary>
    TornWrite = 1,
    /// <summary>Flip bits in bytes written within a configured range.</summary>
    BitFlip = 2,
    /// <summary>Truncate the underlying stream at a configured length.</summary> 
    TruncateFile = 3,
    /// <summary>Fail reads after a configured number of bytes.</summary>
    ReadFailure = 4,
    /// <summary>Fail writes after a configured number of bytes.</summary>
    WriteFailure = 5,
}

/// <summary>
/// Describes a fault injection rule.
/// </summary>
public sealed class WalFaultRule
{
    /// <summary>Creates a rule.</summary>
    public WalFaultRule(WalFaultKind kind, long triggerOffset = 0, int length = 0, byte bitMask = 0x01, bool oneShot = true)
    {
        Kind = kind;
        TriggerOffset = triggerOffset;
        Length = length;
        BitMask = bitMask;
        OneShot = oneShot;
    }

    /// <summary>Fault kind.</summary>
    public WalFaultKind Kind { get; }

    /// <summary>Byte offset in the logical stream at which the fault triggers (meaning depends on kind).</summary>
    public long TriggerOffset { get; }

    /// <summary>Length/limit parameter (meaning depends on kind).</summary>
    public int Length { get; }

    /// <summary>Bit mask for BitFlip faults.</summary>
    public byte BitMask { get; }

    /// <summary>If true, fault triggers once.</summary>
    public bool OneShot { get; }

    /// <summary>Number of times triggered.</summary>
    public int TriggerCount { get; internal set; }

    /// <summary>Creates a torn-write rule that allows only <paramref name="maxBytes"/> total writes.</summary>
    public static WalFaultRule TornWriteAt(long maxBytes) => new(WalFaultKind.TornWrite, triggerOffset: maxBytes);

    /// <summary>Creates a bit-flip rule at <paramref name="offset"/> for <paramref name="length"/> bytes.</summary>
    public static WalFaultRule BitFlip(long offset, int length = 1, byte bitMask = 0x01) => new(WalFaultKind.BitFlip, offset, length, bitMask);

    /// <summary>Creates a truncation rule that truncates stream to <paramref name="length"/> on next flush/trigger check.</summary>
    public static WalFaultRule TruncateTo(long length) => new(WalFaultKind.TruncateFile, triggerOffset: length);

    /// <summary>Creates a read-failure rule after <paramref name="offset"/> bytes read.</summary>
    public static WalFaultRule ReadFailAfter(long offset) => new(WalFaultKind.ReadFailure, triggerOffset: offset);

    /// <summary>Creates a write-failure rule after <paramref name="offset"/> bytes written.</summary>
    public static WalFaultRule WriteFailAfter(long offset) => new(WalFaultKind.WriteFailure, triggerOffset: offset);
}

/// <summary>
/// A stream wrapper that injects configured faults for testing WAL robustness.
/// Supports torn writes, truncated files, bit flips, and read/write failures.
/// </summary>
public sealed class FaultInjectionStream : Stream
{
    private readonly Stream _inner;
    private readonly bool _leaveOpen;
    private readonly List<WalFaultRule> _rules = new();
    private long _totalBytesRead;
    private long _totalBytesWritten;
    private bool _truncated;
    private bool _faultTriggered;

    /// <summary>Creates a fault injection wrapper around <paramref name="inner"/>.</summary>
    public FaultInjectionStream(Stream inner, bool leaveOpen = false)
    {
        _inner = inner ?? throw new ArgumentNullException(nameof(inner));
        _leaveOpen = leaveOpen;
    }

    /// <summary>True when any rule has triggered.</summary>
    public bool FaultTriggered => _faultTriggered || _rules.Any(r => r.TriggerCount > 0);

    /// <summary>When true, disposing this wrapper does not dispose the inner stream.</summary>
    public bool LeaveOpen { get; init; }

    /// <summary>Rules configured on this stream.</summary>
    public IReadOnlyList<WalFaultRule> Rules => _rules;

    /// <summary>Total bytes read through this wrapper.</summary>
    public long TotalBytesRead => _totalBytesRead;

    /// <summary>Total bytes written through this wrapper.</summary>
    public long TotalBytesWritten => _totalBytesWritten;

    /// <summary>Adds a fault rule.</summary>
    public FaultInjectionStream AddRule(WalFaultRule rule)
    {
        if (rule == null) throw new ArgumentNullException(nameof(rule));
        _rules.Add(rule);
        return this;
    }

    /// <summary>Removes all rules.</summary>
    public void ClearRules() => _rules.Clear();

    /// <inheritdoc />
    public override bool CanRead => _inner.CanRead;
    /// <inheritdoc />
    public override bool CanSeek => _inner.CanSeek;
    /// <inheritdoc />
    public override bool CanWrite => _inner.CanWrite;
    /// <inheritdoc />
    public override long Length => _inner.Length;
    /// <inheritdoc />
    public override long Position { get => _inner.Position; set => _inner.Position = value; }

    /// <inheritdoc />
    public override void Flush()
    {
        ApplyPendingTruncation();
        _inner.Flush();
    }

    /// <inheritdoc />
    public override int Read(byte[] buffer, int offset, int count)
    {
        if (buffer == null) throw new ArgumentNullException(nameof(buffer));
        ApplyPendingTruncation();
        CheckReadFailure(count);

        int allowed = LimitReadByFailure(count);
        if (allowed <= 0) ThrowReadFailure();
        int n = _inner.Read(buffer, offset, allowed);
        if (n > 0)
        {
            ApplyBitFlipsOnRead(buffer, offset, n, _inner.Position - n);
            _totalBytesRead += n;
        }
        return n;
    }

    /// <inheritdoc />
    public override long Seek(long offset, SeekOrigin origin) => _inner.Seek(offset, origin);

    /// <inheritdoc />
    public override void SetLength(long value)
    {
        _inner.SetLength(value);
    }

    /// <inheritdoc />
    public override void Write(byte[] buffer, int offset, int count)
    {
        if (buffer == null) throw new ArgumentNullException(nameof(buffer));
        ApplyPendingTruncation();
        CheckWriteFailure(count);

        int allowed = count;
        allowed = LimitWriteByFailure(allowed);
        allowed = LimitWriteByTornWrite(allowed);

        if (allowed <= 0)
        {
            var torn = _rules.FirstOrDefault(r => r.Kind == WalFaultKind.TornWrite && IsRuleActive(r));
            if (torn != null)
            {
                if (torn.OneShot && torn.TriggerCount == 0) { torn.TriggerCount++; _faultTriggered = true; }
                return; // Simulated torn write/power loss: silently drop bytes.
            }
            ThrowWriteFailure();
        }

        // Apply bit flips to a copy so we don't mutate caller buffer.
        var temp = new byte[allowed];
        Buffer.BlockCopy(buffer, offset, temp, 0, allowed);
        ApplyBitFlipsOnWrite(temp, 0, allowed, _inner.Position);

        _inner.Write(temp, 0, allowed);
        _totalBytesWritten += allowed;

        foreach (var r in _rules)
        {
            if (r.Kind == WalFaultKind.TornWrite && IsRuleActive(r) && _totalBytesWritten >= TornWriteLimit(r))
            {
                r.TriggerCount++;
                _faultTriggered = true;
            }
        }

        if (allowed < count)
        {
            var torn = _rules.FirstOrDefault(r => r.Kind == WalFaultKind.TornWrite);
            if (torn != null)
            {
                if (torn.OneShot && torn.TriggerCount == 0) { torn.TriggerCount++; _faultTriggered = true; }
                else _faultTriggered = true;
            }
            // Simulated torn write: silently drop unwritten tail bytes.
        }
    }

    private bool IsRuleActive(WalFaultRule r) => !r.OneShot || r.TriggerCount == 0;

    private void CheckReadFailure(int count)
    {
        foreach (var r in _rules)
        {
            if (r.Kind == WalFaultKind.ReadFailure && IsRuleActive(r) && _totalBytesRead >= r.TriggerOffset)
            {
                r.TriggerCount++;
                _faultTriggered = true;
                throw new IOException("Simulated read failure");
            }
        }
    }

    private void CheckWriteFailure(int count)
    {
        foreach (var r in _rules)
        {
            if (r.Kind == WalFaultKind.WriteFailure && IsRuleActive(r) && _totalBytesWritten >= r.TriggerOffset)
            {
                r.TriggerCount++;
                _faultTriggered = true;
                throw new IOException("Simulated write failure");
            }
        }
    }

    private int LimitReadByFailure(int count)
    {
        int allowed = count;
        foreach (var r in _rules)
        {
            if (r.Kind == WalFaultKind.ReadFailure && IsRuleActive(r))
            {
                long remaining = r.TriggerOffset - _totalBytesRead;
                if (remaining <= 0) return 0;
                allowed = (int)Math.Min(allowed, remaining);
            }
        }
        return Math.Max(0, allowed);
    }

    private int LimitWriteByFailure(int count)
    {
        int allowed = count;
        foreach (var r in _rules)
        {
            if (r.Kind == WalFaultKind.WriteFailure && IsRuleActive(r))
            {
                long remaining = r.TriggerOffset - _totalBytesWritten;
                if (remaining <= 0) return 0;
                allowed = (int)Math.Min(allowed, remaining);
            }
        }
        return Math.Max(0, allowed);
    }

    private static long TornWriteLimit(WalFaultRule r)
    {
        // Support both conventions: TornWriteAt sets triggerOffset=maxBytes;
        // manual rules may set (triggerOffset, length) as (start, limit).
        // WalFaultInjector.TornWriteAt uses TriggerOffset=maxBytes.
        // Manual WalFaultRule(WalFaultKind.TornWrite, triggerOffset:0, length:N) uses Length.
        if (r.Length > 0 && r.TriggerOffset == 0) return r.Length;
        return r.TriggerOffset;
    }

    private int LimitWriteByTornWrite(int count)
    {
        int allowed = count;
        foreach (var r in _rules)
        {
            if (r.Kind == WalFaultKind.TornWrite && IsRuleActive(r))
            {
                long limit = TornWriteLimit(r);
                long remaining = limit - _totalBytesWritten;
                if (remaining < 0) remaining = 0;
                allowed = (int)Math.Min(allowed, remaining);
            }
        }
        return Math.Max(0, allowed);
    }

    private void ApplyBitFlipsOnWrite(byte[] buffer, int offset, int count, long streamPosition)
    {
        foreach (var r in _rules)
        {
            if (r.Kind != WalFaultKind.BitFlip || !IsRuleActive(r)) continue;
            long start = r.TriggerOffset;
            long end = start + Math.Max(1, r.Length);
            for (int i = 0; i < count; i++)
            {
                long pos = streamPosition + i;
                if (pos >= start && pos < end)
                {
                    buffer[offset + i] ^= r.BitMask;
                }
            }
            // Mark triggered if we've passed the region.
            if (streamPosition + count >= end) { r.TriggerCount++; _faultTriggered = true; }
        }
    }

    private void ApplyBitFlipsOnRead(byte[] buffer, int offset, int count, long streamPosition)
    {
        foreach (var r in _rules)
        {
            if (r.Kind != WalFaultKind.BitFlip || !IsRuleActive(r)) continue;
            // Bit flips on read simulate on-disk corruption observed at read time.
            long start = r.TriggerOffset;
            long end = start + Math.Max(1, r.Length);
            for (int i = 0; i < count; i++)
            {
                long pos = streamPosition + i;
                if (pos >= start && pos < end)
                    buffer[offset + i] ^= r.BitMask;
            }
            if (streamPosition + count >= end) { r.TriggerCount++; _faultTriggered = true; }
        }
    }

    private static long TruncateLength(WalFaultRule r)
    {
        // TruncateTo uses TriggerOffset; manual rules may use Length.
        if (r.Length > 0 && r.TriggerOffset == 0) return r.Length;
        return r.TriggerOffset;
    }

    private void ApplyPendingTruncation()
    {
        if (_truncated) return;
        foreach (var r in _rules)
        {
            if (r.Kind == WalFaultKind.TruncateFile && IsRuleActive(r))
            {
                if (_inner.CanWrite && _inner.CanSeek)
                {
                    long len = Math.Max(0, TruncateLength(r));
                    if (_inner.Length > len)
                    {
                        _inner.SetLength(len);
                        if (_inner.Position > len) _inner.Position = len;
                    }
                }
                r.TriggerCount++;
                _faultTriggered = true;
                _truncated = true;
            }
        }
    }

    private static void ThrowReadFailure() => throw new IOException("Simulated read failure");
    private static void ThrowWriteFailure() => throw new IOException("Simulated write failure");

    /// <inheritdoc />
    protected override void Dispose(bool disposing)
    {
        bool leaveOpen = _leaveOpen || LeaveOpen;
        if (disposing && !leaveOpen) _inner.Dispose();
        base.Dispose(disposing);
    }
}

/// <summary>
/// Helpers for creating fault-injected WAL scenarios in tests.
/// </summary>
public static class WalFaultInjector
{
    /// <summary>Creates a stream that simulates a torn write after <paramref name="allowedBytes"/> bytes.</summary>
    public static FaultInjectionStream TornWrite(Stream inner, long allowedBytes, bool leaveOpen = false)
    {
        var s = new FaultInjectionStream(inner, leaveOpen);
        s.AddRule(WalFaultRule.TornWriteAt(allowedBytes));
        return s;
    }

    /// <summary>Alias for <see cref="TornWrite"/>.</summary>
    public static FaultInjectionStream WithTornWrite(Stream inner, long allowedBytes, bool leaveOpen = false) => TornWrite(inner, allowedBytes, leaveOpen);

    /// <summary>Creates a stream that flips bits at the given offset.</summary>
    public static FaultInjectionStream BitFlip(Stream inner, long offset, int length = 1, byte mask = 0x01, bool leaveOpen = false)
    {
        var s = new FaultInjectionStream(inner, leaveOpen);
        s.AddRule(WalFaultRule.BitFlip(offset, length, mask));
        return s;
    }

    /// <summary>Alias for <see cref="BitFlip"/>.</summary>
    public static FaultInjectionStream WithBitFlip(Stream inner, long offset, int length = 1, byte mask = 0x01, bool leaveOpen = false) => BitFlip(inner, offset, length, mask, leaveOpen);

    /// <summary>Creates a stream that truncates the underlying file to <paramref name="length"/> on flush/read/write.</summary>
    public static FaultInjectionStream Truncated(Stream inner, long length, bool leaveOpen = false)
    {
        var s = new FaultInjectionStream(inner, leaveOpen);
        s.AddRule(WalFaultRule.TruncateTo(length));
        return s;
    }

    /// <summary>Alias for <see cref="Truncated"/>.</summary>
    public static FaultInjectionStream WithTruncateFile(Stream inner, long length, bool leaveOpen = false) => Truncated(inner, length, leaveOpen);
}
