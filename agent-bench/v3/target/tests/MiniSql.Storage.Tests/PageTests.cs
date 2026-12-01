using MiniSql.Storage.Pages;

namespace MiniSql.Storage.Tests;

public class PageTests
{
    [Fact]
    public void PageConstants_Values()
    {
        Assert.Equal(4096, PageConstants.DefaultPageSize);
        Assert.Equal(512, PageConstants.MinPageSize);
        Assert.Equal(65536, PageConstants.MaxPageSize);
        Assert.Equal(8, PageConstants.PageHeaderSize);
        Assert.Equal(1, PageConstants.PageKindHeader);
        Assert.Equal(2, PageConstants.PageKindFreeListTrunk);
        Assert.Equal(3, PageConstants.PageKindFreeListLeaf);
        Assert.Equal(4, PageConstants.PageKindTableInterior);
        Assert.Equal(5, PageConstants.PageKindTableLeaf);
        Assert.Equal(6, PageConstants.PageKindIndexInterior);
        Assert.Equal(7, PageConstants.PageKindIndexLeaf);
        Assert.Equal(8, PageConstants.PageKindOverflow);
    }

    [Fact]
    public void Constructor_InitializesBufferAndFields()
    {
        var page = new Page(3, 4096);
        Assert.Equal(3u, page.PageId);
        Assert.Equal(4096, page.PageSize);
        Assert.Equal(4096, page.Buffer.Length);
        Assert.False(page.IsDirty);
        Assert.Equal(0, page.Kind);
        Assert.Equal(0, page.Flags);
    }

    [Theory]
    [InlineData(511)]
    [InlineData(65537)]
    [InlineData(0)]
    public void Constructor_RejectsInvalidPageSize(int size)
    {
        Assert.Throws<ArgumentOutOfRangeException>(() => new Page(1, size));
    }

    [Fact]
    public void Constructor_FromBuffer_WrapsBuffer()
    {
        var buf = new byte[512];
        buf[4] = 5;
        buf[5] = 7;
        var page = new Page(9, buf);
        Assert.Equal(9u, page.PageId);
        Assert.Same(buf, page.Buffer);
        Assert.Equal(512, page.PageSize);
        Assert.Equal(5, page.Kind);
        Assert.Equal(7, page.Flags);
    }

    [Fact]
    public void Constructor_FromBuffer_Null_Throws()
    {
        Assert.Throws<ArgumentNullException>(() => new Page(1, null!));
    }

    [Fact]
    public void KindAndFlags_RoundTrip()
    {
        var page = new Page(1, 512);
        page.Kind = PageConstants.PageKindTableLeaf;
        page.Flags = 0xAB;
        Assert.Equal(PageConstants.PageKindTableLeaf, page.Kind);
        Assert.Equal(0xAB, page.Flags);
        Assert.Equal(PageConstants.PageKindTableLeaf, page.Buffer[4]);
        Assert.Equal(0xAB, page.Buffer[5]);
    }

    [Fact]
    public void DataSpan_ExposesDataRegion()
    {
        var page = new Page(1, 512);
        var span = page.DataSpan;
        Assert.Equal(512 - PageConstants.PageHeaderSize, span.Length);
        span[0] = 0x42;
        span[10] = 0x99;
        Assert.Equal(0x42, page.Buffer[8]);
        Assert.Equal(0x99, page.Buffer[18]);
    }

    [Fact]
    public void DataReadOnlySpan_MirrorsData()
    {
        var page = new Page(1, 512);
        page.Buffer[8] = 1;
        page.Buffer[20] = 2;
        var ro = page.DataReadOnlySpan;
        Assert.Equal(504, ro.Length);
        Assert.Equal(1, ro[0]);
        Assert.Equal(2, ro[12]);
    }

    [Fact]
    public void Checksum_RoundTripAndDetectsCorruption()
    {
        var page = new Page(1, 512);
        page.Kind = PageConstants.PageKindTableLeaf;
        page.DataSpan[0] = 0x11;
        page.DataSpan[100] = 0x22;
        page.UpdateChecksum();
        Assert.True(page.VerifyChecksum());

        // corrupt one byte in data region
        page.Buffer[8] ^= 0x01;
        Assert.False(page.VerifyChecksum());

        // restore and verify
        page.Buffer[8] ^= 0x01;
        Assert.True(page.VerifyChecksum());

        // corrupt kind byte (covered by checksum: bytes [4..end])
        page.Buffer[4] ^= 0x01;
        Assert.False(page.VerifyChecksum());
    }

    [Fact]
    public void Checksum_CoversPageHeaderBytesAfterCrc()
    {
        var page = new Page(1, 512);
        page.UpdateChecksum();
        Assert.True(page.VerifyChecksum());
        page.Flags = 1;
        // not re-checksummed => invalid
        Assert.False(page.VerifyChecksum());
        page.UpdateChecksum();
        Assert.True(page.VerifyChecksum());
    }
}
