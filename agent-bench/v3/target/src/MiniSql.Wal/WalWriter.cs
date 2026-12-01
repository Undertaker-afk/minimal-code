using System.Buffers.Binary;
using MiniSql.Core;

namespace MiniSql.Wal;

/// <summary>
/// Appends frames to a WAL stream for a transaction. Not thread-safe for concurrent writes
/// without external synchronization. Frames carry page images and commit markers.
/// </summary>
public sealed class WalWriter : IDisposable
{
    private readonly Stream _stream;
    private readonly bool _leaveOpen;
    private WalHeader _header;
    private long _frameCount;
    private uint _nextCommitSequence;
    private bool _disposed;
    private readonly long _headerOffset;

    /// <summary>Creates a writer over <paramref name="stream"/>. Writes the header immediately if <paramref name="writeHeader"/> is true and stream is at position 0.</summary>
    public WalWriter(Stream stream, WalHeader header, IClock? clock = null, bool writeHeader = true, bool leaveOpen = false)
    {
        _stream = stream ?? throw new ArgumentNullException(nameof(stream));
        if (!stream.CanWrite) throw new ArgumentException("stream must be writable", nameof(stream));
        _header = header ?? throw new ArgumentNullException(nameof(header));
        _leaveOpen = leaveOpen;
        _ = clock;
        _frameCount = 0;
        _nextCommitSequence = 1;

        if (writeHeader)
        {
            _headerOffset = stream.Position;
            var hdr = _header.ToBytes();
            _stream.Write(hdr, 0, hdr.Length);
            _stream.Flush();
        }
        else
        {
            // Existing WAL: header is at file start (offset 0).
            _headerOffset = 0;
            // Frames are variable-sized (commit frames carry no page image), so walk the frame headers.
            long pos = _headerOffset + WalHeader.Size;
            var buf = new byte[WalFrameHeader.Size];
            while (pos + WalFrameHeader.Size <= _stream.Length)
            {
                _stream.Seek(pos, SeekOrigin.Begin);
                int got = 0;
                while (got < buf.Length) { int n = _stream.Read(buf, got, buf.Length - got); if (n <= 0) break; got += n; }
                if (got < buf.Length) break;
                var fh = WalFrameHeader.Read(buf);
                long next = pos + WalFrameHeader.Size + fh.DataLength;
                if (next > _stream.Length) break;
                _frameCount++;
                pos = next;
            }
            _stream.Seek(pos, SeekOrigin.Begin);
        }
    }

    /// <summary>Current WAL header.</summary>
    public WalHeader Header => _header;

    /// <summary>Page size in bytes.</summary>
    public uint PageSize => _header.PageSize;

    /// <summary>Number of frames appended (including commit frames) in this writer lifetime plus any pre-existing frames when opened without writing header.</summary>
    public long FrameCount => _frameCount;

    /// <summary>Next frame's 0-based index.</summary>
    public long NextFrameIndex => _frameCount;

    /// <summary>Stream position where the file header starts.</summary>
    public long HeaderOffset => _headerOffset;

    /// <summary>Appends a page-image frame. <paramref name="pageNumber"/> must be &gt;= 1.</summary>
    public WalFrame AppendPageFrame(uint pageNumber, ReadOnlySpan<byte> pageImage)
    {
        EnsureNotDisposed();
        if (pageNumber == 0) throw new DbException(DbErrorCode.Misuse, "page frame requires pageNumber >= 1; use AppendCommitFrame");
        if (pageImage.Length != _header.PageSize)
            throw new DbException(DbErrorCode.Corrupt, $"page image length {pageImage.Length} != page size {_header.PageSize}");

        var hdr = new WalFrameHeader
        {
            PageNumber = pageNumber,
            CommitSequence = 0,
            Salt1 = _header.Salt1,
            Salt2 = _header.Salt2,
            DataLength = (uint)pageImage.Length,
        };
        hdr.Checksum = hdr.ComputeChecksum(pageImage);
        var frame = new WalFrame(hdr, pageImage.ToArray());
        WriteFrame(frame);
        return frame;
    }

    /// <summary>Appends a commit marker frame. Commit frames have PageNumber==0 and a non-zero commit sequence.</summary>
    public WalFrame AppendCommitFrame()
    {
        EnsureNotDisposed();
        uint seq = _nextCommitSequence++;
        var hdr = new WalFrameHeader
        {
            PageNumber = 0,
            CommitSequence = seq,
            Salt1 = _header.Salt1,
            Salt2 = _header.Salt2,
            DataLength = 0,
        };
        hdr.Checksum = hdr.ComputeChecksum(ReadOnlySpan<byte>.Empty);
        var frame = new WalFrame(hdr, Array.Empty<byte>());
        WriteFrame(frame);
        return frame;
    }

    /// <summary>
    /// Writes a transaction: appends one frame per page, then a commit frame.
    /// Returns the commit sequence number.
    /// </summary>
    public uint CommitTransaction(IReadOnlyDictionary<uint, byte[]> pages)
    {
        if (pages == null) throw new ArgumentNullException(nameof(pages));
        foreach (var kv in pages.OrderBy(k => k.Key))
            AppendPageFrame(kv.Key, kv.Value);
        var commit = AppendCommitFrame();
        return commit.CommitSequence;
    }

    /// <summary>
    /// Writes a transaction from page/value pairs, then appends commit frame.
    /// </summary>
    public uint CommitTransaction(IEnumerable<(uint PageNumber, byte[] Image)> pages)
    {
        if (pages == null) throw new ArgumentNullException(nameof(pages));
        foreach (var (page, img) in pages)
            AppendPageFrame(page, img);
        return AppendCommitFrame().CommitSequence;
    }

    private void WriteFrame(WalFrame frame)
    {
        var bytes = frame.ToBytes();
        _stream.Write(bytes, 0, bytes.Length);
        _stream.Flush();
        _frameCount++;

        // Update cumulative checksum in-memory and persist header.
        _header.CumulativeChecksum = Crc32.Compute(BitConverter.GetBytes(frame.Header.Checksum), _header.CumulativeChecksum);
        _header.HeaderChecksum = _header.ComputeHeaderChecksum();
        PersistHeader();
    }

    private void PersistHeader()
    {
        long pos = _stream.Position;
        _stream.Seek(_headerOffset, SeekOrigin.Begin);
        var hdr = _header.ToBytes();
        _stream.Write(hdr, 0, hdr.Length);
        _stream.Flush();
        _stream.Seek(pos, SeekOrigin.Begin);
    }

    /// <summary>Resets writer state for a restarted WAL. Writes a fresh header with new salts and resets counters.</summary>
    public void Restart(uint newSalt1, uint newSalt2)
    {
        EnsureNotDisposed();
        _header = _header.WithRestart(newSalt1, newSalt2);
        _frameCount = 0;
        _nextCommitSequence = 1;
        _stream.SetLength(_headerOffset + WalHeader.Size);
        _stream.Seek(_headerOffset, SeekOrigin.Begin);
        var hdr = _header.ToBytes();
        _stream.Write(hdr, 0, hdr.Length);
        _stream.Flush();
    }

    /// <summary>Truncates the WAL back to header only (used by TRUNCATE checkpoint mode after full checkpoint).</summary>
    public void TruncateLog()
    {
        EnsureNotDisposed();
        _stream.SetLength(_headerOffset + WalHeader.Size);
        _stream.Seek(_headerOffset + WalHeader.Size, SeekOrigin.Begin);
        _frameCount = 0;
    }

    /// <summary>Current stream length.</summary>
    public long Length => _stream.Length;

    private void EnsureNotDisposed()
    {
        if (_disposed) throw new ObjectDisposedException(nameof(WalWriter));
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        if (!_leaveOpen) _stream.Dispose();
    }
}
