using MiniSql.Core;

namespace MiniSql.Transactions;

/// <summary>
/// SQLite-style database lock manager with lock states UNLOCKED/SHARED/RESERVED/PENDING/EXCLUSIVE.
/// Busy waits are driven by an injected <see cref="IClock"/>.
/// All public operations are synchronized; blocking waits release the monitor and use
/// <see cref="Monitor.Wait(object, int)"/> / <see cref="Monitor.PulseAll(object)"/>.
/// </summary>
public sealed class DatabaseLockManager : IDisposable
{
    private readonly object _sync = new();
    private readonly IClock _clock;
    private readonly Dictionary<int, LockState> _txStates = new(); // txId -> held state
    private int _sharedCount;
    private int _reservedOwner; // txId, 0 if none
    private int _pending;
    private int _exclusiveOwner; // txId, 0 if none

    /// <summary>Creates a lock manager using the provided clock for busy timeouts.</summary>
    public DatabaseLockManager(IClock clock)
    {
        _clock = clock ?? throw new ArgumentNullException(nameof(clock));
    }

    /// <summary>Current aggregate lock state.</summary>
    public LockState State
    {
        get
        {
            lock (_sync)
            {
                if (_exclusiveOwner != 0) return LockState.Exclusive;
                if (_pending != 0) return LockState.Pending;
                if (_reservedOwner != 0) return LockState.Reserved;
                if (_sharedCount > 0) return LockState.Shared;
                return LockState.Unlocked;
            }
        }
    }

    /// <summary>Number of active shared holders.</summary>
    public int SharedCount { get { lock (_sync) return _sharedCount; } }

    /// <summary>Transaction holding RESERVED, or 0.</summary>
    public int ReservedOwner { get { lock (_sync) return _reservedOwner; } }

    /// <summary>Transaction holding EXCLUSIVE, or 0.</summary>
    public int ExclusiveOwner { get { lock (_sync) return _exclusiveOwner; } }

    /// <summary>
    /// Acquire SHARED lock for a transaction. Blocks while PENDING/EXCLUSIVE is held by another.
    /// </summary>
    public void AcquireShared(int txId, int busyTimeoutMs = 0)
    {
        if (txId <= 0) throw new ArgumentOutOfRangeException(nameof(txId));
        if (busyTimeoutMs < 0) throw new ArgumentOutOfRangeException(nameof(busyTimeoutMs));

        long start = _clock.NowMillis;
        long wallStart = Environment.TickCount64;
        lock (_sync)
        {
            while (true)
            {
                ThrowIfDisposed();
                if (_txStates.TryGetValue(txId, out var held))
                {
                    if (held is LockState.Shared or LockState.Reserved or LockState.Pending or LockState.Exclusive)
                        return;
                }

                bool blocked = _exclusiveOwner != 0 && _exclusiveOwner != txId;
                // PENDING blocks new shared locks (writer waiting for readers to drain).
                blocked |= _pending != 0 && _reservedOwner != txId && _exclusiveOwner != txId;

                if (!blocked)
                {
                    if (!_txStates.ContainsKey(txId))
                    {
                        _txStates[txId] = LockState.Shared;
                        _sharedCount++;
                    }
                    return;
                }

                WaitWithTimeout(start, busyTimeoutMs, "SHARED", wallStart);
            }
        }
    }

    /// <summary>
    /// Acquire RESERVED lock for a transaction. Requires at least SHARED (or acquires SHARED implicitly).
    /// Only one RESERVED lock may exist.
    /// </summary>
    public void AcquireReserved(int txId, int busyTimeoutMs = 0)
    {
        if (txId <= 0) throw new ArgumentOutOfRangeException(nameof(txId));
        if (busyTimeoutMs < 0) throw new ArgumentOutOfRangeException(nameof(busyTimeoutMs));

        long start = _clock.NowMillis;
        long wallStart = Environment.TickCount64;
        lock (_sync)
        {
            while (true)
            {
                ThrowIfDisposed();
                if (_txStates.TryGetValue(txId, out var held))
                {
                    if (held is LockState.Reserved or LockState.Pending or LockState.Exclusive) return;
                    if (held == LockState.Shared)
                    {
                        // upgrade shared -> reserved if no other reserved
                        if (_reservedOwner == 0 || _reservedOwner == txId)
                        {
                            _reservedOwner = txId;
                            _txStates[txId] = LockState.Reserved;
                            return;
                        }
                    }
                }
                else
                {
                    // Implicitly acquire shared first if possible.
                    bool sharedBlocked = (_exclusiveOwner != 0 && _exclusiveOwner != txId)
                        || (_pending != 0 && _reservedOwner != txId && _exclusiveOwner != txId);
                    if (!sharedBlocked && (_reservedOwner == 0 || _reservedOwner == txId))
                    {
                        _txStates[txId] = LockState.Reserved;
                        _sharedCount++;
                        _reservedOwner = txId;
                        return;
                    }
                }

                bool blocked = (_reservedOwner != 0 && _reservedOwner != txId)
                    || (_exclusiveOwner != 0 && _exclusiveOwner != txId);
                if (!blocked && _txStates.TryGetValue(txId, out var h) && h == LockState.Shared)
                {
                    _reservedOwner = txId;
                    _txStates[txId] = LockState.Reserved;
                    return;
                }

                WaitWithTimeout(start, busyTimeoutMs, "RESERVED", wallStart);
            }
        }
    }

    /// <summary>
    /// Acquire PENDING lock state: signals intent to upgrade to EXCLUSIVE and blocks new SHARED locks.
    /// Caller must hold RESERVED.
    /// </summary>
    public void AcquirePending(int txId, int busyTimeoutMs = 0)
    {
        if (txId <= 0) throw new ArgumentOutOfRangeException(nameof(txId));
        if (busyTimeoutMs < 0) throw new ArgumentOutOfRangeException(nameof(busyTimeoutMs));
        long start = _clock.NowMillis;
        long wallStart = Environment.TickCount64;
        lock (_sync)
        {
            while (true)
            {
                ThrowIfDisposed();
                if (_txStates.TryGetValue(txId, out var held))
                {
                    if (held == LockState.Exclusive) return;
                    if (held == LockState.Pending) return;
                    if (held == LockState.Reserved)
                    {
                        _pending = 1;
                        _txStates[txId] = LockState.Pending;
                        return;
                    }
                }
                if (_reservedOwner == txId)
                {
                    _pending = 1;
                    _txStates[txId] = LockState.Pending;
                    return;
                }
                if (_exclusiveOwner == txId)
                {
                    _txStates[txId] = LockState.Exclusive;
                    return;
                }
                if (_reservedOwner == 0 && (_exclusiveOwner == 0 || _exclusiveOwner == txId))
                {
                    if (!_txStates.ContainsKey(txId))
                    {
                        _txStates[txId] = LockState.Shared;
                        _sharedCount++;
                    }
                    _reservedOwner = txId;
                    _pending = 1;
                    _txStates[txId] = LockState.Pending;
                    return;
                }
                WaitWithTimeout(start, busyTimeoutMs, "PENDING", wallStart);
            }
        }
    }

    /// <summary>
    /// Acquire EXCLUSIVE lock. Transaction must hold RESERVED (or will acquire through SHARED/RESERVED).
    /// Waits until all other SHARED holders release.
    /// </summary>
    public void AcquireExclusive(int txId, int busyTimeoutMs = 0)
    {
        if (txId <= 0) throw new ArgumentOutOfRangeException(nameof(txId));
        if (busyTimeoutMs < 0) throw new ArgumentOutOfRangeException(nameof(busyTimeoutMs));

        long start = _clock.NowMillis;
        long wallStart = Environment.TickCount64;
        lock (_sync)
        {
            while (true)
            {
                ThrowIfDisposed();
                if (_exclusiveOwner == txId)
                {
                    _txStates[txId] = LockState.Exclusive;
                    return;
                }

                // Ensure we hold RESERVED/PENDING on path to EXCLUSIVE.
                EnsureReservedForExclusive(txId);

                // Mark pending to block new shared locks.
                if (_reservedOwner == txId && _exclusiveOwner != txId)
                {
                    _pending = 1;
                    if (_txStates.TryGetValue(txId, out var s) && s == LockState.Reserved)
                        _txStates[txId] = LockState.Pending;
                }

                // Can get exclusive only when this tx is the sole shared holder.
                int otherShared = _sharedCount - (_txStates.ContainsKey(txId) ? 1 : 0);
                if (_reservedOwner == txId && otherShared <= 0 && _exclusiveOwner == 0)
                {
                    _pending = 0;
                    _exclusiveOwner = txId;
                    _txStates[txId] = LockState.Exclusive;
                    return;
                }

                WaitWithTimeout(start, busyTimeoutMs, "EXCLUSIVE", wallStart);
            }
        }
    }

    private void EnsureReservedForExclusive(int txId)
    {
        if (_txStates.TryGetValue(txId, out var held))
        {
            if (held is LockState.Reserved or LockState.Pending or LockState.Exclusive) return;
            if (held == LockState.Shared)
            {
                if (_reservedOwner == 0 || _reservedOwner == txId)
                {
                    _reservedOwner = txId;
                    _txStates[txId] = LockState.Reserved;
                    return;
                }
            }
        }
        else
        {
            if (_reservedOwner == 0 && _exclusiveOwner == 0 && _pending == 0)
            {
                _txStates[txId] = LockState.Reserved;
                _sharedCount++;
                _reservedOwner = txId;
            }
        }
    }

private void WaitWithTimeout(long start, int busyTimeoutMs, string target, long wallStart = -1)
        {
            long elapsed = _clock.NowMillis - start;
            if (busyTimeoutMs <= 0 || elapsed >= busyTimeoutMs)
            {
                throw new DbException(DbErrorCode.Busy,
                    $"database is locked: timed out waiting for {target} lock after {Math.Max(0, elapsed)}ms");
            }

            int remaining = (int)Math.Min(int.MaxValue, (long)busyTimeoutMs - elapsed);
            int waitMs = Math.Clamp(remaining, 1, 25);
            long wallBefore = Environment.TickCount64;
            bool signaled = Monitor.Wait(_sync, waitMs);
            long wallAfter = Environment.TickCount64 - wallBefore;
            // Honor timeout by logical clock; also bound by wall-clock to prevent infinite spin on frozen clocks.
            if (busyTimeoutMs <= 0 || _clock.NowMillis - start >= busyTimeoutMs)
            {
                throw new DbException(DbErrorCode.Busy,
                    $"database is locked: timed out waiting for {target} lock after {Math.Max(0, _clock.NowMillis - start)}ms");
            }
            // If a wall-clock start was supplied, also honor wall-clock elapsed across iterations.
            if (wallStart >= 0 && Environment.TickCount64 - wallStart >= busyTimeoutMs)
            {
                throw new DbException(DbErrorCode.Busy,
                    $"database is locked: timed out waiting for {target} lock after {busyTimeoutMs}ms (wall-clock)");
            }
        }

    /// <summary>Release any lock held by the transaction.</summary>
    public void Release(int txId)
    {
        if (txId <= 0) return;
        lock (_sync)
        {
            if (!_txStates.TryGetValue(txId, out var held)) return;

            _txStates.Remove(txId);
            if (held is LockState.Shared or LockState.Reserved or LockState.Pending or LockState.Exclusive)
            {
                if (_sharedCount > 0) _sharedCount--;
            }
            if (_reservedOwner == txId) _reservedOwner = 0;
            if (_exclusiveOwner == txId) _exclusiveOwner = 0;
            if (_reservedOwner == 0 && _exclusiveOwner == 0) _pending = 0;

            Monitor.PulseAll(_sync);
        }
    }

    /// <summary>Downgrade EXCLUSIVE to SHARED (used in some commit protocols).</summary>
    public void DowngradeExclusiveToShared(int txId)
    {
        lock (_sync)
        {
            if (_exclusiveOwner != txId) return;
            _exclusiveOwner = 0;
            _pending = 0;
            _reservedOwner = 0;
            _txStates[txId] = LockState.Shared;
            if (_sharedCount <= 0) _sharedCount = 1;
            Monitor.PulseAll(_sync);
        }
    }

    /// <summary>Returns the lock state held by a transaction.</summary>
    public LockState GetLockState(int txId)
    {
        lock (_sync)
        {
            return _txStates.TryGetValue(txId, out var s) ? s : LockState.Unlocked;
        }
    }

    private bool _disposed;
    private void ThrowIfDisposed()
    {
        if (_disposed) throw new ObjectDisposedException(nameof(DatabaseLockManager));
    }

    /// <summary>Disposes the lock manager and wakes waiters.</summary>
    public void Dispose()
    {
        lock (_sync)
        {
            if (_disposed) return;
            _disposed = true;
            _txStates.Clear();
            _sharedCount = 0;
            _reservedOwner = 0;
            _exclusiveOwner = 0;
            _pending = 0;
            Monitor.PulseAll(_sync);
        }
    }
}