namespace MiniSql.Storage.Pages;

/// <summary>
/// Page format constants and page kind identifiers.
/// </summary>
public static class PageConstants
{
    /// <summary>Default page size in bytes.</summary>
    public const int DefaultPageSize = 4096;

    /// <summary>Minimum page size allowed.</summary>
    public const int MinPageSize = 512;

    /// <summary>Maximum page size allowed.</summary>
    public const int MaxPageSize = 65536;

    /// <summary>Page kind: database header page (page 1).</summary>
    public const byte PageKindHeader = 1;

    /// <summary>Page kind: freelist trunk page.</summary>
    public const byte PageKindFreeListTrunk = 2;

    /// <summary>Page kind: freelist leaf page.</summary>
    public const byte PageKindFreeListLeaf = 3;

    /// <summary>Page kind: table B-tree interior page.</summary>
    public const byte PageKindTableInterior = 4;

    /// <summary>Page kind: table B-tree leaf page.</summary>
    public const byte PageKindTableLeaf = 5;

    /// <summary>Page kind: index B-tree interior page.</summary>
    public const byte PageKindIndexInterior = 6;

    /// <summary>Page kind: index B-tree leaf page.</summary>
    public const byte PageKindIndexLeaf = 7;

    /// <summary>Page kind: overflow page.</summary>
    public const byte PageKindOverflow = 8;

    /// <summary>
    /// Offset of page kind byte inside page (after checksum area in our layout).
    /// We use: [0..3]=CRC32 of page body, [4]=PageKind, [5..7]=flags/reserved, [8..]=payload.
    /// </summary>
    public const int PageHeaderSize = 8;
}
