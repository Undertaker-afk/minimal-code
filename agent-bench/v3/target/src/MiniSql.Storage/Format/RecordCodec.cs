using System;
using System.Buffers.Binary;
using System.Text;
using MiniSql.Core;
using MiniSql.Storage.Pages;

namespace MiniSql.Storage.Format;

/// <summary>
/// Encodes and decodes table row payloads for storage in B-tree leaf cells.
/// Payload format: [columnCount: varuint][value1][value2]...
/// where each value is encoded as ByteWriter.WriteValue (type tag + payload).
/// This keeps the storage layer round-trippable with <see cref="SqlValue"/>.
/// </summary>
public static class RecordCodec
{
    /// <summary>Maximum supported column count in a stored record.</summary>
    public const int MaxColumns = 4096;

    /// <summary>
    /// Encodes a sequence of SQL values into a compact binary payload.
    /// </summary>
    /// <param name="values">Column values in schema order.</param>
    /// <returns>Encoded payload bytes.</returns>
    /// <exception cref="ArgumentNullException">Thrown when <paramref name="values"/> is null.</exception>
    /// <exception cref="DbException">Thrown when the record is invalid.</exception>
    public static byte[] Encode(IReadOnlyList<SqlValue> values)
    {
        if (values is null) throw new ArgumentNullException(nameof(values));
        if (values.Count > MaxColumns)
            throw DbException.Constraint($"record has too many columns: {values.Count}");

        var writer = new ByteWriter(16 + values.Count * 8);
        writer.WriteVarUInt((ulong)values.Count);
        for (int i = 0; i < values.Count; i++)
            writer.WriteValue(values[i]);
        return writer.ToArray();
    }

    /// <summary>
    /// Decodes a record payload produced by <see cref="Encode"/>.
    /// </summary>
    /// <param name="payload">Encoded payload bytes.</param>
    /// <param name="columnCount">Output parameter: number of columns decoded.</param>
    /// <returns>Read-only list of decoded <see cref="SqlValue"/> entries.</returns>
    /// <exception cref="ArgumentNullException">Thrown when <paramref name="payload"/> is null.</exception>
    /// <exception cref="DbException">Thrown when the payload is malformed or out of range.</exception>
    public static IReadOnlyList<SqlValue> Decode(ReadOnlySpan<byte> payload, out int columnCount)
    {
        if (payload.IsEmpty)
            throw DbException.Corrupt("payload is empty or null");

        ByteReader reader = new(payload);
        columnCount = checked((int)reader.ReadVarUInt());
        if (columnCount > MaxColumns)
            throw DbException.Constraint($"record has too many columns: {columnCount}");

        var result = new SqlValue[columnCount];
        for (int i = 0; i < columnCount; i++)
        {
            var val = reader.ReadValue();
            if (val.IsNull && i > 0)
            {
                // allow leading nullable values but not all-zero after first non-null if we want; just store.
            }
            result[i] = val;
        }
        return result;
    }

    /// <summary>
    /// Returns the maximum possible payload size for the given column count,
    /// assuming each column is a double-precision value (8 bytes payload).
    /// </summary>
    public static int MaxPayloadSize(int columnCount)
    {
        if (columnCount < 0 || columnCount > MaxColumns)
            throw new ArgumentOutOfRangeException(nameof(columnCount));
        // header 2 bytes (varuint count) + columnCount * (1 tag + max payload 8 bytes)
        return 2 + columnCount * 9;
    }
}
