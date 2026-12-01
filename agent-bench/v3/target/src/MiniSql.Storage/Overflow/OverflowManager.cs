using System;
using System.Buffers.Binary;
using System.Collections.Generic;
using MiniSql.Storage.Pages;
using MiniSql.Storage.Pager;

namespace MiniSql.Storage.Overflow;

/// <summary>
/// Manages overflow pages for large payloads.
/// </summary>
public sealed class OverflowManager
{
    private readonly Pager.Pager _pager;

    public OverflowManager(Pager.Pager pager)
    {
        _pager = pager;
    }

    /// <summary>
    /// Writes data to overflow pages and returns the chain head page id.
    /// </summary>
    public uint WriteOverflow(ReadOnlySpan<byte> data)
    {
        if (data.Length == 0) return 0;
        var maxChunk = _pager.PageSize - PageConstants.PageHeaderSize - 4; // 4 bytes for next pointer
        uint firstPageId = 0;
        uint prevPageId = 0;

        int offset = 0;
        while (offset < data.Length)
        {
            var page = _pager.AllocatePage(PageConstants.PageKindOverflow);
            if (firstPageId == 0) firstPageId = page.PageId;
            var chunkLen = Math.Min(maxChunk, data.Length - offset);
            data.Slice(offset, chunkLen).CopyTo(page.DataSpan.Slice(0, chunkLen));
            // Write next pointer (0 if none)
            var nextOffset = chunkLen;
            BinaryPrimitives.WriteUInt32LittleEndian(page.DataSpan.Slice(nextOffset, 4), 0);
            page.IsDirty = true;
            _pager.MarkDirty(page);

            if (prevPageId != 0)
            {
                var prevPage = _pager.GetPage(prevPageId);
                var prevMaxChunk = _pager.PageSize - PageConstants.PageHeaderSize - 4;
                // Overwrite next pointer
                BinaryPrimitives.WriteUInt32LittleEndian(prevPage.DataSpan.Slice(prevMaxChunk, 4), page.PageId);
                prevPage.IsDirty = true;
                _pager.MarkDirty(prevPage);
            }
            prevPageId = page.PageId;
            offset += chunkLen;
        }

        return firstPageId;
    }

    /// <summary>
    /// Reads all data from an overflow chain starting at headPageId.
    /// </summary>
    public byte[] ReadOverflow(uint headPageId, int length)
    {
        if (headPageId == 0 || length <= 0) return Array.Empty<byte>();
        var result = new List<byte>(length);
        var current = headPageId;
        var maxChunk = _pager.PageSize - PageConstants.PageHeaderSize - 4;

        while (current != 0 && result.Count < length)
        {
            var page = _pager.GetPage(current);
            var toRead = Math.Min(maxChunk, length - result.Count);
            result.AddRange(page.DataSpan.Slice(0, toRead).ToArray());
            var next = BinaryPrimitives.ReadUInt32LittleEndian(page.DataSpan.Slice(maxChunk, 4));
            current = next;
        }

        return result.ToArray();
    }

    /// <summary>
    /// Frees all pages in an overflow chain.
    /// </summary>
    public void FreeOverflow(uint headPageId)
    {
        var current = headPageId;
        var maxChunk = _pager.PageSize - PageConstants.PageHeaderSize - 4;
        while (current != 0)
        {
            var page = _pager.GetPage(current);
            var next = BinaryPrimitives.ReadUInt32LittleEndian(page.DataSpan.Slice(maxChunk, 4));
            _pager.FreePage(current);
            current = next;
        }
    }
}
