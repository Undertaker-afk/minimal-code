using MiniSql.Core;

namespace MiniSql.Wal;

/// <summary>
/// Result of reading a single WAL frame.
/// </summary>
public sealed class WalFrameReadResult
{
    internal WalFrameReadResult(long frameIndex, long offset, WalFrame frame)
    {
        FrameIndex = frameIndex;
        Offset = offset;
        Frame = frame;
    }

    /// <summary>0-based frame index in the WAL frame stream.</summary>
    public long FrameIndex { get; }

    /// <summary>Byte offset of frame header in the stream.</summary>
    public long Offset { get; }

    /// <summary>The frame.</summary>
    public WalFrame Frame { get; }
}

/// <summary>
/// Reads and validates WAL frames sequentially. Stops at the first invalid/torn frame.
/// </summary>
public sealed class WalReader : IDisposable
{
    private readonly Stream _stream;
    private readonly bool _leaveOpen;
    private WalHeader? _header;
    private bool _disposed;
    private long _nextFrameIndex;
    private long _nextOffset;

    /// <summary>Creates a reader over <paramref name="stream"/>. Does not read the header until <see cref="ReadHeader"/> or enumeration.</summary>
    public WalReader(Stream stream, bool leaveOpen = false)
    {
        _stream = stream ?? throw new ArgumentNullException(nameof(stream));
        if (!stream.CanRead) throw new ArgumentException("stream must be readable", nameof(stream));
        _leaveOpen = leaveOpen;
    }

    /// <summary>The validated header, if read.</summary>
    public WalHeader? Header => _header;

    /// <summary>Reads and validates the WAL file header. Must be called before reading frames unless using <see cref="ReadAllValidFrames"/>.</summary>
    public WalHeader ReadHeader()
    {
        EnsureNotDisposed();
        _stream.Seek(0, SeekOrigin.Begin);
        var buf = new byte[WalHeader.Size];
        int read = ReadExactly(_stream, buf, 0, buf.Length);
        if (read < WalHeader.Size)
            throw DbException.Corrupt($"WAL header truncated: {read} bytes");
        _header = WalHeader.Read(buf);
        _nextOffset = WalHeader.Size;
        _nextFrameIndex = 0;
        return _header;
    }

    /// <summary>
    /// Tries to read the next valid frame. Returns null at EOF or on first invalid/torn frame.
    /// </summary>
    public WalFrameReadResult? TryReadNextFrame()
    {
        EnsureNotDisposed();
        if (_header == null) ReadHeader();
        var header = _header!;

        if (_nextOffset + WalFrameHeader.Size > _stream.Length)
            return null;

        _stream.Seek(_nextOffset, SeekOrigin.Begin);
        var frameHeaderBytes = new byte[WalFrameHeader.Size];
        int read = ReadExactly(_stream, frameHeaderBytes, 0, frameHeaderBytes.Length);
        if (read < WalFrameHeader.Size)
            return null; // torn header

        WalFrameHeader fh;
        try
        {
            fh = WalFrameHeader.Read(frameHeaderBytes);
        }
        catch (DbException)
        {
            return null;
        }

        if (fh.Salt1 != header.Salt1 || fh.Salt2 != header.Salt2)
            return null; // stale/invalid frame

        int imageLen = (int)fh.DataLength;
        if (imageLen < 0 || imageLen > header.PageSize)
        {
            // For commit marker, DataLength may be 0. Anything else out of range is invalid.
            if (!(fh.IsCommit && imageLen == 0))
                return null;
        }

        // Commit frames may carry 0 bytes or a page-sized zero image; accept either.
        if (fh.IsCommit && imageLen == 0)
        {
            // Validate checksum against empty payload.
            uint expected = fh.ComputeChecksum(ReadOnlySpan<byte>.Empty);
            if (fh.Checksum != expected) return null;
            var commitFrame = new WalFrame(fh, Array.Empty<byte>());
            var result = new WalFrameReadResult(_nextFrameIndex, _nextOffset, commitFrame);
            _nextOffset += WalFrameHeader.Size;
            _nextFrameIndex++;
            return result;
        }

        // Normal page frame: expect full page image.
        if (imageLen != (int)header.PageSize)
            return null;

        long total = (long)WalFrameHeader.Size + imageLen;
        if (_nextOffset + total > _stream.Length)
            return null; // torn frame

        var image = new byte[imageLen];
        read = ReadExactly(_stream, image, 0, image.Length);
        if (read < image.Length)
            return null;

        uint expectedChecksum = fh.ComputeChecksum(image);
        if (fh.Checksum != expectedChecksum)
            return null; // checksum mismatch / torn write

        var frame = new WalFrame(fh, image);
        var rr = new WalFrameReadResult(_nextFrameIndex, _nextOffset, frame);
        _nextOffset += total;
        _nextFrameIndex++;
        return rr;
    }

    /// <summary>Reads all valid frames from beginning, stopping at first invalid/torn frame.</summary>
    public IReadOnlyList<WalFrameReadResult> ReadAllValidFrames()
    {
        ReadHeader();
        var list = new List<WalFrameReadResult>();
        while (true)
        {
            var next = TryReadNextFrame();
            if (next == null) break;
            list.Add(next);
        }
        return list;
    }

    /// <summary>Enumerates valid frames from current position (header must have been read).</summary>
    public IEnumerable<WalFrameReadResult> EnumerateValidFrames()
    {
        if (_header == null) ReadHeader();
        while (true)
        {
            var next = TryReadNextFrame();
            if (next == null) yield break;
            yield return next;
        }
    }

    /// <summary>Resets reader to first frame after header.</summary>
    public void Reset()
    {
        EnsureNotDisposed();
        if (_header == null) ReadHeader();
        _nextOffset = WalHeader.Size;
        _nextFrameIndex = 0;
    }

    /// <summary>Reads a frame at a specific 0-based frame index. Returns null if invalid/out of range.</summary>
    public WalFrameReadResult? ReadFrameAt(long frameIndex)
    {
        if (frameIndex < 0) throw new ArgumentOutOfRangeException(nameof(frameIndex));
        EnsureNotDisposed();
        if (_header == null) ReadHeader();
        var header = _header!;
        long offset = WalHeader.Size + frameIndex * ((long)WalFrameHeader.Size + header.PageSize);
        if (offset + WalFrameHeader.Size > _stream.Length) return null;

        long savedOffset = _nextOffset;
        long savedIndex = _nextFrameIndex;
        try
        {
            _nextOffset = offset;
            _nextFrameIndex = frameIndex;
            return TryReadNextFrame();
        }
        finally
        {
            _nextOffset = savedOffset;
            _nextFrameIndex = savedIndex;
        }
    }

    private static int ReadExactly(Stream stream, byte[] buffer, int offset, int count)
    {
        int total = 0;
        while (total < count)
        {
            int n = stream.Read(buffer, offset + total, count - total);
            if (n <= 0) break;
            total += n;
        }
        return total;
    }

    private void EnsureNotDisposed()
    {
        if (_disposed) throw new ObjectDisposedException(nameof(WalReader));
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        if (!_leaveOpen) _stream.Dispose();
    }
}
