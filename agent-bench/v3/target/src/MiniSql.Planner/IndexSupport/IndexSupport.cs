using MiniSql.Core;
using MiniSql.Planner.ExpressionTree;
using MiniSql.Planner.Statistics;

namespace MiniSql.Planner.IndexSupport;

/// <summary>Describes a simple index definition for selection decisions.</summary>
public sealed class IndexDefinition
{
    public readonly string Name;
    public readonly string TableName;
    public readonly IReadOnlyList<string> Columns;
    public readonly bool IsUnique;
    public readonly bool IsCovering;

    public IndexDefinition(string name, string tableName, IReadOnlyList<string> columns, bool isUnique = false, bool isCovering = false)
    {
        Name = name;
        TableName = tableName;
        Columns = columns;
        IsUnique = isUnique;
        IsCovering = isCovering;
    }
}

/// <summary>Result of index selection for a given table and predicates.</summary>
public sealed class IndexSelectionResult
{
    public readonly IndexDefinition? Index;
    public readonly Expr? SearchPredicate;
    public readonly long EstimatedRows;
    public readonly bool IsCovering;

    public IndexSelectionResult(IndexDefinition? index, Expr? searchPredicate, long estimatedRows, bool isCovering)
    {
        Index = index;
        SearchPredicate = searchPredicate;
        EstimatedRows = estimatedRows;
        IsCovering = isCovering;
    }
}

/// <summary>Simple index selection heuristics.</summary>
public sealed class IndexSelector
{
    private readonly StatsCatalog? _stats;
    public IndexSelector(StatsCatalog? stats = null) { _stats = stats; }

    /// <summary>Select best index for a table given predicate. Returns non-null result (Index may be null).</summary>
    public IndexSelectionResult SelectIndex(string tableName, IReadOnlyList<IndexDefinition> indexes, Expr? predicate)
    {
        if (predicate == null || indexes == null || indexes.Count == 0)
            return new IndexSelectionResult(null, null, 0, false);

        var tableIndexes = indexes.Where(i => string.Equals(i.TableName, tableName, StringComparison.OrdinalIgnoreCase)).ToList();
        if (tableIndexes.Count == 0)
            return new IndexSelectionResult(null, null, 0, false);

        var preds = FlattenAnd(predicate);
        IndexDefinition? bestIndex = null;
        var bestScore = int.MinValue;

        foreach (var idx in tableIndexes)
        {
            var matchCount = 0;
            foreach (var p in preds)
            {
                if (p is BinaryExpr be && IsComparison(be.Op))
                {
                    string? colName = null;
                    if (be.Left is ColumnExpr ce) colName = ce.Column.ColumnName;
                    else if (be.Right is ColumnExpr ce2) colName = ce2.Column.ColumnName;
                    if (colName != null && idx.Columns.Any(c => string.Equals(c, colName, StringComparison.OrdinalIgnoreCase)))
                        matchCount++;
                }
            }
            if (matchCount > 0)
            {
                var score = matchCount * 10 + idx.Columns.Count;
                if (idx.IsUnique) score += 5;
                if (score > bestScore)
                {
                    bestScore = score;
                    bestIndex = idx;
                }
            }
        }

        if (bestIndex == null)
            return new IndexSelectionResult(null, null, 0, false);

        long estRows = 1000;
        if (_stats != null)
        {
            var ts = _stats.GetStats(tableName);
            if (ts != null) estRows = Math.Max(1, ts.RowCount / 10);
        }
        return new IndexSelectionResult(bestIndex, predicate, estRows, bestIndex.IsCovering);
    }

    private static bool IsComparison(BinaryOp op) =>
        op is BinaryOp.Equal or BinaryOp.NotEqual or BinaryOp.Less or BinaryOp.LessOrEqual
            or BinaryOp.Greater or BinaryOp.GreaterOrEqual or BinaryOp.Like or BinaryOp.Glob;

    private static List<Expr> FlattenAnd(Expr expr)
    {
        var result = new List<Expr>();
        if (expr is BinaryExpr be && be.Op == BinaryOp.And)
        {
            result.AddRange(FlattenAnd(be.Left));
            result.AddRange(FlattenAnd(be.Right));
        }
        else result.Add(expr);
        return result;
    }
}
