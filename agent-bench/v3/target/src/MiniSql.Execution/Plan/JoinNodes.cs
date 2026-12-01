using MiniSql.Core;
using MiniSql.Execution.Expressions;

namespace MiniSql.Execution.Plan;

/// <summary>Join type.</summary>
public enum JoinType
{
    /// <summary>Inner join.</summary>
    Inner,
    /// <summary>Left outer join.</summary>
    Left,
    /// <summary>Cross join (no predicate).</summary>
    Cross,
}

/// <summary>
/// Nested loop join. Supports inner, left, cross.
/// </summary>
public sealed class NestedLoopJoinNode : BinaryPlanNode
{
    private readonly JoinType _joinType;
    private readonly Expr? _predicate;
    private Row? _leftRow;
    private bool _leftMatched;
    private bool _leftExhausted;
    private bool _rightOpened;
    private IReadOnlyList<string>? _leftCols;
    private IReadOnlyList<string>? _rightCols;
    private IReadOnlyList<string>? _combinedCols;

    /// <summary>Creates a nested loop join.</summary>
    public NestedLoopJoinNode(PlanNode left, PlanNode right, JoinType joinType, Expr? predicate)
        : base(left, right)
    {
        _joinType = joinType;
        _predicate = predicate;
        if (joinType != JoinType.Cross && predicate is null && joinType != JoinType.Inner)
        {
            // left join without predicate is unusual but allow as cross-left
        }
    }

    /// <summary>Join type.</summary>
    public JoinType JoinType => _joinType;
    /// <summary>Join predicate.</summary>
    public Expr? Predicate => _predicate;

    /// <inheritdoc />
    public override IReadOnlyList<PlanColumn> OutputColumns { get => _outputColumns ??= BuildOutputColumns(); }
    private IReadOnlyList<PlanColumn>? _outputColumns;

    private IReadOnlyList<PlanColumn> BuildOutputColumns()
    {
        var cols = new List<PlanColumn>(Left.OutputColumns.Count + Right.OutputColumns.Count);
        cols.AddRange(Left.OutputColumns);
        cols.AddRange(Right.OutputColumns);
        return cols;
    }

    /// <inheritdoc />
    public override void Open(ExecutionContext context)
    {
        Left.Open(context);
        Right.Open(context);
        _rightOpened = true;
        _leftCols = ColumnNames(Left.OutputColumns);
        _rightCols = ColumnNames(Right.OutputColumns);
        var combined = new string[_leftCols.Count + _rightCols.Count];
        for (int i = 0; i < _leftCols.Count; i++) combined[i] = _leftCols[i];
        for (int i = 0; i < _rightCols.Count; i++) combined[_leftCols.Count + i] = _rightCols[i];
        _combinedCols = combined;
        _leftRow = null;
        _leftMatched = false;
        _leftExhausted = false;
    }

    /// <inheritdoc />
    public override Row? Next(ExecutionContext context)
    {
        while (true)
        {
            context.ThrowIfCancelled();
            context.Step();

            if (_leftExhausted) return null;
            if (_leftRow is null)
            {
                _leftRow = Left.Next(context);
                if (_leftRow is null)
                {
                    _leftExhausted = true;
                    return null;
                }
                _leftMatched = false;
                ResetRight(context);
            }

            var rightRow = Right.Next(context);
            if (rightRow is null)
            {
                if (_joinType == JoinType.Left && !_leftMatched)
                {
                    var nullRight = NullRow(Right.OutputColumns.Count);
                    var outRow = Combine(_leftRow, nullRight);
                    _leftRow = null;
                    context.CountProducedRow();
                    return outRow;
                }
                _leftRow = null;
                continue;
            }

            var combined = Combine(_leftRow, rightRow);
            if (Matches(combined, context))
            {
                _leftMatched = true;
                context.CountProducedRow();
                return combined;
            }
        }
    }

    private bool Matches(Row combined, ExecutionContext context)
    {
        if (_joinType == JoinType.Cross) return true;
        if (_predicate is null) return true;
        var ctx = context.CreateExprContext(combined, _combinedCols!);
        return _predicate.Evaluate(ctx).AsTruth == true;
    }

    private void ResetRight(ExecutionContext context)
    {
        if (_rightOpened)
        {
            Right.Reset(context);
        }
        else
        {
            Right.Open(context);
            _rightOpened = true;
        }
    }

    /// <inheritdoc />
    public override void Close(ExecutionContext context)
    {
        _leftRow = null;
        _leftMatched = false;
        _leftExhausted = false;
        _leftCols = null;
        _rightCols = null;
        _combinedCols = null;
        if (_rightOpened)
        {
            Right.Close(context);
            _rightOpened = false;
        }
        Left.Close(context);
    }

    internal static Row NullRow(int count)
    {
        var vals = new SqlValue[count];
        for (int i = 0; i < count; i++) vals[i] = SqlValue.Null;
        return new Row(vals);
    }

    internal static Row Combine(Row left, Row right)
    {
        var vals = new SqlValue[left.Count + right.Count];
        for (int i = 0; i < left.Count; i++) vals[i] = left[i];
        for (int i = 0; i < right.Count; i++) vals[left.Count + i] = right[i];
        return new Row(vals);
    }
}

/// <summary>
/// Hash join node. Builds a hash table on the right input and probes with left.
/// Supports INNER and LEFT joins with equality keys.
/// </summary>
public sealed class HashJoinNode : BinaryPlanNode
{
    private readonly JoinType _joinType;
    private readonly IReadOnlyList<Expr> _leftKeys;
    private readonly IReadOnlyList<Expr> _rightKeys;
    private readonly Expr? _residualPredicate;
    private Dictionary<HashJoinKey, List<Row>>? _hashTable;
    private Row? _currentLeft;
    private List<Row>? _matches;
    private int _matchIndex;
    private bool _currentLeftMatched;
    private bool _leftExhausted;
    private IReadOnlyList<string>? _leftCols;
    private IReadOnlyList<string>? _rightCols;
    private IReadOnlyList<string>? _combinedCols;
    private IReadOnlyList<PlanColumn>? _outputColumns;

    /// <summary>Creates a hash join node.</summary>
    public HashJoinNode(PlanNode left, PlanNode right, JoinType joinType, IReadOnlyList<Expr> leftKeys, IReadOnlyList<Expr> rightKeys, Expr? residualPredicate = null)
        : base(left, right)
    {
        _joinType = joinType;
        _leftKeys = leftKeys ?? throw new ArgumentNullException(nameof(leftKeys));
        _rightKeys = rightKeys ?? throw new ArgumentNullException(nameof(rightKeys));
        if (_leftKeys.Count == 0 || _leftKeys.Count != _rightKeys.Count)
            throw new ArgumentException("Hash join requires equal non-empty key lists.");
        _residualPredicate = residualPredicate;
    }

    /// <summary>Join type.</summary>
    public JoinType JoinType => _joinType;

    /// <inheritdoc />
    public override IReadOnlyList<PlanColumn> OutputColumns => _outputColumns ??= BuildOutput();
    private IReadOnlyList<PlanColumn> BuildOutput()
    {
        var cols = new List<PlanColumn>(Left.OutputColumns.Count + Right.OutputColumns.Count);
        cols.AddRange(Left.OutputColumns);
        cols.AddRange(Right.OutputColumns);
        return cols;
    }

    /// <inheritdoc />
    public override void Open(ExecutionContext context)
    {
        Left.Open(context);
        Right.Open(context);
        _leftCols = ColumnNames(Left.OutputColumns);
        _rightCols = ColumnNames(Right.OutputColumns);
        var combined = new string[_leftCols.Count + _rightCols.Count];
        for (int i = 0; i < _leftCols.Count; i++) combined[i] = _leftCols[i];
        for (int i = 0; i < _rightCols.Count; i++) combined[_leftCols.Count + i] = _rightCols[i];
        _combinedCols = combined;

        _hashTable = new Dictionary<HashJoinKey, List<Row>>();
        Row? r;
        while ((r = Right.Next(context)) is not null)
        {
            context.ThrowIfCancelled();
            context.Step();
            var key = BuildKey(r, _rightCols, _rightKeys, context);
            if (key.HasNull) continue; // SQL equality: NULL never matches
            if (!_hashTable.TryGetValue(key, out var bucket))
            {
                bucket = new List<Row>();
                _hashTable[key] = bucket;
            }
            bucket.Add(r);
        }

        _currentLeft = null;
        _matches = null;
        _matchIndex = 0;
        _currentLeftMatched = false;
        _leftExhausted = false;
    }

    /// <inheritdoc />
    public override Row? Next(ExecutionContext context)
    {
        if (_hashTable is null) return null;

        while (true)
        {
            context.ThrowIfCancelled();
            context.Step();

            if (_currentLeft is not null && _matches is not null)
            {
                while (_matchIndex < _matches.Count)
                {
                    var right = _matches[_matchIndex++];
                    var combined = NestedLoopJoinNode.Combine(_currentLeft, right);
                    if (ResidualMatches(combined, context))
                    {
                        _currentLeftMatched = true;
                        context.CountProducedRow();
                        return combined;
                    }
                }

                if (_joinType == JoinType.Left && !_currentLeftMatched)
                {
                    var outRow = NestedLoopJoinNode.Combine(_currentLeft, NestedLoopJoinNode.NullRow(Right.OutputColumns.Count));
                    _currentLeft = null;
                    _matches = null;
                    context.CountProducedRow();
                    return outRow;
                }

                _currentLeft = null;
                _matches = null;
            }

            if (_leftExhausted) return null;
            _currentLeft = Left.Next(context);
            if (_currentLeft is null)
            {
                _leftExhausted = true;
                return null;
            }
            _currentLeftMatched = false;
            var key = BuildKey(_currentLeft, _leftCols!, _leftKeys, context);
            if (key.HasNull)
            {
                if (_joinType == JoinType.Left)
                {
                    var outRow = NestedLoopJoinNode.Combine(_currentLeft, NestedLoopJoinNode.NullRow(Right.OutputColumns.Count));
                    _currentLeft = null;
                    context.CountProducedRow();
                    return outRow;
                }
                _currentLeft = null;
                continue;
            }

            if (_hashTable.TryGetValue(key, out _matches))
            {
                _matchIndex = 0;
            }
            else
            {
                _matches = null;
                if (_joinType == JoinType.Left)
                {
                    var outRow = NestedLoopJoinNode.Combine(_currentLeft, NestedLoopJoinNode.NullRow(Right.OutputColumns.Count));
                    _currentLeft = null;
                    context.CountProducedRow();
                    return outRow;
                }
                _currentLeft = null;
            }
        }
    }

    private bool ResidualMatches(Row combined, ExecutionContext context)
    {
        if (_residualPredicate is null) return true;
        var ctx = context.CreateExprContext(combined, _combinedCols!);
        return _residualPredicate.Evaluate(ctx).AsTruth == true;
    }

    /// <inheritdoc />
    public override void Close(ExecutionContext context)
    {
        _hashTable = null;
        _currentLeft = null;
        _matches = null;
        _matchIndex = 0;
        _currentLeftMatched = false;
        _leftExhausted = false;
        _leftCols = null;
        _rightCols = null;
        _combinedCols = null;
        Left.Close(context);
        Right.Close(context);
    }

    private static HashJoinKey BuildKey(Row row, IReadOnlyList<string> cols, IReadOnlyList<Expr> keyExprs, ExecutionContext context)
    {
        var ctx = context.CreateExprContext(row, cols);
        var values = new SqlValue[keyExprs.Count];
        bool hasNull = false;
        for (int i = 0; i < keyExprs.Count; i++)
        {
            var v = keyExprs[i].Evaluate(ctx);
            values[i] = v;
            if (v.IsNull) hasNull = true;
        }
        return new HashJoinKey(values, hasNull);
    }

    private readonly struct HashJoinKey : IEquatable<HashJoinKey>
    {
        public readonly SqlValue[] Values;
        public readonly bool HasNull;
        private readonly int _hash;
        public HashJoinKey(SqlValue[] values, bool hasNull)
        {
            Values = values;
            HasNull = hasNull;
            var hc = new HashCode();
            for (int i = 0; i < values.Length; i++)
            {
                var v = values[i];
                hc.Add(v.Type);
                switch (v.Type)
                {
                    case SqlType.Null: break;
                    case SqlType.Integer: hc.Add(v.AsInteger); break;
                    case SqlType.Real: hc.Add(v.AsReal); break;
                    case SqlType.Text: hc.Add(v.AsText, StringComparer.Ordinal); break;
                    case SqlType.Blob: AddBlobHash(ref hc, v.AsBlob); break;
                }
            }
            _hash = hc.ToHashCode();
        }
        public bool Equals(HashJoinKey other)
        {
            if (HasNull || other.HasNull) return false;
            if (Values.Length != other.Values.Length) return false;
            for (int i = 0; i < Values.Length; i++)
            {
                if (ExprCoercion.CompareValues(Values[i], other.Values[i]) != 0) return false;
            }
            return true;
        }
        public override bool Equals(object? obj) => obj is HashJoinKey k && Equals(k);
        public override int GetHashCode() => _hash;
        private static void AddBlobHash(ref HashCode hc, ReadOnlySpan<byte> bytes)
        {
            hc.Add(bytes.Length);
            for (int i = 0; i < bytes.Length; i++) hc.Add(bytes[i]);
        }
    }
}

/// <summary>
/// Merge join node. Both inputs MUST be sorted on the join keys.
/// Supports INNER and LEFT join.
/// </summary>
public sealed class MergeJoinNode : BinaryPlanNode
{
    private readonly JoinType _joinType;
    private readonly IReadOnlyList<Expr> _leftKeys;
    private readonly IReadOnlyList<Expr> _rightKeys;
    private readonly Expr? _residualPredicate;
    private List<Row>? _rightBuffer; // rows with current matching key
    private Row? _currentLeft;
    private Row? _peekRight;
    private bool _rightExhausted;
    private int _rightBufferIndex;
    private bool _currentLeftMatched;
    private IReadOnlyList<string>? _leftCols;
    private IReadOnlyList<string>? _rightCols;
    private IReadOnlyList<string>? _combinedCols;
    private IReadOnlyList<PlanColumn>? _outputColumns;

    /// <summary>Creates a merge join node.</summary>
    public MergeJoinNode(PlanNode left, PlanNode right, JoinType joinType, IReadOnlyList<Expr> leftKeys, IReadOnlyList<Expr> rightKeys, Expr? residualPredicate = null)
        : base(left, right)
    {
        _joinType = joinType;
        _leftKeys = leftKeys ?? throw new ArgumentNullException(nameof(leftKeys));
        _rightKeys = rightKeys ?? throw new ArgumentNullException(nameof(rightKeys));
        if (_leftKeys.Count == 0 || _leftKeys.Count != _rightKeys.Count)
            throw new ArgumentException("Merge join requires equal non-empty key lists.");
        _residualPredicate = residualPredicate;
    }

    /// <inheritdoc />
    public override IReadOnlyList<PlanColumn> OutputColumns => _outputColumns ??= BuildOutput();
    private IReadOnlyList<PlanColumn> BuildOutput()
    {
        var cols = new List<PlanColumn>(Left.OutputColumns.Count + Right.OutputColumns.Count);
        cols.AddRange(Left.OutputColumns);
        cols.AddRange(Right.OutputColumns);
        return cols;
    }

    /// <inheritdoc />
    public override void Open(ExecutionContext context)
    {
        Left.Open(context);
        Right.Open(context);
        _leftCols = ColumnNames(Left.OutputColumns);
        _rightCols = ColumnNames(Right.OutputColumns);
        var combined = new string[_leftCols.Count + _rightCols.Count];
        for (int i = 0; i < _leftCols.Count; i++) combined[i] = _leftCols[i];
        for (int i = 0; i < _rightCols.Count; i++) combined[_leftCols.Count + i] = _rightCols[i];
        _combinedCols = combined;
        _rightBuffer = null;
        _currentLeft = null;
        _peekRight = Right.Next(context);
        _rightExhausted = _peekRight is null;
        _rightBufferIndex = 0;
        _currentLeftMatched = false;
    }

    /// <inheritdoc />
    public override Row? Next(ExecutionContext context)
    {
        while (true)
        {
            context.ThrowIfCancelled();
            context.Step();

            if (_currentLeft is not null && _rightBuffer is not null)
            {
                while (_rightBufferIndex < _rightBuffer.Count)
                {
                    var right = _rightBuffer[_rightBufferIndex++];
                    var combined = NestedLoopJoinNode.Combine(_currentLeft, right);
                    if (ResidualMatches(combined, context))
                    {
                        _currentLeftMatched = true;
                        context.CountProducedRow();
                        return combined;
                    }
                }

                if (_joinType == JoinType.Left && !_currentLeftMatched)
                {
                    var outRow = NestedLoopJoinNode.Combine(_currentLeft, NestedLoopJoinNode.NullRow(Right.OutputColumns.Count));
                    _currentLeft = null;
                    _rightBuffer = null;
                    context.CountProducedRow();
                    return outRow;
                }
                _currentLeft = null;
                _rightBuffer = null;
            }

            // Advance to next left row and find matching right group.
            _currentLeft = Left.Next(context);
            if (_currentLeft is null) return null;
            _currentLeftMatched = false;
            _rightBuffer = null;
            _rightBufferIndex = 0;

            var lkey = EvalKeys(_currentLeft, _leftCols!, _leftKeys, context);
            if (HasNull(lkey))
            {
                if (_joinType == JoinType.Left)
                {
                    var outRow = NestedLoopJoinNode.Combine(_currentLeft, NestedLoopJoinNode.NullRow(Right.OutputColumns.Count));
                    _currentLeft = null;
                    context.CountProducedRow();
                    return outRow;
                }
                _currentLeft = null;
                continue;
            }

            // Advance right until >= lkey
            while (!_rightExhausted)
            {
                var rkey = EvalKeys(_peekRight!, _rightCols!, _rightKeys, context);
                int cmp = CompareKeys(rkey, lkey);
                if (cmp < 0)
                {
                    _peekRight = Right.Next(context);
                    _rightExhausted = _peekRight is null;
                    continue;
                }
                break;
            }

            if (_rightExhausted)
            {
                if (_joinType == JoinType.Left)
                {
                    var outRow = NestedLoopJoinNode.Combine(_currentLeft, NestedLoopJoinNode.NullRow(Right.OutputColumns.Count));
                    _currentLeft = null;
                    context.CountProducedRow();
                    return outRow;
                }
                _currentLeft = null;
                continue;
            }

            var rk = EvalKeys(_peekRight!, _rightCols!, _rightKeys, context);
            if (HasNull(rk) || CompareKeys(rk, lkey) != 0)
            {
                if (_joinType == JoinType.Left)
                {
                    var outRow = NestedLoopJoinNode.Combine(_currentLeft, NestedLoopJoinNode.NullRow(Right.OutputColumns.Count));
                    _currentLeft = null;
                    context.CountProducedRow();
                    return outRow;
                }
                _currentLeft = null;
                continue;
            }

            // Buffer all right rows with equal key
            _rightBuffer = new List<Row>();
            while (!_rightExhausted)
            {
                var rk2 = EvalKeys(_peekRight!, _rightCols!, _rightKeys, context);
                if (HasNull(rk2) || CompareKeys(rk2, lkey) != 0) break;
                _rightBuffer.Add(_peekRight!);
                _peekRight = Right.Next(context);
                _rightExhausted = _peekRight is null;
            }
            _rightBufferIndex = 0;
            // loop will emit matches
        }
    }

    private bool ResidualMatches(Row combined, ExecutionContext context)
    {
        if (_residualPredicate is null) return true;
        var ctx = context.CreateExprContext(combined, _combinedCols!);
        return _residualPredicate.Evaluate(ctx).AsTruth == true;
    }

    private static SqlValue[] EvalKeys(Row row, IReadOnlyList<string> cols, IReadOnlyList<Expr> keys, ExecutionContext context)
    {
        var ctx = context.CreateExprContext(row, cols);
        var vals = new SqlValue[keys.Count];
        for (int i = 0; i < keys.Count; i++) vals[i] = keys[i].Evaluate(ctx);
        return vals;
    }

    private static bool HasNull(SqlValue[] vals)
    {
        for (int i = 0; i < vals.Length; i++) if (vals[i].IsNull) return true;
        return false;
    }

    private static int CompareKeys(SqlValue[] a, SqlValue[] b)
    {
        for (int i = 0; i < a.Length; i++)
        {
            var av = a[i];
            var bv = b[i];
            if (av.IsNull && bv.IsNull) continue;
            if (av.IsNull) return -1;
            if (bv.IsNull) return 1;
            int cmp = ExprCoercion.CompareValues(av, bv);
            if (cmp != 0) return cmp;
        }
        return 0;
    }

    /// <inheritdoc />
    public override void Close(ExecutionContext context)
    {
        _rightBuffer = null;
        _currentLeft = null;
        _peekRight = null;
        _rightExhausted = true;
        _rightBufferIndex = 0;
        _currentLeftMatched = false;
        _leftCols = null;
        _rightCols = null;
        _combinedCols = null;
        Left.Close(context);
        Right.Close(context);
    }
}