using System;
using MiniSql.Core;

namespace MiniSql.Storage.Pages;

/// <summary>
/// Represents a fixed-size page in memory.
/// Layout: [0..3] CRC32 of bytes [4 .. PageSize-1], [4] kind, [5..7] reserved, [8..] data region.
/// </summary>
public sealed class Page
{
    /// <summary>Page number (1-based in database file).</summary>
    public uint PageId { get; set; }

    /// <summary>Page size in bytes.</summary>
    public int PageSize { get; }

    /// <summary>Underlying buffer.</summary>
    public byte[] Buffer { get; }

    /// <summary>Whether the page has been modified.</summary>
    public bool IsDirty { get; set; }

    /// <summary>Creates a new page.</summary>
    public Page(uint pageId, int pageSize)
    {
        if (pageSize < PageConstants.MinPageSize || pageSize > PageConstants.MaxPageSize)
            throw new ArgumentOutOfRangeException(nameof(pageSize));
        PageId = pageId;
        PageSize = pageSize;
        Buffer = new byte[pageSize];
        IsDirty = false;
    }

    /// <summary>Creates a page wrapper around an existing buffer (for reading).</summary>
    public Page(uint pageId, byte[] buffer)
    {
        PageId = pageId;
        Buffer = buffer ?? throw new ArgumentNullException(nameof(buffer));
        PageSize = buffer.Length;
        IsDirty = false;
    }

    /// <summary>Gets or sets the page kind.</summary>
    public byte Kind
    {
        get => Buffer[4];
        set => Buffer[4] = value;
    }

    /// <summary>Gets or sets flags byte.</summary>
    public byte Flags
    {
        get => Buffer[5];
        set => Buffer[5] = value;
    }

    /// <summary>Gets a span over the data region (after page header).</summary>
    public Span<byte> DataSpan => Buffer.AsSpan(PageConstants.PageHeaderSize, PageSize - PageConstants.PageHeaderSize);

    /// <summary>Gets a readonly span over the data region.</summary>
    public ReadOnlySpan<byte> DataReadOnlySpan => Buffer.AsSpan(PageConstants.PageHeaderSize, PageSize - PageConstants.PageHeaderSize);

    /// <summary>Computes and writes the CRC32 checksum into the first 4 bytes.</summary>
    public void UpdateChecksum()
    {
        var span = Buffer.AsSpan(4, PageSize - 4);
        uint crc = Crc32.Compute(span);
        System.Buffers.Binary.BinaryPrimitives.WriteUInt32LittleEndian(Buffer.AsSpan(0, 4), crc);
    }

    /// <summary>Verifies checksum. Returns true if valid.</summary>
    public bool VerifyChecksum()
    {
        var stored = System.Buffers.Binary.BinaryPrimitives.ReadUInt32LittleEndian(Buffer.AsSpan(0, 4));
        var span = Buffer.AsSpan(4, PageSize - 4);
        uint crc = Crc32.Compute(span);
        return stored == crc;
    }
}
