/// <summary>
/// MiniSql.Planner: query planner/optimizer for MiniSql, an embedded SQL database.
/// 
/// Modules (all under MiniSql.Planner namespace):
///   - ExpressionTree: column references, literals, binary/unary operators,
///     function calls, CASE expressions, IN-lists, parameters.
///   - LogicalPlans: Scan, IndexScan, Filter, Project, Join (inner/left/cross),
///     Aggregate, Sort, Limit, Distinct, Union, Values.
///   - PlanBuilder: fluent API for constructing logical plans.
///   - Rules: rule-based rewrites — constant folding, predicate simplification
///     (NULL semantics), predicate pushdown through joins/projections,
///     projection pruning, join reordering by estimated cardinality (up to 6 tables),
///     LIMIT pushdown.
///   - Statistics: row counts, distinct counts, histograms for cost estimation.
///   - CostModel: estimated cost for plan comparison and selection.
///   - IndexSupport: equality/range/prefix of composite indexes, covering indexes.
///   - Explan: EXPLAIN QUERY PLAN rendering as an indented tree.
/// 
/// Design nugget: all types are record/struct where immutability aids reasoning;
/// rules are pure functions taking a plan and returning a new (or same) plan.
/// </summary>
public static class ComponentInfo { }