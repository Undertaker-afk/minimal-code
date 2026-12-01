# Worker w5 — project `MiniSql.Wal`

Your directories: `target/src/MiniSql.Wal/` and `target/tests/MiniSql.Wal.Tests/` (currently stubs). You own them completely; write nothing else.

## Scope
Write-ahead log and crash recovery. Modules: WAL file format (header with magic/version/page size/salts/checksum, frames = frame header + page image, cumulative checksums), a WalWriter appending frames for a transaction with a commit frame marker, a WalReader that validates frames and stops at the first invalid/torn frame, a wal-index (in-memory map page -> latest frame for readers, with read marks/snapshots), checkpointing (PASSIVE/FULL/RESTART/TRUNCATE semantics into a caller-supplied page store interface you define), crash recovery that replays only committed transactions, fault-injection streams for tests (torn writes, truncated files, bit flips), and a rollback-journal alternative mode (hot journal detection and rollback).

Design the namespace/module structure first (write it as an overview XML doc comment on a public static
class `MiniSql.Wal.ComponentInfo` in ComponentInfo.cs), then implement module by module with tests.
Aim for ~3,500-4,200 lines total.
