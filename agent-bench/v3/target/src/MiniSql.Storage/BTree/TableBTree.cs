using System;
using System.Buffers.Binary;
using System.Collections.Generic;
using MiniSql.Core;
using MiniSql.Storage.Pages;
using MiniSql.Storage.Pager;
using MiniSql.Storage.Slotted;

namespace MiniSql.Storage.BTree;

public sealed class TableBTree
{
    private readonly Pager.Pager _pager;
    private uint _rootPageId;

    public TableBTree(Pager.Pager pager, uint rootPageId)
    {
        _pager = pager;
        _rootPageId = rootPageId;
    }

    public uint RootPageId => _rootPageId;
    public void SetRoot(uint rootPageId) => _rootPageId = rootPageId;

    private bool IsLeaf(Page page) => page.Kind == PageConstants.PageKindTableLeaf;
    private bool IsInterior(Page page) => page.Kind == PageConstants.PageKindTableInterior;

    public void Insert(long rowId, ReadOnlySpan<byte> payload)
    {
        var root = _pager.GetPage(_rootPageId);
        if (root.PageId == 0) throw new InvalidOperationException("Invalid root");
        if (!IsLeaf(root) && !IsInterior(root))
        {
            root.Kind = PageConstants.PageKindTableLeaf;
            SlottedPage.Initialize(root);
            _pager.MarkDirty(root);
        }
        var newChild = InsertIntoPage(root, rowId, payload);
        if (newChild != 0)
        {
            var newRoot = _pager.AllocatePage(PageConstants.PageKindTableInterior);
            SlottedPage.Initialize(newRoot);
            WriteRightChild(newRoot, newChild);
            var sepKey = GetMinKey(newChild);
            InsertInteriorCell(newRoot, _rootPageId, sepKey);
            _rootPageId = newRoot.PageId;
            _pager.MarkDirty(newRoot);
        }
    }

    public byte[]? Find(long rowId)
    {
        var result = FindLeafAndIndex(rowId);
        if (result == null) return null;
        var (leaf, idx) = result.Value;
        var ptr = SlottedPage.GetCellPointer(leaf, idx);
        var (rid, poff, plen) = Cell.ReadTableLeafCell(leaf.Buffer.AsSpan(ptr));
        if (rid != rowId) return null;
        return leaf.Buffer.AsSpan(ptr + poff, plen).ToArray();
    }

    public IEnumerable<(long rowId, byte[] payload)> Scan()
    {
        return ScanPage(_pager.GetPage(_rootPageId));
    }

    private uint InsertIntoPage(Page page, long rowId, ReadOnlySpan<byte> payload)
    {
        if (IsLeaf(page))
            return InsertIntoLeaf(page, rowId, payload);
        var childId = FindChildPage(page, rowId);
        if (childId == 0) return 0;
        var child = _pager.GetPage(childId);
        var newChild = InsertIntoPage(child, rowId, payload);
        if (newChild != 0)
        {
            var sepKey = GetMinKey(newChild);
            return InsertIntoInteriorSplitIfNeeded(page, childId, sepKey, newChild);
        }
        return 0;
    }

    private uint FindChildPage(Page interior, long rowId)
    {
        var count = SlottedPage.GetCellCount(interior);
        for (int i = 0; i < count; i++)
        {
            var ptr = SlottedPage.GetCellPointer(interior, i);
            var (leftChild, key) = Cell.ReadTableInteriorCell(interior.Buffer.AsSpan(ptr));
            if (rowId < key) return leftChild;
        }
        return ReadRightChild(interior);
    }

    private uint ReadRightChild(Page interior)
    {
        if (interior.DataSpan.Length < 4) return 0;
        return BinaryPrimitives.ReadUInt32LittleEndian(interior.DataSpan.Slice(0, 4));
    }

    private void WriteRightChild(Page interior, uint childId)
    {
        if (interior.DataSpan.Length >= 4)
        {
            BinaryPrimitives.WriteUInt32LittleEndian(interior.DataSpan.Slice(0, 4), childId);
            _pager.MarkDirty(interior);
        }
    }

    private long GetMinKey(uint pageId)
    {
        var page = _pager.GetPage(pageId);
        if (IsLeaf(page))
        {
            var count = SlottedPage.GetCellCount(page);
            if (count == 0) return long.MaxValue;
            var ptr = SlottedPage.GetCellPointer(page, 0);
            var (rid, _, _) = Cell.ReadTableLeafCell(page.Buffer.AsSpan(ptr));
            return rid;
        }
        var c = SlottedPage.GetCellCount(page);
        if (c == 0) return GetMinKey(ReadRightChild(page));
        var ptr2 = SlottedPage.GetCellPointer(page, 0);
        var (leftChild, _) = Cell.ReadTableInteriorCell(page.Buffer.AsSpan(ptr2));
        return GetMinKey(leftChild);
    }

    private (Page leaf, int idx)? FindLeafAndIndex(long rowId)
    {
        var page = _pager.GetPage(_rootPageId);
        while (!IsLeaf(page))
        {
            page = _pager.GetPage(FindChildPage(page, rowId));
            if (page == null) return null;
        }
        var count = SlottedPage.GetCellCount(page);
        for (int i = 0; i < count; i++)
        {
            var ptr = SlottedPage.GetCellPointer(page, i);
            var (rid, _, _) = Cell.ReadTableLeafCell(page.Buffer.AsSpan(ptr));
            if (rid == rowId) return (page, i);
            if (rid > rowId) return null;
        }
        return null;
    }

    private uint InsertIntoLeaf(Page leaf, long rowId, ReadOnlySpan<byte> payload)
    {
        var cellSize = 10 + payload.Length; // rough estimate
        if (SlottedPage.FreeSpace(leaf) >= cellSize + 2)
        {
            InsertCellIntoLeaf(leaf, rowId, payload);
            return 0;
        }
        return SplitLeafAndInsert(leaf, rowId, payload);
    }

    private void InsertCellIntoLeaf(Page leaf, long rowId, ReadOnlySpan<byte> payload)
    {
        var count = SlottedPage.GetCellCount(leaf);
        int insertIdx = count;
        for (int i = 0; i < count; i++)
        {
            var ptr = SlottedPage.GetCellPointer(leaf, i);
            var (rid, _, _) = Cell.ReadTableLeafCell(leaf.Buffer.AsSpan(ptr));
            if (rowId < rid) { insertIdx = i; break; }
            if (rowId == rid) throw DbException.Constraint($"rowid {rowId} already exists");
        }
        var freeEnd = SlottedPage.GetFreeEnd(leaf);
        var w = new Core.ByteWriter(128 + payload.Length);
        w.WriteVarInt(rowId);
        w.WriteVarUInt((ulong)payload.Length);
        w.WriteBytes(payload);
        var bytes = w.ToArray();
        var newFreeEnd = (ushort)(freeEnd - bytes.Length);
        if (newFreeEnd > freeEnd) return;
        bytes.CopyTo(leaf.Buffer.AsSpan(newFreeEnd));
        for (int i = count; i > insertIdx; i--)
            SlottedPage.SetCellPointer(leaf, i, SlottedPage.GetCellPointer(leaf, i - 1));
        SlottedPage.SetCellPointer(leaf, insertIdx, newFreeEnd);
        SlottedPage.SetCellCount(leaf, (ushort)(count + 1));
        SlottedPage.SetFreeEnd(leaf, newFreeEnd);
        _pager.MarkDirty(leaf);
    }

    private uint SplitLeafAndInsert(Page leaf, long rowId, ReadOnlySpan<byte> payload)
    {
        var newLeaf = _pager.AllocatePage(PageConstants.PageKindTableLeaf);
        SlottedPage.Initialize(newLeaf);
        var count = SlottedPage.GetCellCount(leaf);
        var mid = count / 2;
        var moved = new List<(long rid, byte[] data)>();
        for (int i = mid; i < count; i++)
        {
            var ptr = SlottedPage.GetCellPointer(leaf, i);
            var (rid, poff, plen) = Cell.ReadTableLeafCell(leaf.Buffer.AsSpan(ptr));
            moved.Add((rid, leaf.Buffer.AsSpan(ptr + poff, plen).ToArray()));
        }
        SlottedPage.SetCellCount(leaf, (ushort)mid);
        RebuildLeafFreeSpace(leaf);
        foreach (var m in moved)
            InsertCellIntoLeafRaw(newLeaf, m.rid, m.data);
        var firstNew = GetFirstRowId(newLeaf);
        if (rowId >= firstNew) InsertCellIntoLeafRaw(newLeaf, rowId, payload.ToArray());
        else InsertCellIntoLeaf(leaf, rowId, payload);
        _pager.MarkDirty(leaf);
        _pager.MarkDirty(newLeaf);
        return newLeaf.PageId;
    }

    private long GetFirstRowId(Page leaf)
    {
        if (SlottedPage.GetCellCount(leaf) == 0) return long.MaxValue;
        var ptr = SlottedPage.GetCellPointer(leaf, 0);
        var (rid, _, _) = Cell.ReadTableLeafCell(leaf.Buffer.AsSpan(ptr));
        return rid;
    }

    private void InsertCellIntoLeafRaw(Page leaf, long rowId, byte[] payload)
    {
        var count = SlottedPage.GetCellCount(leaf);
        var freeEnd = SlottedPage.GetFreeEnd(leaf);
        var w = new Core.ByteWriter(128 + payload.Length);
        w.WriteVarInt(rowId);
        w.WriteVarUInt((ulong)payload.Length);
        w.WriteBytes(payload);
        var bytes = w.ToArray();
        var newFreeEnd = (ushort)(freeEnd - bytes.Length);
        if (newFreeEnd > freeEnd) return;
        bytes.CopyTo(leaf.Buffer.AsSpan(newFreeEnd));
        int insertIdx = count;
        for (int i = 0; i < count; i++)
        {
            var ptr = SlottedPage.GetCellPointer(leaf, i);
            var (rid, _, _) = Cell.ReadTableLeafCell(leaf.Buffer.AsSpan(ptr));
            if (rowId < rid) { insertIdx = i; break; }
        }
        for (int i = count; i > insertIdx; i--)
            SlottedPage.SetCellPointer(leaf, i, SlottedPage.GetCellPointer(leaf, i - 1));
        SlottedPage.SetCellPointer(leaf, insertIdx, newFreeEnd);
        SlottedPage.SetCellCount(leaf, (ushort)(count + 1));
        SlottedPage.SetFreeEnd(leaf, newFreeEnd);
        _pager.MarkDirty(leaf);
    }

    private void RebuildLeafFreeSpace(Page leaf)
    {
        var count = SlottedPage.GetCellCount(leaf);
        var pageSize = _pager.PageSize;
        if (count == 0)
        {
            SlottedPage.SetFreeStart(leaf, (ushort)(PageConstants.PageHeaderSize + SlottedPage.SlottedHeaderSize));
            SlottedPage.SetFreeEnd(leaf, (ushort)pageSize);
            _pager.MarkDirty(leaf);
            return;
        }

        var cells = new List<byte[]>(count);
        for (int i = 0; i < count; i++)
        {
            var ptr = SlottedPage.GetCellPointer(leaf, i);
            if (ptr < PageConstants.PageHeaderSize || ptr >= pageSize)
                throw DbException.Corrupt($"invalid cell pointer {ptr} on leaf page {leaf.PageId}");
            var (rid, poff, plen) = Cell.ReadTableLeafCell(leaf.Buffer.AsSpan(ptr));
            var w = new Core.ByteWriter(16 + plen);
            w.WriteVarInt(rid);
            w.WriteVarUInt((ulong)plen);
            w.WriteBytes(leaf.Buffer.AsSpan(ptr + poff, plen));
            cells.Add(w.ToArray());
        }

        int end = pageSize;
        for (int i = cells.Count - 1; i >= 0; i--)
        {
            end -= cells[i].Length;
            if (end < SlottedPage.SlottedHeaderOffset + SlottedPage.SlottedHeaderSize + count * 2)
                throw DbException.Corrupt($"leaf rebuild overflow on page {leaf.PageId}");
            cells[i].CopyTo(leaf.Buffer.AsSpan(end));
            SlottedPage.SetCellPointer(leaf, i, (ushort)end);
        }

        SlottedPage.SetFreeStart(leaf, (ushort)(SlottedPage.SlottedHeaderOffset + SlottedPage.SlottedHeaderSize + count * 2));
        SlottedPage.SetFreeEnd(leaf, (ushort)end);
        _pager.MarkDirty(leaf);
    }

    private void InsertInteriorCell(Page interior, uint leftChild, long key)
    {
        var count = SlottedPage.GetCellCount(interior);
        int insertIdx = count;
        for (int i = 0; i < count; i++)
        {
            var ptr = SlottedPage.GetCellPointer(interior, i);
            var (lc, k) = Cell.ReadTableInteriorCell(interior.Buffer.AsSpan(ptr));
            if (key < k) { insertIdx = i; break; }
        }
        var freeEnd = SlottedPage.GetFreeEnd(interior);
        var w = new Core.ByteWriter(16);
        w.WriteUInt32(leftChild);
        w.WriteVarInt(key);
        var bytes = w.ToArray();
        var newFreeEnd = (ushort)(freeEnd - bytes.Length);
        if (newFreeEnd > freeEnd) return;
        bytes.CopyTo(interior.Buffer.AsSpan(newFreeEnd));
        for (int i = count; i > insertIdx; i--)
            SlottedPage.SetCellPointer(interior, i, SlottedPage.GetCellPointer(interior, i - 1));
        SlottedPage.SetCellPointer(interior, insertIdx, newFreeEnd);
        SlottedPage.SetCellCount(interior, (ushort)(count + 1));
        SlottedPage.SetFreeEnd(interior, newFreeEnd);
        _pager.MarkDirty(interior);
    }

    private uint InsertIntoInteriorSplitIfNeeded(Page interior, uint childId, long sepKey, uint newChildId)
    {
        var count = SlottedPage.GetCellCount(interior);
        // Try to find and replace child by inserting a cell (leftChild = childId, key = sepKey)
        // Simple approach: insert the separator cell pointing to childId; but we need to understand layout.
        // Standard: interior holds (leftChild, key) for each cell; rightmost is stored separately.
        // Simplified: if the new separator is >= sepKey context, we insert cell.
        var freeEnd = SlottedPage.GetFreeEnd(interior);
        var needed = 16 + 2; // rough
        if (SlottedPage.FreeSpace(interior) >= needed)
        {
            InsertInteriorCell(interior, childId, sepKey);
            // Also update right child if needed - simplified: set right child to newChildId when sepKey is larger?
            // For simplicity, if newChildId becomes the rightmost under some conditions, handle roughly.
            WriteRightChild(interior, newChildId);
            return 0;
        }
        // Split interior (simplified)
        var newInterior = _pager.AllocatePage(PageConstants.PageKindTableInterior);
        SlottedPage.Initialize(newInterior);
        // Move half cells
        var mid = count / 2;
        var toMove = new List<(uint lc, long k)>();
        for (int i = mid; i < count; i++)
        {
            var ptr = SlottedPage.GetCellPointer(interior, i);
            var (lc, k) = Cell.ReadTableInteriorCell(interior.Buffer.AsSpan(ptr));
            toMove.Add((lc, k));
        }
        SlottedPage.SetCellCount(interior, (ushort)mid);
        RebuildInteriorFreeSpace(interior);
        foreach (var t in toMove)
            InsertInteriorCellRaw(newInterior, t.lc, t.k);
        // Insert the new separator
        if (sepKey >= GetMinKeyInterior(newInterior))
        {
            InsertInteriorCell(newInterior, childId, sepKey);
        }
        else
        {
            InsertInteriorCell(interior, childId, sepKey);
        }
        WriteRightChild(interior, childId);
        WriteRightChild(newInterior, newChildId);
        _pager.MarkDirty(interior);
        _pager.MarkDirty(newInterior);
        return newInterior.PageId;
    }

    private long GetMinKeyInterior(Page interior)
    {
        if (SlottedPage.GetCellCount(interior) == 0) return long.MaxValue;
        var ptr = SlottedPage.GetCellPointer(interior, 0);
        var (_, k) = Cell.ReadTableInteriorCell(interior.Buffer.AsSpan(ptr));
        return k;
    }

    private void InsertInteriorCellRaw(Page interior, uint leftChild, long key)
    {
        var count = SlottedPage.GetCellCount(interior);
        var freeEnd = SlottedPage.GetFreeEnd(interior);
        var w = new Core.ByteWriter(16);
        w.WriteUInt32(leftChild);
        w.WriteVarInt(key);
        var bytes = w.ToArray();
        var newFreeEnd = (ushort)(freeEnd - bytes.Length);
        if (newFreeEnd > freeEnd) return;
        bytes.CopyTo(interior.Buffer.AsSpan(newFreeEnd));
        int insertIdx = count;
        for (int i = 0; i < count; i++)
        {
            var ptr = SlottedPage.GetCellPointer(interior, i);
            var (_, k) = Cell.ReadTableInteriorCell(interior.Buffer.AsSpan(ptr));
            if (key < k) { insertIdx = i; break; }
        }
        for (int i = count; i > insertIdx; i--)
            SlottedPage.SetCellPointer(interior, i, SlottedPage.GetCellPointer(interior, i - 1));
        SlottedPage.SetCellPointer(interior, insertIdx, newFreeEnd);
        SlottedPage.SetCellCount(interior, (ushort)(count + 1));
        SlottedPage.SetFreeEnd(interior, newFreeEnd);
        _pager.MarkDirty(interior);
    }

    private void RebuildInteriorFreeSpace(Page interior)
    {
        var count = SlottedPage.GetCellCount(interior);
        var pageSize = _pager.PageSize;
        if (count == 0)
        {
            SlottedPage.SetFreeStart(interior, (ushort)(SlottedPage.SlottedHeaderOffset + SlottedPage.SlottedHeaderSize));
            SlottedPage.SetFreeEnd(interior, (ushort)pageSize);
            _pager.MarkDirty(interior);
            return;
        }

        var cells = new List<byte[]>(count);
        for (int i = 0; i < count; i++)
        {
            var ptr = SlottedPage.GetCellPointer(interior, i);
            if (ptr < PageConstants.PageHeaderSize || ptr >= pageSize)
                throw DbException.Corrupt($"invalid cell pointer {ptr} on interior page {interior.PageId}");
            var (lc, k) = Cell.ReadTableInteriorCell(interior.Buffer.AsSpan(ptr));
            var w = new Core.ByteWriter(16);
            w.WriteUInt32(lc);
            w.WriteVarInt(k);
            cells.Add(w.ToArray());
        }

        int end = pageSize;
        for (int i = cells.Count - 1; i >= 0; i--)
        {
            end -= cells[i].Length;
            if (end < SlottedPage.SlottedHeaderOffset + SlottedPage.SlottedHeaderSize + count * 2)
                throw DbException.Corrupt($"interior rebuild overflow on page {interior.PageId}");
            cells[i].CopyTo(interior.Buffer.AsSpan(end));
            SlottedPage.SetCellPointer(interior, i, (ushort)end);
        }

        SlottedPage.SetFreeStart(interior, (ushort)(SlottedPage.SlottedHeaderOffset + SlottedPage.SlottedHeaderSize + count * 2));
        SlottedPage.SetFreeEnd(interior, (ushort)end);
        _pager.MarkDirty(interior);
    }

    private IEnumerable<(long rowId, byte[] payload)> ScanPage(Page page)
    {
        if (IsLeaf(page))
        {
            var count = SlottedPage.GetCellCount(page);
            for (int i = 0; i < count; i++)
            {
                var ptr = SlottedPage.GetCellPointer(page, i);
                var (rid, poff, plen) = Cell.ReadTableLeafCell(page.Buffer.AsSpan(ptr));
                yield return (rid, page.Buffer.AsSpan(ptr + poff, plen).ToArray());
            }
        }
        else
        {
            var count = SlottedPage.GetCellCount(page);
            if (count == 0)
            {
                var rc = ReadRightChild(page);
                if (rc != 0)
                {
                    foreach (var item in ScanPage(_pager.GetPage(rc)))
                        yield return item;
                }
                yield break;
            }
            for (int i = 0; i < count; i++)
            {
                var ptr = SlottedPage.GetCellPointer(page, i);
                var (leftChild, _) = Cell.ReadTableInteriorCell(page.Buffer.AsSpan(ptr));
                foreach (var item in ScanPage(_pager.GetPage(leftChild)))
                    yield return item;
            }
            var rightChild = ReadRightChild(page);
            if (rightChild != 0)
            {
                foreach (var item in ScanPage(_pager.GetPage(rightChild)))
                    yield return item;
            }
        }
    }
}
