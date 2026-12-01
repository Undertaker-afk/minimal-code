using System.Collections.Generic;
using MiniSql.Storage.Pages;

namespace MiniSql.Storage.Pager;

/// <summary>
/// Simple LRU page cache.
/// </summary>
public sealed class PageCache
{
    private readonly int _capacity;
    private readonly Dictionary<uint, LinkedListNode<CacheEntry>> _map;
    private readonly LinkedList<CacheEntry> _list;

    private sealed class CacheEntry
    {
        public uint PageId { get; }
        public Page Page { get; }
        public CacheEntry(uint pageId, Page page)
        {
            PageId = pageId;
            Page = page;
        }
    }

    /// <summary>
    /// Creates a page cache with the specified capacity (number of pages).
    /// </summary>
    public PageCache(int capacity = 1024)
    {
        _capacity = capacity > 0 ? capacity : 1024;
        _map = new Dictionary<uint, LinkedListNode<CacheEntry>>();
        _list = new LinkedList<CacheEntry>();
    }

    /// <summary>Tries to get a page from cache.</summary>
    public bool TryGet(uint pageId, out Page? page)
    {
        if (_map.TryGetValue(pageId, out var node))
        {
            _list.Remove(node);
            _list.AddFirst(node);
            page = node.Value.Page;
            return true;
        }
        page = null;
        return false;
    }

    /// <summary>Adds or updates a page in cache.</summary>
    public void Put(Page page)
    {
        if (_map.TryGetValue(page.PageId, out var node))
        {
            _list.Remove(node);
            node.Value.Page.IsDirty = page.IsDirty || node.Value.Page.IsDirty;
            _list.AddFirst(node);
            return;
        }

        if (_map.Count >= _capacity)
        {
            var last = _list.Last;
            if (last != null)
            {
                _map.Remove(last.Value.PageId);
                _list.RemoveLast();
            }
        }

        var entry = new CacheEntry(page.PageId, page);
        var newNode = new LinkedListNode<CacheEntry>(entry);
        _list.AddFirst(newNode);
        _map[page.PageId] = newNode;
    }

    /// <summary>Removes a page from cache.</summary>
    public void Remove(uint pageId)
    {
        if (_map.TryGetValue(pageId, out var node))
        {
            _map.Remove(pageId);
            _list.Remove(node);
        }
    }

    /// <summary>Clears the cache.</summary>
    public void Clear()
    {
        _map.Clear();
        _list.Clear();
    }

    /// <summary>Gets all cached pages (for flushing).</summary>
    public IEnumerable<Page> GetAllPages()
    {
        foreach (var node in _list)
            yield return node.Page;
    }
}
