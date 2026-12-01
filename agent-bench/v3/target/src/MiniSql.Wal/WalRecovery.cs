using MiniSql.Core;

namespace MiniSql.Wal;

/// <summary>
/// Result of WAL crash recovery.
/// </summary>
public sealed class WalRecoveryResult
{
    /// <summary>Creates a recovery result.</summary>
    public WalRecoveryResult(int totalFramesScanned, int committedTransactions, int uncommittedFramesDiscarded, int pagesApplied, long lastCommitFrameIndex, uint lastCommitSequence)
    {
        TotalFramesScanned = totalFramesScanned;
        CommittedTransactions = committedTransactions;
        UncommittedFramesDiscarded = uncommittedFramesDiscarded;
        PagesApplied = pagesApplied;
        LastCommitFrameIndex = lastCommitFrameIndex;
        LastCommitSequence = lastCommitSequence;
    }

    /// <summary>Total valid frames scanned.</summary>
    public int TotalFramesScanned { get; }

    /// <summary>Number of committed transactions found.</summary>
    public int CommittedTransactions { get; }

    /// <summary>Number of frames belonging to uncommitted transactions discarded.</summary>
    public int UncommittedFramesDiscarded { get; }

    /// <summary>Number of distinct pages applied to the page store.</summary>
    public int PagesApplied { get; }

    /// <summary>Frame index of the last commit frame (-1 if none).</summary>
    public long LastCommitFrameIndex { get; }

    /// <summary>Last commit sequence number.</summary>
    public uint LastCommitSequence { get; }
}

/// <summary>
/// Performs WAL crash recovery: replays only committed transactions into the page store.
/// </summary>
public sealed class WalRecovery
{
    /// <summary>
    /// Recovers database pages by replaying committed frames from <paramref name="walStream"/>.
    /// Frames belonging to uncommitted transactions are discarded. Stops at first invalid/torn frame.
    /// </summary>
    public WalRecoveryResult Recover(Stream walStream, IWalPageStore pageStore, WalIndex? index = null)
    {
        if (walStream == null) throw new ArgumentNullException(nameof(walStream));
        if (pageStore == null) throw new ArgumentNullException(nameof(pageStore));
        if (!walStream.CanRead) throw new ArgumentException("WAL stream must be readable", nameof(walStream));

        using var reader = new WalReader(walStream, leaveOpen: true);
        WalHeader header;
        try
        {
            header = reader.ReadHeader();
        }
        catch (DbException)
        {
            return new WalRecoveryResult(0, 0, 0, 0, -1, 0);
        }

        if (pageStore.PageSize != header.PageSize)
            throw new DbException(DbErrorCode.Mismatch, $"page store page size {pageStore.PageSize} != WAL page size {header.PageSize}");

        var frames = reader.ReadAllValidFrames();
        if (frames.Count == 0)
            return new WalRecoveryResult(0, 0, 0, 0, -1, 0);

        // Group frames into transactions. A transaction is a sequence of page frames followed by a commit frame.
        // Any frames after the last commit frame are uncommitted.
        var committedPageImages = new Dictionary<uint, byte[]>();
        var pendingPageImages = new Dictionary<uint, byte[]>();
        int committedTx = 0;
        int uncommittedDiscarded = 0;
        long lastCommitFrameIndex = -1;
        uint lastCommitSeq = 0;

        foreach (var fr in frames)
        {
            var f = fr.Frame;
            if (f.IsCommit)
            {
                // Commit pending pages.
                foreach (var kv in pendingPageImages)
                    committedPageImages[kv.Key] = kv.Value;
                pendingPageImages.Clear();
                committedTx++;
                lastCommitFrameIndex = fr.FrameIndex;
                if (f.CommitSequence > lastCommitSeq) lastCommitSeq = f.CommitSequence;
                index?.RecordCommit(fr.FrameIndex, f.CommitSequence);
            }
            else if (f.PageNumber != 0)
            {
                pendingPageImages[f.PageNumber] = f.PageImage;
                index?.RecordPage(f.PageNumber, fr.FrameIndex);
            }
            else
            {
                // PageNumber 0 but not a valid commit marker - treat as uncommitted noise; ignore.
                uncommittedDiscarded++;
            }
        }

        uncommittedDiscarded += pendingPageImages.Count;
        pendingPageImages.Clear();

        // Apply committed pages in page-number order for determinism.
        foreach (var kv in committedPageImages.OrderBy(k => k.Key))
        {
            pageStore.WritePage(kv.Key, kv.Value);
        }
        if (committedPageImages.Count > 0)
            pageStore.Sync();

        return new WalRecoveryResult(frames.Count, committedTx, uncommittedDiscarded, committedPageImages.Count, lastCommitFrameIndex, lastCommitSeq);
    }

    /// <summary>
    /// Reads a WAL and populates <paramref name="index"/> with committed page->frame mappings, without writing to the page store.
    /// Useful for opening an existing WAL.
    /// </summary>
    public WalRecoveryResult ScanOnly(Stream walStream, WalIndex index)
    {
        if (walStream == null) throw new ArgumentNullException(nameof(walStream));
        if (index == null) throw new ArgumentNullException(nameof(index));

        using var reader = new WalReader(walStream, leaveOpen: true);
        WalHeader header;
        try
        {
            header = reader.ReadHeader();
        }
        catch (DbException)
        {
            return new WalRecoveryResult(0, 0, 0, 0, -1, 0);
        }

        var frames = reader.ReadAllValidFrames();
        var pending = new List<(uint Page, long FrameIndex)>();
        int committedTx = 0;
        int uncommitted = 0;
        long lastCommitFrameIndex = -1;
        uint lastCommitSeq = 0;
        var committedPages = new HashSet<uint>();

        foreach (var fr in frames)
        {
            var f = fr.Frame;
            if (f.IsCommit)
            {
                foreach (var p in pending)
                {
                    index.RecordPage(p.Page, p.FrameIndex);
                    committedPages.Add(p.Page);
                }
                pending.Clear();
                index.RecordCommit(fr.FrameIndex, f.CommitSequence);
                committedTx++;
                lastCommitFrameIndex = fr.FrameIndex;
                if (f.CommitSequence > lastCommitSeq) lastCommitSeq = f.CommitSequence;
            }
            else if (f.PageNumber != 0)
            {
                pending.Add((f.PageNumber, fr.FrameIndex));
            }
        }
        uncommitted = pending.Count;

        return new WalRecoveryResult(frames.Count, committedTx, uncommitted, committedPages.Count, lastCommitFrameIndex, lastCommitSeq);
    }
}
