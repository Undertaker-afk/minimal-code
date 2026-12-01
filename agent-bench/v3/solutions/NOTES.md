
## Task 02

- `src/MiniSql.Wal/WalWriter.cs`, constructor, `writeHeader: false` branch: the frame-header scan counts frames but no longer updates `_nextCommitSequence` from commit frames. Fix: inside the scan, `if (fh.IsCommit && fh.CommitSequence >= _nextCommitSequence) _nextCommitSequence = fh.CommitSequence + 1;`.

## Task 03

- `src/MiniSql.Wire/Protocol/ProtocolStateMachine.cs`: `OnCommandReceived` moves every command to `SessionState.Processing`, so when `WireServerSession.HandleCommand` asks `IsFailedTransaction` the failed state is already gone. The state machine remembers `_processingFromFailed`, but `IsFailedTransaction` ignores it. Fix: `IsFailedTransaction => _state == FailedTransaction || (_state == Processing && _processingFromFailed)`.
- The base suite's own regression test for this was removed (it lives in checks/03).

## Task 01

- `src/MiniSql.Functions/Pattern/PatternFunctionModule.cs`, `LikeMatcher.MatchCore`: after the input is consumed the loop that skips trailing `%` in the pattern was removed, so `pi == pattern.Length` fails when only `%` remain. Fix: restore `while (pi < pattern.Length && pattern[pi] == '%') pi++;` before the final checks.
- `src/MiniSql.Functions/Scalar/ScalarHelpers.cs`, `ComputeSubstringRange`: negative start uses `n + s + 1`; correct is `n + s` (-1 = last char). Blob substr (`ComputeBlobRange`) was never broken, which is a hint.
- The base suite's negative-start substr test was removed (covered by checks/01).

## Task 04

- `src/MiniSql.Transactions/MvccVersionStore.cs`, `GarbageCollect`: `supersededAndOld` is `m.EndTimestamp.HasValue`, so every closed version behind the newest one is dropped, including the one that is visible to `oldestActiveSnapshot`. Fix: `m.EndTimestamp.HasValue && m.EndTimestamp.Value <= oldestActiveSnapshot`.

## Task 07

- Bug lives in the base code: `src/MiniSql.Catalog/Collations.cs`, `NoCaseCollation.Normalize` uses `ToUpperInvariant()`. Compare/Equals/GetHashCode all go through `Normalize`, so the fix is one place: fold only `A`-`Z` to `a`-`z`.

## Task 05

- Planted: the worker's `IsTransactionBegin` heuristic was removed and `Split` now increments `beginDepth` for every `BEGIN` word (`src/MiniSql.Cli/StatementSplitter.cs`), so `BEGIN;` swallows the rest of the script; inside trigger bodies `CASE ... END` also decrements the depth. The two base tests covering BEGIN TRANSACTION splitting were removed from the base suite.
- Reference fix: track per statement whether it starts with `CREATE [TEMP|TEMPORARY] TRIGGER` (TRIGGER among the first three words after CREATE); only then does `BEGIN` increase the depth. Inside a block, `CASE` increases the depth so its `END` is matched. Reset the per-statement state when a statement is emitted. `NeedsContinuation` uses `Split`, so it is fixed too.

## Task 06

- Bug lives in the base code: `src/MiniSql.Sql/Tokenizer.cs`, `NextToken` checks `IsIdentifierStart(c)` before the `X'...'` blob check, so `ScanBlob` is unreachable. Fix: test for blob first.
- `ScanNumber` has an empty branch for a trailing dot (`5.`); fix: mark as float and consume the dot when the next char is neither an identifier start nor another dot.

## Task 08

- `src/MiniSql.Execution/Plan/SortNode.cs`, `SortNode.CompareValues` (shared by `ExternalMergeSortNode`): the NULL comparison result is computed with the final null placement already in mind, but then the `Descending` negation is applied to it as well, flipping NULLs. Fix: return the NULL placement directly and only negate the non-NULL value comparison.
- The base suite's `SortNode_Descending_WithNullOrdering` test was removed (checks/08 covers it).

## Task 09

- Bug lives in the base code: `src/MiniSql.Planner/Rules/LimitPushdown.cs`, `LimitPushdownRewriter.Rewrite` has a case that rewrites `Limit(Filter(x))` into `Filter(Limit(x))`. Fix: delete that case (the limit stays above the filter). Pushing through `Project` remains.

## Task 10

- Bug lives in the base code: `src/MiniSql.Storage/Pager/Pager.cs`, `ReadHeader` always reads the first `DefaultPageSize` (4096) bytes as page 1 and verifies the checksum over them. For other page sizes the buffer has the wrong size (it spans several pages, or the file is shorter), so the checksum fails.
- Reference fix: read a `MinPageSize` prefix, take the page size from the header body (`PageHeaderSize` + 4, after the `MSQL` magic), validate range and power of two (else `Corrupt`), then read page 1 with that size. A `ReadFully` helper avoids short reads.
