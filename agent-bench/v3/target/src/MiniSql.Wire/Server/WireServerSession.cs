using MiniSql.Core;
using MiniSql.Wire.Encoding;
using MiniSql.Wire.Messages;
using MiniSql.Wire.Protocol;

namespace MiniSql.Wire.Server;

/// <summary>
/// Handles a single wire protocol session against an <see cref="IDatabase"/>.
/// The session reads client messages from <paramref name="input"/> and writes
/// server messages to <paramref name="output"/>.
/// </summary>
public sealed class WireServerSession
{
    private readonly IDatabase _db;
    private readonly WireFramer _reader;
    private readonly WireFramer _writer;
    private readonly ServerOptions _options;
    private readonly ProtocolStateMachine _sm = new();
    private readonly SessionContext _ctx;
    private readonly Dictionary<string, PreparedStatement> _statements = new(StringComparer.Ordinal);
    private readonly Dictionary<string, Portal> _portals = new(StringComparer.Ordinal);

    /// <summary>Raised after each command produces a result.</summary>
    public event Action<QueryResult>? ResultProduced;

    /// <summary>Raised when the session sends an error message to the client.</summary>
    public event Action<DbException>? ErrorSent;

    /// <summary>Creates a new server session.</summary>
    public WireServerSession(Stream input, Stream output, IDatabase db, ServerOptions? options = null, IClock? clock = null)
    {
        ArgumentNullException.ThrowIfNull(input);
        ArgumentNullException.ThrowIfNull(output);
        _db = db ?? throw new ArgumentNullException(nameof(db));
        _options = options ?? new ServerOptions();
        _options.Validate();
        _reader = new WireFramer(input, _options.MaxMessageBytes);
        _writer = new WireFramer(output, _options.MaxMessageBytes);
        _ctx = new SessionContext(clock);
    }

    /// <summary>Creates a session over a single duplex stream.</summary>
    public WireServerSession(Stream duplex, IDatabase db, ServerOptions? options = null, IClock? clock = null)
        : this(duplex, duplex, db, options, clock)
    {
    }

    /// <summary>Current protocol state.</summary>
    public SessionState State => _sm.State;

    /// <summary>Session context.</summary>
    public SessionContext Context => _ctx;

    /// <summary>
    /// Runs the session loop until the client terminates or an unrecoverable I/O/protocol error occurs.
    /// Returns the terminal session state.
    /// </summary>
    public SessionState Run(CancellationToken cancellationToken = default)
    {
        try
        {
            RunStartupPhase(cancellationToken);
            if (_sm.IsTerminated) return _sm.State;
            RunCommandLoop(cancellationToken);
        }
        catch (OperationCanceledException)
        {
            TrySendError(new DbException(DbErrorCode.Interrupted, "session cancelled"));
            _sm.OnTerminate();
        }
        catch (EndOfStreamException)
        {
            _sm.OnTerminate();
        }
        catch (IOException)
        {
            _sm.OnTerminate();
        }
        catch (ObjectDisposedException)
        {
            _sm.OnTerminate();
        }
        catch (DbException ex) when (ex.Code == DbErrorCode.Corrupt || ex.Code == DbErrorCode.TooBig || ex.Code == DbErrorCode.Protocol)
        {
            TrySendError(ex);
            _sm.OnTerminate();
        }
        catch (DbException ex)
        {
            // Unexpected DB exception at session level: report and terminate.
            TrySendError(ex);
            _sm.OnTerminate();
        }

        return _sm.State;
    }

    /// <summary>Async wrapper for <see cref="Run"/>.</summary>
    public Task<SessionState> RunAsync(CancellationToken cancellationToken = default)
        => Task.Run(() => Run(cancellationToken), CancellationToken.None);

    private void RunStartupPhase(CancellationToken ct)
    {
        var first = ReadRequired(ct);
        if (first.Type == MessageType.Terminate)
        {
            _sm.OnTerminate();
            return;
        }

        if (first is not StartupMessage startup)
            throw new DbException(DbErrorCode.Protocol, $"expected Startup, got {first.Type}");

        startup.Validate();
        _sm.OnStartupReceived();
        _ctx.User = startup.User;
        _ctx.Database = startup.Database;
        foreach (var kv in startup.Parameters)
            _ctx.Properties[kv.Key] = kv.Value;

        if (!string.IsNullOrEmpty(_options.RequiredUser) &&
            !string.Equals(_options.RequiredUser, startup.User, StringComparison.Ordinal))
        {
            RejectAuth("invalid user");
            return;
        }

        if (!string.IsNullOrEmpty(_options.RequiredDatabase) &&
            !string.Equals(_options.RequiredDatabase, startup.Database, StringComparison.Ordinal))
        {
            RejectAuth("invalid database");
            return;
        }

        if (string.IsNullOrEmpty(_options.Password))
        {
            _sm.OnAuthSuccess();
            Send(new AuthOkMessage());
            Send(new ReadyMessage { TransactionStatus = _sm.ReadyStatus });
            return;
        }

        byte[] salt = AuthHelper.GenerateSalt();
        Send(new AuthChallengeMessage { Salt = salt });

        var respMsg = ReadRequired(ct);
        if (respMsg.Type == MessageType.Terminate)
        {
            _sm.OnAuthFailure();
            return;
        }

        if (respMsg is not AuthResponseMessage authResp)
        {
            RejectAuth($"expected AuthResponse, got {respMsg.Type}");
            return;
        }

        authResp.Validate();
        byte[] expected = AuthHelper.ComputeProof(_options.Password!, startup.User, startup.Database, salt);
        if (!AuthHelper.VerifyProof(expected, authResp.Proof))
        {
            RejectAuth("authentication failed");
            return;
        }

        _sm.OnAuthSuccess();
        Send(new AuthOkMessage());
        Send(new ReadyMessage { TransactionStatus = _sm.ReadyStatus });
    }

    private void RunCommandLoop(CancellationToken ct)
    {
        while (!_sm.IsTerminated)
        {
            ct.ThrowIfCancellationRequested();
            WireMessage? msg;
            try
            {
                msg = _reader.ReadMessage();
            }
            catch (EndOfStreamException)
            {
                _sm.OnTerminate();
                return;
            }
            catch (IOException)
            {
                _sm.OnTerminate();
                return;
            }

            if (msg is null)
            {
                _sm.OnTerminate();
                return;
            }

            if (msg.Type == MessageType.Terminate)
            {
                _sm.OnTerminate();
                return;
            }

            try
            {
                _sm.OnCommandReceived(msg.Type);
            }
            catch (DbException ex)
            {
                SendError(ex);
                SendReady();
                if (!_sm.IsReady) _sm.OnTerminate();
                continue;
            }

            HandleCommand(msg);
        }
    }

    private void HandleCommand(WireMessage msg)
    {
        try
        {
            // If we're in a failed transaction, only allow recovery commands.
            if (_sm.IsFailedTransaction && !IsRecoveryCommand(msg))
            {
                throw new DbException(DbErrorCode.Misuse, "cannot execute commands in failed transaction; issue ROLLBACK");
            }

            switch (msg)
            {
                case QueryMessage q:
                    HandleQuery(q);
                    break;
                case PrepareMessage p:
                    HandlePrepare(p);
                    break;
                case BindMessage b:
                    HandleBind(b);
                    break;
                case ExecuteMessage e:
                    HandleExecute(e);
                    break;
                case DescribeMessage d:
                    HandleDescribe(d);
                    break;
                default:
                    throw new DbException(DbErrorCode.Protocol, $"unexpected message {msg.Type}");
            }
        }
        catch (DbException ex)
        {
            bool inTx = SafeInTransaction();
            if (_sm.IsFailedTransaction)
            {
                _sm.OnCommandFailed(true);
                SendError(ex);
                SendReady();
                return;
            }
            _sm.OnCommandFailed(inTx);
            SendError(ex);
            SendReady();
        }
        catch (Exception ex)
        {
            bool inTx = SafeInTransaction();
            if (_sm.IsFailedTransaction)
            {
                _sm.OnCommandFailed(true);
                SendError(new DbException(DbErrorCode.Internal, ex.Message, ex));
                SendReady();
                return;
            }
            _sm.OnCommandFailed(inTx);
            SendError(new DbException(DbErrorCode.Internal, ex.Message, ex));
            SendReady();
        }
    }

    private static bool IsRecoveryCommand(WireMessage msg)
    {
        if (msg is not QueryMessage q) return false;
        var sql = q.Sql.TrimStart();
        if (sql.Length == 0) return false;
        if (sql.StartsWith("ROLLBACK", StringComparison.OrdinalIgnoreCase) ||
            sql.StartsWith("ABORT", StringComparison.OrdinalIgnoreCase))
            return true;
        return false;
    }

    private void HandleQuery(QueryMessage q)
    {
        q.Validate();
        var result = _db.Execute(q.Sql);
        _ctx.LastResult = result;
        _ctx.CommandsExecuted++;
        SendQueryResult(result, q.Sql);
        _sm.OnCommandCompleted(_db.InTransaction);
        SendReady();
    }

    private void HandlePrepare(PrepareMessage p)
    {
        p.Validate();
        _statements[p.StatementName] = new PreparedStatement(p.StatementName, p.Sql);
        // Remove portals bound to this statement name? Keep simple: overwrite statement.
        Send(new CommandCompleteMessage { Tag = "PREPARE", RowsAffected = 0 });
        _sm.OnCommandCompleted(_db.InTransaction);
        SendReady();
    }

    private void HandleBind(BindMessage b)
    {
        b.Validate();
        if (!_statements.TryGetValue(b.StatementName, out var stmt))
            throw new DbException(DbErrorCode.NotFound, $"prepared statement '{b.StatementName}' not found");

        _portals[b.PortalName] = new Portal(b.PortalName, b.StatementName, stmt.Sql, b.Parameters.ToArray());
        Send(new CommandCompleteMessage { Tag = "BIND", RowsAffected = 0 });
        _sm.OnCommandCompleted(_db.InTransaction);
        SendReady();
    }

    private void HandleExecute(ExecuteMessage e)
    {
        e.Validate();
        if (!_portals.TryGetValue(e.PortalName, out var portal))
            throw new DbException(DbErrorCode.NotFound, $"portal '{e.PortalName}' not found");

        var result = _db.Execute(portal.Sql, portal.Parameters);
        _ctx.LastResult = result;
        _ctx.CommandsExecuted++;
        SendExecutionResult(result, portal.Sql, e.MaxRows);
        _sm.OnCommandCompleted(_db.InTransaction);
        SendReady();
    }

    private void HandleDescribe(DescribeMessage d)
    {
        d.Validate();
        if (d.Target == 'S')
        {
            if (!_statements.TryGetValue(d.Name, out var stmt))
                throw new DbException(DbErrorCode.NotFound, $"prepared statement '{d.Name}' not found");
            // Best-effort describe: execute with null/defaults? No - that has side effects.
            // Return empty row description. Clients can use Query for metadata.
            Send(new RowDescriptionMessage { Columns = Array.Empty<ResultColumn>() });
            Send(new CommandCompleteMessage { Tag = "DESCRIBE", RowsAffected = 0 });
        }
        else
        {
            if (!_portals.TryGetValue(d.Name, out var portal))
                throw new DbException(DbErrorCode.NotFound, $"portal '{d.Name}' not found");
            // For a portal, try to provide metadata by executing a zero-limit probe is unsafe.
            // Instead send empty description; execution will produce real description.
            Send(new RowDescriptionMessage { Columns = Array.Empty<ResultColumn>() });
            Send(new CommandCompleteMessage { Tag = "DESCRIBE", RowsAffected = 0 });
        }

        _sm.OnCommandCompleted(_db.InTransaction);
        SendReady();
    }

    private void SendQueryResult(QueryResult result, string sql)
    {
        ResultProduced?.Invoke(result);
        string tag = MakeTag(sql, result);

        if (result.Columns.Count > 0)
        {
            Send(new RowDescriptionMessage { Columns = result.Columns.ToArray() });
            foreach (var row in result.Rows)
                Send(new DataRowMessage { Values = row.Values.ToArray() });
        }

        Send(new CommandCompleteMessage
        {
            Tag = tag,
            RowsAffected = result.RowsAffected,
            LastInsertRowId = result.LastInsertRowId,
        });
    }

    private void SendExecutionResult(QueryResult result, string sql, int maxRows)
    {
        ResultProduced?.Invoke(result);
        string tag = MakeTag(sql, result);

        if (result.Columns.Count > 0)
        {
            Send(new RowDescriptionMessage { Columns = result.Columns.ToArray() });
            int count = 0;
            foreach (var row in result.Rows)
            {
                if (maxRows > 0 && count >= maxRows) break;
                Send(new DataRowMessage { Values = row.Values.ToArray() });
                count++;
            }
        }

        Send(new CommandCompleteMessage
        {
            Tag = tag,
            RowsAffected = result.RowsAffected,
            LastInsertRowId = result.LastInsertRowId,
        });
    }

    private static string MakeTag(string sql, QueryResult result)
    {
        string verb = FirstVerb(sql);
        return verb switch
        {
            "SELECT" => $"SELECT {result.Rows.Count}",
            "INSERT" => $"INSERT {result.RowsAffected}",
            "UPDATE" => $"UPDATE {result.RowsAffected}",
            "DELETE" => $"DELETE {result.RowsAffected}",
            "CREATE" => "CREATE",
            "DROP" => "DROP",
            "ALTER" => "ALTER",
            "BEGIN" => "BEGIN",
            "COMMIT" => "COMMIT",
            "ROLLBACK" => "ROLLBACK",
            _ => verb.Length > 0 ? verb : "OK",
        };
    }

    private static string FirstVerb(string sql)
    {
        if (string.IsNullOrWhiteSpace(sql)) return "OK";
        var span = sql.AsSpan().TrimStart();
        int end = 0;
        while (end < span.Length && char.IsLetter(span[end])) end++;
        return end == 0 ? "OK" : span[..end].ToString().ToUpperInvariant();
    }

    private void SendReady()
    {
        if (_sm.IsTerminated) return;
        Send(new ReadyMessage { TransactionStatus = _sm.ReadyStatus });
    }

    private void SendError(DbException ex)
    {
        ErrorSent?.Invoke(ex);
        Send(ErrorMessage.FromException(ex));
    }

    private void TrySendError(DbException ex)
    {
        try { SendError(ex); } catch { /* ignore */ }
    }

    private void RejectAuth(string reason)
    {
        SendError(new DbException(DbErrorCode.Protocol, reason));
        _sm.OnAuthFailure();
    }

    private WireMessage ReadRequired(CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        var msg = _reader.ReadMessage();
        if (msg is null)
            throw new EndOfStreamException("unexpected EOF during session");
        return msg;
    }

    private void Send(WireMessage msg)
    {
        _writer.WriteMessage(msg);
    }

    private bool SafeInTransaction()
    {
        try { return _db.InTransaction; }
        catch { return false; }
    }
}
