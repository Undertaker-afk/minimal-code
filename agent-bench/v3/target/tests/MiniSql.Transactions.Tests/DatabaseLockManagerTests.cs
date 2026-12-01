using MiniSql.Core;
using Xunit;

namespace MiniSql.Transactions.Tests;

public class DatabaseLockManagerTests
{
    [Fact]
    public void InitialState_IsUnlocked()
    {
        var clock = new FixedClock(0);
        using var lm = new DatabaseLockManager(clock);
        Assert.Equal(LockState.Unlocked, lm.State);
        Assert.Equal(0, lm.SharedCount);
        Assert.Equal(0, lm.ReservedOwner);
        Assert.Equal(0, lm.ExclusiveOwner);
    }

    [Fact]
    public void AcquireShared_SetsSharedState()
    {
        var clock = new FixedClock(0);
        using var lm = new DatabaseLockManager(clock);
        lm.AcquireShared(1);
        Assert.Equal(LockState.Shared, lm.State);
        Assert.Equal(LockState.Shared, lm.GetLockState(1));
        Assert.Equal(1, lm.SharedCount);
    }

    [Fact]
    public void MultipleShared_AllowsConcurrentReaders()
    {
        var clock = new FixedClock(0);
        using var lm = new DatabaseLockManager(clock);
        lm.AcquireShared(1);
        lm.AcquireShared(2);
        lm.AcquireShared(3);
        Assert.Equal(3, lm.SharedCount);
    }

    [Fact]
    public void AcquireReserved_FromShared_Promotes()
    {
        var clock = new FixedClock(0);
        using var lm = new DatabaseLockManager(clock);
        lm.AcquireShared(1);
        lm.AcquireReserved(1);
        Assert.Equal(LockState.Reserved, lm.GetLockState(1));
        Assert.Equal(1, lm.ReservedOwner);
    }

    [Fact]
    public void AcquireReserved_BlocksSecondReserved()
    {
        var clock = new FixedClock(0);
        using var lm = new DatabaseLockManager(clock);
        lm.AcquireShared(1);
        lm.AcquireReserved(1);
        lm.AcquireShared(2);

        var ex = Assert.Throws<DbException>(() => lm.AcquireReserved(2, 50));
        Assert.Equal(DbErrorCode.Busy, ex.Code);
    }

    [Fact]
    public void AcquireExclusive_FromReserved_SucceedsWhenOnlyHolder()
    {
        var clock = new FixedClock(0);
        using var lm = new DatabaseLockManager(clock);
        lm.AcquireShared(1);
        lm.AcquireReserved(1);
        lm.AcquireExclusive(1);
        Assert.Equal(LockState.Exclusive, lm.GetLockState(1));
        Assert.Equal(1, lm.ExclusiveOwner);
        Assert.Equal(LockState.Exclusive, lm.State);
    }

    [Fact]
    public void AcquireExclusive_WaitsForOtherSharedHolders()
    {
        var clock = new FixedClock(0);
        using var lm = new DatabaseLockManager(clock);
        lm.AcquireShared(1);
        lm.AcquireShared(2);
        lm.AcquireReserved(1);

        var ex = Assert.Throws<DbException>(() => lm.AcquireExclusive(1, 50));
        Assert.Equal(DbErrorCode.Busy, ex.Code);
    }

    [Fact]
    public void DowngradeExclusiveToShared_KeepsShared()
    {
        var clock = new FixedClock(0);
        using var lm = new DatabaseLockManager(clock);
        lm.AcquireShared(1);
        lm.AcquireReserved(1);
        lm.AcquireExclusive(1);
        lm.DowngradeExclusiveToShared(1);
        Assert.Equal(LockState.Shared, lm.GetLockState(1));
        Assert.Equal(0, lm.ExclusiveOwner);
        Assert.Equal(0, lm.ReservedOwner);
        Assert.Equal(1, lm.SharedCount);
        Assert.Equal(LockState.Shared, lm.State);
    }

    [Fact]
    public void Release_ClearsState()
    {
        var clock = new FixedClock(0);
        using var lm = new DatabaseLockManager(clock);
        lm.AcquireShared(1);
        lm.Release(1);
        Assert.Equal(LockState.Unlocked, lm.State);
        Assert.Equal(0, lm.SharedCount);
    }
}
