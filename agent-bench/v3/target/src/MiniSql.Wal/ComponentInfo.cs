namespace MiniSql.Wal;

/// <summary>
/// Component overview for MiniSql.WAL (Write-Ahead Log).
/// 
/// This module provides a durable write-ahead log with crash recovery, modeled after SQLite's WAL mechanism.
/// The design comprises the following components:
/// 
/// - WAL file header: magic number (0x377f0682), file format version (3007000), page size, 
///   salt-1 and salt-2 (for checksum diversity), checksum-initial value, and a cumulative checksum 
///   of the header (excluding the initial 32-byte magic field).
/// 
/// - WAL frame format: each frame begins with a 24-byte frame header containing:
///   • Page number (uint32) — identifies which database page the frame images
///   • Commit sequence number (uint32) — monotonically increasing; the last frame for a given page 
///     may have a commit sequence that marks a transaction commit
///   • Salt-1 and Salt-2 (uint32) — copied from the header; change when the header salts change
///   • Checksum (uint32) — CRC-32 of the frame content (header + page image), using salt-1 as seed
///   • For commit frames: the page number is 0 and the commit sequence number carries the commit marker
/// 
/// - WalWriter: appends frames to the WAL file for a given transaction. Each append adds a frame 
///   header followed by the page image. Frames are written for all pages modified by the transaction. 
///   A commit frame (page number 0) marks the transaction as committed. The writer maintains a 
///   cumulative checksum across all frame checksums.
/// 
/// - WalReader: reads and validates frames from the WAL file. It validates the file header magic, 
///   version, and header checksum. It then reads frames sequentially, verifying each frame's checksum 
///   using the frame header's salt-1. Reading stops at the first invalid or torn frame (checksum mismatch, 
///   insufficient data, or version mismatch). The reader supports read marks and snapshots to track 
///   consistent read points.
/// 
/// - WalIndex: in-memory mapping from page number to the latest valid frame offset for readers. 
///   The index supports read marks (per-reader points that prevent the writer from truncating frames 
///   that a reader still needs) and snapshots (a snapshot of the index at a point in time, used for 
///   consistent checkpointing and recovery).
/// 
/// - Checkpointing: three modes with semantics into a caller-supplied page store interface:
///   • PASSIVE: copies all modified pages from the WAL to the main database without stopping writers.
///   • FULL: blocks new writes, copies all modified pages, then truncates the WAL.
///   • RESTART: similar to FULL but also resets the W file header (salts, checksum) as if starting fresh.
///   • TRUNCATE: removes the WAL file entirely after ensuring all pages have been checkpointed.
/// The checkpoint interface is IDatabasePageStore with methods FetchPage(pageNum) and StorePage(pageNum, byte[]).
/// 
/// - Crash recovery: replays the WAL from the beginning, applying only committed transactions. 
///   For each page, the latest committed frame is applied. Uncommitted transactions' frames are discarded. 
///   The recovery uses the WAL index to efficiently find the latest frame per page and read marks to 
///   respect ongoing readers. After recovery, the database state is consistent as of the last successful 
///   commit.
/// 
/// - Fault-injection streams: test helpers that can deliberately corrupt WAL files by inserting torn 
///   writes (truncated frames), bit flips (random byte modifications), and truncated files. These streams 
///   use a base stream (FileStream or MemoryStream) and overlay fault injection to test reader robustness.
/// 
/// - Rollback-journal alternative mode: a hot-journal detection and rollback mechanism that can use 
///   the WAL infrastructure to roll back a transaction if a journal file is detected during startup. 
///   This provides an alternative to the traditional delete-based rollback journal.
/// 
/// Invariants:
/// • The WAL file starts with a 32-byte header: 4 bytes magic, 4 bytes version, 4 bytes page size, 
///   4 bytes salt-1, 4 bytes salt-2, 4 bytes checksum-initial, 4 bytes cumulative checksum (of header 
///   bytes 31..0, i.e. excluding the magic). All values are little-endian.
/// • Frame checksums use CRC-32 (IEEE 802.3, reflected, poly 0xEDB88320) with seed = salt-1 from the 
///   header. The checksum covers the frame header (24 bytes) followed by the page image (page_size bytes).
/// • The cumulative checksum of the header is stored in the header itself and is updated incrementally 
///   as frames are appended; it is the CRC-32 of all frame checksums, seeded with the header initial checksum.
/// • Commit frames have page_number = 0; the commit_sequence_number on the last frame of a transaction 
///   serves as the commit marker. After a commit frame, no further frames may be appended for that 
///   transaction unless a new transaction begins.
/// • Read marks in the index prevent the writer from truncating frames that a reader has passed; the 
///   writer must respect read marks before truncating.
/// • The WAL index is a concurrent dictionary (or lock-free structure) mapping page number -> latest frame 
///   offset. Snapshots of the index are immutable copies used for consistent checkpointing and recovery.
/// • Checkpoint TRUNCATE mode deletes the WAL file only after all pages have been flushed to the main 
///   database and no read marks are active.
/// • Recovery replays only committed transactions, ensuring readers see a consistent snapshot.
/// </summary>
/// </remarks>
public static class ComponentInfo
{
    /// <summary>The WAL magic number.</summary>
    public const uint WalMagic = 0x377f0682;

    /// <summary>The WAL file format version.</summary>
    public const uint WalFormatVersion = 3007000;

    /// <summary>The size of the WAL file header in bytes.</summary>
    public const int WalHeaderSize = 32;

    /// <summary>The size of a WAL frame header in bytes.</summary>
    public const int WalFrameHeaderSize = 24;

    /// <summary>The offset within a frame header of the page number.</summary>
    public const int FrameOffsetPageNumber = 0;

    /// <summary>The offset within a frame header of the commit sequence number.</summary>
    public const int FrameOffsetCommitSequence = 4;

    /// <summary>The offset within a frame header of salt-1.</summary>
    public const int FrameOffsetSalt1 = 8;

    /// <summary>The offset within a frame header of salt-2.</summary>
    public const int FrameOffsetSalt2 = 12;

    /// <summary>The offset within a frame header of the checksum.</summary>
    public const int FrameOffsetChecksum = 16;

    /// <summary>Offset of page size within the file header.</summary>
    public const int HeaderOffsetPageSize = 8;

    /// <summary>Offset of salt-1 within the file header.</summary>
    public const int HeaderOffsetSalt1 = 12;

    /// <summary>Offset of salt-2 within the file header.</summary>
    public const int HeaderOffsetSalt2 = 16;

    /// <summary>Offset of checksum-initial within the file header.</summary>
    public const int HeaderOffsetChecksumInit = 20;

    /// <summary>Offset of cumulative checksum within the file header.</summary>
    public const int HeaderOffsetCumulativeChecksum = 24;

    /// <summary>Returns the total size of a frame header plus one page image.</summary>
    public static int FrameTotalSize(int pageSize) => WalFrameHeaderSize + pageSize;
}