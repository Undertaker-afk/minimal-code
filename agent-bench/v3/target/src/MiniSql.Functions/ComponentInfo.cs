namespace MiniSql.Functions;

/// <summary>
/// Overview of the MiniSql.Functions component.
///
/// <para><b>Purpose</b></para>
/// <para>
/// MiniSql.Functions provides the built-in SQL function library used by query evaluation:
/// a case-insensitive function registry with overload resolution, scalar function
/// implementations, aggregate function implementations, pattern matching (LIKE/GLOB),
/// date/time functions, and formatting helpers. All functions operate on
/// <see cref="MiniSql.Core.SqlValue"/> and report errors via
/// <see cref="MiniSql.Core.DbException"/>.
/// </para>
///
/// <para><b>Namespace / module layout</b></para>
/// <list type="bullet">
///   <item>
///     <term><c>MiniSql.Functions</c> (root)</term>
///     <description>
///       <see cref="FunctionRegistry"/> — central case-insensitive registry for scalar and
///       aggregate functions, with overload resolution by name and argument count (including
///       variadic arity). <see cref="IScalarFunction"/> and <see cref="IAggregateFunction"/>
///       define the invocation contracts; <see cref="FunctionArity"/>, <see cref="FunctionKind"/>,
///       and <see cref="FunctionDescriptor"/> describe registration metadata.
///       <see cref="BuiltinFunctions"/> registers the full built-in set into a registry.
///     </description>
///   </item>
///   <item>
///     <term><c>MiniSql.Functions.Scalar</c></term>
///     <description>
///       Scalar function implementations: numeric (<c>abs</c>, <c>round</c>, <c>random</c>),
///       null/conditional (<c>coalesce</c>, <c>ifnull</c>, <c>nullif</c>, <c>iif</c>),
///       type/encoding (<c>typeof</c>, <c>quote</c>, <c>hex</c>, <c>unhex</c>, <c>zeroblob</c>,
///       <c>char</c>, <c>unicode</c>), and string (<c>length</c>, <c>lower</c>, <c>upper</c>,
///       <c>substr</c>/<c>substring</c>, <c>trim</c>/<c>ltrim</c>/<c>rtrim</c>,
///       <c>replace</c>, <c>instr</c>, <c>printf</c>/<c>format</c>).
///     </description>
///   </item>
///   <item>
///     <term><c>MiniSql.Functions.Pattern</c></term>
///     <description>
///       SQL pattern matching: <c>like</c> with optional ESCAPE and case-insensitive ASCII
///       semantics for ASCII letters, and <c>glob</c> with Unix-style case-sensitive matching.
///       Both expose reusable matchers for direct use by expression evaluation.
///     </description>
///   </item>
///   <item>
///     <term><c>MiniSql.Functions.DateTime</c></term>
///     <description>
///       Date/time scalar functions: <c>date</c>, <c>time</c>, <c>datetime</c>,
///       <c>julianday</c>, <c>unixepoch</c>, <c>strftime</c>. Supports SQLite-style
///       modifiers (<c>+N day/hour/minute/second/month/year</c>, <c>start of ...</c>,
///       <c>weekday N</c>, <c>unixepoch</c>, <c>julianday</c>, <c>auto</c>,
///       <c>localtime</c>/<c>utc</c>, <c>subsec</c>/<c>subsecond</c>) with a caller-supplied
///       UTC offset for localtime handling. <c>now</c>/<c>current_timestamp</c> use the
///       provided <see cref="MiniSql.Core.IClock"/>.
///     </description>
///   </item>
///   <item>
///     <term><c>MiniSql.Functions.Aggregate</c></term>
///     <description>
///       Aggregate function implementations: <c>count</c>, <c>sum</c>, <c>total</c>,
///       <c>avg</c>, <c>min</c>, <c>max</c>, <c>group_concat</c>/<c>string_agg</c>.
///       Aggregates implement <see cref="IAggregateFunction"/> with per-group accumulator
///       instances created via <see cref="IAggregateFunction.CreateAccumulator"/>.
///     </description>
///   </item>
/// </list>
///
/// <para><b>Design notes</b></para>
/// <list type="bullet">
///   <item><description>Deterministic by default; <c>random</c> requires an explicit seeded
///   <see cref="Scalar.IRandomSource"/> supplied through <see cref="FunctionEvaluationContext"/>.</description></item>
///   <item><description>No real time in logic: date/time "now" reads from the injected
///   <see cref="MiniSql.Core.IClock"/>.</description></item>
///   <item><description>Lookup is case-insensitive and supports overloads by arity; variadic
///   functions declare a minimum argument count.</description></item>
///   <item><description>NULL propagation and SQL coercions follow SQLite-like behavior where
///   specified by the assignment.</description></item>
/// </list>
/// </summary>
public static class ComponentInfo
{
    /// <summary>Human-readable component name.</summary>
    public const string Name = "MiniSql.Functions";

    /// <summary>Short component description.</summary>
    public const string Description = "Built-in scalar and aggregate SQL function library with case-insensitive registry, pattern matching, and date/time support.";
}
