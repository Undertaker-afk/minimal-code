using MiniSql.Core;
using MiniSql.Wire.Encoding;
using MiniSql.Wire.Messages;
using MiniSql.Wire.Protocol;

namespace MiniSql.Wire.Client;

/// <summary>
/// Client-side wire protocol implementation. Connects over caller-provided streams,
/// performs startup/auth handshake, and executes queries and prepared statements.
/// </summary>
public sealed class WireClient : IDisposable
{
    private readonly Stream _input;
    private readonly Stream _output;
    private readonly bool _ownsStreams;
    private readonly WireFramer _reader;
    private readonly WireFramer _writer;
    private readonly WireClientOptions _options;
    private bool _connected;
    private bool _terminated;
    private char _transactionStatus = 'I';
    private int _stmtCounter;

    /// <summary>Creates a client over separate input and output streams.</summary>
    public WireClient(Stream input, Stream output, WireClientOptions? options = null, bool ownsStreams = false)
    {
        _input = input ?? throw new ArgumentNullException(nameof(input));
        _output = output ?? throw new ArgumentNullException(nameof(output));
        _options = options ?? new WireClientOptions();
        _options.Validate();
        _ownsStreams = ownsStreams;
        _reader = new WireFramer(_input, _options.MaxMessageBytes);
        _writer = new WireFramer(_output, _options.MaxMessageBytes);
        ConfigureTimeouts();
    }

    /// <summary>Creates a client over a single duplex stream.</summary>
    public WireClient(Stream duplex, WireClientOptions? options = null, bool ownsStreams = false)
        : this(duplex, duplex, options, ownsStreams)
    {
    }

    /// <summary>True when the handshake completed successfully and session is not terminated.</summary>
    public bool IsConnected => _connected && !_terminated;

    /// <summary>Current server-reported transaction status: 'I', 'T', or 'E'.</summary>
    public char TransactionStatus => _transactionStatus;

    /// <summary>True when server reports an active transaction.</summary>
    public bool InTransaction => _transactionStatus is 'T' or 'E';

    /// <summary>
    /// Performs the startup/auth handshake.
    /// </summary>
    public void Connect(CancellationToken cancellationToken = default)
    {
        EnsureNotTerminated();
        if (_connected) throw DbException.Misuse("client is already connected");

        var startup = new StartupMessage
        {
            ProtocolVersion = WireConstants.ProtocolVersion,
            User = _options.User,
            Database = _options.Database,
            Parameters = _options.Parameters ?? new Dictionary<string, string>(),
        };
        Send(startup, cancellationToken);

        while (true)
        {
            var msg = ReadExpected(cancellationToken);
            switch (msg)
            {
                case AuthChallengeMessage challenge:
                    HandleAuthChallenge(challenge, cancellationToken);
                    break;
                case AuthOkMessage:
                    // wait for Ready
                    break;
                case ReadyMessage ready:
                    ready.Validate();
                    _transactionStatus = ready.TransactionStatus;
                    _connected = true;
                    return;
                case ErrorMessage err:
                    _terminated = true;
                    throw err.ToException();
                default:
                    throw new DbException(DbErrorCode.Protocol, $"unexpected message during connect: {msg.Type}");
            }
        }
    }

    /// <summary>Async connect wrapper.</summary>
    public Task ConnectAsync(CancellationToken cancellationToken = default)
        => Task.Run(() => Connect(cancellationToken), CancellationToken.None);

    /// <summary>Executes a simple query and returns a materialized result.</summary>
    public QueryResult Query(string sql, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(sql);
        EnsureConnected();
        Send(new QueryMessage { Sql = sql }, cancellationToken);
        return ReadQueryResult(cancellationToken);
    }

    /// <summary>Async query wrapper.</summary>
    public Task<QueryResult> QueryAsync(string sql, CancellationToken cancellationToken = default)
        => Task.Run(() => Query(sql, cancellationToken), CancellationToken.None);

    /// <summary>
    /// Executes a prepared statement flow: Prepare -> Bind -> Execute.
    /// The statement name is client-generated and cleaned up on dispose by connection termination.
    /// </summary>
    public QueryResult ExecutePrepared(string sql, IReadOnlyList<SqlValue>? parameters = null, int maxRows = 0, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(sql);
        EnsureConnected();
        parameters ??= Array.Empty<SqlValue>();

        string stmtName = $"_s{++_stmtCounter}";
        string portalName = $"_p{_stmtCounter}";

        Send(new PrepareMessage { StatementName = stmtName, Sql = sql }, cancellationToken);
        DrainToReady(cancellationToken);

        Send(new BindMessage { PortalName = portalName, StatementName = stmtName, Parameters = parameters.ToArray() }, cancellationToken);
        DrainToReady(cancellationToken);

        Send(new ExecuteMessage { PortalName = portalName, MaxRows = maxRows }, cancellationToken);
        return ReadQueryResult(cancellationToken);
    }

    /// <summary>Async prepared execute wrapper.</summary>
    public Task<QueryResult> ExecutePreparedAsync(string sql, IReadOnlyList<SqlValue>? parameters = null, int maxRows = 0, CancellationToken cancellationToken = default)
        => Task.Run(() => ExecutePrepared(sql, parameters, maxRows, cancellationToken), CancellationToken.None);

    /// <summary>Describes a prepared statement or portal. Returns row description columns (may be empty).</summary>
    public IReadOnlyList<ResultColumn> Describe(char target, string name, CancellationToken cancellationToken = default)
    {
        EnsureConnected();
        Send(new DescribeMessage { Target = target, Name = name ?? string.Empty }, cancellationToken);
        return ReadDescribeResult(cancellationToken);
    }

    /// <summary>Sends Terminate and closes streams.</summary>
    public void Close()
    {
        if (_terminated) return;
        try
        {
            if (_connected)
                Send(new TerminateMessage(), CancellationToken.None);
        }
        catch
        {
            // ignore write failures on close
        }
        finally
        {
            _terminated = true;
            _connected = false;
            if (_ownsStreams)
            {
                try { _input.Dispose(); } catch { }
                if (!ReferenceEquals(_input, _output))
                {
                    try { _output.Dispose(); } catch { }
                }
            }
        }
    }

    /// <inheritdoc />
    public void Dispose() => Close();

    private void HandleAuthChallenge(AuthChallengeMessage challenge, CancellationToken ct)
    {
        challenge.Validate();
        if (string.IsNullOrEmpty(_options.Password))
            throw new DbException(DbErrorCode.Protocol, "server requested authentication but no password was configured");

        byte[] proof = AuthHelper.ComputeProof(_options.Password!, _options.User, _options.Database, challenge.Salt);
        Send(new AuthResponseMessage { Proof = proof }, ct);
    }

    private QueryResult ReadQueryResult(CancellationToken ct)
    {
        List<ResultColumn>? columns = null;
        var rows = new List<Row>();
        long rowsAffected = 0;
        long? lastInsertRowId = null;
        DbException? pendingError = null;

        while (true)
        {
            var msg = ReadExpected(ct);
            switch (msg)
            {
                case RowDescriptionMessage rd:
                    columns = rd.Columns.ToList();
                    break;
                case DataRowMessage dr:
                    rows.Add(new Row(dr.Values.ToArray()));
                    break;
                case CommandCompleteMessage cc:
                    rowsAffected = cc.RowsAffected;
                    lastInsertRowId = cc.LastInsertRowId;
                    break;
                case ErrorMessage err:
                    pendingError = err.ToException();
                    break;
                case ReadyMessage ready:
                    ready.Validate();
                    _transactionStatus = ready.TransactionStatus;
                    if (pendingError is not null) throw pendingError;
                    return new QueryResult(
                        (IReadOnlyList<ResultColumn>?)columns ?? Array.Empty<ResultColumn>(),
                        rows,
                        rowsAffected,
                        lastInsertRowId);
                default:
                    throw new DbException(DbErrorCode.Protocol, $"unexpected message in query result: {msg.Type}");
            }
        }
    }

    private IReadOnlyList<ResultColumn> ReadDescribeResult(CancellationToken ct)
    {
        List<ResultColumn> columns = new();
        DbException? pendingError = null;

        while (true)
        {
            var msg = ReadExpected(ct);
            switch (msg)
            {
                case RowDescriptionMessage rd:
                    columns = rd.Columns.ToList();
                    break;
                case CommandCompleteMessage:
                    break;
                case ErrorMessage err:
                    pendingError = err.ToException();
                    break;
                case ReadyMessage ready:
                    ready.Validate();
                    _transactionStatus = ready.TransactionStatus;
                    if (pendingError is not null) throw pendingError;
                    return columns;
                default:
                    throw new DbException(DbErrorCode.Protocol, $"unexpected message in describe result: {msg.Type}");
            }
        }
    }

    private void DrainToReady(CancellationToken ct)
    {
        DbException? pendingError = null;
        while (true)
        {
            var msg = ReadExpected(ct);
            switch (msg)
            {
                case ErrorMessage err:
                    pendingError = err.ToException();
                    break;
                case ReadyMessage ready:
                    ready.Validate();
                    _transactionStatus = ready.TransactionStatus;
                    if (pendingError is not null) throw pendingError;
                    return;
                case CommandCompleteMessage:
                case RowDescriptionMessage:
                case DataRowMessage:
                    // ignore; we'll return on Ready
                    break;
                default:
                    throw new DbException(DbErrorCode.Protocol, $"unexpected message while draining: {msg.Type}");
            }
        }
    }

    private WireMessage ReadExpected(CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        WireMessage? msg;
        try
        {
            msg = _reader.ReadMessage();
        }
        catch (EndOfStreamException ex)
        {
            _terminated = true;
            _connected = false;
            throw new DbException(DbErrorCode.IoError, "server closed connection", ex);
        }
        catch (IOException ex)
        {
            _terminated = true;
            _connected = false;
            throw new DbException(DbErrorCode.IoError, "wire read failed", ex);
        }

        if (msg is null)
        {
            _terminated = true;
            _connected = false;
            throw new DbException(DbErrorCode.IoError, "server closed connection");
        }
        return msg;
    }

    private void Send(WireMessage msg, CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        try
        {
            _writer.WriteMessage(msg);
        }
        catch (EndOfStreamException ex)
        {
            _terminated = true;
            _connected = false;
            throw new DbException(DbErrorCode.IoError, "server closed connection", ex);
        }
        catch (IOException ex)
        {
            _terminated = true;
            _connected = false;
            throw new DbException(DbErrorCode.IoError, "wire write failed", ex);
        }
        catch (ObjectDisposedException ex)
        {
            _terminated = true;
            _connected = false;
            throw new DbException(DbErrorCode.IoError, "connection disposed", ex);
        }
    }

    private void EnsureConnected()
    {
        EnsureNotTerminated();
        if (!_connected) throw DbException.Misuse("client is not connected");
    }

    private void EnsureNotTerminated()
    {
        if (_terminated) throw DbException.Misuse("client session is terminated");
    }

    private void ConfigureTimeouts()
    {
        if (_input.CanTimeout)
        {
            if (_options.ReceiveTimeoutMs > 0) _input.ReadTimeout = _options.ReceiveTimeoutMs;
        }
        if (_output.CanTimeout)
        {
            if (_options.SendTimeoutMs > 0) _output.WriteTimeout = _options.SendTimeoutMs;
        }
    }
}
