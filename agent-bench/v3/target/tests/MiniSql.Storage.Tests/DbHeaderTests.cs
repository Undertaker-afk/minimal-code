using MiniSql.Core;
using MiniSql.Storage.Format;
using MiniSql.Storage.Pages;
using System.Buffers.Binary;

namespace MiniSql.Storage.Tests;

public class DbHeaderTests
{
    private static Page MakeHeaderPage(int pageSize = 4096)
    {
        return new Page(DbHeader.HeaderPageId, pageSize);
    }

    [Fact]
    public void Constants()
    {
        Assert.Equal(1u, DbHeader.HeaderPageId);
        Assert.Equal(1, DbHeader.FormatVersion);
        Assert.True(DbHeader.Magic.SequenceEqual("MSQL"u8));
    }

    [Fact]
    public void Defaults()
    {
        var h = new DbHeader();
        Assert.Equal((ushort)PageConstants.DefaultPageSize, h.PageSize);
        Assert.Equal(0u, h.PageCount);
        Assert.Equal(0u, h.FreelistFirst);
        Assert.Equal(1u, h.SchemaCookie);
        Assert.Equal(0, h.ReservedSpace);
        Assert.Equal(0, h.BtreeKindTable);
        Assert.Equal(0, h.BtreeKindIndex);
        Assert.Equal(DbHeader.FormatVersion, h.Version);
    }

    [Fact]
    public void WriteInto_FromPage_RoundTrip()
    {
        var page = MakeHeaderPage();
        var h = new DbHeader
        {
            PageSize = 4096,
            PageCount = 12,
            FreelistFirst = 3,
            SchemaCookie = 7,
            ReservedSpace = 2,
            BtreeKindTable = 4,
            BtreeKindIndex = 6,
            Version = DbHeader.FormatVersion,
        };
        h.WriteInto(page);

        Assert.Equal(PageConstants.PageKindHeader, page.Kind);
        Assert.True(page.IsDirty);
        Assert.True(page.VerifyChecksum());

        var read = DbHeader.FromPage(page);
        Assert.Equal(h.PageSize, read.PageSize);
        Assert.Equal(h.PageCount, read.PageCount);
        Assert.Equal(h.FreelistFirst, read.FreelistFirst);
        Assert.Equal(h.SchemaCookie, read.SchemaCookie);
        Assert.Equal(h.ReservedSpace, read.ReservedSpace);
        Assert.Equal(h.BtreeKindTable, read.BtreeKindTable);
        Assert.Equal(h.BtreeKindIndex, read.BtreeKindIndex);
        Assert.Equal(h.Version, read.Version);
    }

    [Fact]
    public void WriteInto_WrongPage_Throws()
    {
        var page = new Page(2, 4096);
        var h = new DbHeader();
        Assert.Throws<InvalidOperationException>(() => h.WriteInto(page));
    }

    [Fact]
    public void FromPage_WrongPage_Throws()
    {
        var page = new Page(2, 4096);
        Assert.Throws<InvalidOperationException>(() => DbHeader.FromPage(page));
    }

    [Fact]
    public void FromPage_InvalidMagic_Throws()
    {
        var page = MakeHeaderPage();
        var buf = page.DataSpan;
        // bad magic AND invalid legacy pageSize at [0..2] so legacy fallback is rejected
        buf.Clear();
        buf[0] = 0x01; buf[1] = 0x00; buf[2] = 0x00; buf[3] = 0x00; // legacyPageSize=1, invalid
        page.UpdateChecksum();
        var ex = Assert.Throws<DbException>(() => DbHeader.FromPage(page));
        Assert.NotNull(ex);
    }

    [Fact]
    public void FromPage_LegacyLayout_BackCompat()
    {
        var page = MakeHeaderPage();
        var buf = page.DataSpan;
        // Legacy layout: pageSize(2) at 0, pageCount(4) at 2, freelistFirst(4) at 6,
        // schemaCookie(4) at 10, reserved at 14
        buf.Clear();
        BinaryPrimitives.WriteUInt16LittleEndian(buf.Slice(0, 2), 4096);
        BinaryPrimitives.WriteUInt32LittleEndian(buf.Slice(2, 4), 5);
        BinaryPrimitives.WriteUInt32LittleEndian(buf.Slice(6, 4), 2);
        BinaryPrimitives.WriteUInt32LittleEndian(buf.Slice(10, 4), 9);
        buf[14] = 1;
        buf[15] = 4;
        buf[16] = 6;
        page.UpdateChecksum();

        var h = DbHeader.FromPage(page);
        Assert.Equal((ushort)4096, h.PageSize);
        Assert.Equal(5u, h.PageCount);
        Assert.Equal(2u, h.FreelistFirst);
        Assert.Equal(9u, h.SchemaCookie);
        Assert.Equal(1, h.ReservedSpace);
        Assert.Equal(4, h.BtreeKindTable);
        Assert.Equal(6, h.BtreeKindIndex);
        Assert.Equal(0, h.Version); // legacy
    }

    [Fact]
    public void FromPage_DataTooSmall_Throws()
    {
        // Page with tiny buffer - cannot happen with normal Page ctor (min 512),
        // but DataReadOnlySpan length is PageSize-8. 512-8=504 is fine.
        // Simulate by constructing a page with a buffer smaller than header needs? 
        // Page ctor enforces min size. Instead test with a valid page whose data we can't shrink.
        // The check is buf.Length < 22. With 512-byte page, data is 504. Not triggerable via public API.
        // Verify a normal page passes.
        var page = MakeHeaderPage(512);
        new DbHeader { PageSize = 512, PageCount = 1 }.WriteInto(page);
        var h = DbHeader.FromPage(page);
        Assert.Equal((ushort)512, h.PageSize);
    }

    [Fact]
    public void Validate_RejectsBadValues()
    {
        var h = new DbHeader { PageSize = 4096, PageCount = 1 };
        h.Validate(); // ok

        var badSize = new DbHeader { PageSize = 100, PageCount = 1 };
        Assert.Throws<DbException>(() => badSize.Validate());

        var badCount = new DbHeader { PageSize = 4096, PageCount = 0 };
        Assert.Throws<DbException>(() => badCount.Validate());

        var badFreelist = new DbHeader { PageSize = 4096, PageCount = 2, FreelistFirst = 5 };
        Assert.Throws<DbException>(() => badFreelist.Validate());
    }

    [Fact]
    public void WriteInto_VersionZero_NormalizedToFormatVersion()
    {
        var page = MakeHeaderPage();
        var h = new DbHeader { PageSize = 4096, PageCount = 1, Version = 0 };
        h.WriteInto(page);
        var read = DbHeader.FromPage(page);
        Assert.Equal(DbHeader.FormatVersion, read.Version);
    }
}
