using System;
using System.IO;
using MiniSql.Core;
using MiniSql.Storage.Format;
using MiniSql.Storage.Integrity;
using MiniSql.Storage.Pages;
using MiniSql.Storage.Pager;
using MiniSql.Storage.BTree;
using MiniSql.Storage.Vacuum;

namespace MiniSql.Storage.Api;

/// <summary>
/// High-level storage engine facade for MiniSql.Storage.
/// </summary>
public sealed class StorageEngine : IDisposable
{
    private readonly Pager.Pager _pager;
    private bool _disposed;

    /// <summary>Gets the pager.</summary>
    public Pager.Pager Pager => _pager;

    /// <summary>Gets the page size.</summary>
    public int PageSize => _pager.PageSize;

    /// <summary>Creates or opens a storage engine from a stream.</summary>
    public StorageEngine(Stream stream, bool leaveOpen = false, int? pageSize = null, int cacheCapacity = 1024)
    {
        _pager = new Pager.Pager(stream, leaveOpen, pageSize, cacheCapacity);
    }

    /// <summary>Creates a table B-tree with a new root page.</summary>
    public TableBTree CreateTableBTree()
    {
        var page = _pager.AllocatePage(PageConstants.PageKindTableLeaf);
        page.Kind = PageConstants.PageKindTableLeaf;
        MiniSql.Storage.Slotted.SlottedPage.Initialize(page);
        _pager.MarkDirty(page);
        return new TableBTree(_pager, page.PageId);
    }

    /// <summary>Opens a table B-tree from an existing root page id.</summary>
    public TableBTree OpenTableBTree(uint rootPageId)
    {
        return new TableBTree(_pager, rootPageId);
    }

    /// <summary>Creates an index B-tree with a new root page.</summary>
    public IndexBTree CreateIndexBTree()
    {
        var page = _pager.AllocatePage(PageConstants.PageKindIndexLeaf);
        page.Kind = PageConstants.PageKindIndexLeaf;
        MiniSql.Storage.Slotted.SlottedPage.Initialize(page);
        _pager.MarkDirty(page);
        return new IndexBTree(_pager, page.PageId);
    }

    /// <summary>Opens an index B-tree from an existing root page id.</summary>
    public IndexBTree OpenIndexBTree(uint rootPageId)
    {
        return new IndexBTree(_pager, rootPageId);
    }

    /// <summary>Flushes all changes to the underlying stream.</summary>
    public void Flush() => _pager.Flush();

    /// <summary>Runs integrity check. Returns list of errors (empty if ok).</summary>
    public string[] IntegrityCheck()
    {
        var checker = new IntegrityChecker(_pager);
        return checker.Run();
    }

    /// <summary>Compacts the database into the destination stream.</summary>
    public void Vacuum(Stream destination)
    {
        VacuumCompactor.Vacuum(_pager, destination);
    }

    /// <summary>Disposes the storage engine.</summary>
    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _pager.Dispose();
    }
}
