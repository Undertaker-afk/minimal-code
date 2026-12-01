using MiniSql.Core;

namespace MiniSql.Wal.Tests;

public sealed class WalCheckpointTests
{
    private static byte[] Page(uint size, byte seed)
    {
        var b = new byte[size];
        for (int i = 0; i < b.Length; i++) b[i] = (byte)(seed + i * 17);
        return b;
    }

    private static (MemoryStream wal, MemoryWalPageStore store, WalIndex index) Setup(uint pageSize = 128)
    {
        var wal = new MemoryStream();
        var store = new MemoryWalPageStore(pageSize);
        var index = new WalIndex();
        return (wal, store, index);
    }

    private static void CommitPages(MemoryStream wal, WalHeader header, WalIndex index, params (uint page, byte seed)[] pages)
    {
        wal.Seek(0, SeekOrigin.End);
        bool writeHeader = wal.Length == 0;
        WalHeader h = writeHeader ? header : WalHeader.Read(wal.ToArray().AsSpan(0, WalHeader.Size));
        using var writer = new WalWriter(wal, h, writeHeader: writeHeader, leaveOpen: true);
        // If appending to existing, writer in writeHeader=false mode infers frame count.
        long baseFrame = writer.FrameCount;
        foreach (var (p, seed) in pages)
        {
            var frame = writer.AppendPageFrame(p, Page(h.PageSize, seed));
            index.RecordPage(p, baseFrame + (frame.Header.IsCommit ? 0 : (writer.FrameCount - 1)));
        }
        var commit = writer.AppendCommitFrame();
        index.RecordCommit(writer.FrameCount - 1, commit.CommitSequence);
    }

    [Fact]
    public void Checkpoint_Passive_CopiesCommittedPages_KeepsWal()
    {
        var (wal, store, index) = Setup(128);
        var header = WalHeader.Create(128, 1, 2);
        using (var writer = new WalWriter(wal, header, leaveOpen: true))
        {
            writer.AppendPageFrame(1, Page(128, 1));
            index.RecordPage(1, 0);
            writer.AppendPageFrame(2, Page(128, 2));
            index.RecordPage(2, 1);
            var c = writer.AppendCommitFrame();
            index.RecordCommit(2, c.CommitSequence);
        }

        long lenBefore = wal.Length;
        var cp = new WalCheckpointer(new FixedClock(100));
        var result = cp.Checkpoint(wal, store, WalCheckpointMode.Passive, index);

        Assert.Equal(WalCheckpointMode.Passive, result.Mode);
        Assert.Equal(3, result.FramesCheckpointed);
        Assert.Equal(2, result.PagesWritten);
        Assert.False(result.WalTruncated);
        Assert.False(result.Restarted);
        Assert.Equal(2, result.LastFrameIndex);
        Assert.Equal(lenBefore, wal.Length);
        Assert.Equal(Page(128, 1), store.ReadPage(1));
        Assert.Equal(Page(128, 2), store.ReadPage(2));
    }

    [Fact]
    public void Checkpoint_Full_TruncatesWalWhenNoReadMarks()
    {
        var (wal, store, index) = Setup(64);
        var header = WalHeader.Create(64, 9, 9);
        using (var writer = new WalWriter(wal, header, leaveOpen: true))
        {
            writer.AppendPageFrame(1, Page(64, 1));
            index.RecordPage(1, 0);
            var c = writer.AppendCommitFrame();
            index.RecordCommit(1, c.CommitSequence);
        }

        var cp = new WalCheckpointer(new FixedClock(100));
        var result = cp.Checkpoint(wal, store, WalCheckpointMode.Full, index);

        Assert.True(result.WalTruncated);
        Assert.False(result.Restarted);
        Assert.Equal(WalHeader.Size, wal.Length);
        Assert.Equal(Page(64, 1), store.ReadPage(1));
    }

    [Fact]
    public void Checkpoint_Restart_ResetsHeaderSalts()
    {
        var (wal, store, index) = Setup(64);
        var header = WalHeader.Create(64, 0x11, 0x22);
        using (var writer = new WalWriter(wal, header, leaveOpen: true))
        {
            writer.AppendPageFrame(1, Page(64, 1));
            index.RecordPage(1, 0);
            var c = writer.AppendCommitFrame();
            index.RecordCommit(1, c.CommitSequence);
        }

        var cp = new WalCheckpointer(new FixedClock(12345));
        var result = cp.Checkpoint(wal, store, WalCheckpointMode.Restart, index);

        Assert.True(result.WalTruncated);
        Assert.True(result.Restarted);
        Assert.Equal(WalHeader.Size, wal.Length);

        wal.Position = 0;
        var newHeader = WalHeader.Read(ReadExactly(wal, WalHeader.Size));
        Assert.True(newHeader.Salt1 != 0x11 || newHeader.Salt2 != 0x22);
        Assert.Equal(64u, newHeader.PageSize);
    }

    [Fact]
    public void Checkpoint_Truncate_BehavesLikeRestart()
    {
        var (wal, store, index) = Setup(64);
        var header = WalHeader.Create(64, 5, 6);
        using (var writer = new WalWriter(wal, header, leaveOpen: true))
        {
            writer.AppendPageFrame(3, Page(64, 3));
            index.RecordPage(3, 0);
            var c = writer.AppendCommitFrame();
            index.RecordCommit(1, c.CommitSequence);
        }

        var cp = new WalCheckpointer(new FixedClock(999));
        var result = cp.Checkpoint(wal, store, WalCheckpointMode.Truncate, index);
        Assert.True(result.WalTruncated);
        Assert.True(result.Restarted);
        Assert.Equal(WalHeader.Size, wal.Length);
    }

    [Fact]
    public void Checkpoint_NoCommittedFrames_ReturnsEmpty()
    {
        var (wal, store, index) = Setup(64);
        using (var writer = new WalWriter(wal, WalHeader.Create(64), leaveOpen: true))
        {
            writer.AppendPageFrame(1, Page(64, 1));
            index.RecordPage(1, 0);
            // no commit
        }

        var cp = new WalCheckpointer();
        var result = cp.Checkpoint(wal, store, WalCheckpointMode.Passive, index);
        Assert.Equal(0, result.FramesCheckpointed);
        Assert.Equal(0, result.PagesWritten);
        Assert.Equal(-1, result.LastFrameIndex);
    }

    [Fact]
    public void Checkpoint_EmptyWal_FullTruncates()
    {
        var (wal, store, index) = Setup(64);
        using (var writer = new WalWriter(wal, WalHeader.Create(64), leaveOpen: true)) { }
        var cp = new WalCheckpointer();
        var result = cp.Checkpoint(wal, store, WalCheckpointMode.Full, index);
        Assert.Equal(0, result.PagesWritten);
        Assert.True(result.WalTruncated);
    }

    [Fact]
    public void Checkpoint_ReadMarkBlocksTruncation()
    {
        var (wal, store, index) = Setup(64);
        var header = WalHeader.Create(64, 1, 2);
        using (var writer = new WalWriter(wal, header, leaveOpen: true))
        {
            writer.AppendPageFrame(1, Page(64, 1));
            index.RecordPage(1, 0);
            var c1 = writer.AppendCommitFrame();
            index.RecordCommit(1, c1.CommitSequence);

            writer.AppendPageFrame(2, Page(64, 2));
            index.RecordPage(2, 2);
            var c2 = writer.AppendCommitFrame();
            index.RecordCommit(3, c2.CommitSequence);
        }

        // Pin at frame 1 (first commit) so checkpoint cannot go past it
        var mark = index.AcquireReadMark(1);
        var cp = new WalCheckpointer(new FixedClock(1));
        var result = cp.Checkpoint(wal, store, WalCheckpointMode.Full, index);

        // Should checkpoint up to frame 1 at most and not truncate because marks/pending work
        Assert.True(result.LastFrameIndex <= 1);
        Assert.False(result.WalTruncated);
        Assert.Equal(Page(64, 1), store.ReadPage(1));

        index.ReleaseReadMark(mark);
    }

    [Fact]
    public void Checkpoint_RespectsPageSizeMismatch()
    {
        var (wal, store, index) = Setup(64);
        using (var writer = new WalWriter(wal, WalHeader.Create(128), leaveOpen: true))
        {
            writer.AppendPageFrame(1, Page(128, 1));
            writer.AppendCommitFrame();
        }
        var cp = new WalCheckpointer();
        var ex = Assert.Throws<DbException>(() => cp.Checkpoint(wal, store, WalCheckpointMode.Passive, index));
        Assert.Equal(DbErrorCode.Mismatch, ex.Code);
    }

    [Fact]
    public void Checkpoint_CorruptHeader_ReturnsEmpty()
    {
        var (wal, store, index) = Setup(64);
        wal.Write(new byte[WalHeader.Size], 0, WalHeader.Size);
        wal.Position = 0;
        var cp = new WalCheckpointer();
        var result = cp.Checkpoint(wal, store, WalCheckpointMode.Passive, index);
        Assert.Equal(0, result.FramesCheckpointed);
        Assert.Equal(0, result.PagesWritten);
    }

    [Fact]
    public void Checkpoint_NullArgs_Throw()
    {
        var cp = new WalCheckpointer();
        var (wal, store, index) = Setup();
        Assert.Throws<ArgumentNullException>(() => cp.Checkpoint(null!, store, WalCheckpointMode.Passive));
        Assert.Throws<ArgumentNullException>(() => cp.Checkpoint(wal, null!, WalCheckpointMode.Passive));
    }

    [Fact]
    public void Checkpoint_UnreadableStream_Throws()
    {
        var cp = new WalCheckpointer();
        var store = new MemoryWalPageStore(64);
        using var ws = new WriteOnlyStream();
        Assert.Throws<ArgumentException>(() => cp.Checkpoint(ws, store, WalCheckpointMode.Passive));
    }

    private static byte[] ReadExactly(Stream s, int count)
    {
        var buf = new byte[count];
        int off = 0;
        while (off < count)
        {
            int n = s.Read(buf, off, count - off);
            if (n <= 0) throw new EndOfStreamException();
            off += n;
        }
        return buf;
    }

    private sealed class WriteOnlyStream : MemoryStream
    {
        public override bool CanRead => false;
    }
}
