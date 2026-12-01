using MiniSql.Core;

namespace MiniSql.Wal;

/// <summary>
/// Checkpoint mode semantics, modeled after SQLite WAL checkpoint modes.
/// </summary>
public enum WalCheckpointMode
{
    /// <summary>Copy committed frames into the page store without blocking writers. WAL is retained.</summary>
    Passive = 0,
    /// <summary>Block new writes, checkpoint all committed frames, then truncate WAL to header.</summary>
    Full = 1,
    /// <summary>Like Full, but also restarts the WAL with fresh salts after checkpoint.</summary>
    Restart = 2,
    /// <summary>Like Restart, then truncates the WAL file to zero-length beyond header and signals truncation. Caller may delete file.</summary>
    Truncate = 3,
}

/// <summary>Outcome of a checkpoint operation.</summary>
public sealed class WalCheckpointResult
{
    /// <summary>Creates a result.</summary>
    public WalCheckpointResult(WalCheckpointMode mode, int framesCheckpointed, int pagesWritten, bool walTruncated, bool restarted, long lastFrameIndex)
    {
        Mode = mode;
        FramesCheckpointed = framesCheckpointed;
        PagesWritten = pagesWritten;
        WalTruncated = walTruncated;
        Restarted = restarted;
        LastFrameIndex = lastFrameIndex;
    }

    /// <summary>Requested mode.</summary>
    public WalCheckpointMode Mode { get; }

    /// <summary>Number of WAL frames considered for checkpoint.</summary>
    public int FramesCheckpointed { get; }

    /// <summary>Number of distinct pages written to the page store.</summary>
    public int PagesWritten { get; }

    /// <summary>True when WAL was truncated to header-only.</summary>
    public bool WalTruncated { get; }

    /// <summary>True when WAL header salts were reset.</summary>
    public bool Restarted { get; }

    /// <summary>Last frame index checkpointed (-1 if none).</summary>
    public long LastFrameIndex { get; }
}

/// <summary>
/// Performs checkpointing from a WAL stream into an <see cref="IWalPageStore"/>.
/// </summary>
public sealed class WalCheckpointer
{
    private readonly IClock _clock;

    /// <summary>Creates a checkpointer using <paramref name="clock"/> for salt generation.</summary>
    public WalCheckpointer(IClock? clock = null)
    {
        _clock = clock ?? SystemClock.Instance;
    }

    /// <summary>
    /// Checkpoints committed frames from <paramref name="walStream"/> into <paramref name="pageStore"/>.
    /// The stream must be readable and, for modes that truncate/restart, writable and seekable.
    /// </summary>
    public WalCheckpointResult Checkpoint(Stream walStream, IWalPageStore pageStore, WalCheckpointMode mode, WalIndex? index = null)
    {
        if (walStream == null) throw new ArgumentNullException(nameof(walStream));
        if (pageStore == null) throw new ArgumentNullException(nameof(pageStore));
        if (!walStream.CanRead) throw new ArgumentException("WAL stream must be readable", nameof(walStream));

        // Read valid frames.
        using var reader = new WalReader(walStream, leaveOpen: true);
        WalHeader header;
        try
        {
            header = reader.ReadHeader();
        }
        catch (DbException)
        {
            return new WalCheckpointResult(mode, 0, 0, false, false, -1);
        }

        if (pageStore.PageSize != header.PageSize)
            throw new DbException(DbErrorCode.Mismatch, $"page store page size {pageStore.PageSize} != WAL page size {header.PageSize}");

        var frames = reader.ReadAllValidFrames();

        // Determine committed frontier: last commit frame index.
        long lastCommitFrameIndex = -1;
        for (int i = frames.Count - 1; i >= 0; i--)
        {
            if (frames[i].Frame.IsCommit)
            {
                lastCommitFrameIndex = frames[i].FrameIndex;
                break;
            }
        }

        if (lastCommitFrameIndex < 0)
        {
            // Nothing committed; PASSIVE does nothing. FULL/RESTART/TRUNCATE still may normalize empty WAL.
            return FinalizeEmpty(mode, walStream, header, index);
        }

        // Respect read marks: do not checkpoint past the minimum active read mark frame.
        long maxCheckpointFrame = lastCommitFrameIndex;
        if (index != null)
        {
            long minMark = index.GetMinReadMarkFrame();
            if (minMark != long.MaxValue && minMark < maxCheckpointFrame)
            {
                // Can only checkpoint up to minMark-1 safely? Use conservative: up to minMark.
                // Find latest commit frame <= minMark.
                long safeCommit = -1;
                for (int i = frames.Count - 1; i >= 0; i--)
                {
                    var f = frames[i];
                    if (f.FrameIndex <= minMark && f.Frame.IsCommit) { safeCommit = f.FrameIndex; break; }
                }
                if (safeCommit >= 0) maxCheckpointFrame = safeCommit;
                else maxCheckpointFrame = -1;
            }
        }

        if (maxCheckpointFrame < 0)
            return new WalCheckpointResult(mode, 0, 0, false, false, -1);

        // Build page->latest frame image mapping for committed frames up to maxCheckpointFrame.
        var pageImages = new Dictionary<uint, byte[]>();
        int framesConsidered = 0;
        foreach (var fr in frames)
        {
            if (fr.FrameIndex > maxCheckpointFrame) break;
            framesConsidered++;
            if (fr.Frame.IsCommit) continue;
            if (fr.Frame.PageNumber == 0) continue;
            pageImages[fr.Frame.PageNumber] = fr.Frame.PageImage;
        }

        foreach (var kv in pageImages.OrderBy(k => k.Key))
        {
            pageStore.WritePage(kv.Key, kv.Value);
        }
        if (pageImages.Count > 0)
            pageStore.Sync();

        if (index != null)
        {
            index.RemovePagesCheckpointedThrough(maxCheckpointFrame);
        }

        bool truncated = false;
        bool restarted = false;
        if (mode == WalCheckpointMode.Full || mode == WalCheckpointMode.Restart || mode == WalCheckpointMode.Truncate)
        {
            // For FULL/RESTART/TRUNCATE, only truncate if we checkpointed through the latest commit and no read marks pin.
            bool canTruncate = maxCheckpointFrame >= lastCommitFrameIndex;
            if (index != null) canTruncate = canTruncate && index.GetMinReadMarkFrame() == long.MaxValue;
            if (canTruncate)
            {
                if (mode == WalCheckpointMode.Restart || mode == WalCheckpointMode.Truncate)
                {
                    RestartWal(walStream, header);
                    restarted = true;
                    truncated = true;
                    index?.Reset();
                }
                else
                {
                    TruncateWal(walStream);
                    truncated = true;
                }
            }
        }

        return new WalCheckpointResult(mode, framesConsidered, pageImages.Count, truncated, restarted, maxCheckpointFrame);
    }

    private WalCheckpointResult FinalizeEmpty(WalCheckpointMode mode, Stream walStream, WalHeader header, WalIndex? index)
    {
        bool truncated = false;
        bool restarted = false;
        bool canModify = mode != WalCheckpointMode.Passive && walStream.CanWrite && walStream.CanSeek;
        if (canModify)
        {
            bool noPins = index == null || index.GetMinReadMarkFrame() == long.MaxValue;
            if (noPins)
            {
                if (mode == WalCheckpointMode.Restart || mode == WalCheckpointMode.Truncate)
                {
                    RestartWal(walStream, header);
                    restarted = true;
                    truncated = true;
                    index?.Reset();
                }
                else if (mode == WalCheckpointMode.Full)
                {
                    TruncateWal(walStream);
                    truncated = true;
                }
            }
        }
        return new WalCheckpointResult(mode, 0, 0, truncated, restarted, -1);
    }

    private void RestartWal(Stream walStream, WalHeader header)
    {
        if (!walStream.CanWrite || !walStream.CanSeek)
            throw new DbException(DbErrorCode.ReadOnly, "WAL stream must be writable/seekable to restart");
        uint salt1 = NextSalt();
        uint salt2 = NextSalt();
        if (salt1 == header.Salt1 && salt2 == header.Salt2) salt2 ^= 0xA5A5A5A5u;
        var fresh = header.WithRestart(salt1, salt2);
        walStream.SetLength(WalHeader.Size);
        walStream.Seek(0, SeekOrigin.Begin);
        var bytes = fresh.ToBytes();
        walStream.Write(bytes, 0, bytes.Length);
        walStream.Flush();
    }

    private static void TruncateWal(Stream walStream)
    {
        if (!walStream.CanWrite || !walStream.CanSeek)
            throw new DbException(DbErrorCode.ReadOnly, "WAL stream must be writable/seekable to truncate");
        walStream.SetLength(WalHeader.Size);
        walStream.Seek(WalHeader.Size, SeekOrigin.Begin);
        walStream.Flush();
    }

    private uint NextSalt()
    {
        long t = _clock.NowMillis;
        unchecked
        {
            uint s = (uint)(t ^ (t >> 32));
            // Mix to avoid trivial zero; deterministic for FixedClock.
            s ^= 0x9E3779B9u;
            s *= 0x85EBCA6Bu;
            s ^= s >> 16;
            if (s == 0) s = 0x6C8E9CF5u;
            return s;
        }
    }
}
