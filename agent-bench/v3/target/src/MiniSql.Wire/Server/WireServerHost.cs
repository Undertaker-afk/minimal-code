using System.Net;
using System.Net.Sockets;
using MiniSql.Core;

namespace MiniSql.Wire.Server;

/// <summary>
/// Optional TCP host for the wire server. Accepts connections and serves them with
/// <see cref="WireServerSession"/> over the accepted socket stream.
/// Tests should prefer in-memory streams; this class exists for integration/runtime use.
/// </summary>
public sealed class WireServerHost : IDisposable
{
    private readonly TcpListener _listener;
    private readonly Func<IDatabase> _dbFactory;
    private readonly ServerOptions _options;
    private readonly CancellationTokenSource _cts = new();
    private readonly List<Task> _sessions = new();
    private readonly object _gate = new();
    private Task? _acceptLoop;
    private bool _disposed;

    /// <summary>Creates a TCP server host.</summary>
    /// <param name="endpoint">Endpoint to bind.</param>
    /// <param name="dbFactory">Factory that produces an IDatabase per session or shared instance.</param>
    /// <param name="options">Server options.</param>
    public WireServerHost(IPEndPoint endpoint, Func<IDatabase> dbFactory, ServerOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(endpoint);
        _dbFactory = dbFactory ?? throw new ArgumentNullException(nameof(dbFactory));
        _options = options ?? new ServerOptions();
        _options.Validate();
        _listener = new TcpListener(endpoint);
    }

    /// <summary>The local endpoint the listener is bound to (valid after Start).</summary>
    public EndPoint LocalEndPoint => _listener.LocalEndpoint;

    /// <summary>Starts listening and accepting connections.</summary>
    public void Start()
    {
        ThrowIfDisposed();
        _listener.Start();
        _acceptLoop = Task.Run(() => AcceptLoopAsync(_cts.Token));
    }

    /// <summary>Stops accepting new connections and waits briefly for active sessions.</summary>
    public void Stop()
    {
        if (_disposed) return;
        _cts.Cancel();
        try { _listener.Stop(); } catch { /* ignore */ }
        Task[] snapshot;
        lock (_gate) snapshot = _sessions.ToArray();
        try { Task.WaitAll(snapshot, TimeSpan.FromSeconds(2)); } catch { /* ignore */ }
    }

    private async Task AcceptLoopAsync(CancellationToken ct)
    {
        while (!ct.IsCancellationRequested)
        {
            TcpClient? client = null;
            try
            {
                client = await _listener.AcceptTcpClientAsync(ct).ConfigureAwait(false);
            }
            catch (OperationCanceledException) { break; }
            catch (ObjectDisposedException) { break; }
            catch (SocketException) when (ct.IsCancellationRequested) { break; }
            catch (SocketException) { continue; }

            var sessionTask = Task.Run(() => ServeClient(client, ct), CancellationToken.None);
            lock (_gate)
            {
                _sessions.RemoveAll(t => t.IsCompleted);
                _sessions.Add(sessionTask);
            }
        }
    }

    private void ServeClient(TcpClient client, CancellationToken ct)
    {
        using (client)
        using (NetworkStream stream = client.GetStream())
        {
            IDatabase? db = _dbFactory();
            try
            {
                if (db is null)
                    throw new InvalidOperationException("database factory returned null");
                var session = new WireServerSession(stream, db, _options);
                session.Run(ct);
            }
            finally
            {
                if (db is not null)
                {
                    try { db.Dispose(); } catch { /* ignore */ }
                }
            }
        }
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        Stop();
        _cts.Dispose();
    }

    private void ThrowIfDisposed()
    {
        if (_disposed) throw new ObjectDisposedException(nameof(WireServerHost));
    }
}
