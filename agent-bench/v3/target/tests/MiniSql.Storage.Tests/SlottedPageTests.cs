using MiniSql.Storage.Pages;
using MiniSql.Storage.Slotted;

namespace MiniSql.Storage.Tests;

public class SlottedPageTests
{
    private static Page MakePage(int size = 512, byte kind = PageConstants.PageKindTableLeaf)
    {
        var p = new Page(1, size);
        p.Kind = kind;
        SlottedPage.Initialize(p);
        return p;
    }

    private static int CellLen(ReadOnlySpan<byte> buf) => buf.Length >= 4 ? buf[0] : 0; // not used generically
    private static int SimpleLen(ReadOnlySpan<byte> buf)
    {
        // For tests we store length-prefixed cells: [u16 len][payload...]
        if (buf.Length < 2) return 0;
        return System.Buffers.Binary.BinaryPrimitives.ReadUInt16LittleEndian(buf) + 2;
    }

    [Fact]
    public void Initialize_SetsEmptyState()
    {
        var page = MakePage();
        Assert.Equal(0, SlottedPage.GetCellCount(page));
        ushort freeStart = SlottedPage.GetFreeStart(page);
        ushort freeEnd = SlottedPage.GetFreeEnd(page);
        Assert.Equal((ushort)(PageConstants.PageHeaderSize + SlottedPage.SlottedHeaderSize), freeStart);
        Assert.Equal((ushort)page.PageSize, freeEnd);
        Assert.True(SlottedPage.FreeSpace(page) > 0);
    }

    [Fact]
    public void InsertAndGetCell_RoundTrip()
    {
        var page = MakePage();
        byte[] cell = [5, 0, 1, 2, 3, 4, 5]; // len=5, 5 bytes payload
        bool ok = SlottedPage.InsertCell(page, 0, cell);
        Assert.True(ok);
        Assert.Equal(1, SlottedPage.GetCellCount(page));

        var span = SlottedPage.GetCellSpan(page, 0, SimpleLen);
        Assert.Equal(cell, span.ToArray());
    }

    [Fact]
    public void InsertMultiple_CellsAreOrderedByIndex()
    {
        var page = MakePage();
        byte[] a = [1, 0, 0xAA];
        byte[] b = [1, 0, 0xBB];
        byte[] c = [1, 0, 0xCC];
        Assert.True(SlottedPage.InsertCell(page, 0, a));
        Assert.True(SlottedPage.InsertCell(page, 1, c));
        Assert.True(SlottedPage.InsertCell(page, 1, b)); // insert in middle

        Assert.Equal(3, SlottedPage.GetCellCount(page));
        Assert.Equal(a, SlottedPage.GetCellSpan(page, 0, SimpleLen).ToArray());
        Assert.Equal(b, SlottedPage.GetCellSpan(page, 1, SimpleLen).ToArray());
        Assert.Equal(c, SlottedPage.GetCellSpan(page, 2, SimpleLen).ToArray());
    }

    [Fact]
    public void RemoveCell_ShiftsPointers()
    {
        var page = MakePage();
        byte[] a = [1, 0, 1];
        byte[] b = [1, 0, 2];
        byte[] c = [1, 0, 3];
        SlottedPage.InsertCell(page, 0, a);
        SlottedPage.InsertCell(page, 1, b);
        SlottedPage.InsertCell(page, 2, c);

        SlottedPage.RemoveCell(page, 1);
        Assert.Equal(2, SlottedPage.GetCellCount(page));
        Assert.Equal(a, SlottedPage.GetCellSpan(page, 0, SimpleLen).ToArray());
        Assert.Equal(c, SlottedPage.GetCellSpan(page, 1, SimpleLen).ToArray());
    }

    [Fact]
    public void InsertCell_FailsWhenFull()
    {
        var page = MakePage(512);
        // Fill page with cells until no space
        int inserted = 0;
        for (int i = 0; i < 500; i++)
        {
            byte[] cell = [10, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
            if (!SlottedPage.InsertCell(page, inserted, cell)) break;
            inserted++;
        }
        Assert.True(inserted > 0);
        Assert.True(inserted < 500);
        // next insert should fail
        byte[] big = [100, 0];
        var payload = new byte[102];
        payload[0] = 100; payload[1] = 0;
        bool ok = SlottedPage.InsertCell(page, 0, payload);
        Assert.False(ok);
    }

    [Fact]
    public void FreeSpace_DecreasesAfterInsert()
    {
        var page = MakePage();
        int before = SlottedPage.FreeSpace(page);
        SlottedPage.InsertCell(page, 0, [3, 0, 1, 2, 3]);
        int after = SlottedPage.FreeSpace(page);
        Assert.True(after < before);
    }

    [Fact]
    public void Defragment_ReclaimsSpace()
    {
        var page = MakePage();
        for (int i = 0; i < 10; i++)
        {
            byte[] cell = [4, 0, (byte)i, 1, 2, 3];
            SlottedPage.InsertCell(page, i, cell);
        }
        // remove some
        SlottedPage.RemoveCell(page, 8);
        SlottedPage.RemoveCell(page, 5);
        SlottedPage.RemoveCell(page, 2);
        Assert.Equal(7, SlottedPage.GetCellCount(page));
        int freeBefore = SlottedPage.FreeSpaceWithoutReservation(page);

        SlottedPage.Defragment(page, SimpleLen);
        int freeAfter = SlottedPage.FreeSpaceWithoutReservation(page);
        Assert.True(freeAfter >= freeBefore);
        Assert.Equal(7, SlottedPage.GetCellCount(page));
        // remaining cells still readable
        for (int i = 0; i < 7; i++)
        {
            var span = SlottedPage.GetCellSpan(page, i, SimpleLen);
            Assert.True(span.Length >= 2);
        }
    }

    [Fact]
    public void EnumerateCells_ReturnsAll()
    {
        var page = MakePage();
        SlottedPage.InsertCell(page, 0, [1, 0, 10]);
        SlottedPage.InsertCell(page, 1, [1, 0, 20]);
        SlottedPage.InsertCell(page, 2, [1, 0, 30]);
        var list = SlottedPage.EnumerateCells(page).ToList();
        Assert.Equal(3, list.Count);
        Assert.Equal(0, list[0].Index);
        Assert.Equal(1, list[1].Index);
        Assert.Equal(2, list[2].Index);
    }

    [Fact]
    public void Validate_HealthyPage_ReturnsNull()
    {
        var page = MakePage();
        SlottedPage.InsertCell(page, 0, [2, 0, 1, 2]);
        SlottedPage.InsertCell(page, 1, [2, 0, 3, 4]);
        var err = SlottedPage.Validate(page, SimpleLen);
        Assert.Null(err);
    }

    [Fact]
    public void ReplaceCell_Works()
    {
        var page = MakePage();
        SlottedPage.InsertCell(page, 0, [2, 0, 1, 2]);
        SlottedPage.InsertCell(page, 1, [2, 0, 3, 4]);
        bool ok = SlottedPage.ReplaceCell(page, 0, [3, 0, 9, 8, 7], SimpleLen);
        Assert.True(ok);
        Assert.Equal(2, SlottedPage.GetCellCount(page));
        Assert.Equal(new byte[] { 3, 0, 9, 8, 7 }, SlottedPage.GetCellSpan(page, 0, SimpleLen).ToArray());
        Assert.Equal(new byte[] { 2, 0, 3, 4 }, SlottedPage.GetCellSpan(page, 1, SimpleLen).ToArray());
    }

    [Fact]
    public void FindCellIndex_UsesCompare()
    {
        var page = MakePage();
        // cells with single-byte payload sorted
        SlottedPage.InsertCell(page, 0, [1, 0, 10]);
        SlottedPage.InsertCell(page, 1, [1, 0, 20]);
        SlottedPage.InsertCell(page, 2, [1, 0, 30]);

        int idx = SlottedPage.FindCellIndex(page, i =>
        {
            var cell = SlottedPage.GetCellSpan(page, i, SimpleLen);
            byte val = cell[2];
            if (val < 20) return -1;
            if (val > 20) return 1;
            return 0;
        });
        Assert.Equal(1, idx);
    }
}
