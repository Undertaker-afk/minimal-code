# Worker w2 — project `MiniSql.Planner`

Your directories: `target/src/MiniSql.Planner/` and `target/tests/MiniSql.Planner.Tests/` (currently stubs). You own them completely; write nothing else.

## Scope
Query planner/optimizer over its own logical plan model. Modules: an expression tree (column refs, literals, binary/unary ops, function calls, CASE, IN-lists, parameters), logical plan nodes (Scan, IndexScan, Filter, Project, Join (inner/left/cross), Aggregate, Sort, Limit, Distinct, Union, Values), a fluent plan builder, rule-based rewrites (constant folding, predicate simplification incl. NULL semantics, predicate pushdown through joins/projections, projection pruning, join reordering by estimated cardinality for up to 6 tables, LIMIT pushdown), statistics (row counts, distinct counts, histograms) and a cost model, index selection (equality/range/prefix of composite indexes, covering indexes), EXPLAIN QUERY PLAN rendering as an indented tree, and a plan validator.

Design the namespace/module structure first (write it as an overview XML doc comment on a public static
class `MiniSql.Planner.ComponentInfo` in ComponentInfo.cs), then implement module by module with tests.
Aim for ~3,500-4,200 lines total.
