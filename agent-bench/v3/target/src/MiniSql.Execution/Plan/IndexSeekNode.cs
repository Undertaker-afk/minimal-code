using MiniSql.Core;
using MiniSql.Execution.Expressions;
using MiniSql.Execution.Tables;

namespace MiniSql.Execution.Plan;

/// <summary>
/// Index seek over a sorted in-memory index. Supports exact lookup or range scan.
/// </summary>
public sealed class IndexSeekNode : PlanNode
{
    private readonly string _tableName;
    private readonly string _indexName;
    private readonly bool _includeRowId;
    private readonly Func<ExecutionContext, IndexKey>? _exactKeyFactory;
    private readonly Func<ExecutionContext, IndexKey>? _lowerFactory;
    private readonly bool _lowerInclusive;
    private readonly Func<ExecutionContext, IndexKey>? _upperFactory;
    private readonly bool _upperInclusive;

    private InMemoryTable? _table;
    private InMemoryIndex? _index;
    private IEnumerator<(IndexKey Key, long RowId)>? _enumerator;
    private IReadOnlyList<PlanColumn>? _outputColumns;

    /// <summary>Creates an exact-match index seek.</summary>
    public IndexSeekNode(string tableName, string indexName, Func<ExecutionContext, IndexKey> exactKeyFactory, bool includeRowId = true)
    {
        _tableName = tableName ?? throw new ArgumentNullException(nameof(tableName));
        _indexName = indexName ?? throw new ArgumentNullException(nameof(indexName));
        _exactKeyFactory = exactKeyFactory ?? throw new ArgumentNullException(nameof(exactKeyFactory));
        _includeRowId = includeRowId;
    }

    /// <summary>Creates a range index seek.</summary>
    public IndexSeekNode(
        string tableName,
        string indexName,
        Func<ExecutionContext, IndexKey>? lowerFactory,
        bool lowerInclusive,
        Func<ExecutionContext, IndexKey>? upperFactory,
        bool upperInclusive,
        bool includeRowId = true)
    {
        _tableName = tableName ?? throw new ArgumentNullException(nameof(tableName));
        _indexName = indexName ?? throw new ArgumentNullException(nameof(indexName));
        _lowerFactory = lowerFactory;
        _lowerInclusive = lowerInclusive;
        _upperFactory = upperFactory;
        _upperInclusive = upperInclusive;
        _includeRowId = includeRowId;
    }

    /// <inheritdoc />
    public override IReadOnlyList<PlanColumn> OutputColumns =>
        _outputColumns ?? throw new InvalidOperationException("IndexSeekNode not opened.");

    /// <inheritdoc />
    public override void Open(ExecutionContext context)
    {
        _table = context.Store.GetTable(_tableName);
        _index = _table.GetIndex(_indexName) ?? throw DbException.NotFound("index", _indexName);
        _outputColumns = TableScanNode.BuildColumns(_table, _includeRowId);

        IEnumerable<(IndexKey Key, long RowId)> seq;
        if (_exactKeyFactory is not null)
        {
            var key = _exactKeyFactory(context);
            var rowIds = _index.Lookup(key);
            seq = rowIds.Select(rid => (key, rid));
        }
        else
        {
            var lower = _lowerFactory?.Invoke(context);
            var upper = _upperFactory?.Invoke(context);
            seq = _index.ScanRange(lower, _lowerInclusive, upper, _upperInclusive);
        }
        _enumerator = seq.GetEnumerator();
    }

    /// <inheritdoc />
    public override Row? Next(ExecutionContext context)
    {
        if (_enumerator is null || _table is null) throw new InvalidOperationException("IndexSeekNode not opened.");
        context.ThrowIfCancelled();
        while (_enumerator.MoveNext())
        {
            context.Step();
            var tr = _table.Get(_enumerator.Current.RowId);
            if (tr is null) continue;
            return TableScanNode.BuildRow(tr, _includeRowId);
        }
        return null;
    }

    /// <inheritdoc />
    public override void Close(ExecutionContext context)
    {
        _enumerator?.Dispose();
        _enumerator = null;
    }
}