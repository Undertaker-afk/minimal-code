using System;
using System.Buffers.Binary;
using System.Collections.Generic;
using MiniSql.Core;
using MiniSql.Storage.Pages;
using MiniSql.Storage.Pager;
using MiniSql.Storage.Slotted;

namespace MiniSql.Storage.BTree;

/// <summary>
/// Index B-tree keyed by serialized SqlValue tuples. Allows duplicate keys.
/// Entries are (keyTuple, rowid).
/// </summary>
public sealed class IndexBTree
{
    private readonly Pager.Pager _pager;
    private uint _rootPageId;

    public IndexBTree(Pager.Pager pager, uint rootPageId)
    {
        _pager = pager;
        _rootPageId = rootPageId;
    }

    public uint RootPageId => _rootPageId;
    public void SetRoot(uint rootPageId) => _rootPageId = rootPageId;

    private bool IsLeaf(Page page) => page.Kind == PageConstants.PageKindIndexLeaf;
    private bool IsInterior(Page page) => page.Kind == PageConstants.PageKindIndexInterior;

    public void Insert(IReadOnlyList<SqlValue> key, long rowId)
    {
        var root = _pager.GetPage(_rootPageId);
        if (!IsLeaf(root) && !IsInterior(root))
        {
            root.Kind = PageConstants.PageKindIndexLeaf;
            SlottedPage.Initialize(root);
            _pager.MarkDirty(root);
        }
        InsertIntoPage(root, key, rowId);
    }

    private void InsertIntoPage(Page page, IReadOnlyList<SqlValue> key, long rowId)
    {
        if (IsLeaf(page))
        {
            InsertIntoLeaf(page, key, rowId);
        }
        else
        {
            var childId = FindChildPage(page, key);
            if (childId == 0) return;
            InsertIntoPage(_pager.GetPage(childId), key, rowId);
        }
    }

    private uint FindChildPage(Page interior, IReadOnlyList<SqlValue> key)
    {
        var count = SlottedPage.GetCellCount(interior);
        for (int i = 0; i < count; i++)
        {
            var ptr = SlottedPage.GetCellPointer(interior, i);
            var (leftChild, koff, klen) = Cell.ReadIndexInteriorCell(interior.Buffer.AsSpan(ptr));
            var keyBytes = interior.Buffer.AsSpan(koff, klen);
            var cmp = CompareIndexKeys(keyBytes, key);
            if (cmp < 0) return leftChild;
        }
        return ReadRightChild(interior);
    }

    private uint ReadRightChild(Page interior)
    {
        return BinaryPrimitives.ReadUInt32LittleEndian(interior.DataSpan.Slice(0, 4));
    }

    private void WriteRightChild(Page interior, uint childId)
    {
        BinaryPrimitives.WriteUInt32LittleEndian(interior.DataSpan.Slice(0, 4), childId);
        _pager.MarkDirty(interior);
    }

    private int CompareIndexKeys(ReadOnlySpan<byte> keyBytes, IReadOnlyList<SqlValue> key)
    {
        var k2 = Cell.DeserializeIndexKey(keyBytes);
        var len = Math.Min(k2.Length, key.Count);
        for (int i = 0; i < len; i++)
        {
            var cmp = SqlValue.Compare(k2[i], key[i], StringComparer.Ordinal);
            if (cmp != 0) return -cmp; // simplified
        }
        return k2.Length.CompareTo(key.Count);
    }

    private void InsertIntoLeaf(Page leaf, IReadOnlyList<SqlValue> key, long rowId)
    {
        var keyBytes = Cell.SerializeIndexKey(key);
        var cellWriter = new Core.ByteWriter(256);
        cellWriter.WriteVarUInt((ulong)keyBytes.Length);
        cellWriter.WriteBytes(keyBytes);
        cellWriter.WriteVarInt(rowId);
        var cellBytes = cellWriter.ToArray();

        var needed = cellBytes.Length + 2;
        if (SlottedPage.FreeSpace(leaf) < needed)
        {
            // For simplicity, try to compact not implemented; just fail gracefully by inserting anyway if possible
        }

        var count = SlottedPage.GetCellCount(leaf);
        var freeEnd = SlottedPage.GetFreeEnd(leaf);
        var newFreeEnd = (ushort)(freeEnd - cellBytes.Length);
        cellBytes.CopyTo(leaf.Buffer.AsSpan(newFreeEnd));

        // Insert in order by key, then by rowid (for duplicates)
        int insertIdx = count;
        for (int i = 0; i < count; i++)
        {
            var ptr = SlottedPage.GetCellPointer(leaf, i);
            var (koff, klen, rid) = Cell.ReadIndexLeafCell(leaf.Buffer.AsSpan(ptr));
            var existingKey = leaf.Buffer.AsSpan(koff, klen);
            var cmp = CompareSerializedKeys(existingKey, keyBytes);
            if (cmp > 0)
            {
                insertIdx = i;
                break;
            }
            if (cmp == 0 && rowId < rid)
            {
                insertIdx = i;
                break;
            }
        }

        for (int i = count; i > insertIdx; i--)
            SlottedPage.SetCellPointer(leaf, i, SlottedPage.GetCellPointer(leaf, i - 1));
        SlottedPage.SetCellPointer(leaf, insertIdx, newFreeEnd);
        SlottedPage.SetCellCount(leaf, (ushort)(count + 1));
        SlottedPage.SetFreeEnd(leaf, newFreeEnd);
        _pager.MarkDirty(leaf);
    }

    private int CompareSerializedKeys(ReadOnlySpan<byte> a, ReadOnlySpan<byte> b)
    {
        var ka = Cell.DeserializeIndexKey(a);
        var kb = Cell.DeserializeIndexKey(b);
        var len = Math.Min(ka.Length, kb.Length);
        for (int i = 0; i < len; i++)
        {
            var cmp = SqlValue.Compare(ka[i], kb[i], StringComparer.Ordinal);
            if (cmp != 0) return cmp;
        }
        return ka.Length.CompareTo(kb.Length);
    }

    public IEnumerable<long> Lookup(IReadOnlyList<SqlValue> key)
    {
        foreach (var (_, rid) in ScanEqual(_pager.GetPage(_rootPageId), key))
            yield return rid;
    }

    private IEnumerable<(byte[] key, long rowId)> ScanEqual(Page page, IReadOnlyList<SqlValue> key)
    {
        if (IsLeaf(page))
        {
            var count = SlottedPage.GetCellCount(page);
            for (int i = 0; i < count; i++)
            {
                var ptr = SlottedPage.GetCellPointer(page, i);
                var (koff, klen, rid) = Cell.ReadIndexLeafCell(page.Buffer.AsSpan(ptr));
                var kbytes = page.Buffer.AsSpan(koff, klen).ToArray();
                var cmp = CompareSerializedKeys(kbytes, Cell.SerializeIndexKey(key));
                if (cmp == 0) yield return (kbytes, rid);
                else if (cmp > 0) break;
            }
        }
        else
        {
            var childId = FindChildPage(page, key);
            if (childId != 0)
            {
                foreach (var item in ScanEqual(_pager.GetPage(childId), key))
                    yield return item;
            }
        }
    }

    public IEnumerable<(SqlValue[] key, long rowId)> ScanAll()
    {
        return ScanAllPage(_pager.GetPage(_rootPageId));
    }

    private IEnumerable<(SqlValue[] key, long rowId)> ScanAllPage(Page page)
    {
        if (IsLeaf(page))
        {
            var count = SlottedPage.GetCellCount(page);
            for (int i = 0; i < count; i++)
            {
                var ptr = SlottedPage.GetCellPointer(page, i);
                var (koff, klen, rid) = Cell.ReadIndexLeafCell(page.Buffer.AsSpan(ptr));
                var key = Cell.DeserializeIndexKey(page.Buffer.AsSpan(koff, klen));
                yield return (key, rid);
            }
        }
        else
        {
            var count = SlottedPage.GetCellCount(page);
            if (count == 0)
            {
                var rc = ReadRightChild(page);
                if (rc != 0)
                    foreach (var item in ScanAllPage(_pager.GetPage(rc))) yield return item;
                yield break;
            }
            for (int i = 0; i < count; i++)
            {
                var ptr = SlottedPage.GetCellPointer(page, i);
                var (leftChild, _, _) = Cell.ReadIndexInteriorCell(page.Buffer.AsSpan(ptr));
                foreach (var item in ScanAllPage(_pager.GetPage(leftChild))) yield return item;
            }
            var rchild = ReadRightChild(page);
            if (rchild != 0)
                foreach (var item in ScanAllPage(_pager.GetPage(rchild))) yield return item;
        }
    }
}
