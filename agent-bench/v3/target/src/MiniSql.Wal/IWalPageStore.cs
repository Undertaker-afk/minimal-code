namespace MiniSql.Wal;

/// <summary>
/// Abstraction over the main database page store used by checkpointing and recovery.
/// Implementations provide page-level read/write access to the persistent database image.
/// </summary>
public interface IWalPageStore
{
    /// <summary>Gets the page size in bytes. Must be a power of two.</summary>
    uint PageSize { get; }

    /// <summary>Gets the number of pages currently in the store.</summary>
    uint PageCount { get; }

    /// <summary>
    /// Reads a page image.
    /// </summary>
    /// <param name="pageNumber">1-based page number.</param>
    /// <returns>A byte array of length <see cref="PageSize"/>.</returns>
    /// <exception cref="MiniSql.Core.DbException">Thrown when the page does not exist in the store.</exception>
    byte[] ReadPage(uint pageNumber);

    /// <summary>
    /// Writes a page image to the store, extending the store if needed.
    /// </summary>
    /// <param name="pageNumber">1-based page number.</param>
    /// <param name="pageImage">Page bytes; length must equal <see cref="PageSize"/>.</param>
    void WritePage(uint pageNumber, ReadOnlySpan<byte> pageImage);

    /// <summary>Flushes any buffered writes to durable storage.</summary>
    void Sync();

    /// <summary>Truncates the store to the specified number of pages.</summary>
    void Truncate(uint pageCount);
}

/// <summary>
/// In-memory page store for tests and simple embedded use.
/// </summary>
public sealed class MemoryWalPageStore : IWalPageStore
{
    private readonly Dictionary<uint, byte[]> _pages = new();
    private readonly object _gate = new();

    /// <summary>Creates an empty store with the given page size.</summary>
    public MemoryWalPageStore(uint pageSize)
    {
        if (pageSize < WalHeader.MinPageSize || pageSize > WalHeader.MaxPageSize || (pageSize & (pageSize - 1)) != 0)
            throw new ArgumentOutOfRangeException(nameof(pageSize), $"page size must be a power of two between {WalHeader.MinPageSize} and {WalHeader.MaxPageSize}");
        PageSize = pageSize;
    }

    /// <inheritdoc />
    public uint PageSize { get; }

    /// <inheritdoc />
    public uint PageCount
    {
        get
        {
            lock (_gate)
            {
                if (_pages.Count == 0) return 0;
                uint max = 0;
                foreach (var k in _pages.Keys) if (k > max) max = k;
                return max;
            }
        }
    }

    /// <summary>Number of explicit pages stored.</summary>
    public int StoredPageCount
    {
        get { lock (_gate) return _pages.Count; }
    }

    /// <inheritdoc />
    public byte[] ReadPage(uint pageNumber)
    {
        if (pageNumber == 0) throw new ArgumentOutOfRangeException(nameof(pageNumber));
        lock (_gate)
        {
            if (_pages.TryGetValue(pageNumber, out var p))
            {
                var copy = new byte[PageSize];
                Buffer.BlockCopy(p, 0, copy, 0, (int)PageSize);
                return copy;
            }
            throw new MiniSql.Core.DbException(MiniSql.Core.DbErrorCode.NotFound, $"page {pageNumber} not found in WAL page store");
        }
    }

    /// <inheritdoc />
    public void WritePage(uint pageNumber, ReadOnlySpan<byte> pageImage)
    {
        if (pageNumber == 0) throw new ArgumentOutOfRangeException(nameof(pageNumber));
        if (pageImage.Length != PageSize) throw new ArgumentException("page image size mismatch", nameof(pageImage));
        lock (_gate)
        {
            var copy = pageImage.ToArray();
            _pages[pageNumber] = copy;
        }
    }

    /// <inheritdoc />
    public void Sync()
    {
        // No-op for in-memory store.
    }

    /// <inheritdoc />
    public void Truncate(uint pageCount)
    {
        lock (_gate)
        {
            if (pageCount == 0)
            {
                _pages.Clear();
                return;
            }
            var toRemove = new List<uint>();
            foreach (var k in _pages.Keys)
                if (k > pageCount) toRemove.Add(k);
            foreach (var k in toRemove) _pages.Remove(k);
        }
    }

    /// <summary>Returns a snapshot copy of stored pages.</summary>
    public Dictionary<uint, byte[]> SnapshotPages()
    {
        lock (_gate)
        {
            var copy = new Dictionary<uint, byte[]>(_pages.Count);
            foreach (var kv in _pages)
            {
                var b = new byte[kv.Value.Length];
                Buffer.BlockCopy(kv.Value, 0, b, 0, kv.Value.Length);
                copy[kv.Key] = b;
            }
            return copy;
        }
    }
}
