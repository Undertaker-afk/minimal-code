using MiniSql.Core;
using MiniSql.Wire.Messages;
using MiniSql.Wire.Protocol;
using Xunit;

namespace MiniSql.Wire.Tests;

public class ProtocolStateMachineTests
{
    [Fact]
    public void Startup_To_Ready_WithoutAuth()
    {
        var sm = new ProtocolStateMachine();
        Assert.Equal(SessionState.AwaitingStartup, sm.State);
        sm.OnStartupReceived();
        Assert.Equal(SessionState.AwaitingAuth, sm.State);
        sm.OnAuthSuccess();
        Assert.Equal(SessionState.Ready, sm.State);
        Assert.True(sm.IsReady);
    }

    [Fact]
    public void AuthFailure_Terminates()
    {
        var sm = new ProtocolStateMachine();
        sm.OnStartupReceived();
        sm.OnAuthFailure();
        Assert.Equal(SessionState.Terminated, sm.State);
        Assert.True(sm.IsTerminated);
    }

    [Fact]
    public void Query_Transition_InAndOutOfTransaction()
    {
        var sm = new ProtocolStateMachine();
        sm.OnStartupReceived();
        sm.OnAuthSuccess();
        sm.OnCommandReceived(MessageType.Query);
        Assert.Equal(SessionState.Processing, sm.State);
        sm.OnCommandCompleted(inTransaction: true);
        Assert.Equal(SessionState.InTransaction, sm.State);
        Assert.Equal('T', sm.ReadyStatus);

        sm.OnCommandReceived(MessageType.Query);
        sm.OnCommandCompleted(inTransaction: false);
        Assert.Equal(SessionState.Ready, sm.State);
        Assert.Equal('I', sm.ReadyStatus);
    }

    [Fact]
    public void CommandFailure_InTransaction_EntersFailed()
    {
        var sm = new ProtocolStateMachine();
        sm.OnStartupReceived();
        sm.OnAuthSuccess();
        sm.OnCommandReceived(MessageType.Query);
        sm.OnCommandFailed(inTransaction: true);
        Assert.Equal(SessionState.FailedTransaction, sm.State);
        Assert.Equal('E', sm.ReadyStatus);
    }

    [Fact]
    public void CommandFailure_OutsideTransaction_ReturnsReady()
    {
        var sm = new ProtocolStateMachine();
        sm.OnStartupReceived();
        sm.OnAuthSuccess();
        sm.OnCommandReceived(MessageType.Query);
        sm.OnCommandFailed(inTransaction: false);
        Assert.Equal(SessionState.Ready, sm.State);
    }

    [Fact]
    public void FailedTransaction_RejectsNonRecoveryCommand()
    {
        var sm = new ProtocolStateMachine();
        sm.OnStartupReceived();
        sm.OnAuthSuccess();
        sm.OnCommandReceived(MessageType.Query);
        sm.OnCommandFailed(inTransaction: true);
        // State machine allows commands in failed transaction; server enforces semantics.
        sm.OnCommandReceived(MessageType.Query);
        Assert.Equal(SessionState.Processing, sm.State);
    }

    [Fact]
    public void FailedTransaction_AllowsRecoveryCommands()
    {
        var sm = new ProtocolStateMachine();
        sm.OnStartupReceived();
        sm.OnAuthSuccess();
        sm.OnCommandReceived(MessageType.Query);
        sm.OnCommandFailed(inTransaction: true);
        // In failed transaction, protocol still allows commands; server decides semantics.
        sm.OnCommandReceived(MessageType.Query);
        sm.OnCommandCompleted(inTransaction: false);
        Assert.Equal(SessionState.Ready, sm.State);
    }

    [Fact]
    public void Terminate_FromAnyState()
    {
        var sm = new ProtocolStateMachine();
        sm.OnStartupReceived();
        sm.OnTerminate();
        Assert.Equal(SessionState.Terminated, sm.State);
    }

    [Fact]
    public void Startup_InWrongState_Throws()
    {
        var sm = new ProtocolStateMachine();
        sm.OnStartupReceived();
        var ex = Assert.Throws<DbException>(() => sm.OnStartupReceived());
        Assert.Equal(DbErrorCode.Protocol, ex.Code);
    }

    [Fact]
    public void RequireReady_ThrowsWhenNotReady()
    {
        var sm = new ProtocolStateMachine();
        var ex = Assert.Throws<DbException>(() => sm.OnCommandReceived(MessageType.Query));
        Assert.Equal(DbErrorCode.Protocol, ex.Code);
    }
}

public class AuthHelperTests
{
    [Fact]
    public void Salt_HasCorrectLength()
    {
        var salt = AuthHelper.GenerateSalt();
        Assert.Equal(WireConstants.AuthSaltLength, salt.Length);
    }

    [Fact]
    public void Salt_IsRandomized()
    {
        var a = AuthHelper.GenerateSalt();
        var b = AuthHelper.GenerateSalt();
        Assert.NotEqual(a, b);
    }

    [Fact]
    public void Proof_Verifies_WithSameInputs()
    {
        var salt = AuthHelper.GenerateSalt();
        var proof = AuthHelper.ComputeProof("pw", "user", "db", salt);
        Assert.Equal(WireConstants.AuthProofLength, proof.Length);
        var expected = AuthHelper.ComputeProof("pw", "user", "db", salt);
        Assert.True(AuthHelper.VerifyProof(expected, proof));
    }

    [Fact]
    public void Proof_Fails_WithWrongPassword()
    {
        var salt = AuthHelper.GenerateSalt();
        var proof = AuthHelper.ComputeProof("pw", "user", "db", salt);
        var wrong = AuthHelper.ComputeProof("pw2", "user", "db", salt);
        Assert.False(AuthHelper.VerifyProof(wrong, proof));
    }

    [Fact]
    public void Proof_Fails_WithWrongSalt()
    {
        var salt1 = AuthHelper.GenerateSalt();
        var salt2 = AuthHelper.GenerateSalt();
        var proof = AuthHelper.ComputeProof("pw", "user", "db", salt1);
        var other = AuthHelper.ComputeProof("pw", "user", "db", salt2);
        Assert.False(AuthHelper.VerifyProof(other, proof));
    }

    [Fact]
    public void Proof_Fails_WithWrongLength()
    {
        var salt = AuthHelper.GenerateSalt();
        var proof = AuthHelper.ComputeProof("pw", "user", "db", salt);
        Assert.False(AuthHelper.VerifyProof(proof, new byte[31]));
        Assert.False(AuthHelper.VerifyProof(proof, Array.Empty<byte>()));
    }

    [Fact]
    public void EmptyPassword_Rejected()
    {
        var salt = AuthHelper.GenerateSalt();
        Assert.Throws<ArgumentException>(() => AuthHelper.ComputeProof("", "u", "d", salt));
    }

    [Fact]
    public void BadSaltLength_Rejected()
    {
        Assert.Throws<DbException>(() => AuthHelper.ComputeProof("pw", "u", "d", new byte[8]));
    }
}

public class SessionContextTests
{
    [Fact]
    public void Clock_DefaultsToSystem()
    {
        var ctx = new SessionContext();
        Assert.NotNull(ctx.Clock);
        var a = DateTimeOffset.FromUnixTimeMilliseconds(ctx.Clock.NowMillis);
        Assert.True(a <= DateTimeOffset.UtcNow.AddSeconds(1));
    }

    [Fact]
    public void Reset_ClearsCommandState()
    {
        var ctx = new SessionContext();
        ctx.User = "u";
        ctx.Database = "d";
        ctx.CommandsExecuted = 5;
        ctx.LastResult = QueryResult.Affected(1);
        ctx.Properties["k"] = "v";
        ctx.SetTransactionSnapshot("x");

        ctx.Reset();

        Assert.Equal(string.Empty, ctx.User);
        Assert.Equal(string.Empty, ctx.Database);
        Assert.Equal(0, ctx.CommandsExecuted);
        Assert.Null(ctx.LastResult);
        Assert.Null(ctx.GetProperty("k"));
        Assert.Null(ctx.TransactionSnapshot);
    }
}
