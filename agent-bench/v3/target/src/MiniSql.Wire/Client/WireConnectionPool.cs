using System.Collections.Concurrent;
using MiniSql.Core;

namespace MiniSql.Wire.Client;

/// <summary>
/// Simple connection pool for <see cref="WireClient"/> instances created from a factory.
/// The pool is intentionally small and synchronous to fit embedded/test scenarios.
/// </summary>
public sealed class WireConnectionPool : IDisposable
{
    private readonly Func<WireClient> _factory;
    private readonly int _maxSize;
    private readonly ConcurrentBag<WireClient> _idle = new();
    private readonly SemaphoreSlim _gate;
    private int _created;
    private bool _disposed;

    /// <summary>Creates a pool.</summary>
    /// <param name="factory">Factory that returns an already-connected or connectable client. Pool calls Connect if needed.</param>
    /// <param name="maxSize">Maximum number of live clients.</param>
    public WireConnectionPool(Func<WireClient> factory, int maxSize = 4)
    {
        _factory = factory ?? throw new ArgumentNullException(nameof(factory));
        if (maxSize <= 0) throw new ArgumentOutOfRangeException(nameof(maxSize));
        _maxSize = maxSize;
        _gate = new SemaphoreSlim(maxSize, maxSize);
    }

    /// <summary>Current number of idle clients.</summary>
    public int IdleCount => _idle.Count;

    /// <summary>Total created clients (including checked out).</summary>
    public int CreatedCount => Volatile.Read(ref _created);

    /// <summary>Rents a connected client from the pool.</summary>
    public WireClient Rent(TimeSpan? timeout = null, CancellationToken cancellationToken = default)
    {
        ThrowIfDisposed();
        var wait = timeout ?? TimeSpan.FromSeconds(30);
        if (!_gate.Wait(wait, cancellationToken))
            throw new DbException(DbErrorCode.Busy, "timed out waiting for pooled wire connection");

        try
        {
            while (_idle.TryTake(out var existing))
            {
                if (existing.IsConnected)
                    return existing;
                SafeDispose(existing);
                Interlocked.Decrement(ref _created);
            }

            var client = _factory();
            Interlocked.Increment(ref _created);
            try
            {
                if (!client.IsConnected)
                    client.Connect(cancellationToken);
                return client;
            }
            catch
            {
                SafeDispose(client);
                Interlocked.Decrement(ref _created);
                throw;
            }
        }
        catch
        {
            _gate.Release();
            throw;
        }
    }

    /// <summary>Returns a client to the pool. Broken or terminated clients are disposed.</summary>
    public void Return(WireClient? client)
    {
        if (client is null) return;
        if (_disposed || !client.IsConnected)
        {
            SafeDispose(client);
            if (!_disposed) Interlocked.Decrement(ref _created);
            _gate.Release();
            return;
        }

        _idle.Add(client);
        _gate.Release();
    }

    /// <summary>Executes a query with a rented client and returns it to the pool.</summary>
    public QueryResult Query(string sql, CancellationToken cancellationToken = default)
    {
        var client = Rent(cancellationToken: cancellationToken);
        bool ok = false;
        try
        {
            var result = client.Query(sql, cancellationToken);
            ok = true;
            return result;
        }
        finally
        {
            if (ok) Return(client);
            else
            {
                SafeDispose(client);
                Interlocked.Decrement(ref _created);
                _gate.Release();
            }
        }
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        while (_idle.TryTake(out var c))
        {
            SafeDispose(c);
            Interlocked.Decrement(ref _created);
        }
        _gate.Dispose();
    }

    private void ThrowIfDisposed()
    {
        if (_disposed) throw new ObjectDisposedException(nameof(WireConnectionPool));
    }

    private static void SafeDispose(WireClient client)
    {
        try { client.Dispose(); } catch { /* ignore */ }
    }
}
