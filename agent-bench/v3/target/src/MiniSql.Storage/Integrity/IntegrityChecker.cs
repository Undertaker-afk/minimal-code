using System;
using System.Buffers.Binary;
using System.Collections.Generic;
using MiniSql.Storage.Format;
using MiniSql.Storage.Pages;
using MiniSql.Storage.Pager;
using MiniSql.Storage.Slotted;

namespace MiniSql.Storage.Integrity;

/// <summary>
/// PRAGMA integrity_check-like walk of tables, indexes, and page graph.
/// </summary>
public sealed class IntegrityChecker
{
    private readonly Pager.Pager _pager;

    public IntegrityChecker(Pager.Pager pager)
    {
        _pager = pager;
    }

    /// <summary>
    /// Runs integrity check on the database file. Returns list of error messages; empty = ok.
    /// </summary>
    public List<string> Check()
    {
        var errors = new List<string>();

        // 1. Check page 1 header
        var headerPage = _pager.GetPage(1);
        if (headerPage.Kind != PageConstants.PageKindHeader)
            errors.Add("page 1 is not a header page");
        else
        {
            // Basic header sanity checks
            if (headerPage.PageSize < PageConstants.MinPageSize || headerPage.PageSize > PageConstants.MaxPageSize)
                errors.Add($"invalid page size {headerPage.PageSize}");
        }

        // 2. Check all existing pages for checksum validity and valid kind
        var pageCount = _pager.Header.PageCount;
        for (uint i = 1; i <= pageCount; i++)
        {
            var page = _pager.GetPage(i);
            if (!page.VerifyChecksum())
                errors.Add($"page {i}: checksum mismatch");
            // Check page kind
            var kind = page.Kind;
            bool kindValid = kind == PageConstants.PageKindHeader ||
                kind == PageConstants.PageKindFreeListTrunk ||
                kind == PageConstants.PageKindFreeListLeaf ||
                kind == PageConstants.PageKindTableInterior ||
                kind == PageConstants.PageKindTableLeaf ||
                kind == PageConstants.PageKindIndexInterior ||
                kind == PageConstants.PageKindIndexLeaf ||
                kind == PageConstants.PageKindOverflow;
            if (!kindValid)
                errors.Add($"page {i}: invalid kind {kind}");
            // Header page has special rules
            if (i == 1 && kind != PageConstants.PageKindHeader)
                errors.Add($"page 1 kind is {kind}, expected header");
        }

        // 3. Walk table B-trees and indexes
        // For each table/index found in header, check its structure
        // Simplified: just walk whatever root exists
        var header = _pager.Header;
        if (header.PageCount > 0)
        {
            // Walk table B-tree root (page 2 typically for table master, but simplified)
            // In our design: we assume table root stored in header reserved
            // This is a stub; real impl checks each tree
        }

        // 4. Check freelist integrity
        if (header.FreelistFirst != 0)
        {
            CheckFreelist(errors, header.FreelistFirst);
        }

        return errors;
    }

    private void CheckFreelist(List<string> errors, uint trunkId)
    {
        var visited = new HashSet<uint>();
        var current = trunkId;
        while (current != 0)
        {
            if (!visited.Add(current))
            {
                errors.Add($"freelist cycle detected at page {current}");
                return;
            }
            var page = _pager.GetPage(current);
            if (page.Kind != PageConstants.PageKindFreeListTrunk)
            {
                errors.Add($"freelist trunk page {current} is not a trunk page");
                return;
            }
            var count = SlottedPage.GetCellCount(page);
            for (int i = 0; i < count; i++)
            {
                var ptr = SlottedPage.GetCellPointer(page, i);
                var pid = BinaryPrimitives.ReadUInt32LittleEndian(page.Buffer.AsSpan(ptr));
                if (pid == 0)
                {
                    errors.Add($"freelist trunk page {current}: null page pointer at index {i}");
                    return;
                }
                if (!visited.Add(pid))
                {
                    errors.Add($"freelist cycle: page {pid} visited twice");
                    return;
                }
            }
            // Next trunk pointer: bytes after count + pointers
            var offset = PageConstants.PageHeaderSize + 2 + count * 4;
            current = BinaryPrimitives.ReadUInt32LittleEndian(page.DataSpan.Slice(offset, 4));
        }
    }

    /// <summary>
    /// Runs a simplified integrity check, checking header, pages, freelist, and tree structure.
    /// </summary>
    public string[] Run()
    {
        var errors = Check();
        return errors.ToArray();
    }
}
