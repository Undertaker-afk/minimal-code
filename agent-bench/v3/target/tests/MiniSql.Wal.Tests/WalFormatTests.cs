using MiniSql.Core;

namespace MiniSql.Wal.Tests;

public sealed class WalFormatTests
{
    private static WalHeader MakeHeader(uint pageSize = 4096, uint salt1 = 0x11111111, uint salt2 = 0x22222222, uint seed = 0)
        => WalHeader.Create(pageSize, salt1, salt2, seed);

    [Fact]
    public void Header_Create_SetsFieldsAndValidChecksum()
    {
        var h = MakeHeader(4096, 0xAA, 0xBB, 7);
        Assert.Equal(WalHeader.Magic, h.MagicNumber);
        Assert.Equal(WalHeader.FormatVersion, h.Version);
        Assert.Equal(4096u, h.PageSize);
        Assert.Equal(0xAAu, h.Salt1);
        Assert.Equal(0xBBu, h.Salt2);
        Assert.Equal(7u, h.ChecksumInitial);
        Assert.Equal(7u, h.CumulativeChecksum);
        Assert.Equal(h.ComputeHeaderChecksum(), h.HeaderChecksum);
        h.Validate();
    }

    [Theory]
    [InlineData(512u)]
    [InlineData(1024u)]
    [InlineData(4096u)]
    [InlineData(8192u)]
    [InlineData(65536u)]
    public void Header_Create_AcceptsPowerOfTwoPageSizes(uint pageSize)
    {
        var h = MakeHeader(pageSize);
        Assert.Equal(pageSize, h.PageSize);
        h.Validate();
    }

    [Theory]
    [InlineData(0u)]
    [InlineData(1u)]
    [InlineData(511u)]
    [InlineData(513u)]
    [InlineData(70000u)]
    public void Header_Create_RejectsInvalidPageSize(uint pageSize)
    {
        var ex = Assert.Throws<DbException>(() => MakeHeader(pageSize));
        Assert.Equal(DbErrorCode.Misuse, ex.Code);
    }

    [Fact]
    public void Header_RoundTrip_Bytes()
    {
        var h = MakeHeader(8192, 0xDEAD, 0xBEEF, 123);
        h.CumulativeChecksum = 0xCAFEBABE;
        h.HeaderChecksum = h.ComputeHeaderChecksum();
        var bytes = h.ToBytes();
        Assert.Equal(WalHeader.Size, bytes.Length);

        var h2 = WalHeader.Read(bytes);
        Assert.Equal(h.MagicNumber, h2.MagicNumber);
        Assert.Equal(h.Version, h2.Version);
        Assert.Equal(h.PageSize, h2.PageSize);
        Assert.Equal(h.Salt1, h2.Salt1);
        Assert.Equal(h.Salt2, h2.Salt2);
        Assert.Equal(h.ChecksumInitial, h2.ChecksumInitial);
        Assert.Equal(h.CumulativeChecksum, h2.CumulativeChecksum);
        Assert.Equal(h.HeaderChecksum, h2.HeaderChecksum);
    }

    [Fact]
    public void Header_Read_RejectsShortBuffer()
    {
        var ex = Assert.Throws<DbException>(() => WalHeader.Read(new byte[31]));
        Assert.Equal(DbErrorCode.Corrupt, ex.Code);
    }

    [Fact]
    public void Header_Read_RejectsBadMagic()
    {
        var h = MakeHeader();
        var bytes = h.ToBytes();
        bytes[0] ^= 0xFF;
        // Fix header checksum so only magic fails
        var damaged = WalHeaderReadRaw(bytes);
        damaged.MagicNumber ^= 1;
        // easier: reconstruct manually
        var h2 = MakeHeader();
        var b2 = h2.ToBytes();
        b2[0] = 0;
        // recompute header checksum at 28-31
        FixHeaderChecksum(b2);
        var ex = Assert.Throws<DbException>(() => WalHeader.Read(b2));
        Assert.Equal(DbErrorCode.Corrupt, ex.Code);
        Assert.Contains("magic", ex.Message, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void Header_Read_RejectsBadVersion()
    {
        var b = MakeHeader().ToBytes();
        WriteU32(b, 4, WalHeader.FormatVersion + 1);
        FixHeaderChecksum(b);
        var ex = Assert.Throws<DbException>(() => WalHeader.Read(b));
        Assert.Equal(DbErrorCode.Corrupt, ex.Code);
        Assert.Contains("version", ex.Message, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void Header_Read_RejectsBadPageSize()
    {
        var b = MakeHeader().ToBytes();
        WriteU32(b, 8, 513);
        FixHeaderChecksum(b);
        var ex = Assert.Throws<DbException>(() => WalHeader.Read(b));
        Assert.Equal(DbErrorCode.Corrupt, ex.Code);
    }

    [Fact]
    public void Header_Read_RejectsChecksumMismatch()
    {
        var b = MakeHeader().ToBytes();
        b[10] ^= 0x01; // mutate page size bytes but keep header checksum stale? No - better mutate a field covered by checksum and not fix
        var b2 = MakeHeader().ToBytes();
        b2[12] ^= 0x01; // salt1 changed, checksum no longer valid
        var ex = Assert.Throws<DbException>(() => WalHeader.Read(b2));
        Assert.Equal(DbErrorCode.Corrupt, ex.Code);
        Assert.Contains("checksum", ex.Message, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void Header_WithRestart_ResetsSaltsAndChecksums()
    {
        var h = MakeHeader(4096, 1, 2, 99);
        h.CumulativeChecksum = 1234;
        h.HeaderChecksum = h.ComputeHeaderChecksum();
        var r = h.WithRestart(0xAAA, 0xBBB);
        Assert.Equal(h.MagicNumber, r.MagicNumber);
        Assert.Equal(h.Version, r.Version);
        Assert.Equal(h.PageSize, r.PageSize);
        Assert.Equal(0xAAAu, r.Salt1);
        Assert.Equal(0xBBBu, r.Salt2);
        Assert.Equal(0u, r.ChecksumInitial);
        Assert.Equal(0u, r.CumulativeChecksum);
        Assert.Equal(r.ComputeHeaderChecksum(), r.HeaderChecksum);
        r.Validate();
    }

    [Fact]
    public void Header_WriteTo_ThrowsOnSmallDestination()
    {
        var h = MakeHeader();
        Assert.Throws<ArgumentException>(() => h.WriteTo(new byte[31]));
    }

    [Fact]
    public void FrameHeader_RoundTrip()
    {
        var fh = new WalFrameHeader
        {
            PageNumber = 42,
            CommitSequence = 7,
            Salt1 = 0x11,
            Salt2 = 0x22,
            DataLength = 4096,
        };
        var image = MakePage(4096, 0xAB);
        fh.Checksum = fh.ComputeChecksum(image);

        var bytes = fh.ToBytes();
        Assert.Equal(WalFrameHeader.Size, bytes.Length);
        var fh2 = WalFrameHeader.Read(bytes);
        Assert.Equal(fh.PageNumber, fh2.PageNumber);
        Assert.Equal(fh.CommitSequence, fh2.CommitSequence);
        Assert.Equal(fh.Salt1, fh2.Salt1);
        Assert.Equal(fh.Salt2, fh2.Salt2);
        Assert.Equal(fh.Checksum, fh2.Checksum);
        Assert.Equal(fh.DataLength, fh2.DataLength);
    }

    [Fact]
    public void FrameHeader_Read_RejectsShortBuffer()
    {
        var ex = Assert.Throws<DbException>(() => WalFrameHeader.Read(new byte[23]));
        Assert.Equal(DbErrorCode.Corrupt, ex.Code);
    }

    [Fact]
    public void FrameHeader_IsCommit_TrueOnlyForPageZeroWithSeq()
    {
        var commit = new WalFrameHeader { PageNumber = 0, CommitSequence = 1 };
        var notCommit1 = new WalFrameHeader { PageNumber = 1, CommitSequence = 1 };
        var notCommit2 = new WalFrameHeader { PageNumber = 0, CommitSequence = 0 };
        Assert.True(commit.IsCommit);
        Assert.False(notCommit1.IsCommit);
        Assert.False(notCommit2.IsCommit);
    }

    [Fact]
    public void FrameHeader_Validate_AcceptsGoodFrame()
    {
        var header = MakeHeader(512, 0x10, 0x20);
        var image = MakePage(512, 5);
        var fh = new WalFrameHeader
        {
            PageNumber = 3,
            CommitSequence = 0,
            Salt1 = header.Salt1,
            Salt2 = header.Salt2,
            DataLength = 512,
        };
        fh.Checksum = fh.ComputeChecksum(image);
        fh.Validate(header, image); // should not throw
    }

    [Fact]
    public void FrameHeader_Validate_RejectsSaltMismatch()
    {
        var header = MakeHeader(512, 0x10, 0x20);
        var image = MakePage(512, 1);
        var fh = new WalFrameHeader { PageNumber = 1, CommitSequence = 0, Salt1 = 0xBAD, Salt2 = header.Salt2, DataLength = 512 };
        fh.Checksum = fh.ComputeChecksum(image);
        var ex = Assert.Throws<DbException>(() => fh.Validate(header, image));
        Assert.Equal(DbErrorCode.Corrupt, ex.Code);
        Assert.Contains("salt", ex.Message, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void FrameHeader_Validate_RejectsDataLengthMismatch()
    {
        var header = MakeHeader(512, 1, 2);
        var image = MakePage(512, 1);
        var fh = new WalFrameHeader { PageNumber = 1, CommitSequence = 0, Salt1 = 1, Salt2 = 2, DataLength = 100 };
        fh.Checksum = fh.ComputeChecksum(image);
        var ex = Assert.Throws<DbException>(() => fh.Validate(header, image));
        Assert.Equal(DbErrorCode.Corrupt, ex.Code);
        Assert.Contains("length", ex.Message, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void FrameHeader_Validate_RejectsChecksumMismatch()
    {
        var header = MakeHeader(512, 1, 2);
        var image = MakePage(512, 1);
        var fh = new WalFrameHeader { PageNumber = 1, CommitSequence = 0, Salt1 = 1, Salt2 = 2, DataLength = 512 };
        fh.Checksum = fh.ComputeChecksum(image) ^ 0xFFFF;
        var ex = Assert.Throws<DbException>(() => fh.Validate(header, image));
        Assert.Equal(DbErrorCode.Corrupt, ex.Code);
        Assert.Contains("checksum", ex.Message, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void WalFrame_SerializesAndExposesProperties()
    {
        var image = MakePage(128, 9);
        var fh = new WalFrameHeader { PageNumber = 5, CommitSequence = 2, Salt1 = 1, Salt2 = 2, DataLength = 128 };
        fh.Checksum = fh.ComputeChecksum(image);
        var frame = new WalFrame(fh, image);

        Assert.Same(fh, frame.Header);
        Assert.Same(image, frame.PageImage);
        Assert.Equal(5u, frame.PageNumber);
        Assert.Equal(2u, frame.CommitSequence);
        Assert.False(frame.IsCommit);
        Assert.Equal(WalFrameHeader.Size + 128, frame.TotalSize);

        var bytes = frame.ToBytes();
        Assert.Equal(frame.TotalSize, bytes.Length);
        var fh2 = WalFrameHeader.Read(bytes.AsSpan(0, WalFrameHeader.Size));
        Assert.Equal(5u, fh2.PageNumber);
        Assert.True(bytes.AsSpan(WalFrameHeader.Size).SequenceEqual(image));
    }

    [Fact]
    public void WalFrame_CommitMarker_IsCommitTrue()
    {
        var image = new byte[64];
        var fh = new WalFrameHeader { PageNumber = 0, CommitSequence = 42, Salt1 = 1, Salt2 = 2, DataLength = 64 };
        fh.Checksum = fh.ComputeChecksum(image);
        var frame = new WalFrame(fh, image);
        Assert.True(frame.IsCommit);
    }

    [Fact]
    public void WalFrame_WriteTo_ThrowsOnSmallDestination()
    {
        var image = new byte[16];
        var fh = new WalFrameHeader { PageNumber = 1, DataLength = 16 };
        var frame = new WalFrame(fh, image);
        Assert.Throws<ArgumentException>(() => frame.WriteTo(new byte[frame.TotalSize - 1]));
    }

    [Fact]
    public void WalFrame_NullChecks()
    {
        var fh = new WalFrameHeader();
        Assert.Throws<ArgumentNullException>(() => new WalFrame(null!, new byte[1]));
        Assert.Throws<ArgumentNullException>(() => new WalFrame(fh, null!));
    }

    private static byte[] MakePage(int size, byte fill)
    {
        var b = new byte[size];
        for (int i = 0; i < b.Length; i++) b[i] = (byte)(fill + i);
        return b;
    }

    private static void WriteU32(byte[] buf, int offset, uint value)
    {
        buf[offset] = (byte)(value & 0xFF);
        buf[offset + 1] = (byte)((value >> 8) & 0xFF);
        buf[offset + 2] = (byte)((value >> 16) & 0xFF);
        buf[offset + 3] = (byte)((value >> 24) & 0xFF);
    }

    private static uint ReadU32(byte[] buf, int offset)
        => (uint)(buf[offset] | (buf[offset + 1] << 8) | (buf[offset + 2] << 16) | (buf[offset + 3] << 24));

    private static void FixHeaderChecksum(byte[] header)
    {
        // compute CRC32 of 0-27 and write to 28-31
        uint c = Crc32.Compute(header.AsSpan(0, 28));
        WriteU32(header, 28, c);
    }

    private static WalHeader WalHeaderReadRaw(byte[] bytes)
    {
        // Build header without validation by using Read and catching, so instead reconstruct
        return new WalHeader
        {
            MagicNumber = ReadU32(bytes, 0),
            Version = ReadU32(bytes, 4),
            PageSize = ReadU32(bytes, 8),
            Salt1 = ReadU32(bytes, 12),
            Salt2 = ReadU32(bytes, 16),
            ChecksumInitial = ReadU32(bytes, 20),
            CumulativeChecksum = ReadU32(bytes, 24),
            HeaderChecksum = ReadU32(bytes, 28),
        };
    }
}
