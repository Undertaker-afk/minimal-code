using MiniSql.Core;

namespace MiniSql.Wal.Tests;

public sealed class WalWriterReaderTests
{
    private static byte[] Page(uint size, byte seed)
    {
        var b = new byte[size];
        for (int i = 0; i < b.Length; i++) b[i] = (byte)(seed + i * 7);
        return b;
    }

    private static WalHeader Header(uint pageSize = 512, uint salt1 = 1, uint salt2 = 2)
        => WalHeader.Create(pageSize, salt1, salt2);

    [Fact]
    public void Writer_WritesHeaderAndFrames()
    {
        using var ms = new MemoryStream();
        var header = Header(512, 0xAA, 0xBB);
        using (var writer = new WalWriter(ms, header, writeHeader: true, leaveOpen: true))
        {
            Assert.Equal(512u, writer.PageSize);
            Assert.Equal(0, writer.FrameCount);
            var f1 = writer.AppendPageFrame(1, Page(512, 1));
            Assert.Equal(1u, f1.PageNumber);
            Assert.Equal(0u, f1.CommitSequence);
            Assert.Equal(1, writer.FrameCount);

            var commit = writer.AppendCommitFrame();
            Assert.True(commit.IsCommit);
            Assert.Equal(1u, commit.CommitSequence);
            Assert.Equal(2, writer.FrameCount);
        }

        ms.Position = 0;
        using var reader = new WalReader(ms, leaveOpen: true);
        var h = reader.ReadHeader();
        Assert.Equal(0xAAu, h.Salt1);
        Assert.Equal(0xBBu, h.Salt2);
        var frames = reader.ReadAllValidFrames();
        Assert.Equal(2, frames.Count);
        Assert.Equal(1u, frames[0].Frame.PageNumber);
        Assert.False(frames[0].Frame.IsCommit);
        Assert.True(frames[1].Frame.IsCommit);
        Assert.Equal(1u, frames[1].Frame.CommitSequence);
        Assert.Equal(Page(512, 1), frames[0].Frame.PageImage);
    }

    [Fact]
    public void Writer_AppendPageFrame_RejectsPageZero()
    {
        using var ms = new MemoryStream();
        using var writer = new WalWriter(ms, Header());
        var ex = Assert.Throws<DbException>(() => writer.AppendPageFrame(0, Page(512, 1)));
        Assert.Equal(DbErrorCode.Misuse, ex.Code);
    }

    [Fact]
    public void Writer_AppendPageFrame_RejectsWrongSize()
    {
        using var ms = new MemoryStream();
        using var writer = new WalWriter(ms, Header(512));
        var ex = Assert.Throws<DbException>(() => writer.AppendPageFrame(1, new byte[511]));
        Assert.Equal(DbErrorCode.Corrupt, ex.Code);
    }

    [Fact]
    public void Writer_CommitTransaction_Dictionary_WritesFramesAndCommit()
    {
        using var ms = new MemoryStream();
        using (var writer = new WalWriter(ms, Header(128), leaveOpen: true))
        {
            uint seq = writer.CommitTransaction(new Dictionary<uint, byte[]>
            {
                [2] = Page(128, 2),
                [1] = Page(128, 1),
            });
            Assert.Equal(1u, seq);
            Assert.Equal(3, writer.FrameCount); // 2 pages + commit
        }

        ms.Position = 0;
        using var reader = new WalReader(ms, leaveOpen: true);
        var frames = reader.ReadAllValidFrames();
        Assert.Equal(3, frames.Count);
        // dictionary ordered by key
        Assert.Equal(1u, frames[0].Frame.PageNumber);
        Assert.Equal(2u, frames[1].Frame.PageNumber);
        Assert.True(frames[2].Frame.IsCommit);
    }

    [Fact]
    public void Writer_CommitTransaction_Tuples_PreservesOrder()
    {
        using var ms = new MemoryStream();
        using (var writer = new WalWriter(ms, Header(64), leaveOpen: true))
        {
            uint seq = writer.CommitTransaction(new (uint, byte[])[]
            {
                (5, Page(64, 5)),
                (3, Page(64, 3)),
            });
            Assert.Equal(1u, seq);
        }

        ms.Position = 0;
        using var reader = new WalReader(ms, leaveOpen: true);
        var frames = reader.ReadAllValidFrames();
        Assert.Equal(3, frames.Count);
        Assert.Equal(5u, frames[0].Frame.PageNumber);
        Assert.Equal(3u, frames[1].Frame.PageNumber);
        Assert.True(frames[2].Frame.IsCommit);
    }

    [Fact]
    public void Writer_ReopenWithoutHeader_Appends()
    {
        using var ms = new MemoryStream();
        var header = Header(256, 7, 8);
        using (var writer = new WalWriter(ms, header, writeHeader: true, leaveOpen: true))
        {
            writer.AppendPageFrame(1, Page(256, 1));
            writer.AppendCommitFrame();
        }

        ms.Position = 0;
        var existingHeader = WalHeader.Read(ReadExactly(ms, WalHeader.Size));
        ms.Seek(0, SeekOrigin.End);
        using (var writer2 = new WalWriter(ms, existingHeader, writeHeader: false, leaveOpen: true))
        {
            Assert.Equal(2, writer2.FrameCount);
            writer2.AppendPageFrame(2, Page(256, 2));
            writer2.AppendCommitFrame();
            Assert.Equal(4, writer2.FrameCount);
        }

        ms.Position = 0;
        using var reader = new WalReader(ms, leaveOpen: true);
        var frames = reader.ReadAllValidFrames();
        Assert.Equal(4, frames.Count);
        Assert.Equal(1u, frames[0].Frame.PageNumber);
        Assert.True(frames[1].Frame.IsCommit);
        Assert.Equal(2u, frames[2].Frame.PageNumber);
        Assert.True(frames[3].Frame.IsCommit);
    }

    [Fact]
    public void Writer_Restart_ResetsLogAndSalts()
    {
        using var ms = new MemoryStream();
        using var writer = new WalWriter(ms, Header(128, 1, 2), leaveOpen: true);
        writer.AppendPageFrame(1, Page(128, 1));
        writer.AppendCommitFrame();
        Assert.Equal(2, writer.FrameCount);

        writer.Restart(0xAAA, 0xBBB);
        Assert.Equal(0, writer.FrameCount);
        Assert.Equal(0xAAAu, writer.Header.Salt1);
        Assert.Equal(0xBBBu, writer.Header.Salt2);
        Assert.Equal(WalHeader.Size, ms.Length);

        writer.AppendPageFrame(9, Page(128, 9));
        writer.AppendCommitFrame();
        Assert.Equal(2, writer.FrameCount);

        ms.Position = 0;
        using var reader = new WalReader(ms, leaveOpen: true);
        var frames = reader.ReadAllValidFrames();
        Assert.Equal(2, frames.Count);
        Assert.Equal(9u, frames[0].Frame.PageNumber);
        Assert.Equal(0xAAAu, frames[0].Frame.Header.Salt1);
    }

    [Fact]
    public void Writer_TruncateLog_KeepsHeader()
    {
        using var ms = new MemoryStream();
        using var writer = new WalWriter(ms, Header(128, 3, 4), leaveOpen: true);
        writer.CommitTransaction(new Dictionary<uint, byte[]> { [1] = Page(128, 1) });
        Assert.True(ms.Length > WalHeader.Size);
        writer.TruncateLog();
        Assert.Equal(WalHeader.Size, ms.Length);
        Assert.Equal(0, writer.FrameCount);
    }

    [Fact]
    public void Writer_Dispose_RespectsLeaveOpen()
    {
        var ms = new MemoryStream();
        var writer = new WalWriter(ms, Header(), leaveOpen: true);
        writer.Dispose();
        // should not throw - stream still open
        ms.WriteByte(1);
        Assert.Equal(WalHeader.Size + 1, ms.Length);

        var ms2 = new MemoryStream();
        var writer2 = new WalWriter(ms2, Header(), leaveOpen: false);
        writer2.Dispose();
        Assert.Throws<ObjectDisposedException>(() => ms2.WriteByte(1));
    }

    [Fact]
    public void Writer_AfterDispose_Throws()
    {
        var ms = new MemoryStream();
        var writer = new WalWriter(ms, Header());
        writer.Dispose();
        Assert.Throws<ObjectDisposedException>(() => writer.AppendCommitFrame());
        Assert.Throws<ObjectDisposedException>(() => writer.TruncateLog());
        Assert.Throws<ObjectDisposedException>(() => writer.Restart(1, 2));
    }

    [Fact]
    public void Reader_ReadHeader_RejectsTruncated()
    {
        using var ms = new MemoryStream(new byte[10]);
        using var reader = new WalReader(ms);
        var ex = Assert.Throws<DbException>(() => reader.ReadHeader());
        Assert.Equal(DbErrorCode.Corrupt, ex.Code);
    }

    [Fact]
    public void Reader_TryReadNextFrame_ReturnsNullAtEof()
    {
        using var ms = new MemoryStream();
        using (var writer = new WalWriter(ms, Header(64), leaveOpen: true))
        {
            writer.AppendPageFrame(1, Page(64, 1));
            writer.AppendCommitFrame();
        }
        ms.Position = 0;
        using var reader = new WalReader(ms);
        reader.ReadHeader();
        Assert.NotNull(reader.TryReadNextFrame());
        Assert.NotNull(reader.TryReadNextFrame());
        Assert.Null(reader.TryReadNextFrame());
    }

    [Fact]
    public void Reader_StopsAtSaltMismatch()
    {
        using var ms = new MemoryStream();
        var h = Header(64, 1, 2);
        using (var writer = new WalWriter(ms, h, leaveOpen: true))
        {
            writer.AppendPageFrame(1, Page(64, 1));
            writer.AppendCommitFrame();
        }

        // Corrupt salt in second frame header
        var bytes = ms.ToArray();
        int secondFrameOffset = WalHeader.Size + WalFrameHeader.Size + 64;
        // salt1 at offset 8 in frame header
        bytes[secondFrameOffset + 8] ^= 0xFF;
        using var ms2 = new MemoryStream(bytes);
        using var reader = new WalReader(ms2);
        var frames = reader.ReadAllValidFrames();
        Assert.Single(frames);
        Assert.Equal(1u, frames[0].Frame.PageNumber);
    }

    [Fact]
    public void Reader_StopsAtChecksumMismatch()
    {
        using var ms = new MemoryStream();
        using (var writer = new WalWriter(ms, Header(64), leaveOpen: true))
        {
            writer.AppendPageFrame(1, Page(64, 1));
            writer.AppendCommitFrame();
        }
        var bytes = ms.ToArray();
        // flip a byte in page image of first frame
        int imageOffset = WalHeader.Size + WalFrameHeader.Size;
        bytes[imageOffset + 10] ^= 0x01;
        using var ms2 = new MemoryStream(bytes);
        using var reader = new WalReader(ms2);
        var frames = reader.ReadAllValidFrames();
        Assert.Empty(frames);
    }

    [Fact]
    public void Reader_StopsAtTornFrame()
    {
        using var ms = new MemoryStream();
        using (var writer = new WalWriter(ms, Header(64), leaveOpen: true))
        {
            writer.AppendPageFrame(1, Page(64, 1));
            writer.AppendCommitFrame();
        }
        var bytes = ms.ToArray();
        // truncate into the second frame
        var torn = new byte[bytes.Length - 10];
        Array.Copy(bytes, torn, torn.Length);
        using var ms2 = new MemoryStream(torn);
        using var reader = new WalReader(ms2);
        var frames = reader.ReadAllValidFrames();
        Assert.Single(frames);
    }

    [Fact]
    public void Reader_StopsAtTornHeader()
    {
        using var ms = new MemoryStream();
        using (var writer = new WalWriter(ms, Header(64), leaveOpen: true))
        {
            writer.AppendPageFrame(1, Page(64, 1));
            writer.AppendCommitFrame();
        }
        var bytes = ms.ToArray();
        // leave only partial second frame header
        var torn = new byte[WalHeader.Size + WalFrameHeader.Size + 64 + 5];
        Array.Copy(bytes, torn, torn.Length);
        using var ms2 = new MemoryStream(torn);
        using var reader = new WalReader(ms2);
        var frames = reader.ReadAllValidFrames();
        Assert.Single(frames);
    }

    [Fact]
    public void Reader_Reset_RescansFromBeginning()
    {
        using var ms = new MemoryStream();
        using (var writer = new WalWriter(ms, Header(64), leaveOpen: true))
        {
            writer.CommitTransaction(new Dictionary<uint, byte[]> { [1] = Page(64, 1) });
        }
        ms.Position = 0;
        using var reader = new WalReader(ms, leaveOpen: true);
        var a = reader.ReadAllValidFrames();
        reader.Reset();
        var b = reader.ReadAllValidFrames();
        Assert.Equal(a.Count, b.Count);
        Assert.Equal(a[0].Frame.PageNumber, b[0].Frame.PageNumber);
    }

    [Fact]
    public void Reader_ReadFrameAt_ReturnsFrameOrNull()
    {
        using var ms = new MemoryStream();
        using (var writer = new WalWriter(ms, Header(64), leaveOpen: true))
        {
            writer.AppendPageFrame(1, Page(64, 1));
            writer.AppendPageFrame(2, Page(64, 2));
            writer.AppendCommitFrame();
        }
        ms.Position = 0;
        using var reader = new WalReader(ms, leaveOpen: true);
        var f1 = reader.ReadFrameAt(1);
        Assert.NotNull(f1);
        Assert.Equal(2u, f1!.Frame.PageNumber);
        Assert.Null(reader.ReadFrameAt(99));
        Assert.Throws<ArgumentOutOfRangeException>(() => reader.ReadFrameAt(-1));
    }

    [Fact]
    public void Reader_EnumerateValidFrames_Streams()
    {
        using var ms = new MemoryStream();
        using (var writer = new WalWriter(ms, Header(32), leaveOpen: true))
        {
            for (uint i = 1; i <= 5; i++)
            {
                writer.AppendPageFrame(i, Page(32, (byte)i));
                writer.AppendCommitFrame();
            }
        }
        ms.Position = 0;
        using var reader = new WalReader(ms, leaveOpen: true);
        var list = reader.EnumerateValidFrames().ToList();
        Assert.Equal(10, list.Count);
        Assert.Equal(5, list.Count(x => x.Frame.IsCommit));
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
}
