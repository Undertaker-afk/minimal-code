using System.Collections.Concurrent;
using System.IO;
using MiniSql.Core;
using MiniSql.Wire.Client;
using MiniSql.Wire.Protocol;
using MiniSql.Wire.Server;

namespace MiniSql.Wire.Tests;

internal sealed class FakeDatabase : IDatabase
{
    private readonly object _gate = new();
    private readonly List<string> _executed = new();
    private readonly Queue<Func<string, IReadOnlyList<SqlValue>?, QueryResult>> _scripted = new();
    private bool _inTransaction;
    private bool _disposed;

    public List<string> Executed
    {
        get { lock (_gate) return _executed.ToList(); }
    }

    public Func<string, IReadOnlyList<SqlValue>?, QueryResult>? Handler { get; set; }
    public Action? OnExecute { get; set; }

    public void EnqueueResult(QueryResult result)
    {
        lock (_gate) _scripted.Enqueue((_, _) => result);
    }

    public void EnqueueHandler(Func<string, IReadOnlyList<SqlValue>?, QueryResult> handler)
    {
        lock (_gate) _scripted.Enqueue(handler);
    }

    public bool InTransaction
    {
        get { lock (_gate) return _inTransaction; }
    }

    public IReadOnlyList<string> TableNames() => Array.Empty<string>();

    public QueryResult Execute(string sql, IReadOnlyList<SqlValue>? parameters = null)
    {
        OnExecute?.Invoke();
        lock (_gate)
        {
            if (_disposed) throw new ObjectDisposedException(nameof(FakeDatabase));
            _executed.Add(sql);

            if (_scripted.Count > 0)
            {
                var fn = _scripted.Dequeue();
                var r = fn(sql, parameters);
                UpdateTransactionState(sql, r);
                return r;
            }

            if (Handler is not null)
            {
                var r = Handler(sql, parameters);
                UpdateTransactionState(sql, r);
                return r;
            }

            var result = DefaultResult(sql);
            UpdateTransactionState(sql, result);
            return result;
        }
    }

    private QueryResult DefaultResult(string sql)
    {
        string verb = FirstVerb(sql);
        return verb switch
        {
            "SELECT" => new QueryResult(
                new[] { new ResultColumn("value", SqlType.Integer) },
                new[] { new Row(SqlValue.FromInteger(1)) },
                0),
            "INSERT" => QueryResult.Affected(1, 1),
            "UPDATE" => QueryResult.Affected(1),
            "DELETE" => QueryResult.Affected(0),
            "BEGIN" => QueryResult.Affected(0),
            "COMMIT" => QueryResult.Affected(0),
            "ROLLBACK" => QueryResult.Affected(0),
            _ => QueryResult.Affected(0),
        };
    }

    private void UpdateTransactionState(string sql, QueryResult _)
    {
        string verb = FirstVerb(sql);
        if (verb == "BEGIN") _inTransaction = true;
        else if (verb is "COMMIT" or "ROLLBACK") _inTransaction = false;
    }

    private static string FirstVerb(string sql)
    {
        var span = sql.AsSpan().TrimStart();
        int end = 0;
        while (end < span.Length && char.IsLetter(span[end])) end++;
        return end == 0 ? "" : span[..end].ToString().ToUpperInvariant();
    }

    public void Dispose()
    {
        lock (_gate) _disposed = true;
    }
}

/// <summary>
/// In-memory full-duplex byte pipe. Each side writes to the other's read buffer.
/// </summary>
internal sealed class DuplexPipe : IDisposable
{
    private readonly BlockingStream _aToB = new();
    private readonly BlockingStream _bToA = new();

    public Stream EndpointA { get; }
    public Stream EndpointB { get; }

    public DuplexPipe()
    {
        EndpointA = new DuplexEndpoint(_bToA, _aToB);
        EndpointB = new DuplexEndpoint(_aToB, _bToA);
    }

    public void Dispose()
    {
        EndpointA.Dispose();
        EndpointB.Dispose();
    }

    private sealed class DuplexEndpoint : Stream
    {
        private readonly BlockingStream _read;
        private readonly BlockingStream _write;

        public DuplexEndpoint(BlockingStream read, BlockingStream write)
        {
            _read = read;
            _write = write;
        }

        public override bool CanRead => true;
        public override bool CanSeek => false;
        public override bool CanWrite => true;
        public override long Length => throw new NotSupportedException();
        public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }

        public override void Flush() { }

        public override int Read(byte[] buffer, int offset, int count) => _read.Read(buffer, offset, count);
        public override Task<int> ReadAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken)
            => _read.ReadAsync(buffer, offset, count, cancellationToken);
        public override ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancellationToken = default)
            => _read.ReadAsync(buffer, cancellationToken);

        public override void Write(byte[] buffer, int offset, int count) => _write.Write(buffer, offset, count);
        public override Task WriteAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken)
            => _write.WriteAsync(buffer, offset, count, cancellationToken);
        public override ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken cancellationToken = default)
            => _write.WriteAsync(buffer, cancellationToken);

        public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
        public override void SetLength(long value) => throw new NotSupportedException();

        protected override void Dispose(bool disposing)
        {
            if (disposing)
            {
                _read.Complete();
                _write.Complete();
            }
            base.Dispose(disposing);
        }
    }
}

/// <summary>
/// Simple blocking in-memory stream supporting one writer and one reader.
/// </summary>
internal sealed class BlockingStream : Stream
{
    private readonly object _gate = new();
    private readonly Queue<byte[]> _chunks = new();
    private int _offsetInChunk;
    private bool _completed;
    private bool _disposed;

    public override bool CanRead => true;
    public override bool CanSeek => false;
    public override bool CanWrite => true;
    public override bool CanTimeout => true;
    public override int ReadTimeout { get; set; } = Timeout.Infinite;
    public override int WriteTimeout { get; set; } = Timeout.Infinite;
    public override long Length => throw new NotSupportedException();
    public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }

    public override void Flush() { }

    public void Complete()
    {
        lock (_gate)
        {
            _completed = true;
            Monitor.PulseAll(_gate);
        }
    }

    public override int Read(byte[] buffer, int offset, int count)
    {
        if (buffer is null) throw new ArgumentNullException(nameof(buffer));
        if (offset < 0 || count < 0 || offset + count > buffer.Length) throw new ArgumentOutOfRangeException();
        if (count == 0) return 0;

        lock (_gate)
        {
            while (_chunks.Count == 0 && !_completed && !_disposed)
            {
                if (ReadTimeout == Timeout.Infinite)
                {
                    Monitor.Wait(_gate);
                }
                else
                {
                    if (!Monitor.Wait(_gate, ReadTimeout))
                        throw new IOException("read timed out");
                }
            }

            if (_chunks.Count == 0) return 0; // EOF

            var chunk = _chunks.Peek();
            int avail = chunk.Length - _offsetInChunk;
            int toCopy = Math.Min(avail, count);
            Buffer.BlockCopy(chunk, _offsetInChunk, buffer, offset, toCopy);
            _offsetInChunk += toCopy;
            if (_offsetInChunk >= chunk.Length)
            {
                _chunks.Dequeue();
                _offsetInChunk = 0;
            }
            return toCopy;
        }
    }

    public override void Write(byte[] buffer, int offset, int count)
    {
        if (buffer is null) throw new ArgumentNullException(nameof(buffer));
        if (offset < 0 || count < 0 || offset + count > buffer.Length) throw new ArgumentOutOfRangeException();
        if (count == 0) return;

        var copy = new byte[count];
        Buffer.BlockCopy(buffer, offset, copy, 0, count);
        lock (_gate)
        {
            if (_completed || _disposed) throw new IOException("stream completed");
            _chunks.Enqueue(copy);
            Monitor.PulseAll(_gate);
        }
    }

    public override Task<int> ReadAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken)
        => Task.FromResult(Read(buffer, offset, count));
    public override ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancellationToken = default)
    {
        var tmp = new byte[buffer.Length];
        int n = Read(tmp, 0, tmp.Length);
        tmp.AsMemory(0, n).CopyTo(buffer);
        return ValueTask.FromResult(n);
    }

    public override Task WriteAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken)
    {
        Write(buffer, offset, count);
        return Task.CompletedTask;
    }

    public override ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken cancellationToken = default)
    {
        Write(buffer.ToArray(), 0, buffer.Length);
        return ValueTask.CompletedTask;
    }

    public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
    public override void SetLength(long value) => throw new NotSupportedException();

    protected override void Dispose(bool disposing)
    {
        if (disposing)
        {
            lock (_gate)
            {
                _disposed = true;
                _completed = true;
                Monitor.PulseAll(_gate);
            }
        }
        base.Dispose(disposing);
    }
}

internal static class TestHelpers
{
    public static (WireClient client, Task<SessionState> serverTask, FakeDatabase db, DuplexPipe pipe) StartSession(
        ServerOptions? serverOptions = null,
        WireClientOptions? clientOptions = null,
        FakeDatabase? db = null)
    {
        db ??= new FakeDatabase();
        var pipe = new DuplexPipe();
        var session = new WireServerSession(pipe.EndpointB, db, serverOptions);
        var serverTask = Task.Run(() => session.Run());
        var client = new WireClient(pipe.EndpointA, clientOptions ?? new WireClientOptions());
        client.Connect();
        return (client, serverTask, db, pipe);
    }

    public static QueryResult ScalarInt(long value, string name = "v") =>
        new(new[] { new ResultColumn(name, SqlType.Integer) }, new[] { new Row(SqlValue.FromInteger(value)) }, 0);
}
