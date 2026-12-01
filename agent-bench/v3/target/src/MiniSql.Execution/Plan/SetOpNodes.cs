using MiniSql.Core;
using MiniSql.Execution.Expressions;

namespace MiniSql.Execution.Plan;

/// <summary>
/// Kind of set operation.
/// </summary>
public enum SetOpKind
{
    /// <summary>UNION ALL.</summary>
    UnionAll,
    /// <summary>UNION (distinct).</summary>
    Union,
    /// <summary>INTERSECT.</summary>
    Intersect,
    /// <summary>EXCEPT.</summary>
    Except,
}

/// <summary>
/// Set-operation node: UNION/UNION ALL/INTERSECT/EXCEPT.
/// </summary>
public sealed class SetOpNode : BinaryPlanNode
{
    private readonly SetOpKind _kind;
    private IEnumerator<Row>? _results;

    /// <summary>Creates a set operation node.</summary>
    public SetOpNode(PlanNode left, PlanNode right, SetOpKind kind)
        : base(left, right)
    {
        _kind = kind;
    }

    /// <summary>Set operation kind.</summary>
    public SetOpKind Kind => _kind;

    /// <inheritdoc />
    public override IReadOnlyList<PlanColumn> OutputColumns => Left.OutputColumns;

    /// <inheritdoc />
    public override void Open(ExecutionContext context)
    {
        Left.Open(context);
        Right.Open(context);
        if (Left.OutputColumns.Count != Right.OutputColumns.Count)
            throw new DbException(DbErrorCode.Error, "Set operation inputs must have the same number of columns.");
        try
        {
            var rows = _kind switch
            {
                SetOpKind.UnionAll => ExecuteUnionAll(context),
                SetOpKind.Union => ExecuteUnion(context),
                SetOpKind.Intersect => ExecuteIntersect(context),
                SetOpKind.Except => ExecuteExcept(context),
                _ => throw new DbException(DbErrorCode.Internal, $"Unknown set op {_kind}."),
            };
            // Materialize now: the iterators read from the inputs, which are closed below.
            _results = rows.ToList().GetEnumerator();
        }
        finally
        {
            // Inputs are consumed fully during Open; close eagerly.
            Right.Close(context);
            Left.Close(context);
        }
    }

    private IEnumerable<Row> ExecuteUnionAll(ExecutionContext context)
    {
        Row? r;
        while ((r = Left.Next(context)) is not null) { context.ThrowIfCancelled(); context.Step(); yield return r; }
        while ((r = Right.Next(context)) is not null) { context.ThrowIfCancelled(); context.Step(); yield return r; }
    }

    private IEnumerable<Row> ExecuteUnion(ExecutionContext context)
    {
        var seen = new HashSet<RowKey>();
        Row? r;
        while ((r = Left.Next(context)) is not null)
        {
            context.ThrowIfCancelled(); context.Step();
            if (seen.Add(new RowKey(r))) yield return r;
        }
        while ((r = Right.Next(context)) is not null)
        {
            context.ThrowIfCancelled(); context.Step();
            if (seen.Add(new RowKey(r))) yield return r;
        }
    }

    private IEnumerable<Row> ExecuteIntersect(ExecutionContext context)
    {
        var rightSet = new HashSet<RowKey>();
        Row? r;
        while ((r = Right.Next(context)) is not null)
        {
            context.ThrowIfCancelled(); context.Step();
            rightSet.Add(new RowKey(r));
        }
        var emitted = new HashSet<RowKey>();
        while ((r = Left.Next(context)) is not null)
        {
            context.ThrowIfCancelled(); context.Step();
            var k = new RowKey(r);
            if (rightSet.Contains(k) && emitted.Add(k)) yield return r;
        }
    }

    private IEnumerable<Row> ExecuteExcept(ExecutionContext context)
    {
        var rightSet = new HashSet<RowKey>();
        Row? r;
        while ((r = Right.Next(context)) is not null)
        {
            context.ThrowIfCancelled(); context.Step();
            rightSet.Add(new RowKey(r));
        }
        var emitted = new HashSet<RowKey>();
        while ((r = Left.Next(context)) is not null)
        {
            context.ThrowIfCancelled(); context.Step();
            var k = new RowKey(r);
            if (!rightSet.Contains(k) && emitted.Add(k)) yield return r;
        }
    }

    /// <inheritdoc />
    public override Row? Next(ExecutionContext context)
    {
        if (_results is null) return null;
        if (!_results.MoveNext()) return null;
        context.CountProducedRow();
        return _results.Current;
    }

    /// <inheritdoc />
    public override void Close(ExecutionContext context)
    {
        _results?.Dispose();
        _results = null;
        // inputs closed in Open, but Close should be idempotent/safe if called again
    }

    private readonly struct RowKey : IEquatable<RowKey>
    {
        private readonly Row _row;
        private readonly int _hash;
        public RowKey(Row row)
        {
            _row = row;
            var hc = new HashCode();
            for (int i = 0; i < row.Count; i++)
            {
                var v = row[i];
                hc.Add(v.Type);
                switch (v.Type)
                {
                    case SqlType.Integer: hc.Add(v.AsInteger); break;
                    case SqlType.Real: hc.Add(v.AsReal); break;
                    case SqlType.Text: hc.Add(v.AsText, StringComparer.Ordinal); break;
                    case SqlType.Blob:
                        var b = v.AsBlob;
                        hc.Add(b.Length);
                        for (int j = 0; j < b.Length; j++) hc.Add(b[j]);
                        break;
                }
            }
            _hash = hc.ToHashCode();
        }

        public bool Equals(RowKey other)
        {
            if (_row.Count != other._row.Count) return false;
            for (int i = 0; i < _row.Count; i++)
            {
                if (ExprCoercion.CompareValues(_row[i], other._row[i]) != 0) return false;
            }
            return true;
        }

        public override bool Equals(object? obj) => obj is RowKey k && Equals(k);
        public override int GetHashCode() => _hash;
    }
}
