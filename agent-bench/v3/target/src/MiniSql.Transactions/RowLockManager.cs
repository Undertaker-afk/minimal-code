using MiniSql.Core;

namespace MiniSql.Transactions;

/// <summary>
/// Row-level lock table keyed by resource string. Supports shared/exclusive row locks,
/// wait-for graph deadlock detection, and busy timeout driven by <see cref="IClock"/>.
/// </summary>
public sealed class RowLockManager : IDisposable
{
    private sealed class LockEntry
    {
        public readonly HashSet<int> SharedOwners = new();
        public int ExclusiveOwner; // 0 if none
    }

    private readonly object _sync = new();
    private readonly IClock _clock;
    private readonly Dictionary<string, LockEntry> _locks = new(StringComparer.Ordinal);
    private readonly Dictionary<int, HashSet<string>> _heldByTx = new();
    private readonly Dictionary<int, int> _waitFor = new(); // waiter -> holder

    /// <summary>Create a row lock manager.</summary>
    public RowLockManager(IClock clock)
    {
        _clock = clock ?? throw new ArgumentNullException(nameof(clock));
    }

    /// <summary>Number of tracked resource lock entries.</summary>
    public int ResourceCount { get { lock (_sync) return _locks.Count; } }

    /// <summary>Acquire a shared row lock.</summary>
    public void AcquireShared(int txId, string resource, int busyTimeoutMs = 0)
    {
        Validate(txId, resource, busyTimeoutMs);
        long start = _clock.NowMillis;
        long wallStart = Environment.TickCount64;
        lock (_sync)
        {
            while (true)
            {
                var entry = GetOrCreate(resource);
                if (entry.ExclusiveOwner == 0 || entry.ExclusiveOwner == txId)
                {
                    if (entry.SharedOwners.Add(txId))
                        AddHeld(txId, resource);
                    _waitFor.Remove(txId);
                    Monitor.PulseAll(_sync);
                    return;
                }

                _waitFor[txId] = entry.ExclusiveOwner;
                DetectDeadlock(txId, entry.ExclusiveOwner, resource);
                Wait(txId, start, busyTimeoutMs, "shared row lock", resource, wallStart);
            }
        }
    }

    /// <summary>Acquire an exclusive row lock.</summary>
    public void AcquireExclusive(int txId, string resource, int busyTimeoutMs = 0)
    {
        Validate(txId, resource, busyTimeoutMs);
        long start = _clock.NowMillis;
        long wallStart = Environment.TickCount64;
        lock (_sync)
        {
            while (true)
            {
                var entry = GetOrCreate(resource);
                if (entry.ExclusiveOwner == txId)
                {
                    AddHeld(txId, resource);
                    _waitFor.Remove(txId);
                    return;
                }

                bool onlySelfShared = entry.SharedOwners.Count == 0
                    || (entry.SharedOwners.Count == 1 && entry.SharedOwners.Contains(txId));
                if (entry.ExclusiveOwner == 0 && onlySelfShared)
                {
                    entry.ExclusiveOwner = txId;
                    entry.SharedOwners.Remove(txId);
                    AddHeld(txId, resource);
                    _waitFor.Remove(txId);
                    Monitor.PulseAll(_sync);
                    return;
                }

                int blocker = entry.ExclusiveOwner != 0
                    ? entry.ExclusiveOwner
                    : entry.SharedOwners.First(o => o != txId);
                _waitFor[txId] = blocker;
                DetectDeadlock(txId, blocker, resource);
                Wait(txId, start, busyTimeoutMs, "exclusive row lock", resource, wallStart);
            }
        }
    }

    /// <summary>Release a specific row lock held by a transaction.</summary>
    public void Release(int txId, string resource)
    {
        if (txId <= 0 || string.IsNullOrEmpty(resource)) return;
        lock (_sync)
        {
            if (!_locks.TryGetValue(resource, out var entry)) return;
            bool changed = entry.SharedOwners.Remove(txId);
            if (entry.ExclusiveOwner == txId)
            {
                entry.ExclusiveOwner = 0;
                changed = true;
            }
            if (changed)
            {
                RemoveHeld(txId, resource);
                if (entry.ExclusiveOwner == 0 && entry.SharedOwners.Count == 0)
                    _locks.Remove(resource);
                _waitFor.Remove(txId);
                Monitor.PulseAll(_sync);
            }
        }
    }

    /// <summary>Release all row locks held by a transaction.</summary>
    public void ReleaseAll(int txId)
    {
        if (txId <= 0) return;
        lock (_sync)
        {
            if (!_heldByTx.TryGetValue(txId, out var held))
            {
                _waitFor.Remove(txId);
                return;
            }

            foreach (var resource in held.ToArray())
            {
                if (!_locks.TryGetValue(resource, out var entry)) continue;
                entry.SharedOwners.Remove(txId);
                if (entry.ExclusiveOwner == txId) entry.ExclusiveOwner = 0;
                if (entry.ExclusiveOwner == 0 && entry.SharedOwners.Count == 0)
                    _locks.Remove(resource);
            }
            _heldByTx.Remove(txId);
            _waitFor.Remove(txId);
            Monitor.PulseAll(_sync);
        }
    }

    /// <summary>Check whether transaction holds any lock on resource.</summary>
    public bool Holds(int txId, string resource)
    {
        lock (_sync)
        {
            return _heldByTx.TryGetValue(txId, out var held) && held.Contains(resource);
        }
    }

    /// <summary>Get lock holders snapshot for diagnostics.</summary>
    public (IReadOnlyCollection<int> Shared, int Exclusive) GetHolders(string resource)
    {
        lock (_sync)
        {
            if (!_locks.TryGetValue(resource, out var entry))
                return (Array.Empty<int>(), 0);
            return (entry.SharedOwners.ToArray(), entry.ExclusiveOwner);
        }
    }

    private void Validate(int txId, string resource, int busyTimeoutMs)
    {
        if (txId <= 0) throw new ArgumentOutOfRangeException(nameof(txId));
        ArgumentNullException.ThrowIfNull(resource);
        if (busyTimeoutMs < 0) throw new ArgumentOutOfRangeException(nameof(busyTimeoutMs));
    }

    private LockEntry GetOrCreate(string resource)
    {
        if (!_locks.TryGetValue(resource, out var entry))
        {
            entry = new LockEntry();
            _locks[resource] = entry;
        }
        return entry;
    }

    private void AddHeld(int txId, string resource)
    {
        if (!_heldByTx.TryGetValue(txId, out var set))
        {
            set = new HashSet<string>(StringComparer.Ordinal);
            _heldByTx[txId] = set;
        }
        set.Add(resource);
    }

    private void RemoveHeld(int txId, string resource)
    {
        if (_heldByTx.TryGetValue(txId, out var set))
        {
            set.Remove(resource);
            if (set.Count == 0) _heldByTx.Remove(txId);
        }
    }

    private void DetectDeadlock(int waiter, int blocker, string resource)
    {
        // Follow wait-for edges; if we return to waiter, cycle exists.
        var seen = new HashSet<int>();
        int cur = blocker;
        while (cur != 0 && seen.Add(cur))
        {
            if (cur == waiter)
            {
                _waitFor.Remove(waiter);
                throw new DbException(DbErrorCode.Busy,
                    $"deadlock detected: tx {waiter} waiting for tx {blocker} on '{resource}'");
            }
            if (!_waitFor.TryGetValue(cur, out var next)) break;
            cur = next;
        }
    }

    private void Wait(int txId, long start, int busyTimeoutMs, string what, string resource, long wallStart = -1)
    {
        long elapsed = _clock.NowMillis - start;
        if (busyTimeoutMs <= 0 || elapsed >= busyTimeoutMs)
        {
            _waitFor.Remove(txId);
            throw new DbException(DbErrorCode.Busy,
                $"timed out waiting for {what} on '{resource}' after {Math.Max(0, elapsed)}ms");
        }
        int remaining = (int)Math.Min(int.MaxValue, (long)busyTimeoutMs - elapsed);
        int waitMs = Math.Clamp(remaining, 1, 25);
        Monitor.Wait(_sync, waitMs);
        long clockAfter = _clock.NowMillis - start;
        if (clockAfter >= busyTimeoutMs)
        {
            _waitFor.Remove(txId);
            throw new DbException(DbErrorCode.Busy,
                $"timed out waiting for {what} on '{resource}' after {Math.Max(clockAfter, 0)}ms");
        }
        if (wallStart >= 0 && Environment.TickCount64 - wallStart >= busyTimeoutMs)
        {
            _waitFor.Remove(txId);
            throw new DbException(DbErrorCode.Busy,
                $"timed out waiting for {what} on '{resource}' after {busyTimeoutMs}ms (wall-clock)");
        }
        // If neither logical nor wall budget exhausted, loop (Monitor.Wait may spuriously wake).
    }

    /// <inheritdoc />
    public void Dispose()
    {
        lock (_sync)
        {
            _locks.Clear();
            _heldByTx.Clear();
            _waitFor.Clear();
            Monitor.PulseAll(_sync);
        }
    }
}

internal static class DictionaryExtensions
{
    public static void RemoveWhere<TKey, TValue>(this Dictionary<TKey, TValue> dict, Func<KeyValuePair<TKey, TValue>, bool> predicate)
        where TKey : notnull
    {
        List<TKey>? toRemove = null;
        foreach (var kv in dict)
        {
            if (predicate(kv))
            {
                toRemove ??= new List<TKey>();
                toRemove.Add(kv.Key);
            }
        }
        if (toRemove != null)
        {
            foreach (var k in toRemove) dict.Remove(k);
        }
    }
}