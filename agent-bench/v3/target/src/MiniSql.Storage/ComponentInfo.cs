using System;

namespace MiniSql.Storage;

/// <summary>
/// Overview of the MiniSql.Storage module layout (w4).
/// </summary>
/// <remarks>
/// <para>
/// This library provides a pager + B-tree storage engine layered over a caller-supplied <see cref="System.IO.Stream"/> (file or in-memory).
/// </para>
/// <list type="bullet">
/// <item><description><b>Pages</b> (<c>Pages/</c>): fixed page size (default 4096), page header with checksum (CRC32 via <see cref="MiniSql.Core.Crc32"/>), typed page kinds (database header page, interior/table/index pages, overflow pages, freelist trunk/leaf pages). All page buffers are fixed arrays.</description></item>
/// <item><description><b>Database file format</b> (<c>Format/</c>): file header on page 1 (magic, version, page size, page count, freelist head page id, schema cookie, reserved space). <c>DbHeader</c> read/write helpers.</description></item>
/// <item><description><b>Pager</b> (<c>Pager/</c>): <c>Pager</c> owns stream reads/writes, free-list allocation/reuse, page allocation, flush/commit semantics (sync-to-stream on flush), dirty page tracking, and an LRU page cache (<c>PageCache</c>).</description></item>
/// <item><description><b>Slotted pages</b> (<c>Slotted/</c>): variable-length cell storage in table/index leaf/interior pages using a slot directory (offsets to cells from page end region). Cell encoding helpers for rowid tables and index tuples.</description></item>
/// <item><description><b>B+trees</b> (<c>BTree/</c>): table B+tree keyed by 64-bit rowid (<c>TableBTree</c>), index B+tree keyed by serialized <see cref="MiniSql.Core.SqlValue"/> tuples (<c>IndexBTree</c>), with insert/update/delete/point lookup/range scans (forward/backward cursors), page splits, merges/rebalancing, and duplicate handling for indexes.</description></item>
/// <item><description><b>Overflow</b> (<c>Overflow/</c>): overflow chain pages for large records/cell payloads that do not fit in a normal page (<c>OverflowManager</c>).</description></item>
/// <item><description><b>Integrity</b> (<c>Integrity/</c>): <c>IntegrityChecker</c> performing a PRAGMA integrity_check-like walk of all trees and page graph, reporting errors.</description></item>
/// <item><description><b>Vacuum</b> (<c>Vacuum/</c>): <c>VacuumCompactor</c> to rebuild the database into a compact form (copy live pages into a new stream/file layout) and rewrite header.</description></item>
/// <item><description><b>Public API</b> (<c>Api/</c>): <c>StorageEngine</c> facade tying together pager, btrees, and high-level operations.</description></item>
/// </list>
/// <para>
/// Determinism: no randomness without caller-provided seeds; time comes from <see cref="MiniSql.Core.IClock"/> where needed. Only the supplied <see cref="System.IO.Stream"/> is accessed. Threading not used.
/// </para>
/// </remarks>
public static class ComponentInfo
{
    /// <summary>Gets the component version string.</summary>
    public const string Version = "0.1.0-w4";
}
