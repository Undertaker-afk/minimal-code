using System;
using System.Buffers.Binary;
using MiniSql.Core;
using MiniSql.Storage.Pages;

namespace MiniSql.Storage.Format;

/// <summary>
/// Database file header stored on page 1.
/// Layout in page data region: magic(4)="MSQL", pageSize(2), pageCount(4), freelistFirst(4),
/// schemaCookie(4), reservedSpace(1), btreeKindTable(1), btreeKindIndex(1), formatVersion(1).
/// </summary>
public sealed class DbHeader
{
    /// <summary>Page 1 id.</summary>
    public const uint HeaderPageId = 1;

    /// <summary>Magic bytes identifying a MiniSql database file: ASCII "MSQL".</summary>
    public static ReadOnlySpan<byte> Magic => "MSQL"u8;

    /// <summary>Current on-disk format version.</summary>
    public const byte FormatVersion = 1;

    /// <summary>Page size stored in header (512..65536).</summary>
    public ushort PageSize { get; set; } = (ushort)PageConstants.DefaultPageSize;

    /// <summary>Total number of pages in the database file.</summary>
    public uint PageCount { get; set; }

    /// <summary>Page number of the first freelist trunk page, or 0 if no freelist.</summary>
    public uint FreelistFirst { get; set; }

    /// <summary>Schema cookie (incremented on schema changes).</summary>
    public uint SchemaCookie { get; set; } = 1;

    /// <summary>Reserved space at end of each page (bytes).</summary>
    public byte ReservedSpace { get; set; }

    /// <summary>Table btree root kind marker (reserved).</summary>
    public byte BtreeKindTable { get; set; }

    /// <summary>Index btree root kind marker (reserved).</summary>
    public byte BtreeKindIndex { get; set; }

    /// <summary>On-disk format version.</summary>
    public byte Version { get; set; } = FormatVersion;

    /// <summary>Reads the database header from a page buffer.</summary>
    public static DbHeader FromPage(Page page)
    {
        if (page.PageId != HeaderPageId)
            throw new InvalidOperationException("Database header must be on page 1.");

        var buf = page.DataReadOnlySpan;
        if (buf.Length < 22)
            throw DbException.Corrupt("header page data too small");

        var magic = buf.Slice(0, 4);
        if (!magic.SequenceEqual(Magic))
        {
            // Backward-compatible read for legacy layout without magic.
            var legacyPageSize = BinaryPrimitives.ReadUInt16LittleEndian(buf.Slice(0, 2));
            if (legacyPageSize >= PageConstants.MinPageSize && (int)legacyPageSize <= PageConstants.MaxPageSize)
            {
                return new DbHeader
                {
                    PageSize = legacyPageSize,
                    PageCount = BinaryPrimitives.ReadUInt32LittleEndian(buf.Slice(2, 4)),
                    FreelistFirst = BinaryPrimitives.ReadUInt32LittleEndian(buf.Slice(6, 4)),
                    SchemaCookie = BinaryPrimitives.ReadUInt32LittleEndian(buf.Slice(10, 4)),
                    ReservedSpace = buf.Length > 14 ? buf[14] : (byte)0,
                    BtreeKindTable = buf.Length > 15 ? buf[15] : (byte)0,
                    BtreeKindIndex = buf.Length > 16 ? buf[16] : (byte)0,
                    Version = 0,
                };
            }

            throw DbException.Corrupt("invalid database magic");
        }

        return new DbHeader
        {
            PageSize = BinaryPrimitives.ReadUInt16LittleEndian(buf.Slice(4, 2)),
            PageCount = BinaryPrimitives.ReadUInt32LittleEndian(buf.Slice(6, 4)),
            FreelistFirst = BinaryPrimitives.ReadUInt32LittleEndian(buf.Slice(10, 4)),
            SchemaCookie = BinaryPrimitives.ReadUInt32LittleEndian(buf.Slice(14, 4)),
            ReservedSpace = buf[18],
            BtreeKindTable = buf[19],
            BtreeKindIndex = buf[20],
            Version = buf[21],
        };
    }

    /// <summary>Writes this header into the given page buffer.</summary>
    public void WriteInto(Page page)
    {
        if (page.PageId != HeaderPageId)
            throw new InvalidOperationException("Database header must be on page 1.");
        page.Kind = PageConstants.PageKindHeader;
        var buf = page.DataSpan;
        Magic.CopyTo(buf.Slice(0, 4));
        BinaryPrimitives.WriteUInt16LittleEndian(buf.Slice(4, 2), PageSize);
        BinaryPrimitives.WriteUInt32LittleEndian(buf.Slice(6, 4), PageCount);
        BinaryPrimitives.WriteUInt32LittleEndian(buf.Slice(10, 4), FreelistFirst);
        BinaryPrimitives.WriteUInt32LittleEndian(buf.Slice(14, 4), SchemaCookie);
        if (buf.Length > 18) buf[18] = ReservedSpace;
        if (buf.Length > 19) buf[19] = BtreeKindTable;
        if (buf.Length > 20) buf[20] = BtreeKindIndex;
        if (buf.Length > 21) buf[21] = Version == 0 ? FormatVersion : Version;
        if (buf.Length > 22) buf.Slice(22, Math.Min(10, buf.Length - 22)).Clear();
        page.UpdateChecksum();
        page.IsDirty = true;
    }

    /// <summary>Validates header fields for basic sanity.</summary>
    public void Validate()
    {
        if (PageSize < PageConstants.MinPageSize || (int)PageSize > PageConstants.MaxPageSize)
            throw DbException.Corrupt($"invalid page size {PageSize}");
        if (PageCount == 0)
            throw DbException.Corrupt("page count must be >= 1");
        if (FreelistFirst > PageCount)
            throw DbException.Corrupt($"freelist head {FreelistFirst} out of range (pageCount={PageCount})");
    }
}
