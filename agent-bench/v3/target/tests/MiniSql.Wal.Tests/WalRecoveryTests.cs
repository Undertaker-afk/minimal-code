using MiniSql.Core;

namespace MiniSql.Wal.Tests;

public sealed class WalRecoveryTests
{
    private static byte[] Page(uint size, byte seed)
    {
        var b = new byte[size];
        for (int i = 0; i < b.Length; i++) b[i] = (byte)(seed + i * 13);
        return b;
    }

    [Fact]
    public void Recover_AppliesOnlyCommittedTransactions()
    {
        using var wal = new MemoryStream();
        var header = WalHeader.Create(128, 1, 2);
        using (var writer = new WalWriter(wal, header, leaveOpen: true))
        {
            writer.AppendPageFrame(1, Page(128, 1));
            writer.AppendPageFrame(2, Page(128, 2));
            writer.AppendCommitFrame(); // commit 1

            writer.AppendPageFrame(1, Page(128, 99)); // uncommitted overwrite
            writer.AppendPageFrame(3, Page(128, 3));
            // no commit
        }

        var store = new MemoryWalPageStore(128);
        store.WritePage(1, Page(128, 0)); // existing baseline
        store.WritePage(2, Page(128, 0));

        wal.Position = 0;
        var recovery = new WalRecovery();
        var result = recovery.Recover(wal, store);

        Assert.Equal(5, result.TotalFramesScanned);
        Assert.Equal(1, result.CommittedTransactions);
        Assert.Equal(2, result.UncommittedFramesDiscarded);
        Assert.Equal(2, result.PagesApplied);
        Assert.Equal(2, result.LastCommitFrameIndex);
        Assert.Equal(1u, result.LastCommitSequence);

        Assert.Equal(Page(128, 1), store.ReadPage(1)); // committed value, not 99
        Assert.Equal(Page(128, 2), store.ReadPage(2));
        Assert.Throws<DbException>(() => store.ReadPage(3)); // uncommitted, not applied
    }

    [Fact]
    public void Recover_MultipleCommits_LastCommittedWins()
    {
        using var wal = new MemoryStream();
        using (var writer = new WalWriter(wal, WalHeader.Create(64, 5, 6), leaveOpen: true))
        {
            writer.CommitTransaction(new Dictionary<uint, byte[]> { [1] = Page(64, 1), [2] = Page(64, 2) });
            writer.CommitTransaction(new Dictionary<uint, byte[]> { [1] = Page(64, 10) });
            writer.CommitTransaction(new Dictionary<uint, byte[]> { [3] = Page(64, 3) });
        }

        var store = new MemoryWalPageStore(64);
        wal.Position = 0;
        var result = new WalRecovery().Recover(wal, store);

        Assert.Equal(3, result.CommittedTransactions);
        Assert.Equal(3, result.PagesApplied);
        Assert.Equal(Page(64, 10), store.ReadPage(1));
        Assert.Equal(Page(64, 2), store.ReadPage(2));
        Assert.Equal(Page(64, 3), store.ReadPage(3));
    }

    [Fact]
    public void Recover_StopsAtTornFrame()
    {
        using var wal = new MemoryStream();
        using (var writer = new WalWriter(wal, WalHeader.Create(64, 1, 1), leaveOpen: true))
        {
            writer.CommitTransaction(new Dictionary<uint, byte[]> { [1] = Page(64, 1) });
            writer.CommitTransaction(new Dictionary<uint, byte[]> { [2] = Page(64, 2) });
        }

        var bytes = wal.ToArray();
        var torn = new byte[bytes.Length - 5];
        Array.Copy(bytes, torn, torn.Length);
        using var tornWal = new MemoryStream(torn);

        var store = new MemoryWalPageStore(64);
        var result = new WalRecovery().Recover(tornWal, store);

        Assert.Equal(1, result.CommittedTransactions);
        Assert.Equal(1, result.PagesApplied);
        Assert.Equal(Page(64, 1), store.ReadPage(1));
        Assert.Throws<DbException>(() => store.ReadPage(2));
    }

    [Fact]
    public void Recover_EmptyWal_ReturnsEmptyResult()
    {
        using var wal = new MemoryStream();
        using (var writer = new WalWriter(wal, WalHeader.Create(64), leaveOpen: true)) { }

        var store = new MemoryWalPageStore(64);
        wal.Position = 0;
        var result = new WalRecovery().Recover(wal, store);
        Assert.Equal(0, result.TotalFramesScanned);
        Assert.Equal(0, result.CommittedTransactions);
        Assert.Equal(0, result.PagesApplied);
        Assert.Equal(-1, result.LastCommitFrameIndex);
    }

    [Fact]
    public void Recover_CorruptHeader_ReturnsEmptyResult()
    {
        using var wal = new MemoryStream(new byte[WalHeader.Size]); // all zeros, bad magic
        var store = new MemoryWalPageStore(64);
        var result = new WalRecovery().Recover(wal, store);
        Assert.Equal(0, result.TotalFramesScanned);
        Assert.Equal(0, result.CommittedTransactions);
    }

    [Fact]
    public void Recover_PageSizeMismatch_Throws()
    {
        using var wal = new MemoryStream();
        using (var writer = new WalWriter(wal, WalHeader.Create(128), leaveOpen: true))
        {
            writer.CommitTransaction(new Dictionary<uint, byte[]> { [1] = Page(128, 1) });
        }
        wal.Position = 0;
        var store = new MemoryWalPageStore(64);
        var ex = Assert.Throws<DbException>(() => new WalRecovery().Recover(wal, store));
        Assert.Equal(DbErrorCode.Mismatch, ex.Code);
    }

    [Fact]
    public void Recover_PopulatesWalIndex()
    {
        using var wal = new MemoryStream();
        using (var writer = new WalWriter(wal, WalHeader.Create(64, 1, 2), leaveOpen: true))
        {
            writer.AppendPageFrame(1, Page(64, 1));
            writer.AppendPageFrame(2, Page(64, 2));
            writer.AppendCommitFrame();
            writer.AppendPageFrame(3, Page(64, 3)); // uncommitted
        }
        wal.Position = 0;
        var store = new MemoryWalPageStore(64);
        var index = new WalIndex();
        var result = new WalRecovery().Recover(wal, store, index);

        Assert.Equal(1, result.CommittedTransactions);
        // Index records pages and commits as seen. Uncommitted page was recorded but is not committed.
        Assert.True(index.LastCommitSequence >= 1);
        Assert.True(index.LastFrameIndex >= 2);
    }

    [Fact]
    public void ScanOnly_PopulatesIndexWithoutWritingStore()
    {
        using var wal = new MemoryStream();
        using (var writer = new WalWriter(wal, WalHeader.Create(64, 1, 2), leaveOpen: true))
        {
            writer.AppendPageFrame(5, Page(64, 5));
            writer.AppendPageFrame(6, Page(64, 6));
            writer.AppendCommitFrame();
            writer.AppendPageFrame(7, Page(64, 7)); // uncommitted tail
        }
        wal.Position = 0;
        var index = new WalIndex();
        var recovery = new WalRecovery();
        var result = recovery.ScanOnly(wal, index);

        Assert.Equal(4, result.TotalFramesScanned);
        Assert.Equal(1, result.CommittedTransactions);
        Assert.Equal(1, result.UncommittedFramesDiscarded);
        Assert.Equal(2, result.PagesApplied); // distinct committed pages
        Assert.Equal(0, index.GetFrameIndex(5));
        Assert.Equal(1, index.GetFrameIndex(6));
        Assert.Equal(-1, index.GetFrameIndex(7)); // uncommitted, not in committed mapping
        Assert.Equal(1u, index.LastCommitSequence);
    }

    [Fact]
    public void ScanOnly_CorruptHeader_ReturnsEmpty()
    {
        using var wal = new MemoryStream(new byte[10]);
        var index = new WalIndex();
        var result = new WalRecovery().ScanOnly(wal, index);
        Assert.Equal(0, result.TotalFramesScanned);
        Assert.Equal(-1, result.LastCommitFrameIndex);
    }

    [Fact]
    public void Recover_NullArgs_Throw()
    {
        var recovery = new WalRecovery();
        var store = new MemoryWalPageStore(64);
        using var ms = new MemoryStream();
        Assert.Throws<ArgumentNullException>(() => recovery.Recover(null!, store));
        Assert.Throws<ArgumentNullException>(() => recovery.Recover(ms, null!));
    }

    [Fact]
    public void ScanOnly_NullArgs_Throw()
    {
        var recovery = new WalRecovery();
        using var ms = new MemoryStream();
        var index = new WalIndex();
        Assert.Throws<ArgumentNullException>(() => recovery.ScanOnly(null!, index));
        Assert.Throws<ArgumentNullException>(() => recovery.ScanOnly(ms, null!));
    }
}
