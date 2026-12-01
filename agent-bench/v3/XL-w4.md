# Worker w4 — project `MiniSql.Storage`

Your directories: `target/src/MiniSql.Storage/` and `target/tests/MiniSql.Storage.Tests/` (currently stubs). You own them completely; write nothing else.

## Scope
Pager + B-tree storage engine. Modules: fixed-size pages (default 4096) with a header and Crc32 checksum, a Pager over a caller-supplied Stream (file or MemoryStream) with an LRU page cache, dirty tracking, flush, free-list page allocation and reuse, a database file header (magic, page size, page count, freelist head, schema cookie), slotted-page cell layout, a table B+tree keyed by 64-bit rowid (insert, update, delete, point lookup, range scan cursor forward/backward, page splits and merges/rebalancing), an index B-tree keyed by serialised SqlValue tuples (ByteWriter) with duplicate handling, overflow pages for large records, an integrity check (PRAGMA integrity_check-like) that walks the trees, and a vacuum/compaction routine.

Design the namespace/module structure first (write it as an overview XML doc comment on a public static
class `MiniSql.Storage.ComponentInfo` in ComponentInfo.cs), then implement module by module with tests.
Aim for ~3,500-4,200 lines total.
