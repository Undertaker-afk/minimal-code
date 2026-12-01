using MiniSql.Core;

namespace MiniSql.Transactions;

/// <summary>
/// MVCC version store: per-key version chains with begin/end timestamps, snapshot isolation
/// visibility, write-write conflict detection (first-committer-wins), and garbage collection
/// of versions older than the oldest active snapshot.
/// </summary>
public sealed class MvccVersionStore : IDisposable
{
    private sealed class VersionNode
    {
        public VersionedValue Version;
        public VersionNode? Next;

        public VersionNode(VersionedValue version, VersionNode? next)
        {
            Version = version;
            Next = next;
        }
    }

    private readonly Dictionary<string, VersionNode?> _chains = new(StringComparer.Ordinal);
    private readonly object _sync = new();
    private bool _disposed;

    /// <summary>Number of keys with at least one version.</summary>
    public int KeyCount
    {
        get { lock (_sync) return _chains.Count; }
    }

    /// <summary>Total version nodes across all keys (for diagnostics/tests).</summary>
    public int VersionCount
    {
        get
        {
            lock (_sync)
            {
                int count = 0;
                foreach (var kv in _chains)
                {
                    for (var n = kv.Value; n != null; n = n.Next) count++;
                }
                return count;
            }
        }
    }

    private void ThrowIfDisposed()
    {
        if (_disposed) throw new ObjectDisposedException(nameof(MvccVersionStore));
    }

    /// <summary>
    /// Read the visible version for a key at the given snapshot.
    /// Returns null when no visible version exists (key absent or deleted).
    /// </summary>
    public VersionedValue? Read(string key, long snapshotTimestamp, int readingTxId, IsolationLevel isolation)
    {
        ArgumentNullException.ThrowIfNull(key);
        ThrowIfDisposed();
        lock (_sync)
        {
            if (!_chains.TryGetValue(key, out var head)) return null;
            for (var n = head; n != null; n = n.Next)
            {
                if (MvccVisibility.IsVisible(n.Version.Meta, snapshotTimestamp, readingTxId, isolation))
                {
                    return n.Version.Meta.IsDeleted ? null : n.Version;
                }
            }
            return null;
        }
    }

    /// <summary>
    /// Returns true when a committed write-write conflict exists for a snapshot writer.
    /// First-committer-wins: conflict if any other transaction committed a version for the key
    /// with begin timestamp after the writer's snapshot.
    /// </summary>
    public bool HasWriteConflict(string key, long snapshotTimestamp, int writingTxId)
    {
        ArgumentNullException.ThrowIfNull(key);
        ThrowIfDisposed();
        lock (_sync)
        {
            if (!_chains.TryGetValue(key, out var head)) return false;
            for (var n = head; n != null; n = n.Next)
            {
                var m = n.Version.Meta;
                if (m.CommitTx != writingTxId && m.CommitTx > 0 && m.BeginTimestamp > snapshotTimestamp)
                    return true;
            }
            return false;
        }
    }

    /// <summary>
    /// Stage/commit a new version at commit timestamp. Closes the previous visible current version
    /// by setting its end timestamp when appropriate.
    /// </summary>
    /// <exception cref="DbException">Thrown on write-write conflict (first-committer-wins).</exception>
    public VersionedValue CommitWrite(string key, byte[] value, int commitTxId, long commitTimestamp, long snapshotTimestamp)
    {
        ArgumentNullException.ThrowIfNull(key);
        ArgumentNullException.ThrowIfNull(value);
        if (commitTxId <= 0) throw new ArgumentOutOfRangeException(nameof(commitTxId));
        ThrowIfDisposed();

        lock (_sync)
        {
            if (HasWriteConflict(key, snapshotTimestamp, commitTxId))
            {
                throw new DbException(DbErrorCode.Constraint,
                    $"write-write conflict on key '{key}': another transaction committed after snapshot {snapshotTimestamp}");
            }

            _chains.TryGetValue(key, out var head);

            // Close current latest committed version (end timestamp = commitTimestamp) if it is open.
            if (head != null && !head.Version.Meta.EndTimestamp.HasValue)
            {
                var oldMeta = head.Version.Meta;
                if (oldMeta.CommitTx != commitTxId)
                {
                    head.Version = new VersionedValue(
                        head.Version.Value,
                        new VersionMeta(oldMeta.BeginTimestamp, oldMeta.CommitTx, commitTimestamp, oldMeta.IsDeleted));
                }
            }

            var meta = new VersionMeta(commitTimestamp, commitTxId, null, false);
            var version = new VersionedValue((byte[])value.Clone(), meta);
            _chains[key] = new VersionNode(version, head);
            return version;
        }
    }

    /// <summary>
    /// Commit a delete tombstone for a key.
    /// </summary>
    public VersionedValue CommitDelete(string key, int commitTxId, long commitTimestamp, long snapshotTimestamp)
    {
        ArgumentNullException.ThrowIfNull(key);
        if (commitTxId <= 0) throw new ArgumentOutOfRangeException(nameof(commitTxId));
        ThrowIfDisposed();

        lock (_sync)
        {
            if (HasWriteConflict(key, snapshotTimestamp, commitTxId))
            {
                throw new DbException(DbErrorCode.Constraint,
                    $"write-write conflict on key '{key}': another transaction committed after snapshot {snapshotTimestamp}");
            }

            _chains.TryGetValue(key, out var head);
            if (head != null && !head.Version.Meta.EndTimestamp.HasValue && head.Version.Meta.CommitTx != commitTxId)
            {
                var oldMeta = head.Version.Meta;
                head.Version = new VersionedValue(
                    head.Version.Value,
                    new VersionMeta(oldMeta.BeginTimestamp, oldMeta.CommitTx, commitTimestamp, oldMeta.IsDeleted));
            }

            var meta = new VersionMeta(commitTimestamp, commitTxId, null, true);
            var version = new VersionedValue(Array.Empty<byte>(), meta);
            _chains[key] = new VersionNode(version, head);
            return version;
        }
    }

    /// <summary>
    /// Remove a committed version written by a specific transaction for a key, used for rollback
    /// of uncommitted/staged structures when needed. Returns true if removed.
    /// </summary>
    public bool RemoveVersion(string key, int commitTxId, long beginTimestamp)
    {
        ArgumentNullException.ThrowIfNull(key);
        ThrowIfDisposed();
        lock (_sync)
        {
            if (!_chains.TryGetValue(key, out var head) || head == null) return false;
            VersionNode? prev = null;
            for (var n = head; n != null; prev = n, n = n.Next)
            {
                var m = n.Version.Meta;
                if (m.CommitTx == commitTxId && m.BeginTimestamp == beginTimestamp)
                {
                    if (prev == null) _chains[key] = n.Next;
                    else prev.Next = n.Next;

                    // Re-open next version if it was closed by this commit.
                    if (prev == null && n.Next != null && n.Next.Version.Meta.EndTimestamp == beginTimestamp)
                    {
                        var nm = n.Next.Version.Meta;
                        n.Next.Version = new VersionedValue(n.Next.Version.Value,
                            new VersionMeta(nm.BeginTimestamp, nm.CommitTx, null, nm.IsDeleted));
                    }
                    if (_chains.TryGetValue(key, out var newHead) && newHead == null) _chains.Remove(key);
                    return true;
                }
            }
            return false;
        }
    }

    /// <summary>
    /// Garbage collect versions that are no longer visible to any active snapshot.
    /// A version node can be removed when its end timestamp is older than the oldest active snapshot,
    /// and a newer version exists that is also visible/closed before or at that boundary.
    /// </summary>
    /// <param name="oldestActiveSnapshot">Oldest active snapshot timestamp; versions fully older than this may be collected.</param>
    /// <returns>Number of version nodes removed.</returns>
    public int GarbageCollect(long oldestActiveSnapshot)
    {
        ThrowIfDisposed();
        lock (_sync)
        {
            int removed = 0;
            var keys = _chains.Keys.ToList();
            foreach (var key in keys)
            {
                if (!_chains.TryGetValue(key, out var head) || head == null) continue;

                // Keep the newest version that may still be visible; prune older fully-obsolete nodes.
                // We keep at least one node.
                VersionNode? prev = null;
                var n = head;
                bool seenVisibleBoundary = false;
                while (n != null)
                {
                    var m = n.Version.Meta;
                    bool obsolete = seenVisibleBoundary
                        && m.EndTimestamp.HasValue
                        && m.EndTimestamp.Value <= oldestActiveSnapshot;

                    // Also allow pruning very old closed nodes when a newer node already covers oldest snapshot.
                    bool supersededAndOld = m.EndTimestamp.HasValue;

                    if (!seenVisibleBoundary)
                    {
                        // First node that can satisfy snapshots >= oldestActiveSnapshot acts as boundary.
                        if (!m.EndTimestamp.HasValue || m.EndTimestamp.Value > oldestActiveSnapshot)
                        {
                            seenVisibleBoundary = true;
                            prev = n;
                            n = n.Next;
                            continue;
                        }
                        // Head itself is old; keep it only if it's the only one.
                        if (n.Next == null)
                        {
                            prev = n;
                            n = n.Next;
                            continue;
                        }
                        // Drop old head
                        _chains[key] = n.Next;
                        removed++;
                        n = n.Next;
                        head = _chains[key];
                        prev = null;
                        continue;
                    }

                    if (obsolete || supersededAndOld)
                    {
                        if (prev != null) prev.Next = n.Next;
                        removed++;
                        n = n.Next;
                        continue;
                    }

                    prev = n;
                    n = n.Next;
                }

                if (_chains.TryGetValue(key, out var finalHead) && finalHead == null)
                    _chains.Remove(key);
            }

            return removed;
        }
    }

    /// <summary>Clears all versions.</summary>
    public void Clear()
    {
        ThrowIfDisposed();
        lock (_sync) _chains.Clear();
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed) return;
        lock (_sync)
        {
            _disposed = true;
            _chains.Clear();
        }
    }
}