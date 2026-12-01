namespace MiniSql.Core;

/// <summary>An immutable tuple of values.</summary>
public sealed class Row : IEquatable<Row>
{
    private readonly SqlValue[] _values;

    public Row(params SqlValue[] values) { _values = (SqlValue[])values.Clone(); }
    public Row(IEnumerable<SqlValue> values) { _values = values.ToArray(); }

    public static readonly Row Empty = new();

    public int Count => _values.Length;
    public SqlValue this[int index] => _values[index];
    public IReadOnlyList<SqlValue> Values => _values;

    public Row Append(Row other) => new(_values.Concat(other._values));
    public Row Project(IReadOnlyList<int> indexes) => new(indexes.Select(i => _values[i]));

    public bool Equals(Row? other) => other is not null && _values.AsSpan().SequenceEqual(other._values);
    public override bool Equals(object? obj) => Equals(obj as Row);
    public override int GetHashCode()
    {
        var h = new HashCode();
        foreach (var v in _values) h.Add(v);
        return h.ToHashCode();
    }

    public override string ToString() => "(" + string.Join(", ", _values.Select(v => v.ToSqlLiteral())) + ")";
}
