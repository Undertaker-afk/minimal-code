using System;
using System.IO;
using MiniSql.Core;
using MiniSql.Storage.Format;
using MiniSql.Storage.Pages;
using MiniSql.Storage.Pager;

namespace MiniSql.Storage.Vacuum;

/// <summary>
/// Vacuum/compaction: rebuild the database into a compact form by copying live pages.
/// </summary>
public sealed class VacuumCompactor
{
    /// <summary>
    /// Vacuums the database: copies all used pages to a new stream, rebuilding header.
    /// </summary>
    public static void Vacuum(Pager.Pager source, Stream destination)
    {
        if (destination == null) throw new ArgumentNullException(nameof(destination));
        if (!destination.CanWrite || !destination.CanSeek)
            throw new ArgumentException("Destination must be writable and seekable.", nameof(destination));

        var pageSize = source.PageSize;
        var pageCount = source.PageCount;

        // Create a temporary pager for the destination
        using var destPager = new Pager.Pager(destination, leaveOpen: true, initialPageSize: pageSize);

        // Copy page 1 (header) - we'll update it
        var srcPage1 = source.GetPage(1);
        var destPage1 = destPager.GetPage(1);
        srcPage1.Buffer.CopyTo(destPage1.Buffer);
        destPage1.IsDirty = true;
        destPage1.UpdateChecksum();
        destPager.MarkDirty(destPage1);

        // Copy all pages except header
        for (uint i = 2; i <= pageCount; i++)
        {
            var srcPage = source.GetPage(i);
            var destPage = destPager.AllocatePage(srcPage.Kind);
            srcPage.Buffer.CopyTo(destPage.Buffer);
            destPage.IsDirty = true;
            destPage.UpdateChecksum();
            destPager.MarkDirty(destPage);
        }

        // Reset free list in new file
        destPager.Header.FreelistFirst = 0;
        destPager.Header.WriteInto(destPager.GetPage(1));
        destPager.Flush();
    }
}
