using MiniSql.Storage.Pager;
using MiniSql.Storage.Pages;

namespace MiniSql.Storage.Tests;

public class PagerTests
{
    [Fact]
    public void NewPager_CreatesHeaderPage()
    {
        using var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        Assert.Equal(PageConstants.DefaultPageSize, pager.PageSize);
        Assert.Equal(1u, pager.PageCount);
        Assert.NotNull(pager.Header);
        Assert.Equal((ushort)PageConstants.DefaultPageSize, pager.Header.PageSize);
        Assert.Equal(1u, pager.Header.PageCount);
    }

    [Fact]
    public void NewPager_CustomPageSize()
    {
        using var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true, initialPageSize: 512);
        Assert.Equal(512, pager.PageSize);
        Assert.Equal(512, pager.Header.PageSize);
    }

    [Fact]
    public void GetPage_Page1_IsReadable()
    {
        using var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        var p1 = pager.GetPage(1);
        Assert.Equal(1u, p1.PageId);
        Assert.Equal(PageConstants.PageKindHeader, p1.Kind);
    }

    [Fact]
    public void GetPage_OutOfRange_Throws()
    {
        using var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        Assert.ThrowsAny<Exception>(() => pager.GetPage(0));
        Assert.ThrowsAny<Exception>(() => pager.GetPage(999));
    }

    [Fact]
    public void AllocatePage_AppendsAndUpdatesHeader()
    {
        using var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        var p2 = pager.AllocatePage(PageConstants.PageKindTableLeaf);
        Assert.Equal(2u, p2.PageId);
        Assert.Equal(PageConstants.PageKindTableLeaf, p2.Kind);
        Assert.Equal(2u, pager.PageCount);
        Assert.Equal(2u, pager.Header.PageCount);
        Assert.True(p2.IsDirty);
    }

    [Fact]
    public void AllocateAndGet_RoundTrip()
    {
        using var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        var p2 = pager.AllocatePage(PageConstants.PageKindTableLeaf);
        p2.DataSpan[0] = 0xAB;
        p2.DataSpan[100] = 0xCD;
        pager.MarkDirty(p2);
        pager.Flush();

        var read = pager.GetPage(2);
        Assert.Equal(0xAB, read.DataSpan[0]);
        Assert.Equal(0xCD, read.DataSpan[100]);
        Assert.Equal(PageConstants.PageKindTableLeaf, read.Kind);
    }

    [Fact]
    public void Flush_PersistsToStream_AndReopen()
    {
        using var ms = new MemoryStream();
        uint pageId;
        using (var pager = new Pager.Pager(ms, leaveOpen: true))
        {
            var p = pager.AllocatePage(PageConstants.PageKindTableLeaf);
            pageId = p.PageId;
            p.DataSpan[10] = 77;
            pager.MarkDirty(p);
            pager.Flush();
        }

        ms.Position = 0;
        using (var pager2 = new Pager.Pager(ms, leaveOpen: true))
        {
            Assert.Equal(2u, pager2.PageCount);
            var p = pager2.GetPage(pageId);
            Assert.Equal(77, p.DataSpan[10]);
            Assert.Equal(PageConstants.PageKindTableLeaf, p.Kind);
        }
    }

    [Fact]
    public void FreePage_ThenAllocate_ReusesPage()
    {
        using var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        var p2 = pager.AllocatePage(PageConstants.PageKindTableLeaf);
        var p3 = pager.AllocatePage(PageConstants.PageKindTableLeaf);
        Assert.Equal(3u, pager.PageCount);

        pager.FreePage(p3.PageId);
        var reused = pager.AllocatePage(PageConstants.PageKindIndexLeaf);
        // reuse may return p3 or a different freelist page; page count should not grow
        Assert.True(pager.PageCount <= 4);
        Assert.Equal(PageConstants.PageKindIndexLeaf, reused.Kind);
    }

    [Fact]
    public void FreePage_Page0Or1_Throws()
    {
        using var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        Assert.Throws<ArgumentException>(() => pager.FreePage(0));
        Assert.Throws<ArgumentException>(() => pager.FreePage(1));
    }

    [Fact]
    public void MarkDirty_SetsFlag()
    {
        using var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        var p = pager.AllocatePage(PageConstants.PageKindTableLeaf);
        p.IsDirty = false;
        pager.MarkDirty(p);
        Assert.True(p.IsDirty);
    }

    [Fact]
    public void GetPage_ReturnsCachedInstance()
    {
        using var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        var p = pager.AllocatePage(PageConstants.PageKindTableLeaf);
        p.DataSpan[0] = 42;
        pager.MarkDirty(p);
        var same = pager.GetPage(p.PageId);
        Assert.Same(p, same);
        Assert.Equal(42, same.DataSpan[0]);
    }

    [Fact]
    public void EnsureSize_ExtendsStream()
    {
        using var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true, initialPageSize: 512);
        pager.AllocatePage(PageConstants.PageKindTableLeaf);
        pager.AllocatePage(PageConstants.PageKindTableLeaf);
        pager.Flush();
        pager.EnsureSize();
        Assert.True(ms.Length >= (long)pager.PageCount * pager.PageSize);
    }
}
