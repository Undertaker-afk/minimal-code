using MiniSql.Core;

namespace MiniSql.Wal.Tests;

public sealed class WalFaultAndJournalTests
{
    private static byte[] Page(uint size, byte seed)
    {
        var b = new byte[size];
        for (int i = 0; i < b.Length; i++) b[i] = (byte)(seed + i * 3);
        return b;
    }

    [Fact]
    public void FaultInjection_TornWrite_TruncatesStream()
    {
        var inner = new MemoryStream();
        var faulted = new FaultInjectionStream(inner);
        faulted.AddRule(new WalFaultRule(WalFaultKind.TornWrite, triggerOffset: 0, length: 10));

        var data = Enumerable.Range(0, 100).Select(i => (byte)i).ToArray();
        faulted.Write(data, 0, data.Length);

        Assert.Equal(10, inner.Length);
        Assert.True(faulted.FaultTriggered);
    }

    [Fact]
    public void FaultInjection_BitFlip_CorruptsBytes()
    {
        var inner = new MemoryStream();
        var data = new byte[32];
        for (int i = 0; i < data.Length; i++) data[i] = 0xAA;
        var faulted = new FaultInjectionStream(inner);
        faulted.AddRule(new WalFaultRule(WalFaultKind.BitFlip, triggerOffset: 5, length: 2, bitMask: 0x01));

        faulted.Write(data, 0, data.Length);
        var written = inner.ToArray();
        Assert.Equal((byte)(0xAA ^ 0x01), written[5]);
        Assert.Equal((byte)(0xAA ^ 0x01), written[6]);
        Assert.Equal(0xAA, written[4]);
        Assert.Equal(0xAA, written[7]);
    }

    [Fact]
    public void FaultInjection_TruncateFile_SetsLength()
    {
        var inner = new MemoryStream();
        inner.Write(new byte[100], 0, 100);
        inner.Position = 0;
        var faulted = new FaultInjectionStream(inner);
        faulted.AddRule(new WalFaultRule(WalFaultKind.TruncateFile, triggerOffset: 0, length: 16));

        faulted.Write(new byte[10], 0, 10);
        Assert.Equal(16, inner.Length);
    }

    [Fact]
    public void FaultInjection_ReadFailure_ThrowsOnRead()
    {
        var inner = new MemoryStream(new byte[100]);
        var faulted = new FaultInjectionStream(inner);
        faulted.AddRule(new WalFaultRule(WalFaultKind.ReadFailure, triggerOffset: 0));

        Assert.Throws<IOException>(() => faulted.Read(new byte[10], 0, 10));
    }

    [Fact]
    public void FaultInjection_WriteFailure_ThrowsOnWrite()
    {
        var inner = new MemoryStream();
        var faulted = new FaultInjectionStream(inner);
        faulted.AddRule(new WalFaultRule(WalFaultKind.WriteFailure, triggerOffset: 0));

        Assert.Throws<IOException>(() => faulted.Write(new byte[10], 0, 10));
    }

    [Fact]
    public void FaultInjection_OneShot_TriggersOnce()
    {
        var inner = new MemoryStream();
        var faulted = new FaultInjectionStream(inner);
        faulted.AddRule(new WalFaultRule(WalFaultKind.BitFlip, triggerOffset: 0, length: 1, bitMask: 0xFF, oneShot: true));

        faulted.Write(new byte[] { 0x00 }, 0, 1);
        faulted.Write(new byte[] { 0x00 }, 0, 1);
        var bytes = inner.ToArray();
        Assert.Equal(0xFF, bytes[0]);
        Assert.Equal(0x00, bytes[1]);
    }

    [Fact]
    public void FaultInjection_ClearRules_DisablesFaults()
    {
        var inner = new MemoryStream();
        var faulted = new FaultInjectionStream(inner);
        faulted.AddRule(new WalFaultRule(WalFaultKind.TornWrite, triggerOffset: 0, length: 0));
        faulted.ClearRules();
        faulted.Write(new byte[20], 0, 20);
        Assert.Equal(20, inner.Length);
    }

    [Fact]
    public void FaultInjector_Factories_CreateRules()
    {
        var inner = new MemoryStream();
        var f = WalFaultInjector.WithTornWrite(inner, 5);
        f.Write(new byte[20], 0, 20);
        Assert.Equal(5, inner.Length);

        inner = new MemoryStream();
        f = WalFaultInjector.WithBitFlip(inner, 1, 1, 0x0F);
        f.Write(new byte[] { 0xF0, 0xF0, 0xF0 }, 0, 3);
        Assert.Equal(0xFF, inner.ToArray()[1]);

        inner = new MemoryStream(new byte[50]);
        f = WalFaultInjector.WithTruncateFile(inner, 7);
        f.Write(new byte[1], 0, 1);
        Assert.Equal(7, inner.Length);
    }

    [Fact]
    public void TornWrite_DuringWalAppend_ReaderStopsAtLastValid()
    {
        var inner = new MemoryStream();
        var header = WalHeader.Create(64, 1, 2);

        // Write a good committed tx
        using (var writer = new WalWriter(inner, header, leaveOpen: true))
        {
            writer.CommitTransaction(new Dictionary<uint, byte[]> { [1] = Page(64, 1) });
        }

        // Append a second tx through a faulting stream that tears mid-frame
        var faulted = new FaultInjectionStream(inner) { LeaveOpen = true };
        long before = inner.Length;
        faulted.AddRule(new WalFaultRule(WalFaultKind.TornWrite, triggerOffset: 0, length: 10)); // tear after 10 bytes of the new frame (at offset before + 10)
        using (var writer = new WalWriter(faulted, header, writeHeader: false, leaveOpen: true))
        {
            try
            {
                writer.AppendPageFrame(2, Page(64, 2));
                writer.AppendCommitFrame();
            }
            catch
            {
                // torn write may or may not throw depending on implementation
            }
        }

        inner.Position = 0;
        using var reader = new WalReader(inner, leaveOpen: true);
        var frames = reader.ReadAllValidFrames();
        // Only the first commit should be fully readable
        Assert.Equal(2, frames.Count);
        Assert.True(frames[1].Frame.IsCommit);
        Assert.Equal(1u, frames[0].Frame.PageNumber);
    }

    [Fact]
    public void RollbackJournal_WriteRead_RoundTrips()
    {
        using var ms = new MemoryStream();
        uint salt = 0xABC;
        using (var writer = new RollbackJournalWriter(ms, 64, salt, leaveOpen: true))
        {
            writer.AppendPage(1, Page(64, 1));
            writer.AppendPage(5, Page(64, 5));
            writer.FinalizeJournal();
            Assert.Equal(2u, writer.PageCount);
        }

        ms.Position = 0;
        var reader = new RollbackJournalReader();
        var scan = reader.Scan(ms);
        Assert.True(scan.IsHot);
        Assert.True(scan.IsValid);
        Assert.NotNull(scan.Header);
        Assert.Equal(2, scan.Records.Count);
        Assert.Equal(1u, scan.Records[0].PageNumber);
        Assert.Equal(Page(64, 1), scan.Records[0].PageImage);
        Assert.Equal(5u, scan.Records[1].PageNumber);
        Assert.Equal(Page(64, 5), scan.Records[1].PageImage);
    }

    [Fact]
    public void RollbackJournal_Invalidate_MakesNotHot()
    {
        using var ms = new MemoryStream();
        using (var writer = new RollbackJournalWriter(ms, 64, leaveOpen: true))
        {
            writer.AppendPage(1, Page(64, 1));
            writer.Invalidate();
        }
        Assert.Equal(0, ms.Length);
        ms.Position = 0;
        var scan = new RollbackJournalReader().Scan(ms);
        Assert.False(scan.IsHot);
        Assert.True(scan.IsValid);
    }

    [Fact]
    public void RollbackJournal_CorruptChecksum_NotHot()
    {
        using var ms = new MemoryStream();
        using (var writer = new RollbackJournalWriter(ms, 64, leaveOpen: true))
        {
            writer.AppendPage(1, Page(64, 1));
            writer.FinalizeJournal();
        }
        var bytes = ms.ToArray();
        // Corrupt a byte in the page image
        bytes[RollbackJournalFormat.HeaderSize + RollbackJournalFormat.RecordOverhead + 5] ^= 0xFF;
        using var corrupt = new MemoryStream(bytes);
        var scan = new RollbackJournalReader().Scan(corrupt);
        Assert.False(scan.IsHot);
        Assert.False(scan.IsValid);
        Assert.Contains("checksum", scan.InvalidReason!, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void RollbackJournal_TruncatedRecord_NotHot()
    {
        using var ms = new MemoryStream();
        using (var writer = new RollbackJournalWriter(ms, 64, leaveOpen: true))
        {
            writer.AppendPage(1, Page(64, 1));
            writer.FinalizeJournal();
        }
        var bytes = ms.ToArray();
        var torn = new byte[bytes.Length - 3];
        Array.Copy(bytes, torn, torn.Length);
        using var corrupt = new MemoryStream(torn);
        var scan = new RollbackJournalReader().Scan(corrupt);
        Assert.False(scan.IsHot);
        Assert.False(scan.IsValid);
        Assert.Contains("truncated", scan.InvalidReason!, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void RollbackJournalRecovery_HotJournal_RestoresPages()
    {
        using var ms = new MemoryStream();
        using (var writer = new RollbackJournalWriter(ms, 64, leaveOpen: true))
        {
            writer.AppendPage(2, Page(64, 22));
            writer.AppendPage(3, Page(64, 33));
            writer.FinalizeJournal();
        }

        var store = new MemoryWalPageStore(64);
        store.WritePage(2, Page(64, 99));
        store.WritePage(3, Page(64, 99));

        ms.Position = 0;
        var recovery = new RollbackJournalRecovery();
        var result = recovery.Recover(ms, store);

        Assert.True(result.JournalDetected);
        Assert.True(result.WasHot);
        Assert.True(result.RolledBack);
        Assert.Equal(2, result.PagesRestored);
        Assert.Equal(Page(64, 22), store.ReadPage(2));
        Assert.Equal(Page(64, 33), store.ReadPage(3));
    }

    [Fact]
    public void RollbackJournalRecovery_NonHot_NoOp()
    {
        using var ms = new MemoryStream();
        var store = new MemoryWalPageStore(64);
        var result = new RollbackJournalRecovery().Recover(ms, store);
        Assert.False(result.WasHot);
        Assert.False(result.RolledBack);
        Assert.Equal(0, result.PagesRestored);
    }

    [Fact]
    public void RollbackJournalRecovery_PageSizeMismatch_DoesNotRollback()
    {
        using var ms = new MemoryStream();
        using (var writer = new RollbackJournalWriter(ms, 128, leaveOpen: true))
        {
            writer.AppendPage(1, Page(128, 1));
            writer.FinalizeJournal();
        }
        var store = new MemoryWalPageStore(64);
        ms.Position = 0;
        var result = new RollbackJournalRecovery().Recover(ms, store);
        Assert.True(result.WasHot);
        Assert.False(result.RolledBack);
        Assert.Contains("mismatch", result.Reason!, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void RollbackJournalReader_Empty_IsNotHot()
    {
        using var ms = new MemoryStream();
        var scan = new RollbackJournalReader().Scan(ms);
        Assert.False(scan.IsHot);
        Assert.True(scan.IsValid);
        Assert.Null(scan.Header);
    }

    [Fact]
    public void RollbackJournalRecovery_IsHotJournal()
    {
        using var ms = new MemoryStream();
        using (var writer = new RollbackJournalWriter(ms, 64, leaveOpen: true))
        {
            writer.AppendPage(1, Page(64, 1));
            writer.FinalizeJournal();
        }
        ms.Position = 0;
        var recovery = new RollbackJournalRecovery();
        Assert.True(recovery.IsHotJournal(ms));
        ms.SetLength(0);
        ms.Position = 0;
        Assert.False(recovery.IsHotJournal(ms));
    }
}
