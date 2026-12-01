using MiniSql.Core;

namespace MiniSql.Planner.Statistics;

/// <summary>A bucket in a histogram representing a range of values up to an upper bound.</summary>
public sealed class HistogramBucket
{
    /// <summary>The upper bound value (inclusive).</summary>
    public readonly SqlValue UpperBound;
    /// <summary>The count of rows whose values fall within this bucket.</summary>
    public readonly long Count;

    public HistogramBucket(SqlValue upperBound, long count)
    {
        UpperBound = upperBound;
        Count = count;
    }
}

/// <summary>A histogram over a column's value distribution.</summary>
public sealed class Histogram
{
    /// <summary>Buckets covering the value range.</summary>
    public readonly IReadOnlyList<HistogramBucket> Buckets;
    /// <summary>Optional custom selectivity estimator.</summary>
    public readonly Func<double>? CustomSelectivityEstimator;

    public Histogram(IReadOnlyList<HistogramBucket> buckets, Func<double>? customSelectivityEstimator = null)
    {
        Buckets = buckets;
        CustomSelectivityEstimator = customSelectivityEstimator;
    }

    /// <summary>Estimate selectivity (fraction of rows matching a comparison) based on histogram buckets.</summary>
    public double EstimateSelectivityForValue(SqlValue comparisonValue)
    {
        if (Buckets.Count == 0) return 0.5;
        if (comparisonValue.IsNull) return 0.5;

        long matchingRows = 0;
        foreach (var bucket in Buckets)
        {
            var cmp = comparisonValue.CompareTo(bucket.UpperBound);
            if (cmp <= 0)
            {
                matchingRows += bucket.Count;
            }
        }
        var total = Buckets.Sum(b => b.Count);
        if (total == 0) return 0.5;
        return (double)matchingRows / total;
    }
}

/// <summary>Statistics for a table (row counts, column distinct counts, histograms).</summary>
public sealed class TableStats
{
    /// <summary>Table name.</summary>
    public readonly string TableName;
    /// <summary>Estimated total row count.</summary>
    public readonly long RowCount;
    /// <summary>Per-column distinct value counts (null = unknown).</summary>
    public readonly IReadOnlyDictionary<string, long> ColumnDistinctCounts;
    /// <summary>Histograms per column (null = unknown).</summary>
    public readonly IReadOnlyDictionary<string, Histogram> ColumnHistograms;

    public TableStats(string tableName, long rowCount,
        IReadOnlyDictionary<string, long>? columnDistinctCounts = null,
        IReadOnlyDictionary<string, Histogram>? columnHistograms = null)
    {
        TableName = tableName;
        RowCount = rowCount;
        ColumnDistinctCounts = columnDistinctCounts ?? new Dictionary<string, long>();
        ColumnHistograms = columnHistograms ?? new Dictionary<string, Histogram>();
    }
}

/// <summary>Catalog of table statistics used by the cost model.</summary>
public sealed class StatsCatalog
{
    private readonly Dictionary<string, TableStats> _stats = new(StringComparer.OrdinalIgnoreCase);

    public void Add(string tableName, TableStats stats)
    {
        _stats[tableName] = stats;
    }

    public bool ContainsKey(string tableName) => _stats.ContainsKey(tableName);

    public bool TryGet(string tableName, out TableStats? stats)
    {
        return _stats.TryGetValue(tableName, out stats);
    }

    public TableStats? GetStats(string tableName)
    {
        _stats.TryGetValue(tableName, out var s);
        return s;
    }

    public void AddOrUpdate(string tableName, TableStats stats)
    {
        _stats[tableName] = stats;
    }

    public void SetTableStats(string tableName, TableStats stats)
    {
        Add(tableName, stats);
    }

    public IReadOnlyList<string> AllTableNames => _stats.Keys.ToList();

    public int Count => _stats.Count;
}