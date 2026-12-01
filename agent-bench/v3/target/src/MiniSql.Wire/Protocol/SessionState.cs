namespace MiniSql.Wire.Protocol;

/// <summary>
/// Session lifecycle states for the wire protocol state machine.
/// </summary>
public enum SessionState
{
    /// <summary>Awaiting initial Startup message.</summary>
    AwaitingStartup = 0,

    /// <summary>Startup received; authentication in progress.</summary>
    AwaitingAuth = 1,

    /// <summary>Authenticated and idle, ready for commands.</summary>
    Ready = 2,

    /// <summary>Inside an active transaction.</summary>
    InTransaction = 3,

    /// <summary>Inside a transaction that encountered an error; only rollback/terminate sensible.</summary>
    FailedTransaction = 4,

    /// <summary>Session has been terminated.</summary>
    Terminated = 5,

    /// <summary>Processing a command message.</summary>
    Processing = 6,
}
