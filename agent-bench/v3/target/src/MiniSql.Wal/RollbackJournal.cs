using System.Buffers.Binary;
using MiniSql.Core;

namespace MiniSql.Wal;

/// <summary>
/// Rollback-journal alternative to WAL mode. Before modifying database pages in place,
/// original page images are written to a hot journal file. On commit the journal is
/// invalidated; on crash recovery a valid hot journal is rolled back to restore the
/// database to its pre-transaction state.
///
/// File layout:
///   [JournalHeader (32 bytes)]
///   [JournalPageRecord]*
///
/// Each JournalPageRecord:
///   [PageNumber: u32][Checksum: u32][PageImage: PageSize bytes]
///
/// A journal is "hot" when it exists, has a valid header, and contains at least one
/// valid page record whose header page-count and checksum chain are consistent.
/// </summary>
public static class RollbackJournalFormat
{
    /// <summary>Magic number for rollback journal files.</summary>
    public const uint Magic = 0xD9B4BEF9;

    /// <summary>Format version.</summary>
    public const uint FormatVersion = 1;

    /// <summary>Header size in bytes.</summary>
    public const int HeaderSize = 32;

    /// <summary>Per-record fixed overhead before page image (page number + checksum).</summary>
    public const int RecordOverhead = 8;
}

/// <summary>
/// Header for a rollback journal file.
/// Layout (32 bytes, little-endian):
///   0-3:   Magic
///   4-7:   Format version
///   8-11:  Page size
///   12-15: Page count in journal
///   16-19: Salt
///   20-23: Cumulative checksum (CRC32 of record checksums, seeded with salt)
///   24-27: Reserved
///   28-31: Header checksum (CRC32 of bytes 0-27)
/// </summary>
public sealed class RollbackJournalHeader
{
    /// <summary>Magic number.</summary>
    public uint MagicNumber { get; set; } = RollbackJournalFormat.Magic;

    /// <summary>Format version.</summary>
    public uint Version { get; set; } = RollbackJournalFormat.FormatVersion;

    /// <summary>Page size in bytes.</summary>
    public uint PageSize { get; set; }

    /// <summary>Number of page records in the journal.</summary>
    public uint PageCount { get; set; }

    /// <summary>Salt mixed into checksums.</summary>
    public uint Salt { get; set; }

    /// <summary>Cumulative checksum of record checksums.</summary>
    public uint CumulativeChecksum { get; set; }

    /// <summary>Reserved field for future use.</summary>
    public uint Reserved { get; set; }

    /// <summary>Header checksum.</summary>
    public uint HeaderChecksum { get; set; }

    /// <summary>Creates a header for the given page size and salt.</summary>
    public static RollbackJournalHeader Create(uint pageSize, uint salt)
    {
        ValidatePageSize(pageSize);
        var h = new RollbackJournalHeader
        {
            PageSize = pageSize,
            Salt = salt,
            CumulativeChecksum = salt,
        };
        h.HeaderChecksum = h.ComputeHeaderChecksum();
        return h;
    }

    /// <summary>Validates page size constraints.</summary>
    public static void ValidatePageSize(uint pageSize)
    {
        if (pageSize < WalHeader.MinPageSize || pageSize > WalHeader.MaxPageSize || (pageSize & (pageSize - 1)) != 0)
            throw new DbException(DbErrorCode.Misuse, $"invalid rollback journal page size: {pageSize}");
    }

    /// <summary>Computes header checksum over bytes 0-27.</summary>
    public uint ComputeHeaderChecksum()
    {
        Span<byte> buf = stackalloc byte[28];
        WritePrefix(buf);
        return Crc32.Compute(buf);
    }

    private void WritePrefix(Span<byte> dest)
    {
        BinaryPrimitives.WriteUInt32LittleEndian(dest[0..], MagicNumber);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[4..], Version);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[8..], PageSize);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[12..], PageCount);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[16..], Salt);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[20..], CumulativeChecksum);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[24..], Reserved);
    }

    /// <summary>Serializes header to bytes.</summary>
    public byte[] ToBytes()
    {
        var buf = new byte[RollbackJournalFormat.HeaderSize];
        WriteTo(buf);
        return buf;
    }

    /// <summary>Serializes header into destination.</summary>
    public void WriteTo(Span<byte> dest)
    {
        if (dest.Length < RollbackJournalFormat.HeaderSize)
            throw new ArgumentException("destination too small", nameof(dest));
        WritePrefix(dest[..28]);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[28..], HeaderChecksum);
    }

    /// <summary>Reads and validates a header from bytes.</summary>
    public static RollbackJournalHeader Read(ReadOnlySpan<byte> data)
    {
        if (data.Length < RollbackJournalFormat.HeaderSize)
            throw DbException.Corrupt($"rollback journal header too short: {data.Length}");
        var h = new RollbackJournalHeader
        {
            MagicNumber = BinaryPrimitives.ReadUInt32LittleEndian(data[0..]),
            Version = BinaryPrimitives.ReadUInt32LittleEndian(data[4..]),
            PageSize = BinaryPrimitives.ReadUInt32LittleEndian(data[8..]),
            PageCount = BinaryPrimitives.ReadUInt32LittleEndian(data[12..]),
            Salt = BinaryPrimitives.ReadUInt32LittleEndian(data[16..]),
            CumulativeChecksum = BinaryPrimitives.ReadUInt32LittleEndian(data[20..]),
            Reserved = BinaryPrimitives.ReadUInt32LittleEndian(data[24..]),
            HeaderChecksum = BinaryPrimitives.ReadUInt32LittleEndian(data[28..]),
        };
        h.Validate();
        return h;
    }

    /// <summary>Validates header fields and checksum.</summary>
    public void Validate()
    {
        if (MagicNumber != RollbackJournalFormat.Magic)
            throw DbException.Corrupt($"bad rollback journal magic: 0x{MagicNumber:X8}");
        if (Version != RollbackJournalFormat.FormatVersion)
            throw DbException.Corrupt($"unsupported rollback journal version: {Version}");
        ValidatePageSize(PageSize);
        uint expected = ComputeHeaderChecksum();
        if (HeaderChecksum != expected)
            throw DbException.Corrupt($"rollback journal header checksum mismatch: expected 0x{expected:X8}, got 0x{HeaderChecksum:X8}");
    }
}

/// <summary>
/// A single page record in a rollback journal.
/// </summary>
public sealed class RollbackJournalPageRecord
{
    /// <summary>Creates a record.</summary>
    public RollbackJournalPageRecord(uint pageNumber, uint checksum, byte[] pageImage)
    {
        PageNumber = pageNumber;
        Checksum = checksum;
        PageImage = pageImage ?? throw new ArgumentNullException(nameof(pageImage));
    }

    /// <summary>1-based database page number.</summary>
    public uint PageNumber { get; }

    /// <summary>Record checksum (CRC32 of pageNumber bytes + page image, seeded with salt).</summary>
    public uint Checksum { get; }

    /// <summary>Original page image.</summary>
    public byte[] PageImage { get; }

    /// <summary>Computes checksum for a record.</summary>
    public static uint ComputeChecksum(uint pageNumber, ReadOnlySpan<byte> pageImage, uint salt)
    {
        Span<byte> pn = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32LittleEndian(pn, pageNumber);
        uint c = Crc32.Compute(pn, salt);
        c = Crc32.Compute(pageImage, c);
        return c;
    }

    /// <summary>Serializes this record to a byte array.</summary>
    public byte[] ToBytes()
    {
        var buf = new byte[RollbackJournalFormat.RecordOverhead + PageImage.Length];
        WriteTo(buf);
        return buf;
    }

    /// <summary>Serializes this record into destination.</summary>
    public void WriteTo(Span<byte> dest)
    {
        int need = RollbackJournalFormat.RecordOverhead + PageImage.Length;
        if (dest.Length < need) throw new ArgumentException("destination too small", nameof(dest));
        BinaryPrimitives.WriteUInt32LittleEndian(dest[0..], PageNumber);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[4..], Checksum);
        PageImage.AsSpan().CopyTo(dest[8..]);
    }
}

/// <summary>
/// Result of scanning a rollback journal.
/// </summary>
public sealed class RollbackJournalScanResult
{
    /// <summary>Creates a scan result.</summary>
    public RollbackJournalScanResult(bool isHot, bool isValid, RollbackJournalHeader? header, IReadOnlyList<RollbackJournalPageRecord> records, string? invalidReason)
    {
        IsHot = isHot;
        IsValid = isValid;
        Header = header;
        Records = records ?? throw new ArgumentNullException(nameof(records));
        InvalidReason = invalidReason;
    }

    /// <summary>True when a valid hot journal was detected.</summary>
    public bool IsHot { get; }

    /// <summary>True when the journal structure is valid (or absent/empty in a non-hot way).</summary>
    public bool IsValid { get; }

    /// <summary>Parsed header, if present.</summary>
    public RollbackJournalHeader? Header { get; }

    /// <summary>Recovered valid page records.</summary>
    public IReadOnlyList<RollbackJournalPageRecord> Records { get; }

    /// <summary>Reason the journal was considered invalid or not hot, if any.</summary>
    public string? InvalidReason { get; }
}

/// <summary>
/// Writes a rollback journal for a set of original page images. The caller writes page
/// records before modifying the main database; on commit it discards/invalidate the journal.
/// </summary>
public sealed class RollbackJournalWriter : IDisposable
{
    private readonly Stream _stream;
    private readonly bool _leaveOpen;
    private RollbackJournalHeader _header;
    private bool _finalized;
    private bool _disposed;

    /// <summary>Creates a writer over <paramref name="stream"/>.</summary>
    public RollbackJournalWriter(Stream stream, uint pageSize, uint salt = 0x13579BDFu, bool leaveOpen = false)
    {
        _stream = stream ?? throw new ArgumentNullException(nameof(stream));
        if (!stream.CanWrite) throw new ArgumentException("stream must be writable", nameof(stream));
        _leaveOpen = leaveOpen;
        _header = RollbackJournalHeader.Create(pageSize, salt);
        _stream.Seek(0, SeekOrigin.Begin);
        _stream.SetLength(0);
        _stream.Write(_header.ToBytes(), 0, RollbackJournalFormat.HeaderSize);
        _stream.Flush();
    }

    /// <summary>Journal header.</summary>
    public RollbackJournalHeader Header => _header;

    /// <summary>Number of records written.</summary>
    public uint PageCount => _header.PageCount;

    /// <summary>Appends an original page image record to the journal.</summary>
    public RollbackJournalPageRecord AppendPage(uint pageNumber, ReadOnlySpan<byte> pageImage)
    {
        EnsureNotDisposed();
        if (_finalized) throw new InvalidOperationException("journal is finalized");
        if (pageNumber == 0) throw new ArgumentOutOfRangeException(nameof(pageNumber));
        if (pageImage.Length != _header.PageSize)
            throw new DbException(DbErrorCode.Corrupt, $"page image length {pageImage.Length} != page size {_header.PageSize}");

        uint checksum = RollbackJournalPageRecord.ComputeChecksum(pageNumber, pageImage, _header.Salt);
        var record = new RollbackJournalPageRecord(pageNumber, checksum, pageImage.ToArray());
        var bytes = record.ToBytes();
        _stream.Write(bytes, 0, bytes.Length);
        _stream.Flush();

        _header.PageCount++;
        _header.CumulativeChecksum = Crc32.Compute(BitConverter.GetBytes(checksum), _header.CumulativeChecksum);
        _header.HeaderChecksum = _header.ComputeHeaderChecksum();
        PersistHeader();
        return record;
    }

    /// <summary>Appends multiple pages.</summary>
    public void AppendPages(IEnumerable<(uint PageNumber, byte[] Image)> pages)
    {
        if (pages == null) throw new ArgumentNullException(nameof(pages));
        foreach (var (pn, img) in pages) AppendPage(pn, img);
    }

    /// <summary>
    /// Finalizes the journal as hot: flushes header and underlying stream. The caller should
    /// fsync directory metadata in real storage; this class flushes the stream.
    /// </summary>
    public void FinalizeJournal()
    {
        EnsureNotDisposed();
        PersistHeader();
        _stream.Flush();
        _finalized = true;
    }

    /// <summary>
    /// Invalidates the journal to mark commit. The journal is truncated to zero length so
    /// recovery treats it as absent/non-hot.
    /// </summary>
    public void Invalidate()
    {
        EnsureNotDisposed();
        _stream.SetLength(0);
        _stream.Flush();
        _header.PageCount = 0;
        _header.CumulativeChecksum = _header.Salt;
        _header.HeaderChecksum = _header.ComputeHeaderChecksum();
        _finalized = true;
    }

    private void PersistHeader()
    {
        long pos = _stream.Position;
        _stream.Seek(0, SeekOrigin.Begin);
        var hdr = _header.ToBytes();
        _stream.Write(hdr, 0, hdr.Length);
        _stream.Flush();
        _stream.Seek(pos, SeekOrigin.Begin);
    }

    private void EnsureNotDisposed()
    {
        if (_disposed) throw new ObjectDisposedException(nameof(RollbackJournalWriter));
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        if (!_leaveOpen) _stream.Dispose();
    }
}

/// <summary>
/// Reads and validates rollback journals, detecting hot journals for crash recovery.
/// </summary>
public sealed class RollbackJournalReader
{
    /// <summary>Scans a journal stream and returns valid records. Does not throw for torn/invalid tail; marks not hot.</summary>
    public RollbackJournalScanResult Scan(Stream stream)
    {
        if (stream == null) throw new ArgumentNullException(nameof(stream));
        if (!stream.CanRead) throw new ArgumentException("stream must be readable", nameof(stream));

        if (stream.Length == 0)
            return new RollbackJournalScanResult(isHot: false, isValid: true, header: null, Array.Empty<RollbackJournalPageRecord>(), "empty journal");

        if (stream.Length < RollbackJournalFormat.HeaderSize)
            return new RollbackJournalScanResult(isHot: false, isValid: false, header: null, Array.Empty<RollbackJournalPageRecord>(), "journal header truncated");

        stream.Seek(0, SeekOrigin.Begin);
        var headerBuf = new byte[RollbackJournalFormat.HeaderSize];
        try
        {
            ReadExactly(stream, headerBuf, 0, headerBuf.Length);
        }
        catch (EndOfStreamException)
        {
            return new RollbackJournalScanResult(false, false, null, Array.Empty<RollbackJournalPageRecord>(), "journal header truncated");
        }

        RollbackJournalHeader header;
        try
        {
            header = RollbackJournalHeader.Read(headerBuf);
        }
        catch (DbException ex)
        {
            return new RollbackJournalScanResult(false, false, null, Array.Empty<RollbackJournalPageRecord>(), ex.Message);
        }

        var records = new List<RollbackJournalPageRecord>();
        int recordSize = RollbackJournalFormat.RecordOverhead + checked((int)header.PageSize);
        uint cumulative = header.Salt;
        for (uint i = 0; i < header.PageCount; i++)
        {
            long remaining = stream.Length - stream.Position;
            if (remaining < recordSize)
                return new RollbackJournalScanResult(false, false, header, records, $"record {i} truncated");

            var recBuf = new byte[recordSize];
            try
            {
                ReadExactly(stream, recBuf, 0, recBuf.Length);
            }
            catch (EndOfStreamException)
            {
                return new RollbackJournalScanResult(false, false, header, records, $"record {i} truncated");
            }

            uint pageNumber = BinaryPrimitives.ReadUInt32LittleEndian(recBuf.AsSpan(0, 4));
            uint checksum = BinaryPrimitives.ReadUInt32LittleEndian(recBuf.AsSpan(4, 4));
            var image = recBuf.AsSpan(8, (int)header.PageSize).ToArray();
            uint expected = RollbackJournalPageRecord.ComputeChecksum(pageNumber, image, header.Salt);
            if (checksum != expected)
                return new RollbackJournalScanResult(false, false, header, records, $"record {i} checksum mismatch");

            cumulative = Crc32.Compute(BitConverter.GetBytes(checksum), cumulative);
            records.Add(new RollbackJournalPageRecord(pageNumber, checksum, image));
        }

        if (cumulative != header.CumulativeChecksum)
            return new RollbackJournalScanResult(false, false, header, records, "cumulative checksum mismatch");

        bool hot = records.Count > 0;
        return new RollbackJournalScanResult(hot, true, header, records, hot ? null : "journal has no page records");
    }

    private static void ReadExactly(Stream stream, byte[] buffer, int offset, int count)
    {
        int total = 0;
        while (total < count)
        {
            int n = stream.Read(buffer, offset + total, count - total);
            if (n <= 0) throw new EndOfStreamException();
            total += n;
        }
    }
}

/// <summary>
/// Result of rollback-journal recovery.
/// </summary>
public sealed class RollbackJournalRecoveryResult
{
    /// <summary>Creates a recovery result.</summary>
    public RollbackJournalRecoveryResult(bool journalDetected, bool wasHot, bool rolledBack, int pagesRestored, string? reason)
    {
        JournalDetected = journalDetected;
        WasHot = wasHot;
        RolledBack = rolledBack;
        PagesRestored = pagesRestored;
        Reason = reason;
    }

    /// <summary>True when a journal file/stream had content.</summary>
    public bool JournalDetected { get; }

    /// <summary>True when the journal was a valid hot journal.</summary>
    public bool WasHot { get; }

    /// <summary>True when rollback was applied to the page store.</summary>
    public bool RolledBack { get; }

    /// <summary>Number of pages restored from the journal.</summary>
    public int PagesRestored { get; }

    /// <summary>Human-readable reason/status.</summary>
    public string? Reason { get; }
}

/// <summary>
/// Detects hot rollback journals and rolls them back into a page store.
/// </summary>
public sealed class RollbackJournalRecovery
{
    private readonly RollbackJournalReader _reader = new();

    /// <summary>
    /// Scans a journal. If it is hot, restores all recorded original page images to
    /// <paramref name="pageStore"/> and returns a rollback result. Invalid or non-hot journals
    /// are not applied.
    /// </summary>
    public RollbackJournalRecoveryResult Recover(Stream journalStream, IWalPageStore pageStore)
    {
        if (journalStream == null) throw new ArgumentNullException(nameof(journalStream));
        if (pageStore == null) throw new ArgumentNullException(nameof(pageStore));

        var scan = _reader.Scan(journalStream);
        if (!scan.IsHot || scan.Header == null)
        {
            return new RollbackJournalRecoveryResult(
                journalDetected: journalStream.Length > 0,
                wasHot: false,
                rolledBack: false,
                pagesRestored: 0,
                reason: scan.InvalidReason);
        }

        if (scan.Header.PageSize != pageStore.PageSize)
        {
            return new RollbackJournalRecoveryResult(
                journalDetected: true,
                wasHot: true,
                rolledBack: false,
                pagesRestored: 0,
                reason: $"page size mismatch: journal {scan.Header.PageSize}, store {pageStore.PageSize}");
        }

        int restored = 0;
        foreach (var rec in scan.Records)
        {
            if (rec.PageNumber == 0) continue;
            pageStore.WritePage(rec.PageNumber, rec.PageImage);
            restored++;
        }
        pageStore.Sync();
        return new RollbackJournalRecoveryResult(true, true, true, restored, "hot journal rolled back");
    }

    /// <summary>Convenience: returns true when the stream contains a hot, valid journal.</summary>
    public bool IsHotJournal(Stream journalStream)
    {
        if (journalStream == null) throw new ArgumentNullException(nameof(journalStream));
        return _reader.Scan(journalStream).IsHot;
    }
}
