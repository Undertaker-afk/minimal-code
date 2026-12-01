namespace MiniSql.Wal.Tests;

public sealed class WalIndexTests
{
    [Fact]
    public void InitialState_Empty()
    {
        var idx = new WalIndex();
        Assert.Equal(-1, idx.LastFrameIndex);
        Assert.Equal(0u, idx.LastCommitSequence);
        Assert.Equal(0, idx.PageCount);
        Assert.Equal(0, idx.ActiveReadMarkCount);
        Assert.Equal(-1, idx.GetFrameIndex(1));
        Assert.False(idx.ContainsPage(1));
    }

    [Fact]
    public void RecordPage_TracksLatestFrame()
    {
        var idx = new WalIndex();
        idx.RecordPage(1, 0);
        idx.RecordPage(2, 1);
        idx.RecordPage(1, 5);

        Assert.Equal(5, idx.GetFrameIndex(1));
        Assert.Equal(1, idx.GetFrameIndex(2));
        Assert.Equal(-1, idx.GetFrameIndex(3));
        Assert.True(idx.ContainsPage(1));
        Assert.False(idx.ContainsPage(3));
        Assert.Equal(5, idx.LastFrameIndex);
        Assert.Equal(2, idx.PageCount);
    }

    [Fact]
    public void RecordPage_RejectsInvalidArgs()
    {
        var idx = new WalIndex();
        Assert.Throws<ArgumentOutOfRangeException>(() => idx.RecordPage(0, 1));
        Assert.Throws<ArgumentOutOfRangeException>(() => idx.RecordPage(1, -1));
    }

    [Fact]
    public void RecordCommit_UpdatesLastCommitAndFrameIndex()
    {
        var idx = new WalIndex();
        idx.RecordPage(1, 0);
        idx.RecordCommit(1, 10);
        Assert.Equal(1, idx.LastFrameIndex);
        Assert.Equal(10u, idx.LastCommitSequence);

        idx.RecordCommit(5, 11);
        Assert.Equal(5, idx.LastFrameIndex);
        Assert.Equal(11u, idx.LastCommitSequence);

        // older commit seq should not regress
        idx.RecordCommit(6, 9);
        Assert.Equal(6, idx.LastFrameIndex);
        Assert.Equal(11u, idx.LastCommitSequence);
    }

    [Fact]
    public void RecordCommit_RejectsNegativeFrame()
    {
        var idx = new WalIndex();
        Assert.Throws<ArgumentOutOfRangeException>(() => idx.RecordCommit(-1, 1));
    }

    [Fact]
    public void ReadMarks_AcquireReleaseAndMin()
    {
        var idx = new WalIndex();
        idx.RecordPage(1, 10);
        idx.RecordCommit(10, 1);

        var m1 = idx.AcquireReadMark();
        Assert.True(m1.IsActive);
        Assert.Equal(10, m1.FrameIndex);
        Assert.Equal(1, idx.ActiveReadMarkCount);

        idx.RecordCommit(20, 2);
        var m2 = idx.AcquireReadMark(15);
        Assert.Equal(2, idx.ActiveReadMarkCount);
        Assert.Equal(10, idx.GetMinReadMarkFrame());

        idx.ReleaseReadMark(m1);
        Assert.False(m1.IsActive);
        Assert.Equal(1, idx.ActiveReadMarkCount);
        Assert.Equal(15, idx.GetMinReadMarkFrame());

        idx.ReleaseReadMark(m2);
        Assert.Equal(long.MaxValue, idx.GetMinReadMarkFrame());
        Assert.Equal(0, idx.ActiveReadMarkCount);
    }

    [Fact]
    public void AdvanceReadMark_MovesForwardOnly()
    {
        var idx = new WalIndex();
        idx.RecordCommit(5, 1);
        var m = idx.AcquireReadMark(2);
        idx.AdvanceReadMark(m, 3);
        Assert.Equal(3, m.FrameIndex);
        idx.AdvanceReadMark(m, 1); // backward ignored
        Assert.Equal(3, m.FrameIndex);
        idx.ReleaseReadMark(m);
    }

    [Fact]
    public void AdvanceReadMark_ThrowsOnInactive()
    {
        var idx = new WalIndex();
        var m = idx.AcquireReadMark();
        idx.ReleaseReadMark(m);
        Assert.Throws<InvalidOperationException>(() => idx.AdvanceReadMark(m, 10));
    }

    [Fact]
    public void AdvanceReadMark_NullThrows()
    {
        var idx = new WalIndex();
        Assert.Throws<ArgumentNullException>(() => idx.AdvanceReadMark(null!, 1));
    }

    [Fact]
    public void ReleaseReadMark_NullThrows()
    {
        var idx = new WalIndex();
        Assert.Throws<ArgumentNullException>(() => idx.ReleaseReadMark(null!));
    }

    [Fact]
    public void IsFramePinnedByReadMark()
    {
        var idx = new WalIndex();
        var m = idx.AcquireReadMark(5);
        Assert.True(idx.IsFramePinnedByReadMark(5));
        Assert.True(idx.IsFramePinnedByReadMark(10));
        Assert.False(idx.IsFramePinnedByReadMark(4));
        idx.ReleaseReadMark(m);
        Assert.False(idx.IsFramePinnedByReadMark(5));
    }

    [Fact]
    public void Snapshot_CapturesState()
    {
        var idx = new WalIndex();
        idx.RecordPage(1, 0);
        idx.RecordPage(2, 1);
        idx.RecordCommit(2, 7);

        var snap = idx.Snapshot();
        Assert.Equal(1, snap.SnapshotId);
        Assert.Equal(2, snap.LastFrameIndex);
        Assert.Equal(7u, snap.LastCommitSequence);
        Assert.Equal(0, snap.GetFrameIndex(1));
        Assert.Equal(1, snap.GetFrameIndex(2));
        Assert.Equal(-1, snap.GetFrameIndex(9));
        Assert.Equal(2, snap.PageToFrame.Count);

        // Mutate index; snapshot should be immutable
        idx.RecordPage(3, 5);
        idx.RecordCommit(6, 8);
        Assert.Equal(-1, snap.GetFrameIndex(3));
        Assert.Equal(2, snap.LastFrameIndex);
        Assert.Equal(7u, snap.LastCommitSequence);

        var snap2 = idx.Snapshot();
        Assert.True(snap2.SnapshotId > snap.SnapshotId);
        Assert.Equal(5, snap2.GetFrameIndex(3));
        Assert.Equal(6, snap2.LastFrameIndex);
    }

    [Fact]
    public void RemovePagesCheckpointedThrough_RemovesEligiblePages()
    {
        var idx = new WalIndex();
        idx.RecordPage(1, 1);
        idx.RecordPage(2, 5);
        idx.RecordPage(3, 10);
        idx.RecordCommit(10, 1);

        int removed = idx.RemovePagesCheckpointedThrough(5);
        Assert.Equal(2, removed);
        Assert.False(idx.ContainsPage(1));
        Assert.False(idx.ContainsPage(2));
        Assert.True(idx.ContainsPage(3));
        Assert.Equal(10, idx.GetFrameIndex(3));
    }

    [Fact]
    public void Reset_ClearsEverything()
    {
        var idx = new WalIndex();
        idx.RecordPage(1, 1);
        idx.RecordCommit(2, 3);
        var m = idx.AcquireReadMark();
        idx.Reset();

        Assert.Equal(-1, idx.LastFrameIndex);
        Assert.Equal(0u, idx.LastCommitSequence);
        Assert.Equal(0, idx.PageCount);
        Assert.Equal(0, idx.ActiveReadMarkCount);
        Assert.False(m.IsActive);
        Assert.Equal(long.MaxValue, idx.GetMinReadMarkFrame());
    }

    [Fact]
    public void GetTrackedPages_ReturnsSorted()
    {
        var idx = new WalIndex();
        idx.RecordPage(5, 1);
        idx.RecordPage(2, 2);
        idx.RecordPage(9, 3);
        Assert.Equal(new uint[] { 2, 5, 9 }, idx.GetTrackedPages());
    }
}
