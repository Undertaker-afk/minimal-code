using System;
using System.Buffers.Binary;
using System.Collections.Generic;
using System.IO;
using MiniSql.Core;
using MiniSql.Storage.Format;
using MiniSql.Storage.Pages;

namespace MiniSql.Storage.Pager;

/// <summary>
/// Pager manages reading/writing fixed-size pages to a caller-supplied stream, with page cache and free list.
/// </summary>
public sealed class Pager : IDisposable
{
    private readonly Stream _stream;
    private readonly bool _leaveOpen;
    private readonly PageCache _cache;
    private readonly object _lock = new();

    private DbHeader _header;
    private bool _disposed;

    /// <summary>Gets the page size.</summary>
    public int PageSize => _header.PageSize;

    /// <summary>Gets the header.</summary>
    public DbHeader Header => _header;

    /// <summary>Gets the total number of pages.</summary>
    public uint PageCount => _header.PageCount;

    /// <summary>
    /// Opens or creates a pager over the given stream.
    /// </summary>
    public Pager(Stream stream, bool leaveOpen = false, int? initialPageSize = null, int cacheCapacity = 1024)
    {
        _stream = stream ?? throw new ArgumentNullException(nameof(stream));
        _leaveOpen = leaveOpen;
        _cache = new PageCache(cacheCapacity);

        if (!_stream.CanRead || !_stream.CanSeek)
            throw new ArgumentException("Stream must be readable and seekable.", nameof(stream));

        _header = new DbHeader
        {
            PageSize = (ushort)(initialPageSize ?? PageConstants.DefaultPageSize),
            PageCount = 0,
            FreelistFirst = 0,
            SchemaCookie = 1,
            ReservedSpace = 0,
            BtreeKindTable = 0,
            BtreeKindIndex = 0,
        };

        if (_stream.Length == 0)
        {
            // Create new empty database with page 1 (header page).
            _header.PageCount = 1;
            WriteHeaderPage(newPage: true);
        }
        else
        {
            ReadHeader();
        }
    }

    private void ReadHeader()
    {
        if (_stream.Length < PageConstants.DefaultPageSize)
        {
            // Try to read what we can, but better to enforce min size
        }
        var ps = (int)PageConstants.DefaultPageSize;
        // Try to detect page size from file: read first 4 bytes of header body? We'll read fixed chunk
        var buf = new byte[ps];
        _stream.Seek(0, SeekOrigin.Begin);
        var read = _stream.Read(buf, 0, ps);
        if (read < PageConstants.MinPageSize)
            throw DbException.Corrupt("database file too small to contain a header");

        var page = new Page(1, buf);
        if (!page.VerifyChecksum())
        {
            // Try with different page size detection if needed; for simplicity assume default
            throw DbException.Corrupt("invalid page 1 checksum");
        }
        if (page.Kind != PageConstants.PageKindHeader)
            throw DbException.Corrupt("page 1 is not a header page");

        _header = DbHeader.FromPage(page);
        if (_header.PageSize == 0)
            _header.PageSize = (ushort)ps;
    }

    private void WriteHeaderPage(bool newPage)
    {
        var ps = _header.PageSize;
        var page = new Page(1, ps);
        page.Kind = PageConstants.PageKindHeader;
        page.Flags = 0;
        Array.Clear(page.Buffer, PageConstants.PageHeaderSize, ps - PageConstants.PageHeaderSize);
        _header.WriteInto(page);
        page.UpdateChecksum();
        WritePageToStream(page);
    }

    private void WritePageToStream(Page page)
    {
        _stream.Seek((long)(page.PageId - 1) * PageSize, SeekOrigin.Begin);
        _stream.Write(page.Buffer, 0, PageSize);
        _stream.Flush();
    }

    private Page ReadPageFromStream(uint pageId)
    {
        if (pageId == 0 || pageId > _header.PageCount)
            throw DbException.Corrupt($"page {pageId} out of range (count={_header.PageCount})");
        var buf = new byte[PageSize];
        _stream.Seek((long)(pageId - 1) * PageSize, SeekOrigin.Begin);
        var read = _stream.Read(buf, 0, PageSize);
        if (read != PageSize)
            throw DbException.Corrupt($"short read for page {pageId}");
        var page = new Page(pageId, buf);
        if (!page.VerifyChecksum())
            throw DbException.Corrupt($"checksum mismatch for page {pageId}");
        return page;
    }

    /// <summary>Gets a page (from cache or disk).</summary>
    public Page GetPage(uint pageId)
    {
        lock (_lock)
        {
            if (pageId == 0)
                throw new ArgumentOutOfRangeException(nameof(pageId));
            if (_cache.TryGet(pageId, out var cached) && cached != null)
                return cached;
            var page = ReadPageFromStream(pageId);
            _cache.Put(page);
            return page;
        }
    }

    /// <summary>Allocates a new page (from freelist if available, otherwise appends).</summary>
    public Page AllocatePage(byte kind)
    {
        lock (_lock)
        {
            // Try freelist first. Trunk layout in data region:
            // [count:u16][nextTrunk:u32][entry0:u32]...[entryN-1:u32]
            if (_header.FreelistFirst != 0)
            {
                try
                {
                    var freePage = GetPage(_header.FreelistFirst);
                    if (freePage.Kind == PageConstants.PageKindFreeListTrunk)
                    {
                        var data = freePage.DataSpan;
                        var count = BinaryPrimitives.ReadUInt16LittleEndian(data.Slice(0, 2));
                        if (count > 0)
                        {
                            var offset = 6 + (count - 1) * 4;
                            if (offset + 4 <= data.Length)
                            {
                                var pid = BinaryPrimitives.ReadUInt32LittleEndian(data.Slice(offset, 4));
                                BinaryPrimitives.WriteUInt16LittleEndian(data.Slice(0, 2), (ushort)(count - 1));
                                freePage.IsDirty = true;
                                _cache.Put(freePage);

                                if (count - 1 == 0)
                                {
                                    var nextTrunk = BinaryPrimitives.ReadUInt32LittleEndian(data.Slice(2, 4));
                                    _header.FreelistFirst = nextTrunk;
                                    var hp = GetPage(1);
                                    _header.WriteInto(hp);
                                    hp.IsDirty = true; _cache.Put(hp);
                                }

                                if (pid > 0 && pid <= _header.PageCount)
                                {
                                    var page = GetPage(pid);
                                    page.Kind = kind;
                                    page.Flags = 0;
                                    Array.Clear(page.Buffer, PageConstants.PageHeaderSize, PageSize - PageConstants.PageHeaderSize);
                                    page.IsDirty = true;
                                    _cache.Put(page);
                                    return page;
                                }
                            }
                        }
                        else
                        {
                            // Empty trunk - advance freelist head.
                            var nextTrunk = BinaryPrimitives.ReadUInt32LittleEndian(data.Slice(2, 4));
                            _header.FreelistFirst = nextTrunk;
                            var hp = GetPage(1);
                            _header.WriteInto(hp);
                            hp.IsDirty = true; _cache.Put(hp);
                        }
                    }
                }
                catch
                {
                    // ignore freelist errors, fall through to append
                }
            }

            // Append new page
            _header.PageCount++;
            var newPid = _header.PageCount;
            var newPage = new Page(newPid, PageSize);
            newPage.Kind = kind;
            newPage.Flags = 0;
            Array.Clear(newPage.Buffer, PageConstants.PageHeaderSize, PageSize - PageConstants.PageHeaderSize);
            newPage.UpdateChecksum();
            newPage.IsDirty = true;
            _cache.Put(newPage);

            // Update header
            var hp2 = GetPage(1);
            _header.WriteInto(hp2);
            return newPage;
        }
    }

    /// <summary>Adds a page to the free list.</summary>
    public void FreePage(uint pageId)
    {
        if (pageId == 0 || pageId == 1)
            throw new ArgumentException("Cannot free page 1 or page 0", nameof(pageId));

        lock (_lock)
        {
            try
            {
                if (_header.FreelistFirst == 0)
                {
                    // Create new trunk page by appending (avoid AllocatePage recursion issues)
                    _header.PageCount++;
                    var trunkId = _header.PageCount;
                    var trunk = new Page(trunkId, PageSize);
                    trunk.Kind = PageConstants.PageKindFreeListTrunk;
                    Array.Clear(trunk.Buffer, 0, PageSize);
                    trunk.Kind = PageConstants.PageKindFreeListTrunk;
                    var data = trunk.DataSpan;
                    BinaryPrimitives.WriteUInt16LittleEndian(data.Slice(0), 1);
                    BinaryPrimitives.WriteUInt32LittleEndian(data.Slice(2), 0);
                    BinaryPrimitives.WriteUInt32LittleEndian(data.Slice(6), pageId);
                    trunk.UpdateChecksum();
                    trunk.IsDirty = true;
                    _cache.Put(trunk);
                    _header.FreelistFirst = trunkId;
                    var hp = GetPage(1);
                    _header.WriteInto(hp);
                    return;
                }

                var trunkPage = GetPage(_header.FreelistFirst);
                if (trunkPage.Kind != PageConstants.PageKindFreeListTrunk)
                    throw DbException.Corrupt("freelist head is not a trunk page");
                var tdata = trunkPage.DataSpan;
                var count = BinaryPrimitives.ReadUInt16LittleEndian(tdata.Slice(0));
                var maxEntries = (PageSize - PageConstants.PageHeaderSize - 6) / 4;
                if (count >= maxEntries)
                {
                    // Create new trunk appended
                    _header.PageCount++;
                    var newTrunkId = _header.PageCount;
                    var newTrunk = new Page(newTrunkId, PageSize);
                    newTrunk.Kind = PageConstants.PageKindFreeListTrunk;
                    Array.Clear(newTrunk.Buffer, 0, PageSize);
                    newTrunk.Kind = PageConstants.PageKindFreeListTrunk;
                    var ndata = newTrunk.DataSpan;
                    BinaryPrimitives.WriteUInt16LittleEndian(ndata.Slice(0), 1);
                    BinaryPrimitives.WriteUInt32LittleEndian(ndata.Slice(2), _header.FreelistFirst);
                    BinaryPrimitives.WriteUInt32LittleEndian(ndata.Slice(6), pageId);
                    newTrunk.UpdateChecksum();
                    newTrunk.IsDirty = true;
                    _cache.Put(newTrunk);
                    _header.FreelistFirst = newTrunkId;
                    var hp2 = GetPage(1);
                    _header.WriteInto(hp2);
                }
                else
                {
                    BinaryPrimitives.WriteUInt16LittleEndian(tdata.Slice(0), (ushort)(count + 1));
                    BinaryPrimitives.WriteUInt32LittleEndian(tdata.Slice(6 + count * 4), pageId);
                    trunkPage.UpdateChecksum();
                    trunkPage.IsDirty = true;
                }
            }
            catch (Exception ex) when (ex is not DbException)
            {
                // fallback: ignore freelist if broken
                throw DbException.Corrupt($"freelist error: {ex.Message}");
            }
        }
    }

    /// <summary>Marks a page as dirty.</summary>
    public void MarkDirty(Page page)
    {
        page.IsDirty = true;
        _cache.Put(page);
    }

    /// <summary>Flushes all dirty pages to the stream.</summary>
    public void Flush()
    {
        lock (_lock)
        {
            foreach (var page in _cache.GetAllPages())
            {
                if (page.IsDirty)
                {
                    page.UpdateChecksum();
                    WritePageToStream(page);
                    page.IsDirty = false;
                }
            }
            _header.WriteInto(GetPage(1));
            WritePageToStream(GetPage(1));
            _stream.Flush();
        }
    }

    /// <summary>Ensures the stream is long enough for the page count.</summary>
    public void EnsureSize()
    {
        var needed = (long)_header.PageCount * PageSize;
        if (_stream.Length < needed)
        {
            _stream.SetLength(needed);
        }
    }

    /// <summary>Disposes the pager.</summary>
    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        try
        {
            Flush();
        }
        catch { /* best effort */ }
        if (!_leaveOpen)
            _stream.Dispose();
    }
}
