namespace MiniSql.Planner.LogicalPlans;

using MiniSql.Core;
using MiniSql.Planner.ExpressionTree;

/// <summary>Base class for all logical plan nodes.</summary>
public abstract class Plan
{
    /// <summary>The type of this plan node.</summary>
    public PlanType Type { get; }
    protected Plan(PlanType type) { Type = type; }
}

/// <summary>Node types for the logical plan hierarchy.</summary>
public enum PlanType
{
    Scan,
    IndexScan,
    Filter,
    Project,
    Join,
    Aggregate,
    Sort,
    Limit,
    Distinct,
    Union,
    Values,
}

/// <summary>Scan over a table (full table scan).</summary>
public sealed class TableScan : Plan
{
    /// <summary>The table name to scan.</summary>
    public readonly string TableName;
    /// <summary>Optional column list to project; null = all columns.</summary>
    public readonly IReadOnlyList<string>? ColumnNames;
    /// <summary>Optional index name if scanning via index (logical marker).</summary>
    public readonly string? IndexName;

    public TableScan(string tableName, IReadOnlyList<string>? columnNames = null, string? indexName = null)
        : base(PlanType.Scan) { TableName = tableName; ColumnNames = columnNames; IndexName = indexName; }
    public override string ToString() => $"SCAN {TableName}" + (ColumnNames != null ? $" cols=[{string.Join(", ", ColumnNames)}]" : "");
}

/// <summary>Scan over a table using an index with a predicate.</summary>
public sealed class IndexScan : Plan
{
    /// <summary>The table name.</summary>
    public readonly string TableName;
    /// <summary>Index name.</summary>
    public readonly string IndexName;
    /// <summary>The search predicate.</summary>
    public readonly Expr? SearchPredicate;
    /// <summary>Optional column list.</summary>
    public readonly IReadOnlyList<string>? ColumnNames;

    public IndexScan(string tableName, string indexName, Expr? searchPredicate = null,
        IReadOnlyList<string>? columnNames = null)
        : base(PlanType.IndexScan) { TableName = tableName; IndexName = indexName; SearchPredicate = searchPredicate; ColumnNames = columnNames; }
    public override string ToString() => $"INDEX SCAN {IndexName} ON {TableName} PRED={SearchPredicate}";
}

/// <summary>Filter rows based on a predicate expression.</summary>
public sealed class Filter : Plan
{
    /// <summary>The input plan.</summary>
    public readonly Plan Input;
    /// <summary>The filter predicate.</summary>
    public readonly Expr Predicate;

    public Filter(Plan input, Expr predicate)
        : base(PlanType.Filter)
    {
        Input = input ?? throw new ArgumentNullException(nameof(input));
        Predicate = predicate ?? throw new ArgumentNullException(nameof(predicate));
    }
    public override string ToString() => $"FILTER {Predicate}";
}

/// <summary>Project a subset of columns from the input.</summary>
public sealed class Project : Plan
{
    /// <summary>The input plan.</summary>
    public readonly Plan Input;
    /// <summary>Expression per output column; null means pass through from input row.</summary>
    public readonly IReadOnlyList<Expr?> OutputExpressions;

    public Project(Plan input, IReadOnlyList<Expr?> outputExpressions)
        : base(PlanType.Project)
    {
        Input = input ?? throw new ArgumentNullException(nameof(input));
        OutputExpressions = outputExpressions ?? throw new ArgumentNullException(nameof(outputExpressions));
    }
    public override string ToString() => $"PROJECTION [{string.Join(", ", OutputExpressions.Select(e => e?.ToString() ?? "pass"))}]";
}

/// <summary>Join node.</summary>
public sealed class Join : Plan
{
    /// <summary>The input plans (left and right).</summary>
    public readonly Plan[] Inputs;
    /// <summary>Join type.</summary>
    public JoinType JoinType { get; set; }
    /// <summary>The join predicate.</summary>
    public readonly Expr? Predicate;
    /// <summary>Join algorithm: NestedLoops, Hash, Merge.</summary>
    public JoinAlgorithm Algorithm { get; set; }

    public Join(Plan left, Plan right, JoinType joinType, Expr? predicate = null, JoinAlgorithm algorithm = JoinAlgorithm.NestedLoops)
        : base(PlanType.Join)
    {
        Inputs = new[] { left, right };
        JoinType = joinType;
        Predicate = predicate;
        Algorithm = algorithm;
    }

    public Join(IReadOnlyList<Plan> inputs, JoinType joinType, Expr? predicate = null, JoinAlgorithm algorithm = JoinAlgorithm.NestedLoops)
        : base(PlanType.Join)
    {
        Inputs = inputs.ToArray();
        JoinType = joinType;
        Predicate = predicate;
        Algorithm = algorithm;
    }

    public override string ToString()
    {
        var inps = string.Join(", ", Inputs.Select(p => p.ToString()));
        return $"{JoinType} JOIN algorithm={Algorithm} [{inps}] PRED={Predicate}";
    }
}

/// <summary>Join types.</summary>
public enum JoinType
{
    Inner,
    LeftOuter,
    RightOuter,
    FullOuter,
    Cross,
}

/// <summary>Join algorithms.</summary>
public enum JoinAlgorithm
{
    NestedLoops,
    Hash,
    Merge,
}

/// <summary>Aggregate (GROUP BY) node.</summary>
public sealed class Aggregate : Plan
{
    /// <summary>The input plan.</summary>
    public readonly Plan Input;
    /// <summary>Group-by expressions.</summary>
    public readonly IReadOnlyList<Expr?> GroupByExpressions;
    /// <summary>Aggregation expressions (Aggr, Alias).</summary>
    public readonly IReadOnlyList<(Expr Aggr, string Alias)> Aggregates;

    public Aggregate(Plan input, IReadOnlyList<Expr?> groupBy, IReadOnlyList<(Expr Aggr, string Alias)> aggregates)
        : base(PlanType.Aggregate)
    {
        Input = input ?? throw new ArgumentNullException(nameof(input));
        GroupByExpressions = groupBy ?? throw new ArgumentNullException(nameof(groupBy));
        Aggregates = aggregates ?? throw new ArgumentNullException(nameof(aggregates));
    }
    public override string ToString() => $"AGGREGATE GROUP BY [{string.Join(", ", GroupByExpressions)}] AGG[{string.Join(", ", Aggregates.Select(a => a.Aggr.ToString()))}]";
}

/// <summary>Sort node with ordering expressions.</summary>
public sealed class Sort : Plan
{
    /// <summary>The input plan.</summary>
    public readonly Plan Input;
    /// <summary>Order-by expressions (expression, descending flag).</summary>
    public readonly IReadOnlyList<(Expr Expr, bool Descending)> OrderByExpressions;

    public Sort(Plan input, IReadOnlyList<(Expr Expr, bool Descending)> orderBy)
        : base(PlanType.Sort)
    {
        Input = input ?? throw new ArgumentNullException(nameof(input));
        OrderByExpressions = orderBy ?? throw new ArgumentNullException(nameof(orderBy));
    }
    public override string ToString() => $"SORT BY [{string.Join(", ", OrderByExpressions.Select(o => $"{o.Expr} {(o.Descending ? "DESC" : "ASC")}"))}]";
}

/// <summary>Limit node (LIMIT / TOP clause).</summary>
public sealed class Limit : Plan
{
    /// <summary>The input plan.</summary>
    public readonly Plan Input;
    /// <summary>Maximum rows to return.</summary>
    public readonly long? RowCount;
    /// <summary>Optional offset.</summary>
    public readonly long? Offset;

    public Limit(Plan input, long? rowCount, long? offset = null)
        : base(PlanType.Limit)
    {
        Input = input ?? throw new ArgumentNullException(nameof(input));
        RowCount = rowCount;
        Offset = offset;
    }
    public override string ToString() => RowCount.HasValue
        ? Offset.HasValue ? $"LIMIT {RowCount} OFFSET {Offset}" : $"LIMIT {RowCount}"
        : $"OFFSET {Offset}";
}

/// <summary>Distinct node (SELECT DISTINCT).</summary>
public sealed class Distinct : Plan
{
    /// <summary>The input plan.</summary>
    public readonly Plan Input;
    /// <summary>Distinct expressions (null or empty = all columns).</summary>
    public readonly IReadOnlyList<Expr>? DistinctExpressions;

    public Distinct(Plan input, IReadOnlyList<Expr>? distinctExpressions = null)
        : base(PlanType.Distinct)
    {
        Input = input ?? throw new ArgumentNullException(nameof(input));
        DistinctExpressions = distinctExpressions;
    }
    public override string ToString() => DistinctExpressions != null && DistinctExpressions.Count > 0
        ? $"DISTINCT [{string.Join(", ", DistinctExpressions)}]"
        : "DISTINCT";
}

/// <summary>UNION node.</summary>
public sealed class Union : Plan
{
    /// <summary>The left input plan.</summary>
    public readonly Plan Left;
    /// <summary>The right input plan.</summary>
    public readonly Plan Right;
    /// <summary>UNION ALL if true.</summary>
    public readonly bool All;

    public Union(Plan left, Plan right, bool all = false)
        : base(PlanType.Union)
    {
        Left = left ?? throw new ArgumentNullException(nameof(left));
        Right = right ?? throw new ArgumentNullException(nameof(right));
        All = all;
    }
    public override string ToString() => All ? "UNION ALL" : "UNION";
}

/// <summary>VALUES node (literal row source).</summary>
public sealed class Values : Plan
{
    /// <summary>Row values.</summary>
    public readonly IReadOnlyList<Row> Rows;

    public Values(IReadOnlyList<Row> rows)
        : base(PlanType.Values)
    {
        Rows = rows ?? throw new ArgumentNullException(nameof(rows));
    }
    public override string ToString() => $"VALUES [{Rows.Count} rows]";
}
