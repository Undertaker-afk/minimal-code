namespace MiniSql.Catalog;

/// <summary>
/// <para>
/// <b>MiniSql.Catalog</b> owns schema metadata, type-affinity coercion, constraint
/// validation, and catalog persistence for the MiniSql embedded database.
/// </para>
/// <para><b>Module map</b></para>
/// <list type="bullet">
///   <item>
///     <description>
///       <c>Schema</c> — immutable-ish definition records for tables, columns, indexes,
///       views, and triggers, plus constraint descriptors (PRIMARY KEY, AUTOINCREMENT,
///       NOT NULL, UNIQUE, CHECK, DEFAULT, COLLATE, REFERENCES with ON DELETE/UPDATE).
///     </description>
///   </item>
///   <item>
///     <description>
///       <c>Collations</c> — <see cref="Collations.ICollation"/> abstraction, a
///       <see cref="Collations.CollationRegistry"/> and built-in BINARY, NOCASE, RTRIM
///       collations used for equality, ordering, and UNIQUE/PK key comparison.
///     </description>
///   </item>
///   <item>
///     <description>
///       <c>Affinity</c> — <see cref="Affinity.TypeAffinityApplier"/> applies SQLite
///       type-affinity rules on insert/update coercion (numeric text to INTEGER/REAL,
///       integer-valued REAL to INTEGER for INTEGER affinity, etc.).
///     </description>
///   </item>
///   <item>
///     <description>
///       <c>Checks</c> — a small self-contained CHECK predicate evaluator
///       (<see cref="Checks.CheckExpression"/>, <see cref="Checks.CheckEvaluator"/>)
///       used by constraint validation without depending on the SQL parser/planner.
///     </description>
///   </item>
///   <item>
///     <description>
///       <c>Validation</c> — <see cref="Validation.ConstraintChecker"/> enforces NOT NULL,
///       CHECK, UNIQUE/PRIMARY KEY (via in-memory key sets), and FOREIGN KEY checks
///       against in-memory parent-table snapshots.
///     </description>
///   </item>
///   <item>
///     <description>
///       <c>Catalog</c> — <see cref="Catalog.SchemaCatalog"/> provides case-insensitive
///       name lookup, schema cookie/versioning, DDL validation (duplicate names, unknown
///       index columns, multiple primary keys), CREATE/DROP operations, and ALTER TABLE
///       (rename table/column, add/drop column) with dependent index/view updates.
///     </description>
///   </item>
///   <item>
///     <description>
///       <c>Serialization</c> — <see cref="Serialization.SchemaSerializer"/> emits and
///       reads a <c>sqlite_schema</c>-like table of rows and binary payloads encoded with
///       <see cref="MiniSql.Core.ByteWriter"/>.
///     </description>
///   </item>
/// </list>
/// <para>
/// The component is self-contained: it references only <c>MiniSql.Core</c> and defines
/// its own CHECK expression model and in-memory relation snapshots for FK validation.
/// </para>
/// </summary>
public static class ComponentInfo
{
    /// <summary>Human-readable component name.</summary>
    public const string Name = "MiniSql.Catalog";

    /// <summary>Short component description used in diagnostics.</summary>
    public const string Description = "Schema catalog, affinity coercion, constraints, collations, and schema serialization.";
}
