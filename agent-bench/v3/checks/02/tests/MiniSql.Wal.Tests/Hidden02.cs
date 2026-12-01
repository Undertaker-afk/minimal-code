using MiniSql.Core;
using Xunit;

namespace MiniSql.Wal.Tests;

public sealed class Hidden02
{
    private static byte[] Page(uint size, byte seed)
    {
        var b = new byte[size];
        for (int i = 0; i < b.Length; i++) b[i] = (byte)(seed + i * 3);
        return b;
    }

    private static WalHeader ReadHeader(Stream s)
    {
        s.Position = 0;
        var buf = new byte[WalHeader.Size];
        int got = 0;
        while (got < buf.Length) got += s.Read(buf, got, buf.Length - got);
        return WalHeader.Read(buf);
    }

    [Fact]
    public void Reopen_ContinuesCommitSequence()
    {
        using var ms = new MemoryStream();
        using (var w = new WalWriter(ms, WalHeader.Create(128, 5, 6), leaveOpen: true))
        {
            Assert.Equal(1u, w.CommitTransaction(new Dictionary<uint, byte[]> { [1] = Page(128, 1) }));
            Assert.Equal(2u, w.CommitTransaction(new Dictionary<uint, byte[]> { [2] = Page(128, 2) }));
        }
        var h = ReadHeader(ms);
        ms.Seek(0, SeekOrigin.End);
        using (var w2 = new WalWriter(ms, h, writeHeader: false, leaveOpen: true))
        {
            Assert.Equal(4, w2.FrameCount);
            Assert.Equal(3u, w2.CommitTransaction(new Dictionary<uint, byte[]> { [1] = Page(128, 9) }));
        }

        ms.Position = 0;
        using var reader = new WalReader(ms, leaveOpen: true);
        var commits = reader.ReadAllValidFrames().Where(f => f.Frame.IsCommit).Select(f => f.Frame.CommitSequence).ToList();
        Assert.Equal(new uint[] { 1, 2, 3 }, commits);
    }

    [Fact]
    public void Reopen_EmptyWal_StartsAtOne()
    {
        using var ms = new MemoryStream();
        using (new WalWriter(ms, WalHeader.Create(64, 1, 1), leaveOpen: true)) { }
        var h = ReadHeader(ms);
        ms.Seek(0, SeekOrigin.End);
        using var w = new WalWriter(ms, h, writeHeader: false, leaveOpen: true);
        Assert.Equal(0, w.FrameCount);
        Assert.Equal(1u, w.CommitTransaction(new Dictionary<uint, byte[]> { [3] = Page(64, 3) }));
    }
}
