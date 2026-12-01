using System.Buffers.Binary;
using MiniSql.Core;

namespace MiniSql.Wal;

/// <summary>
/// Represents the on-disk WAL file header (32 bytes).
/// Layout (little-endian):
///   0-3:   Magic (0x377f0682)
///   4-7:   Format version
///   8-11:  Page size in bytes
///   12-15: Salt-1 (random per WAL lifetime, used in checksums)
///   16-19: Salt-2 (random per WAL lifetime)
///   20-23: Checksum initial seed
///   24-27: Cumulative checksum of all frame checksums appended so far
///   28-31: Header checksum (CRC-32 of bytes 0-27)
/// </summary>
public sealed class WalHeader
{
    /// <summary>WAL magic number identifying a valid WAL file.</summary>
    public const uint Magic = 0x377f0682;

    /// <summary>Current WAL format version.</summary>
    public const uint FormatVersion = 3007000;

    /// <summary>Fixed header size in bytes.</summary>
    public const int Size = 32;
    /// <summary>Minimum supported page size.</summary>
    public const int MinPageSize = 32;

    /// <summary>Maximum supported page size.</summary>
    public const int MaxPageSize = 65536;

    /// <summary>Gets or sets the magic number.</summary>
    public uint MagicNumber { get; set; } = Magic;

    /// <summary>Gets or sets the format version.</summary>
    public uint Version { get; set; } = FormatVersion;

    /// <summary>Gets or sets the database page size in bytes.</summary>
    public uint PageSize { get; set; }

    /// <summary>Gets or sets salt-1, used as checksum seed diversity.</summary>
    public uint Salt1 { get; set; }

    /// <summary>Gets or sets salt-2, used to invalidate stale frames after restart.</summary>
    public uint Salt2 { get; set; }

    /// <summary>Gets or sets the initial checksum seed carried in the header.</summary>
    public uint ChecksumInitial { get; set; }

    /// <summary>Gets or sets the cumulative checksum over appended frame checksums.</summary>
    public uint CumulativeChecksum { get; set; }

    /// <summary>Gets or sets the header checksum (CRC-32 of bytes 0-27).</summary>
    public uint HeaderChecksum { get; set; }

    /// <summary>Creates a default header for the given page size.</summary>
    public static WalHeader Create(uint pageSize, uint salt1 = 0x12345678, uint salt2 = 0x9ABCDEF0, uint checksumInitial = 0)
    {
        if (pageSize < MinPageSize || pageSize > MaxPageSize || (pageSize & (pageSize - 1)) != 0)
            throw new DbException(DbErrorCode.Misuse, $"page size must be a power of two between {MinPageSize} and {MaxPageSize}");
        var h = new WalHeader
        {
            PageSize = pageSize,
            Salt1 = salt1,
            Salt2 = salt2,
            ChecksumInitial = checksumInitial,
            CumulativeChecksum = checksumInitial,
        };
        h.HeaderChecksum = h.ComputeHeaderChecksum();
        return h;
    }

    /// <summary>Computes the CRC-32 checksum of the first 28 header bytes.</summary>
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
        BinaryPrimitives.WriteUInt32LittleEndian(dest[12..], Salt1);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[16..], Salt2);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[20..], ChecksumInitial);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[24..], CumulativeChecksum);
    }

    /// <summary>Serializes the header to a 32-byte array.</summary>
    public byte[] ToBytes()
    {
        var buf = new byte[Size];
        WriteTo(buf);
        return buf;
    }

    /// <summary>Serializes the header into the provided span.</summary>
    public void WriteTo(Span<byte> dest)
    {
        if (dest.Length < Size) throw new ArgumentException("destination too small", nameof(dest));
        WritePrefix(dest[..28]);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[28..], HeaderChecksum);
    }

    /// <summary>Deserializes and validates a WAL header from bytes.</summary>
    public static WalHeader Read(ReadOnlySpan<byte> data)
    {
        if (data.Length < Size)
            throw DbException.Corrupt($"WAL header too short: {data.Length} bytes");

        var h = new WalHeader
        {
            MagicNumber = BinaryPrimitives.ReadUInt32LittleEndian(data[0..]),
            Version = BinaryPrimitives.ReadUInt32LittleEndian(data[4..]),
            PageSize = BinaryPrimitives.ReadUInt32LittleEndian(data[8..]),
            Salt1 = BinaryPrimitives.ReadUInt32LittleEndian(data[12..]),
            Salt2 = BinaryPrimitives.ReadUInt32LittleEndian(data[16..]),
            ChecksumInitial = BinaryPrimitives.ReadUInt32LittleEndian(data[20..]),
            CumulativeChecksum = BinaryPrimitives.ReadUInt32LittleEndian(data[24..]),
            HeaderChecksum = BinaryPrimitives.ReadUInt32LittleEndian(data[28..]),
        };
        h.Validate();
        return h;
    }

    /// <summary>Validates magic, version, page size, and header checksum.</summary>
    public void Validate()
    {
        if (MagicNumber != Magic)
            throw DbException.Corrupt($"bad WAL magic: 0x{MagicNumber:X8}");
        if (Version != FormatVersion)
            throw DbException.Corrupt($"unsupported WAL version: {Version}");
        if (PageSize < MinPageSize || PageSize > MaxPageSize || (PageSize & (PageSize - 1)) != 0)
            throw DbException.Corrupt($"invalid WAL page size: {PageSize}");
        uint expected = ComputeHeaderChecksum();
        if (HeaderChecksum != expected)
            throw DbException.Corrupt($"WAL header checksum mismatch: expected 0x{expected:X8}, got 0x{HeaderChecksum:X8}");
    }

    /// <summary>Returns a copy of this header with salts and checksums reset for a restart.</summary>
    public WalHeader WithRestart(uint newSalt1, uint newSalt2)
    {
        var h = new WalHeader
        {
            MagicNumber = MagicNumber,
            Version = Version,
            PageSize = PageSize,
            Salt1 = newSalt1,
            Salt2 = newSalt2,
            ChecksumInitial = 0,
            CumulativeChecksum = 0,
        };
        h.HeaderChecksum = h.ComputeHeaderChecksum();
        return h;
    }
}

/// <summary>
/// A WAL frame header (24 bytes) preceding each page image.
/// Layout (little-endian):
///   0-3:   Page number (0 for commit marker frame)
///   4-7:   Commit sequence number (monotonic; >0 on commit frame)
///   8-11:  Salt-1 (must match file header)
///   12-15: Salt-2 (must match file header)
///   16-19: Frame checksum (CRC-32 of frame header bytes 0-15 + page image, seeded with salt-1)
///   20-23: Data length (page payload size; allows partial last frame detection)
/// </summary>
public sealed class WalFrameHeader
{
    /// <summary>Frame header size in bytes.</summary>
    public const int Size = 24;

    /// <summary>Database page number this frame images. Zero indicates a commit marker frame.</summary>
    public uint PageNumber { get; set; }

    /// <summary>Monotonically increasing commit sequence number. Non-zero on commit frames.</summary>
    public uint CommitSequence { get; set; }

    /// <summary>Salt-1 copied from the WAL header at write time.</summary>
    public uint Salt1 { get; set; }

    /// <summary>Salt-2 copied from the WAL header at write time.</summary>
    public uint Salt2 { get; set; }

    /// <summary>CRC-32 checksum of frame header prefix + page image, seeded with Salt1.</summary>
    public uint Checksum { get; set; }

    /// <summary>Page image length in bytes (normally equals file header page size).</summary>
    public uint DataLength { get; set; }

    /// <summary>True when this frame is a commit marker (no page image payload semantics beyond marker).</summary>
    public bool IsCommit => PageNumber == 0 && CommitSequence > 0;

    /// <summary>Serializes the frame header to a 24-byte array.</summary>
    public byte[] ToBytes()
    {
        var buf = new byte[Size];
        WriteTo(buf);
        return buf;
    }

    /// <summary>Serializes the frame header into a destination span.</summary>
    public void WriteTo(Span<byte> dest)
    {
        if (dest.Length < Size) throw new ArgumentException("destination too small", nameof(dest));
        BinaryPrimitives.WriteUInt32LittleEndian(dest[0..], PageNumber);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[4..], CommitSequence);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[8..], Salt1);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[12..], Salt2);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[16..], Checksum);
        BinaryPrimitives.WriteUInt32LittleEndian(dest[20..], DataLength);
    }

    /// <summary>Deserializes a frame header from bytes (no checksum validation).</summary>
    public static WalFrameHeader Read(ReadOnlySpan<byte> data)
    {
        if (data.Length < Size)
            throw DbException.Corrupt($"WAL frame header too short: {data.Length} bytes");
        return new WalFrameHeader
        {
            PageNumber = BinaryPrimitives.ReadUInt32LittleEndian(data[0..]),
            CommitSequence = BinaryPrimitives.ReadUInt32LittleEndian(data[4..]),
            Salt1 = BinaryPrimitives.ReadUInt32LittleEndian(data[8..]),
            Salt2 = BinaryPrimitives.ReadUInt32LittleEndian(data[12..]),
            Checksum = BinaryPrimitives.ReadUInt32LittleEndian(data[16..]),
            DataLength = BinaryPrimitives.ReadUInt32LittleEndian(data[20..]),
        };
    }

    /// <summary>Computes the checksum for this frame given the page image.</summary>
    public uint ComputeChecksum(ReadOnlySpan<byte> pageImage)
    {
        Span<byte> prefix = stackalloc byte[16];
        BinaryPrimitives.WriteUInt32LittleEndian(prefix[0..], PageNumber);
        BinaryPrimitives.WriteUInt32LittleEndian(prefix[4..], CommitSequence);
        BinaryPrimitives.WriteUInt32LittleEndian(prefix[8..], Salt1);
        BinaryPrimitives.WriteUInt32LittleEndian(prefix[12..], Salt2);
        uint c = Crc32.Compute(prefix, Salt1);
        c = Crc32.Compute(pageImage, c);
        return c;
    }

    /// <summary>Validates the frame header against the expected header salts and page image checksum.</summary>
    public void Validate(WalHeader fileHeader, ReadOnlySpan<byte> pageImage)
    {
        if (Salt1 != fileHeader.Salt1 || Salt2 != fileHeader.Salt2)
            throw DbException.Corrupt($"WAL frame salt mismatch: frame({Salt1:X8},{Salt2:X8}) file({fileHeader.Salt1:X8},{fileHeader.Salt2:X8})");
        if (DataLength != pageImage.Length)
            throw DbException.Corrupt($"WAL frame data length mismatch: header {DataLength}, actual {pageImage.Length}");
        uint expected = ComputeChecksum(pageImage);
        if (Checksum != expected)
            throw DbException.Corrupt($"WAL frame checksum mismatch for page {PageNumber}: expected 0x{expected:X8}, got 0x{Checksum:X8}");
    }
}

/// <summary>A fully materialized WAL frame (header + page image).</summary>
public sealed class WalFrame
{
    /// <summary>Creates a frame.</summary>
    public WalFrame(WalFrameHeader header, byte[] pageImage)
    {
        Header = header ?? throw new ArgumentNullException(nameof(header));
        PageImage = pageImage ?? throw new ArgumentNullException(nameof(pageImage));
    }

    /// <summary>The frame header.</summary>
    public WalFrameHeader Header { get; }

    /// <summary>The page image bytes.</summary>
    public byte[] PageImage { get; }

    /// <summary>Page number convenience accessor.</summary>
    public uint PageNumber => Header.PageNumber;

    /// <summary>Commit sequence convenience accessor.</summary>
    public uint CommitSequence => Header.CommitSequence;

    /// <summary>True if this is a commit marker frame.</summary>
    public bool IsCommit => Header.IsCommit;

    /// <summary>Total serialized size of this frame.</summary>
    public int TotalSize => WalFrameHeader.Size + PageImage.Length;

    /// <summary>Serializes header+image into a destination span.</summary>
    public void WriteTo(Span<byte> dest)
    {
        if (dest.Length < TotalSize) throw new ArgumentException("destination too small", nameof(dest));
        Header.WriteTo(dest[..WalFrameHeader.Size]);
        PageImage.AsSpan().CopyTo(dest[WalFrameHeader.Size..]);
    }

    /// <summary>Serializes to a new byte array.</summary>
    public byte[] ToBytes()
    {
        var buf = new byte[TotalSize];
        WriteTo(buf);
        return buf;
    }
}
