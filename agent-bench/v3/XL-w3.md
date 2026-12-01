# Worker w3 — project `MiniSql.Execution`

Your directories: `target/src/MiniSql.Execution/` and `target/tests/MiniSql.Execution.Tests/` (currently stubs). You own them completely; write nothing else.

## Scope
Volcano-style executor over its own physical plan + in-memory tables. Modules: expression evaluator with SQL three-valued logic, type affinity conversions and comparison rules (use Core SqlValue), operators (TableScan, IndexSeek over a sorted in-memory index, Filter, Project, NestedLoopJoin, HashJoin, MergeJoin, Sort with multi-key + NULLS FIRST/LAST + collation, external-merge sort with a spill-size limit kept in memory, HashAggregate and StreamAggregate with COUNT/SUM/AVG/MIN/MAX/TOTAL/GROUP_CONCAT incl. DISTINCT, Limit/Offset, Distinct, Union/Intersect/Except, window functions ROW_NUMBER/RANK/DENSE_RANK/LAG/LEAD/running SUM), a simple in-memory table store with rowids for tests, DML executors (insert/update/delete with RETURNING), an execution context with cancellation and row/step counters, and result materialisation into Core.QueryResult.

Design the namespace/module structure first (write it as an overview XML doc comment on a public static
class `MiniSql.Execution.ComponentInfo` in ComponentInfo.cs), then implement module by module with tests.
Aim for ~3,500-4,200 lines total.
