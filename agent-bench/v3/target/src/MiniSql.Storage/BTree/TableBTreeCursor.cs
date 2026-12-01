using System;
using System.Collections;
using System.Collections.Generic;
using MiniSql.Storage.Pages;
using MiniSql.Storage.Slotted;

namespace MiniSql.Storage.BTree;

/// <summary>
/// Forward/backward cursor over a table B+tree. The cursor snapshots positions as (pageId, cellIndex)
/// and is invalidated by structural modifications; callers should treat it as best-effort for read scans.
/// </summary>
public sealed class TableBTreeCursor : IEnumerable<(long RowId, byte[] Payload)>
{
    private readonly Pager.Pager _pager;
    private readonly Func<uint> _rootAccessor;
    private readonly long? _startRowId;
    private readonly long? _endRowId;
    private readonly bool _inclusiveStart;
    private readonly bool _inclusiveEnd;

    /// <summary>Creates a cursor over a table B-tree.</summary>
    public TableBTreeCursor(
        Pager.Pager pager,
        Func<uint> rootAccessor,
        long? startRowId = null,
        long? endRowId = null,
        bool inclusiveStart = true,
        bool inclusiveEnd = true)
    {
        _pager = pager ?? throw new ArgumentNullException(nameof(pager));
        _rootAccessor = rootAccessor ?? throw new ArgumentNullException(nameof(rootAccessor));
        _startRowId = startRowId;
        _endRowId = endRowId;
        _inclusiveStart = inclusiveStart;
        _inclusiveEnd = inclusiveEnd;
    }

    /// <summary>Enumerates records in forward rowid order.</summary>
    public IEnumerator<(long RowId, byte[] Payload)> GetEnumerator()
    {
        foreach (var item in ScanForward())
            yield return item;
    }

    IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();

    /// <summary>Enumerates records in forward rowid order.</summary>
    public IEnumerable<(long RowId, byte[] Payload)> ScanForward()
    {
        var root = _pager.GetPage(_rootAccessor());
        foreach (var item in ScanForwardPage(root))
            yield return item;
    }

    /// <summary>Enumerates records in reverse rowid order.</summary>
    public IEnumerable<(long RowId, byte[] Payload)> ScanBackward()
    {
        var root = _pager.GetPage(_rootAccessor());
        var list = new List<(long RowId, byte[] Payload)>();
        foreach (var item in ScanForwardPage(root))
            list.Add(item);
        for (int i = list.Count - 1; i >= 0; i--)
            yield return list[i];
    }

    private IEnumerable<(long RowId, byte[] Payload)> ScanForwardPage(Page page)
    {
        if (page.Kind == PageConstants.PageKindTableLeaf)
        {
            var count = SlottedPage.GetCellCount(page);
            for (int i = 0; i < count; i++)
            {
                var ptr = SlottedPage.GetCellPointer(page, i);
                var (rid, poff, plen) = Cell.ReadTableLeafCell(page.Buffer.AsSpan(ptr));
                if (_startRowId.HasValue)
                {
                    if (_inclusiveStart ? rid < _startRowId.Value : rid <= _startRowId.Value)
                        continue;
                }
                if (_endRowId.HasValue)
                {
                    if (_inclusiveEnd ? rid > _endRowId.Value : rid >= _endRowId.Value)
                        yield break;
                }
                yield return (rid, page.Buffer.AsSpan(ptr + poff, plen).ToArray());
            }
            yield break;
        }

        if (page.Kind != PageConstants.PageKindTableInterior)
            yield break;

        var cellCount = SlottedPage.GetCellCount(page);
        if (cellCount == 0)
        {
            var rc = ReadRightChild(page);
            if (rc != 0)
            {
                foreach (var item in ScanForwardPage(_pager.GetPage(rc)))
                    yield return item;
            }
            yield break;
        }

        for (int i = 0; i < cellCount; i++)
        {
            var ptr = SlottedPage.GetCellPointer(page, i);
            var (leftChild, key) = Cell.ReadTableInteriorCell(page.Buffer.AsSpan(ptr));
            if (_endRowId.HasValue && key > _endRowId.Value + (_inclusiveEnd ? 0 : -1))
            {
                // Still may need to descend left if range starts below key.
            }
            if (leftChild != 0)
            {
                // Prune: if max in left subtree is below start, skip. We don't know max; cheap bound uses key.
                if (!_startRowId.HasValue || key > _startRowId.Value - (_inclusiveStart ? 1 : 0))
                {
                    foreach (var item in ScanForwardPage(_pager.GetPage(leftChild)))
                        yield return item;
                }
            }
        }

        var rightChild = ReadRightChild(page);
        if (rightChild != 0)
        {
            foreach (var item in ScanForwardPage(_pager.GetPage(rightChild)))
                yield return item;
        }
    }

    private static uint ReadRightChild(Page interior)
    {
        return System.Buffers.Binary.BinaryPrimitives.ReadUInt32LittleEndian(interior.DataSpan.Slice(0, 4));
    }
}
