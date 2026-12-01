using System;
using System.Buffers.Binary;
using System.Collections.Generic;
using MiniSql.Core;
using MiniSql.Storage.Pages;
using MiniSql.Storage.Slotted;

namespace MiniSql.Storage.BTree;

/// <summary>
/// Low-level helpers for B-tree page layout.
///
/// <para>
/// Layout convention (absolute page offsets):
/// <list type="bullet">
/// <item><description><c>[0..7]</c> common page header (<see cref="PageConstants.PageHeaderSize"/>).</description></item>
/// <item><description>Leaf pages: slotted header starts at 8.</description></item>
/// <item><description>Interior pages: right-child pointer at 8..11, slotted header starts at 12.</description></item>
/// </list>
/// The slotted directory uses <see cref="SlottedPage"/> with a configurable header offset.
/// </para>
/// </summary>
internal static class BTreePage
{
    /// <summary>Absolute offset of the right-child pointer on interior pages.</summary>
    public const int RightChildAbsoluteOffset = PageConstants.PageHeaderSize;

    /// <summary>Size of the right-child pointer field in bytes.</summary>
    public const int RightChildSize = 4;

    /// <summary>Returns the absolute offset of the slotted header for <paramref name="page"/>.</summary>
    public static int HeaderOffset(Page page) =>
        IsInterior(page)
            ? PageConstants.PageHeaderSize + RightChildSize
            : PageConstants.PageHeaderSize;

    /// <summary>Returns true when the page is any B-tree leaf.</summary>
    public static bool IsLeaf(Page page) =>
        page.Kind == PageConstants.PageKindTableLeaf || page.Kind == PageConstants.PageKindIndexLeaf;

    /// <summary>Returns true when the page is any B-tree interior node.</summary>
    public static bool IsInterior(Page page) =>
        page.Kind == PageConstants.PageKindTableInterior || page.Kind == PageConstants.PageKindIndexInterior;

    /// <summary>Returns true when page is a table leaf or interior node.</summary>
    public static bool IsTable(Page page) =>
        page.Kind == PageConstants.PageKindTableLeaf || page.Kind == PageConstants.PageKindTableInterior;

    /// <summary>Returns true when page is an index leaf or interior node.</summary>
    public static bool IsIndex(Page page) =>
        page.Kind == PageConstants.PageKindIndexLeaf || page.Kind == PageConstants.PageKindIndexInterior;

    /// <summary>Initializes an interior page with no cells and right child 0.</summary>
    public static void InitializeInterior(Page page)
    {
        if (page is null) throw new ArgumentNullException(nameof(page));
        SlottedPage.Initialize(page, HeaderOffset(page));
        BinaryPrimitives.WriteUInt32LittleEndian(page.Buffer.AsSpan(RightChildAbsoluteOffset, RightChildSize), 0u);
        page.IsDirty = true;
    }

    /// <summary>Initializes a leaf page with no cells.</summary>
    public static void InitializeLeaf(Page page)
    {
        if (page is null) throw new ArgumentNullException(nameof(page));
        SlottedPage.Initialize(page, HeaderOffset(page));
        page.IsDirty = true;
    }

    /// <summary>Reads the rightmost child pointer from an interior page.</summary>
    public static uint GetRightChild(Page page)
    {
        if (page is null) throw new ArgumentNullException(nameof(page));
        if (!IsInterior(page))
            throw DbException.Corrupt($"page {page.PageId} is not an interior B-tree page (kind={page.Kind})");
        if (page.PageSize < RightChildAbsoluteOffset + RightChildSize)
            throw DbException.Corrupt($"interior page {page.PageId} too small for right-child pointer");
        return BinaryPrimitives.ReadUInt32LittleEndian(page.Buffer.AsSpan(RightChildAbsoluteOffset, RightChildSize));
    }

    /// <summary>Writes the rightmost child pointer on an interior page.</summary>
    public static void SetRightChild(Page page, uint childPageId)
    {
        if (page is null) throw new ArgumentNullException(nameof(page));
        if (!IsInterior(page))
            throw DbException.Corrupt($"page {page.PageId} is not an interior B-tree page (kind={page.Kind})");
        BinaryPrimitives.WriteUInt32LittleEndian(page.Buffer.AsSpan(RightChildAbsoluteOffset, RightChildSize), childPageId);
        page.IsDirty = true;
    }

    /// <summary>Returns the number of cells on the page.</summary>
    public static int CellCount(Page page) => SlottedPage.GetCellCount(page, HeaderOffset(page));

    /// <summary>Returns the raw cell bytes for <paramref name="index"/>.</summary>
    public static ReadOnlySpan<byte> GetCell(Page page, int index, Func<ReadOnlySpan<byte>, int> cellLength)
    {
        return SlottedPage.GetCellSpan(page, index, cellLength, HeaderOffset(page));
    }

    /// <summary>Returns contiguous free bytes in the page (excluding the 2-byte pointer reservation).</summary>
    public static int FreeBytes(Page page) => SlottedPage.FreeSpace(page, HeaderOffset(page));

    /// <summary>Checks whether page can accept another cell of given size (including pointer overhead).</summary>
    public static bool CanFit(Page page, int cellSize) => SlottedPage.FreeSpace(page, HeaderOffset(page)) >= cellSize;

    /// <summary>
    /// Inserts raw cell bytes at the given cell index. Returns false if insufficient space.
    /// </summary>
    public static bool InsertCell(Page page, int index, ReadOnlySpan<byte> cellBytes)
    {
        return SlottedPage.InsertCell(page, index, cellBytes, HeaderOffset(page));
    }

    /// <summary>
    /// Removes a cell at the given index, shifting pointers. Cell bytes remain as garbage until defragmentation.
    /// </summary>
    public static void RemoveCell(Page page, int index)
    {
        SlottedPage.RemoveCell(page, index, HeaderOffset(page));
    }

    /// <summary>
    /// Rebuilds page content by compacting live cells in order.
    /// </summary>
    public static void Defragment(Page page, Func<ReadOnlySpan<byte>, int> cellLength)
    {
        SlottedPage.Defragment(page, cellLength, HeaderOffset(page));
    }

    /// <summary>
    /// Returns the logical content size: slotted header + pointer array + live cell bytes.
    /// Does not include the common page header or the interior right-child pointer.
    /// </summary>
    public static int UsedContentBytes(Page page, Func<ReadOnlySpan<byte>, int> cellLength)
    {
        if (page is null) throw new ArgumentNullException(nameof(page));
        if (cellLength is null) throw new ArgumentNullException(nameof(cellLength));
        int hdr = HeaderOffset(page);
        int count = SlottedPage.GetCellCount(page, hdr);
        int used = SlottedPage.SlottedHeaderSize + count * 2;
        for (int i = 0; i < count; i++)
        {
            var raw = page.Buffer.AsSpan(SlottedPage.GetCellPointer(page, i, hdr), page.PageSize - SlottedPage.GetCellPointer(page, i, hdr));
            used += Math.Max(0, cellLength(raw));
        }
        if (IsInterior(page))
            used += RightChildSize;
        return used;
    }

    /// <summary>Returns a stable upper bound on bytes required to store <paramref name="cellCount"/> cells of <paramref name="totalCellBytes"/>.</summary>
    public static int RequiredBytes(int cellCount, int totalCellBytes, bool interior)
    {
        int baseBytes = SlottedPage.SlottedHeaderSize + cellCount * 2 + totalCellBytes;
        return interior ? baseBytes + RightChildSize : baseBytes;
    }

    /// <summary>
    /// Computes a split point for a page with <paramref name="cellLengths"/> (in order), aiming for a roughly even split.
    /// Returns the number of cells to keep in the left/original page (at least 1, at most count-1).
    /// </summary>
    public static int ComputeSplitPoint(IReadOnlyList<int> cellLengths)
    {
        if (cellLengths is null) throw new ArgumentNullException(nameof(cellLengths));
        if (cellLengths.Count < 2)
            throw new ArgumentException("need at least 2 cells to split", nameof(cellLengths));

        int total = 0;
        for (int i = 0; i < cellLengths.Count; i++) total += cellLengths[i] + 2;
        int half = total / 2;
        int running = 0;
        int split = 1;
        for (int i = 0; i < cellLengths.Count - 1; i++)
        {
            running += cellLengths[i] + 2;
            split = i + 1;
            if (running >= half) break;
        }

        if (split < 1) split = 1;
        if (split >= cellLengths.Count) split = cellLengths.Count - 1;
        return split;
    }

    /// <summary>
    /// Validates page invariants and returns an error message, or <see langword="null"/> when the page looks healthy.
    /// </summary>
    public static string? Validate(Page page, Func<ReadOnlySpan<byte>, int>? cellLength = null)
    {
        if (page is null) return "page is null";
        if (!IsLeaf(page) && !IsInterior(page))
            return $"page {page.PageId} has non-btree kind {page.Kind}";
        return SlottedPage.Validate(page, cellLength, HeaderOffset(page));
    }
}
