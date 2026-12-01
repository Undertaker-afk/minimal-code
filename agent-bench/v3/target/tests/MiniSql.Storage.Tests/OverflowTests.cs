using MiniSql.Storage.Overflow;
using MiniSql.Storage.Pager;

namespace MiniSql.Storage.Tests;

public class OverflowTests
{
    [Fact]
    public void WriteOverflow_EmptyData_ReturnsZero()
    {
        var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        var mgr = new OverflowManager(pager);
        uint head = mgr.WriteOverflow(Array.Empty<byte>());
        Assert.Equal(0u, head);
    }

    [Fact]
    public void WriteOverflow_WithinOnePage_RoundTrips()
    {
        var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        var mgr = new OverflowManager(pager);
        var data = Enumerable.Range(0, 200).Select(i => (byte)i).ToArray();
        uint head = mgr.WriteOverflow(data);
        Assert.NotEqual(0u, head);

        var read = mgr.ReadOverflow(head, data.Length);
        Assert.Equal(data, read);
    }

    [Fact]
    public void WriteOverflow_MultiPage_RoundTrips()
    {
        var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        var mgr = new OverflowManager(pager);
        var data = new byte[1200];
        for (int i = 0; i < data.Length; i++) data[i] = (byte)(i * 7 % 256);
        uint head = mgr.WriteOverflow(data);
        Assert.NotEqual(0u, head);

        var read = mgr.ReadOverflow(head, data.Length);
        Assert.Equal(data, read);
    }

    [Fact]
    public void ReadOverflow_NullHeadOrZeroLength_ReturnsEmpty()
    {
        var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        var mgr = new OverflowManager(pager);
        Assert.Empty(mgr.ReadOverflow(0, 100));
        Assert.Empty(mgr.ReadOverflow(1, 0));
    }

    [Fact]
    public void FreeOverflow_EmptyChain_DoesNotThrow()
    {
        var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        var mgr = new OverflowManager(pager);
        mgr.FreeOverflow(0);
    }

    [Fact]
    public void FreeOverflow_AllowsPagesToBeReused()
    {
        var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        var mgr = new OverflowManager(pager);
        uint before = pager.PageCount;
        uint head = mgr.WriteOverflow(new byte[1200]);
        Assert.True(pager.PageCount > before);
        mgr.FreeOverflow(head);

        uint head2 = mgr.WriteOverflow(new byte[1200]);
        var read = mgr.ReadOverflow(head2, 1200);
        Assert.Equal(1200, read.Length);
        // Page count should not grow dramatically after reuse
        Assert.True(pager.PageCount <= before + 8);
    }

    [Fact]
    public void ReadOverflow_PartialLength_ReturnsRequestedPrefix()
    {
        var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        var mgr = new OverflowManager(pager);
        var data = Enumerable.Range(0, 300).Select(i => (byte)i).ToArray();
        uint head = mgr.WriteOverflow(data);
        var read = mgr.ReadOverflow(head, 50);
        Assert.Equal(data.Take(50).ToArray(), read);
    }

    [Fact]
    public void WriteOverflow_ExactPageBoundary()
    {
        var ms = new MemoryStream();
        using var pager = new Pager.Pager(ms, leaveOpen: true);
        var mgr = new OverflowManager(pager);
        // For 512-byte page: 512 - 8 - 4 = 500 bytes fit in one overflow
        var data = new byte[500];
        for (int i = 0; i < data.Length; i++) data[i] = (byte)i;
        uint head = mgr.WriteOverflow(data);
        Assert.NotEqual(0u, head);
        var read = mgr.ReadOverflow(head, data.Length);
        Assert.Equal(data, read);
    }
}
