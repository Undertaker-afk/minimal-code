using System.Collections.Concurrent;

namespace MiniSql.Wal;

/// <summary>
/// Identifies a read mark held by a reader. While active, the WAL writer must not
/// checkpoint past the mark's frame index.
/// </summary>
public sealed class WalReadMark
{
    internal WalReadMark(long id, long frameIndex)
    {
        Id = id;
        FrameIndex = frameIndex;
    }

    /// <summary>Monotonic mark identifier.</summary>
    public long Id { get; }

    /// <summary>Frame index (0-based in WAL frame stream) the reader is at.</summary>
    public long FrameIndex { get; internal set; }

    /// <summary>True if the mark is still active in the index.</summary>
    public bool IsActive { get; internal set; } = true;
}

/// <summary>
/// Immutable snapshot of the WAL index mapping page number to latest frame index.
/// </summary>
public sealed class WalIndexSnapshot
{
    internal WalIndexSnapshot(long snapshotId, long lastFrameIndex, uint lastCommitSequence, IReadOnlyDictionary<uint, long> pageToFrame)
    {
        SnapshotId = snapshotId;
        LastFrameIndex = lastFrameIndex;
        LastCommitSequence = lastCommitSequence;
        PageToFrame = pageToFrame;
    }

    /// <summary>Snapshot identifier.</summary>
    public long SnapshotId { get; }

    /// <summary>Last frame index included in this snapshot (-1 if empty).</summary>
    public long LastFrameIndex { get; }

    /// <summary>Last committed sequence number seen in this snapshot.</summary>
    public uint LastCommitSequence { get; }

    /// <summary>Mapping from page number to latest frame index containing that page.</summary>
    public IReadOnlyDictionary<uint, long> PageToFrame { get; }

    /// <summary>Gets the latest frame index for a page, or -1 if not present.</summary>
    public long GetFrameIndex(uint pageNumber) => PageToFrame.TryGetValue(pageNumber, out var idx) ? idx : -1;
}

/// <summary>
/// In-memory WAL index: tracks latest frame per page, active read marks, and snapshots.
/// Thread-safe for concurrent readers and a single writer pattern (external writer synchronization recommended).
/// </summary>
public sealed class WalIndex
{
    private readonly ConcurrentDictionary<uint, long> _pageToFrame = new();
    private readonly ConcurrentDictionary<long, WalReadMark> _readMarks = new();
    private readonly object _snapshotGate = new();
    private long _nextMarkId;
    private long _nextSnapshotId;
    private long _lastFrameIndex = -1;
    private uint _lastCommitSequence;

    /// <summary>Gets the last frame index recorded (-1 if none).</summary>
    public long LastFrameIndex
    {
        get { lock (_snapshotGate) return _lastFrameIndex; }
    }

    /// <summary>Gets the last committed sequence number recorded.</summary>
    public uint LastCommitSequence
    {
        get { lock (_snapshotGate) return _lastCommitSequence; }
    }

    /// <summary>Number of pages currently tracked.</summary>
    public int PageCount => _pageToFrame.Count;

    /// <summary>Number of active read marks.</summary>
    public int ActiveReadMarkCount
    {
        get
        {
            int count = 0;
            foreach (var kv in _readMarks)
                if (kv.Value.IsActive) count++;
            return count;
        }
    }

    /// <summary>
    /// Records that <paramref name="pageNumber"/> was written at <paramref name="frameIndex"/>.
    /// </summary>
    public void RecordPage(uint pageNumber, long frameIndex)
    {
        if (pageNumber == 0) throw new ArgumentOutOfRangeException(nameof(pageNumber), "page number must be >= 1");
        if (frameIndex < 0) throw new ArgumentOutOfRangeException(nameof(frameIndex));
        lock (_snapshotGate)
        {
            _pageToFrame.AddOrUpdate(pageNumber, frameIndex, (_, old) => Math.Max(old, frameIndex));
            if (frameIndex > _lastFrameIndex) _lastFrameIndex = frameIndex;
        }
    }

    /// <summary>
    /// Records a commit frame at the given frame index with the given commit sequence.
    /// </summary>
    public void RecordCommit(long frameIndex, uint commitSequence)
    {
        if (frameIndex < 0) throw new ArgumentOutOfRangeException(nameof(frameIndex));
        lock (_snapshotGate)
        {
            if (frameIndex > _lastFrameIndex) _lastFrameIndex = frameIndex;
            if (commitSequence > _lastCommitSequence) _lastCommitSequence = commitSequence;
        }
    }

    /// <summary>Looks up the latest frame index for a page. Returns -1 if not found.</summary>
    public long GetFrameIndex(uint pageNumber)
    {
        return _pageToFrame.TryGetValue(pageNumber, out var idx) ? idx : -1;
    }

    /// <summary>Returns true if the index tracks the given page.</summary>
    public bool ContainsPage(uint pageNumber) => _pageToFrame.ContainsKey(pageNumber);

    /// <summary>Acquires a read mark at the current last frame index.</summary>
    public WalReadMark AcquireReadMark()
    {
        lock (_snapshotGate)
        {
            long id = Interlocked.Increment(ref _nextMarkId);
            var mark = new WalReadMark(id, _lastFrameIndex);
            _readMarks[id] = mark;
            return mark;
        }
    }

    /// <summary>Acquires a read mark at a specific frame index.</summary>
    public WalReadMark AcquireReadMark(long frameIndex)
    {
        lock (_snapshotGate)
        {
            long id = Interlocked.Increment(ref _nextMarkId);
            var mark = new WalReadMark(id, frameIndex);
            _readMarks[id] = mark;
            return mark;
        }
    }

    /// <summary>Moves an existing read mark forward (never backward).</summary>
    public void AdvanceReadMark(WalReadMark mark, long frameIndex)
    {
        if (mark == null) throw new ArgumentNullException(nameof(mark));
        lock (_snapshotGate)
        {
            if (!mark.IsActive) throw new InvalidOperationException("read mark is not active");
            if (frameIndex > mark.FrameIndex) mark.FrameIndex = frameIndex;
        }
    }

    /// <summary>Releases a read mark, allowing checkpointing past it.</summary>
    public void ReleaseReadMark(WalReadMark mark)
    {
        if (mark == null) throw new ArgumentNullException(nameof(mark));
        lock (_snapshotGate)
        {
            mark.IsActive = false;
            _readMarks.TryRemove(mark.Id, out _);
        }
    }

    /// <summary>
    /// Gets the minimum frame index across all active read marks.
    /// Returns <see cref="long.MaxValue"/> if there are no active marks.
    /// </summary>
    public long GetMinReadMarkFrame()
    {
        long min = long.MaxValue;
        foreach (var kv in _readMarks)
        {
            var m = kv.Value;
            if (m.IsActive && m.FrameIndex < min) min = m.FrameIndex;
        }
        return min;
    }

    /// <summary>Returns true if any active read mark prevents checkpointing past <paramref name="frameIndex"/>.</summary>
    public bool IsFramePinnedByReadMark(long frameIndex)
    {
        foreach (var kv in _readMarks)
        {
            var m = kv.Value;
            if (m.IsActive && m.FrameIndex <= frameIndex) return true;
        }
        return false;
    }

    /// <summary>Creates an immutable snapshot of the current page mapping.</summary>
    public WalIndexSnapshot Snapshot()
    {
        lock (_snapshotGate)
        {
            long id = Interlocked.Increment(ref _nextSnapshotId);
            var copy = new Dictionary<uint, long>(_pageToFrame.Count);
            foreach (var kv in _pageToFrame) copy[kv.Key] = kv.Value;
            return new WalIndexSnapshot(id, _lastFrameIndex, _lastCommitSequence, copy);
        }
    }

    /// <summary>
    /// Removes page mappings whose latest frame index is &lt;= <paramref name="frameIndex"/>,
    /// used after checkpointing those frames into the main database.
    /// </summary>
    public int RemovePagesCheckpointedThrough(long frameIndex)
    {
        int removed = 0;
        lock (_snapshotGate)
        {
            var toRemove = new List<uint>();
            foreach (var kv in _pageToFrame)
            {
                if (kv.Value <= frameIndex) toRemove.Add(kv.Key);
            }
            foreach (var p in toRemove)
            {
                if (_pageToFrame.TryRemove(p, out _)) removed++;
            }
        }
        return removed;
    }

    /// <summary>Clears all page mappings, read marks, and resets counters.</summary>
    public void Reset()
    {
        lock (_snapshotGate)
        {
            _pageToFrame.Clear();
            foreach (var kv in _readMarks) kv.Value.IsActive = false;
            _readMarks.Clear();
            _lastFrameIndex = -1;
            _lastCommitSequence = 0;
        }
    }

    /// <summary>Returns a sorted list of all tracked page numbers.</summary>
    public List<uint> GetTrackedPages()
    {
        var list = new List<uint>(_pageToFrame.Count);
        foreach (var k in _pageToFrame.Keys) list.Add(k);
        list.Sort();
        return list;
    }
}
