using System;
using System.Buffers.Binary;
using MiniSql.Core;
using MiniSql.Storage.Pages;

namespace MiniSql.Storage.Slotted;

/// <summary>
/// Helpers for slotted page layout used by B-tree leaf and interior pages.
///
/// <para>
/// The slotted header is <see cref="SlottedHeaderSize"/> bytes: cellCount(2) + freeStart(2) + freeEnd(2).
/// Cell pointers (2 bytes each) grow upward immediately after the slotted header; cell content grows
/// downward from the page end. All offsets stored in the header/pointer array are absolute page offsets.
/// </para>
/// <para>
/// Most methods accept an optional <c>headerOffset</c> so callers can place the slotted region at a
/// non-default location (interior B-tree pages reserve 4 bytes for a right-child pointer at offset 8,
/// so their slotted header starts at 12). Default is <see cref="SlottedHeaderOffset"/> (8).
/// </para>
/// </summary>
public static class SlottedPage
{
    /// <summary>Size of the slotted header: cellCount(2) + freeStart(2) + freeEnd(2).</summary>
    public const int SlottedHeaderSize = 6;

    /// <summary>Default absolute offset where the slotted header begins (immediately after the common page header).</summary>
    public static int SlottedHeaderOffset => PageConstants.PageHeaderSize;

    /// <summary>Gets the number of cells in the page.</summary>
    public static ushort GetCellCount(Page page, int headerOffset = -1)
    {
        int hdr = Resolve(headerOffset);
        EnsureSlottedRegion(page, hdr);
        return BinaryPrimitives.ReadUInt16LittleEndian(page.Buffer.AsSpan(hdr, 2));
    }

    /// <summary>Sets the number of cells in the page.</summary>
    public static void SetCellCount(Page page, ushort count, int headerOffset = -1)
    {
        int hdr = Resolve(headerOffset);
        EnsureSlottedRegion(page, hdr);
        BinaryPrimitives.WriteUInt16LittleEndian(page.Buffer.AsSpan(hdr, 2), count);
        page.IsDirty = true;
    }

    /// <summary>Gets free start offset (absolute offset in page buffer; start of unallocated gap).</summary>
    public static ushort GetFreeStart(Page page, int headerOffset = -1)
    {
        int hdr = Resolve(headerOffset);
        EnsureSlottedRegion(page, hdr);
        return BinaryPrimitives.ReadUInt16LittleEndian(page.Buffer.AsSpan(hdr + 2, 2));
    }

    /// <summary>Sets free start offset (absolute offset in page buffer).</summary>
    public static void SetFreeStart(Page page, ushort offset, int headerOffset = -1)
    {
        int hdr = Resolve(headerOffset);
        EnsureSlottedRegion(page, hdr);
        BinaryPrimitives.WriteUInt16LittleEndian(page.Buffer.AsSpan(hdr + 2, 2), offset);
        page.IsDirty = true;
    }

    /// <summary>Gets free end offset (absolute offset in page buffer; start of cell content area from top).</summary>
    public static ushort GetFreeEnd(Page page, int headerOffset = -1)
    {
        int hdr = Resolve(headerOffset);
        EnsureSlottedRegion(page, hdr);
        return BinaryPrimitives.ReadUInt16LittleEndian(page.Buffer.AsSpan(hdr + 4, 2));
    }

    /// <summary>Sets free end offset (absolute offset in page buffer).</summary>
    public static void SetFreeEnd(Page page, ushort offset, int headerOffset = -1)
    {
        int hdr = Resolve(headerOffset);
        EnsureSlottedRegion(page, hdr);
        BinaryPrimitives.WriteUInt16LittleEndian(page.Buffer.AsSpan(hdr + 4, 2), offset);
        page.IsDirty = true;
    }

    /// <summary>Initializes an empty slotted page.</summary>
    public static void Initialize(Page page, int headerOffset = -1)
    {
        if (page is null) throw new ArgumentNullException(nameof(page));
        int hdr = Resolve(headerOffset);
        SetCellCount(page, 0, hdr);
        SetFreeStart(page, (ushort)(hdr + SlottedHeaderSize), hdr);
        SetFreeEnd(page, (ushort)page.PageSize, hdr);
        page.IsDirty = true;
    }

    /// <summary>Gets a cell pointer (absolute offset in page buffer where cell data starts).</summary>
    public static ushort GetCellPointer(Page page, int index, int headerOffset = -1)
    {
        int hdr = Resolve(headerOffset);
        var count = GetCellCount(page, hdr);
        if (index < 0 || index >= count)
            throw new ArgumentOutOfRangeException(nameof(index), $"cell index {index} out of range [0,{count})");
        var ptrOffset = CellPointerOffset(index, hdr);
        return BinaryPrimitives.ReadUInt16LittleEndian(page.Buffer.AsSpan(ptrOffset, 2));
    }

    /// <summary>Sets a cell pointer (absolute page offset).</summary>
    public static void SetCellPointer(Page page, int index, ushort cellOffset, int headerOffset = -1)
    {
        if (index < 0) throw new ArgumentOutOfRangeException(nameof(index));
        int hdr = Resolve(headerOffset);
        var ptrOffset = CellPointerOffset(index, hdr);
        if (ptrOffset + 2 > page.PageSize)
            throw DbException.Corrupt($"cell pointer offset out of range on page {page.PageId}");
        BinaryPrimitives.WriteUInt16LittleEndian(page.Buffer.AsSpan(ptrOffset, 2), cellOffset);
        page.IsDirty = true;
    }

    /// <summary>Returns the byte offset of the pointer slot for <paramref name="index"/>.</summary>
    public static int CellPointerOffset(int index, int headerOffset = -1)
    {
        int hdr = Resolve(headerOffset);
        return hdr + SlottedHeaderSize + index * 2;
    }

    /// <summary>Gets contiguous free space in the page, accounting for one potential new pointer.</summary>
    public static int FreeSpace(Page page, int headerOffset = -1)
    {
        int hdr = Resolve(headerOffset);
        var freeStart = GetFreeStart(page, hdr);
        var freeEnd = GetFreeEnd(page, hdr);
        var available = freeEnd - freeStart - 2; // reserve for new pointer
        return available < 0 ? 0 : available;
    }

    /// <summary>Gets contiguous free space without reserving a new pointer slot.</summary>
    public static int FreeSpaceWithoutReservation(Page page, int headerOffset = -1)
    {
        int hdr = Resolve(headerOffset);
        var freeStart = GetFreeStart(page, hdr);
        var freeEnd = GetFreeEnd(page, hdr);
        var available = freeEnd - freeStart;
        return available < 0 ? 0 : available;
    }

    /// <summary>
    /// Inserts a cell's raw bytes at <paramref name="index"/>. Returns true on success, false if insufficient space.
    /// </summary>
    public static bool InsertCell(Page page, int index, ReadOnlySpan<byte> cellBytes, int headerOffset = -1)
    {
        if (page is null) throw new ArgumentNullException(nameof(page));
        int hdr = Resolve(headerOffset);
        var count = GetCellCount(page, hdr);
        if (index < 0 || index > count) throw new ArgumentOutOfRangeException(nameof(index));
        if (cellBytes.Length == 0) throw new ArgumentException("cell must not be empty", nameof(cellBytes));

        int needed = cellBytes.Length + 2;
        if (FreeSpaceWithoutReservation(page, hdr) < needed)
            return false;

        int newFreeEnd = GetFreeEnd(page, hdr) - cellBytes.Length;
        int requiredFreeStart = CellPointerOffset(count + 1, hdr);
        if (newFreeEnd < requiredFreeStart)
            return false;

        cellBytes.CopyTo(page.Buffer.AsSpan(newFreeEnd));
        for (int i = count; i > index; i--)
            SetCellPointer(page, i, GetCellPointer(page, i - 1, hdr), hdr);
        SetCellPointer(page, index, (ushort)newFreeEnd, hdr);
        SetCellCount(page, (ushort)(count + 1), hdr);
        SetFreeEnd(page, (ushort)newFreeEnd, hdr);
        SetFreeStart(page, (ushort)CellPointerOffset(count + 1, hdr), hdr);
        page.IsDirty = true;
        return true;
    }

    /// <summary>
    /// Removes a cell pointer at <paramref name="index"/>. Cell bytes become garbage until defragmentation.
    /// </summary>
    public static void RemoveCell(Page page, int index, int headerOffset = -1)
    {
        int hdr = Resolve(headerOffset);
        var count = GetCellCount(page, hdr);
        if (index < 0 || index >= count) throw new ArgumentOutOfRangeException(nameof(index));
        for (int i = index; i < count - 1; i++)
            SetCellPointer(page, i, GetCellPointer(page, i + 1, hdr), hdr);
        SetCellCount(page, (ushort)(count - 1), hdr);
        SetFreeStart(page, (ushort)CellPointerOffset(count - 1, hdr), hdr);
        page.IsDirty = true;
    }

    /// <summary>
    /// Replaces a cell by remove+insert at the same logical index. Returns true on success.
    /// On failure the page is defragmented and insertion retried; throws if still insufficient space.
    /// </summary>
    public static bool ReplaceCell(Page page, int index, ReadOnlySpan<byte> cellBytes, Func<ReadOnlySpan<byte>, int> cellLength, int headerOffset = -1)
    {
        int hdr = Resolve(headerOffset);
        var count = GetCellCount(page, hdr);
        if (index < 0 || index >= count) throw new ArgumentOutOfRangeException(nameof(index));
        RemoveCell(page, index, hdr);
        if (InsertCell(page, index, cellBytes, hdr))
            return true;
        Defragment(page, cellLength, hdr);
        if (InsertCell(page, index, cellBytes, hdr))
            return true;
        throw DbException.Corrupt($"failed to replace cell on page {page.PageId}; page needs split");
    }

    /// <summary>
    /// Compacts the page by rebuilding cell content contiguously at the end of the page.
    /// </summary>
    public static void Defragment(Page page, Func<ReadOnlySpan<byte>, int> cellLength, int headerOffset = -1)
    {
        if (page is null) throw new ArgumentNullException(nameof(page));
        if (cellLength is null) throw new ArgumentNullException(nameof(cellLength));
        int hdr = Resolve(headerOffset);

        var count = GetCellCount(page, hdr);
        if (count == 0)
        {
            Initialize(page, hdr);
            return;
        }

        var cells = new byte[count][];
        for (int i = 0; i < count; i++)
        {
            var ptr = GetCellPointer(page, i, hdr);
            if (ptr < hdr + SlottedHeaderSize || ptr >= page.PageSize)
                throw DbException.Corrupt($"invalid cell pointer {ptr} on page {page.PageId} index {i}");
            var raw = page.Buffer.AsSpan(ptr, page.PageSize - ptr);
            int len = cellLength(raw);
            if (len <= 0 || len > raw.Length)
                throw DbException.Corrupt($"invalid cell length {len} on page {page.PageId} index {i}");
            cells[i] = raw.Slice(0, len).ToArray();
        }

        int end = page.PageSize;
        for (int i = count - 1; i >= 0; i--)
        {
            end -= cells[i].Length;
            if (end < CellPointerOffset(count, hdr))
                throw DbException.Corrupt($"defragmentation overflow on page {page.PageId}");
            cells[i].CopyTo(page.Buffer.AsSpan(end));
            SetCellPointer(page, i, (ushort)end, hdr);
        }

        SetFreeEnd(page, (ushort)end, hdr);
        SetFreeStart(page, (ushort)CellPointerOffset(count, hdr), hdr);
        page.IsDirty = true;
    }

    /// <summary>Returns the live bytes occupied by a cell at <paramref name="index"/>.</summary>
    public static ReadOnlySpan<byte> GetCellSpan(Page page, int index, Func<ReadOnlySpan<byte>, int> cellLength, int headerOffset = -1)
    {
        int hdr = Resolve(headerOffset);
        var ptr = GetCellPointer(page, index, hdr);
        var raw = page.Buffer.AsSpan(ptr, page.PageSize - ptr);
        int len = cellLength(raw);
        if (len < 0 || len > raw.Length)
            throw DbException.Corrupt($"invalid cell length {len} on page {page.PageId} index {index}");
        return raw.Slice(0, len);
    }

    /// <summary>Enumerates cell pointers in order.</summary>
    public static IEnumerable<(int Index, ushort Offset)> EnumerateCells(Page page, int headerOffset = -1)
    {
        int hdr = Resolve(headerOffset);
        var count = GetCellCount(page, hdr);
        for (int i = 0; i < count; i++)
            yield return (i, GetCellPointer(page, i, hdr));
    }

    /// <summary>Binary search over cells. <paramref name="compare"/> receives a cell index and returns negative if target &lt; cell[i].</summary>
    public static int FindCellIndex(Page page, Func<int, int> compare, int headerOffset = -1)
    {
        if (compare is null) throw new ArgumentNullException(nameof(compare));
        int hdr = Resolve(headerOffset);
        int lo = 0;
        int hi = GetCellCount(page, hdr) - 1;
        while (lo <= hi)
        {
            int mid = lo + ((hi - lo) >> 1);
            int cmp = compare(mid);
            if (cmp == 0) return mid;
            if (cmp < 0) hi = mid - 1;
            else lo = mid + 1;
        }
        return ~lo; // insertion point
    }

    /// <summary>Validates slotted page invariants; returns null if ok or an error message.</summary>
    public static string? Validate(Page page, Func<ReadOnlySpan<byte>, int>? cellLength = null, int headerOffset = -1)
    {
        try
        {
            int hdr = Resolve(headerOffset);
            var count = GetCellCount(page, hdr);
            var freeStart = GetFreeStart(page, hdr);
            var freeEnd = GetFreeEnd(page, hdr);
            int expectedFreeStart = CellPointerOffset(count, hdr);
            if (freeStart < expectedFreeStart) return $"freeStart {freeStart} < expected {expectedFreeStart}";
            if (freeEnd > page.PageSize) return $"freeEnd {freeEnd} > pageSize {page.PageSize}";
            if (freeStart > freeEnd) return $"freeStart {freeStart} > freeEnd {freeEnd}";
            for (int i = 0; i < count; i++)
            {
                var ptr = GetCellPointer(page, i, hdr);
                if (ptr < hdr + SlottedHeaderSize || ptr >= page.PageSize)
                    return $"cell {i} pointer {ptr} outside valid range [{hdr + SlottedHeaderSize},{page.PageSize})";
                if (ptr < freeEnd)
                    return $"cell {i} pointer {ptr} overlaps free gap (freeEnd={freeEnd})";
                if (cellLength != null)
                {
                    var raw = page.Buffer.AsSpan(ptr, page.PageSize - ptr);
                    int len = cellLength(raw);
                    if (len <= 0 || ptr + len > page.PageSize)
                        return $"cell {i} has invalid length {len}";
                }
            }
            return null;
        }
        catch (Exception ex)
        {
            return ex.Message;
        }
    }

    private static int Resolve(int headerOffset) =>
        headerOffset < 0 ? SlottedHeaderOffset : headerOffset;

    private static void EnsureSlottedRegion(Page page, int headerOffset)
    {
        if (page is null) throw new ArgumentNullException(nameof(page));
        if (headerOffset < PageConstants.PageHeaderSize)
            throw DbException.Corrupt($"slotted header offset {headerOffset} overlaps page header on page {page.PageId}");
        if (page.PageSize < headerOffset + SlottedHeaderSize)
            throw DbException.Corrupt($"page {page.PageId} too small for slotted header at {headerOffset}");
    }
}
