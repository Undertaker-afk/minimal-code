# agent-bench v3 — "MiniSql" .NET solution: shared rules for all workers

`target/` is a .NET 10 solution (`MiniSql.slnx`) for **MiniSql**, an embedded SQL database in the
spirit of SQLite, written in C#. It is the codebase a token benchmark for coding agents runs against,
so it must be big (~40k lines of C# in total), realistic, coherent and idiomatic — like a real
open-source database engine, not generated filler.

## Layout
- `target/src/MiniSql.Core` — shared primitives (SqlValue, SqlType/affinity, DbException/DbErrorCode,
  Row, IClock/FixedClock, ByteWriter/ByteReader with varints, Crc32, IDatabase/QueryResult).
  **Read-only for workers.** Read all of it first.
- one library per worker under `target/src/MiniSql.<Name>/` with its xUnit test project in
  `target/tests/MiniSql.<Name>.Tests/`. Each library references ONLY `MiniSql.Core` (already set up in the
  .csproj). The libraries are developed independently: where you need a concept owned by another
  component (e.g. an expression tree in the planner), define your own types for it inside your project.

## Hard rules
1. Write ONLY inside your two directories `target/src/MiniSql.<Yours>/` and
   `target/tests/MiniSql.<Yours>.Tests/`. Never edit any other file: not the solution, not
   Directory.Build.props, not MiniSql.Core, not other projects, not this file.
2. No new NuGet packages, no new project references. Do not change your .csproj files.
3. No git commands that change state (no commit, checkout, reset, stash, branch).
4. NEVER delete, move, rename or truncate existing files, and never rewrite a file from scratch to make
   it shorter; only add code or edit in place. Never stub out or comment out code to make errors go away.
5. Code quality: real, coherent engine logic; file-scoped namespaces `MiniSql.<Yours>[.Sub]`; public
   APIs with XML doc comments; files of roughly 150-600 lines; no `unsafe`; no `NotImplementedException`
   placeholders; no giant generated tables or copy-paste; everything reachable from the public API.
   Errors are reported with `DbException` + an appropriate `DbErrorCode`; values are `SqlValue`.
6. Tests: xUnit `[Fact]`/`[Theory]` tests in your test project (keep or extend SmokeTests.cs).
   `dotnet build src/MiniSql.<Yours>` must have 0 errors and 0 warnings, and
   `dotnet test tests/MiniSql.<Yours>.Tests` must be green.
7. Size: your library should end at ~3,500-4,200 lines of C# (src + tests), at least ~2,700 in src.
8. Determinism: no randomness without a caller-provided seed, no real time in logic (take an `IClock`),
   no real network or file system access except where your assignment says so (and then only under a
   path/stream passed in by the caller; tests use `Path.GetTempPath()` with unique subdirectories or
   in-memory streams). Threads only where the assignment asks for it.
9. Build hygiene: always build/test only your own projects (from `target/`):
   `dotnet build src/MiniSql.<Yours> -v q` and `dotnet test tests/MiniSql.<Yours>.Tests -v q`.
   Write files in large chunks (several hundred lines per write) to keep turns low.
