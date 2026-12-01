using MiniSql.Core;
using MiniSql.Transactions;

namespace MiniSql.Transactions.Tests;

public static class TestHelpers
{
    public static byte[] B(string s) => System.Text.Encoding.UTF8.GetBytes(s);
    public static string S(byte[]? b) => b == null ? "<null>" : System.Text.Encoding.UTF8.GetString(b);
}

public class ComponentInfoTests
{
    [Fact]
    public void ComponentInfo_DescribeContainsKeywords()
    {
        var desc = ComponentInfo.Describe();
        Assert.Contains("transaction manager", desc, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("MVCC", desc, StringComparison.OrdinalIgnoreCase);
        Assert.Contains("savepoint", desc, StringComparison.OrdinalIgnoreCase);
    }
}

public class TransactionLifecycleTests
{
    [Fact]
    public void Begin_Deferred_AssignsIdAndActiveState()
    {
        var clock = new FixedClock(100);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin(TransactionType.Deferred, IsolationLevel.Snapshot);

        Assert.True(tx.Id > 0);
        Assert.Equal(TransactionType.Deferred, tx.Type);
        Assert.Equal(IsolationLevel.Snapshot, tx.Isolation);
        Assert.Equal(TransactionState.ActiveDeferred, tx.State);
        Assert.True(tx.IsActive);
        Assert.Equal(100, tx.SnapshotTimestamp);
        Assert.Null(tx.CommitTimestamp);
    }

    [Fact]
    public void Begin_Immediate_AcquiresReservedLock()
    {
        var clock = new FixedClock(10);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin(TransactionType.Immediate);

        Assert.Equal(TransactionState.ActiveImmediate, tx.State);
        Assert.Equal(LockState.Reserved, tm.DatabaseLocks.GetLockState(tx.Id));
    }

    [Fact]
    public void Begin_Exclusive_AcquiresExclusiveLock()
    {
        var clock = new FixedClock(10);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin(TransactionType.Exclusive);

        Assert.Equal(TransactionState.ActiveExclusive, tx.State);
        Assert.Equal(LockState.Exclusive, tm.DatabaseLocks.GetLockState(tx.Id));
    }

    [Fact]
    public void Begin_Deferred_NoDbLockUntilAccess()
    {
        var clock = new FixedClock(10);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin(TransactionType.Deferred);

        Assert.Equal(LockState.Unlocked, tm.DatabaseLocks.GetLockState(tx.Id));
    }

    [Fact]
    public void Read_Deferred_AcquiresSharedDbLock()
    {
        var clock = new FixedClock(10);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin(TransactionType.Deferred);
        var value = tm.Read(tx, "missing");

        Assert.Null(value);
        Assert.Equal(LockState.Shared, tm.DatabaseLocks.GetLockState(tx.Id));
    }

    [Fact]
    public void Write_Deferred_PromotesToImmediateReserved()
    {
        var clock = new FixedClock(10);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin(TransactionType.Deferred);

        tm.Write(tx, "k", TestHelpers.B("v"));

        Assert.Equal(TransactionType.Immediate, tx.Type);
        Assert.Equal(TransactionState.ActiveImmediate, tx.State);
        Assert.Equal(LockState.Reserved, tm.DatabaseLocks.GetLockState(tx.Id));
    }

    [Fact]
    public void Commit_SetsStateAndTimestamp()
    {
        var clock = new FixedClock(100);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin(TransactionType.Deferred);
        tm.Write(tx, "k", TestHelpers.B("v"));
        clock.Advance(5);
        tm.Commit(tx);

        Assert.Equal(TransactionState.Committed, tx.State);
        Assert.Equal(105, tx.CommitTimestamp);
        Assert.False(tx.IsActive);
    }

    [Fact]
    public void Rollback_SetsStateAndReleasesLocks()
    {
        var clock = new FixedClock(100);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin(TransactionType.Immediate);
        tm.Write(tx, "k", TestHelpers.B("v"));

        tm.Rollback(tx);

        Assert.Equal(TransactionState.RolledBack, tx.State);
        Assert.False(tx.IsActive);
        Assert.Equal(LockState.Unlocked, tm.DatabaseLocks.GetLockState(tx.Id));
        Assert.False(tm.RowLocks.Holds(tx.Id, "k"));
    }

    [Fact]
    public void Rollback_IsIdempotent()
    {
        var clock = new FixedClock(0);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin();
        tm.Rollback(tx);
        tm.Rollback(tx); // no throw
        Assert.Equal(TransactionState.RolledBack, tx.State);
    }

    [Fact]
    public void Commit_AfterCommit_Throws()
    {
        var clock = new FixedClock(0);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin();
        tm.Commit(tx);

        var ex = Assert.Throws<DbException>(() => tm.Commit(tx));
        Assert.Equal(DbErrorCode.Busy, ex.Code);
    }

    [Fact]
    public void Operations_OnRolledBack_Throw()
    {
        var clock = new FixedClock(0);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin();
        tm.Rollback(tx);

        Assert.Throws<DbException>(() => tm.Read(tx, "k"));
        Assert.Throws<DbException>(() => tm.Write(tx, "k", TestHelpers.B("v")));
        Assert.Throws<DbException>(() => tm.Commit(tx));
    }

    [Fact]
    public void ReadOwnWrite_ReturnsStagedValue()
    {
        var clock = new FixedClock(1);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin();
        tm.Write(tx, "k", TestHelpers.B("hello"));

        var v = tm.Read(tx, "k");
        Assert.Equal("hello", TestHelpers.S(v));
    }

    [Fact]
    public void Delete_StagesTombstone_ReadReturnsNull()
    {
        var clock = new FixedClock(1);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin();
        tm.Write(tx, "k", TestHelpers.B("v"));
        tm.Delete(tx, "k");

        Assert.Null(tm.Read(tx, "k"));
        Assert.Contains("k", tx.DeleteSet);
        Assert.DoesNotContain("k", tx.WriteSet.Keys);
    }

    [Fact]
    public void CommittedWrite_VisibleToNewSnapshot()
    {
        var clock = new FixedClock(10);
        using var tm = new TransactionManager(clock);

        var tx1 = tm.Begin();
        tm.Write(tx1, "k", TestHelpers.B("v1"));
        clock.Advance(1);
        tm.Commit(tx1);

        clock.Advance(1);
        var tx2 = tm.Begin();
        var v = tm.Read(tx2, "k");
        Assert.Equal("v1", TestHelpers.S(v));
        tm.Commit(tx2);
    }

    [Fact]
    public void UncommittedWrite_NotVisibleToOtherSnapshot()
    {
        var clock = new FixedClock(10);
        using var tm = new TransactionManager(clock);

        var tx1 = tm.Begin();
        tm.Write(tx1, "k", TestHelpers.B("v1"));
        // not committed

        clock.Advance(1);
        var tx2 = tm.Begin();
        var v = tm.Read(tx2, "k");
        Assert.Null(v);
        tm.Rollback(tx2);
        tm.Rollback(tx1);
    }

    [Fact]
    public void Rollback_DiscardsStagedWrites()
    {
        var clock = new FixedClock(10);
        using var tm = new TransactionManager(clock);

        var tx1 = tm.Begin();
        tm.Write(tx1, "k", TestHelpers.B("v1"));
        tm.Rollback(tx1);

        var tx2 = tm.Begin();
        Assert.Null(tm.Read(tx2, "k"));
        tm.Commit(tx2);
    }

    [Fact]
    public void MultipleTransactions_IndependentIds()
    {
        var clock = new FixedClock(0);
        using var tm = new TransactionManager(clock);
        var a = tm.Begin();
        var b = tm.Begin();
        var c = tm.Begin();
        Assert.NotEqual(a.Id, b.Id);
        Assert.NotEqual(b.Id, c.Id);
        tm.Rollback(a); tm.Rollback(b); tm.Rollback(c);
    }
}

public class SavepointTests
{
    [Fact]
    public void Savepoint_CreateAndRelease()
    {
        var clock = new FixedClock(1);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin();
        tm.Write(tx, "a", TestHelpers.B("1"));

        var sp = tm.CreateSavepoint(tx, "sp1");
        Assert.Equal("sp1", sp.Name);
        Assert.Equal(SavepointState.Active, sp.State);
        Assert.Single(tx.Savepoints);

        tm.ReleaseSavepoint(tx, "sp1");
        Assert.Empty(tx.Savepoints);
        Assert.Equal(SavepointState.Released, sp.State);
    }

    [Fact]
    public void RollbackToSavepoint_RestoresStagedWrites()
    {
        var clock = new FixedClock(1);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin();
        tm.Write(tx, "a", TestHelpers.B("1"));
        tm.CreateSavepoint(tx, "sp1");

        tm.Write(tx, "a", TestHelpers.B("2"));
        tm.Write(tx, "b", TestHelpers.B("b2"));
        Assert.Equal("2", TestHelpers.S(tm.Read(tx, "a")));
        Assert.Equal("b2", TestHelpers.S(tm.Read(tx, "b")));

        tm.RollbackToSavepoint(tx, "sp1");

        Assert.Equal("1", TestHelpers.S(tm.Read(tx, "a")));
        Assert.Null(tm.Read(tx, "b"));
        // Savepoint remains addressable
        Assert.Single(tx.Savepoints);
    }

    [Fact]
    public void RollbackToSavepoint_DiscardsLaterSavepoints()
    {
        var clock = new FixedClock(1);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin();
        tm.CreateSavepoint(tx, "sp1");
        tm.Write(tx, "a", TestHelpers.B("1"));
        tm.CreateSavepoint(tx, "sp2");
        tm.Write(tx, "a", TestHelpers.B("2"));

        tm.RollbackToSavepoint(tx, "sp1");

        Assert.Single(tx.Savepoints);
        Assert.Equal("sp1", tx.Savepoints[0].Name);
        Assert.Throws<DbException>(() => tm.RollbackToSavepoint(tx, "sp2"));
    }

    [Fact]
    public void NestedSavepoints_RollbackInnerThenCommit()
    {
        var clock = new FixedClock(1);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin();
        tm.Write(tx, "base", TestHelpers.B("0"));

        tm.CreateSavepoint(tx, "outer");
        tm.Write(tx, "a", TestHelpers.B("1"));
        tm.CreateSavepoint(tx, "inner");
        tm.Write(tx, "a", TestHelpers.B("2"));
        tm.Write(tx, "b", TestHelpers.B("2"));

        tm.RollbackToSavepoint(tx, "inner");
        Assert.Equal("1", TestHelpers.S(tm.Read(tx, "a")));
        Assert.Null(tm.Read(tx, "b"));

        clock.Advance(1);
        tm.Commit(tx);

        var tx2 = tm.Begin();
        Assert.Equal("0", TestHelpers.S(tm.Read(tx2, "base")));
        Assert.Equal("1", TestHelpers.S(tm.Read(tx2, "a")));
        Assert.Null(tm.Read(tx2, "b"));
        tm.Commit(tx2);
    }

    [Fact]
    public void ReleaseSavepoint_ReleasesTargetAndAfter()
    {
        var clock = new FixedClock(1);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin();
        tm.CreateSavepoint(tx, "sp1");
        tm.CreateSavepoint(tx, "sp2");
        tm.CreateSavepoint(tx, "sp3");

        tm.ReleaseSavepoint(tx, "sp2");
        Assert.Single(tx.Savepoints);
        Assert.Equal("sp1", tx.Savepoints[0].Name);
    }

    [Fact]
    public void Savepoint_UnknownName_Throws()
    {
        var clock = new FixedClock(1);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin();
        var ex = Assert.Throws<DbException>(() => tm.RollbackToSavepoint(tx, "nope"));
        Assert.Equal(DbErrorCode.NotFound, ex.Code);
        Assert.Throws<DbException>(() => tm.ReleaseSavepoint(tx, "nope"));
        tm.Rollback(tx);
    }

    [Fact]
    public void RollbackToSavepoint_RestoresDeleteSet()
    {
        var clock = new FixedClock(1);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin();
        tm.Write(tx, "k", TestHelpers.B("v1"));
        tm.CreateSavepoint(tx, "sp1");
        tm.Delete(tx, "k");
        Assert.Null(tm.Read(tx, "k"));

        tm.RollbackToSavepoint(tx, "sp1");
        Assert.Equal("v1", TestHelpers.S(tm.Read(tx, "k")));
        tm.Rollback(tx);
    }

    [Fact]
    public void Savepoint_CanBeRolledBackToMultipleTimes()
    {
        var clock = new FixedClock(1);
        using var tm = new TransactionManager(clock);
        var tx = tm.Begin();
        tm.Write(tx, "k", TestHelpers.B("base"));
        tm.CreateSavepoint(tx, "sp");

        tm.Write(tx, "k", TestHelpers.B("v1"));
        tm.RollbackToSavepoint(tx, "sp");
        Assert.Equal("base", TestHelpers.S(tm.Read(tx, "k")));

        tm.Write(tx, "k", TestHelpers.B("v2"));
        tm.RollbackToSavepoint(tx, "sp");
        Assert.Equal("base", TestHelpers.S(tm.Read(tx, "k")));

        tm.Commit(tx);
    }
}