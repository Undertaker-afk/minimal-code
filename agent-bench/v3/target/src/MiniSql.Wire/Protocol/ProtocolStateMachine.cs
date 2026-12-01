using MiniSql.Core;
using MiniSql.Wire.Messages;

namespace MiniSql.Wire.Protocol;

/// <summary>
/// Protocol state machine for the server session.
/// Enforces valid message sequences and state transitions.
/// </summary>
public sealed class ProtocolStateMachine
{
    private SessionState _state = SessionState.AwaitingStartup;

    /// <summary>Current protocol state.</summary>
    public SessionState State => _state;

    /// <summary>True when the session is in a failed transaction and only rollback/simple recovery is sensible.</summary>
    public bool IsFailedTransaction => _state == SessionState.FailedTransaction;

    // True while processing a command that arrived in the failed-transaction state.
    private bool _processingFromFailed;

    /// <summary>True when a transaction is active (normal or failed).</summary>
    public bool InTransaction => _state is SessionState.InTransaction or SessionState.FailedTransaction;

    /// <summary>True when the session can accept query/extended protocol commands.</summary>
    public bool IsReady => _state is SessionState.Ready or SessionState.InTransaction or SessionState.FailedTransaction;

    /// <summary>True when the session has terminated.</summary>
    public bool IsTerminated => _state == SessionState.Terminated;

    /// <summary>Marks startup as received and moves to Auth state.</summary>
    public void OnStartupReceived()
    {
        if (_state != SessionState.AwaitingStartup)
            throw new DbException(DbErrorCode.Protocol, $"Startup not allowed in state {_state}");
        _state = SessionState.AwaitingAuth;
    }

    /// <summary>Marks authentication success and moves to Ready state.</summary>
    public void OnAuthSuccess()
    {
        if (_state != SessionState.AwaitingAuth)
            throw new DbException(DbErrorCode.Protocol, $"AuthOk not allowed in state {_state}");
        _state = SessionState.Ready;
    }

    /// <summary>Marks authentication failure and terminates the session.</summary>
    public void OnAuthFailure()
    {
        if (_state != SessionState.AwaitingAuth)
            throw new DbException(DbErrorCode.Protocol, $"AuthFailure not allowed in state {_state}");
        _state = SessionState.Terminated;
    }

    /// <summary>Validates that a command message is allowed in the current state.</summary>
    public void OnCommandReceived(MessageType type)
    {
        if (_state == SessionState.Terminated)
            throw new DbException(DbErrorCode.Protocol, "session is terminated");
        if (_state is SessionState.AwaitingStartup or SessionState.AwaitingAuth)
            throw new DbException(DbErrorCode.Protocol, $"message {type} not allowed during {StateName()}");

switch (type)
    {
        case MessageType.Query:
        case MessageType.Prepare:
        case MessageType.Bind:
        case MessageType.Execute:
        case MessageType.Describe:
            if (_state != SessionState.Ready && _state != SessionState.InTransaction && _state != SessionState.FailedTransaction && _state != SessionState.Processing)
                throw new DbException(DbErrorCode.Protocol, $"message {type} not allowed in state {_state}");
            _processingFromFailed = _state == SessionState.FailedTransaction;
            _state = SessionState.Processing;
            break;
            case MessageType.Terminate:
                if (!IsReady && _state != SessionState.Processing)
                    throw new DbException(DbErrorCode.Protocol, "terminate not allowed in current state");
                break;
            default:
                throw new DbException(DbErrorCode.Protocol, $"unexpected client message {type}");
        }
    }

    /// <summary>Transitions after a command completes successfully.</summary>
    public void OnCommandCompleted(bool inTransaction)
    {
        _processingFromFailed = false;
        _state = inTransaction ? SessionState.InTransaction : SessionState.Ready;
    }

    /// <summary>Transitions after a command fails.</summary>
    public void OnCommandFailed(bool inTransaction)
    {
        _processingFromFailed = false;
        _state = inTransaction ? SessionState.FailedTransaction : SessionState.Ready;
    }

    /// <summary>Transitions after explicit rollback in failed-transaction state.</summary>
    public void OnRollbackCompleted()
    {
        if (_state is not (SessionState.InTransaction or SessionState.FailedTransaction))
            throw new DbException(DbErrorCode.Protocol, "rollback completed outside transaction");
        _processingFromFailed = false;
        _state = SessionState.Ready;
    }

    /// <summary>Marks session as terminated.</summary>
    public void OnTerminate()
    {
        _state = SessionState.Terminated;
    }

    /// <summary>Returns the Ready message status character for the current state.</summary>
    public char ReadyStatus => _state switch
    {
        SessionState.InTransaction => 'T',
        SessionState.FailedTransaction => 'E',
        SessionState.Processing => 'I',
        _ => 'I',
    };

    private string StateName() => _state switch
    {
        SessionState.AwaitingStartup => "startup",
        SessionState.AwaitingAuth => "auth",
        _ => _state.ToString().ToLowerInvariant(),
    };
}
