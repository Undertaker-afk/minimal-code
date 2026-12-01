using System;
using System.Buffers.Binary;
using System.Collections.Generic;
using MiniSql.Core;
using MiniSql.Storage.Pages;

namespace MiniSql.Storage.Slotted;

/// <summary>
/// Cell encoding utilities for table (rowid-keyed) and index B-trees.
/// </summary>
public static class Cell
{
    /// <summary>
    /// Writes a table leaf cell: [rowid as varint] [payload length as varint] [payload bytes].
    /// Returns total bytes written.
    /// </summary>
    public static int WriteTableLeafCell(Span<byte> dest, long rowId, ReadOnlySpan<byte> payload)
    {
        var writer = new Core.ByteWriter(256);
        writer.WriteVarInt(rowId);
        writer.WriteVarUInt((ulong)payload.Length);
        writer.WriteBytes(payload);
        var arr = writer.ToArray();
        arr.CopyTo(dest);
        return arr.Length;
    }

    /// <summary>
    /// Reads a table leaf cell from buffer at offset. Returns (rowId, payloadOffset, payloadLength).
    /// </summary>
    public static (long rowId, int payloadOffset, int payloadLength) ReadTableLeafCell(ReadOnlySpan<byte> buf)
    {
        var reader = new Core.ByteReader(buf);
        var rowId = reader.ReadVarInt();
        var payloadLen = (int)reader.ReadVarUInt();
        var payloadOffset = reader.Position;
        return (rowId, payloadOffset, payloadLen);
    }

    /// <summary>
    /// Writes a table interior cell: [leftChildPageId (4 bytes)] [rowid as varint].
    /// </summary>
    public static void WriteTableInteriorCell(Span<byte> dest, uint leftChildPageId, long rowId)
    {
        BinaryPrimitives.WriteUInt32LittleEndian(dest.Slice(0, 4), leftChildPageId);
        var writer = new Core.ByteWriter(16);
        writer.WriteVarInt(rowId);
        var arr = writer.ToArray();
        arr.CopyTo(dest.Slice(4));
    }

    /// <summary>
    /// Reads a table interior cell. Returns (leftChildPageId, rowId).
    /// </summary>
    public static (uint leftChildPageId, long rowId) ReadTableInteriorCell(ReadOnlySpan<byte> buf)
    {
        var left = BinaryPrimitives.ReadUInt32LittleEndian(buf.Slice(0, 4));
        var reader = new Core.ByteReader(buf.Slice(4));
        var rowId = reader.ReadVarInt();
        return (left, rowId);
    }

    /// <summary>
    /// Serializes an index key: number of values as varint, then each SqlValue tagged.
    /// </summary>
    public static byte[] SerializeIndexKey(IReadOnlyList<SqlValue> key)
    {
        var writer = new Core.ByteWriter(64);
        writer.WriteVarUInt((ulong)key.Count);
        foreach (var v in key)
            writer.WriteValue(v);
        return writer.ToArray();
    }

    /// <summary>
    /// Deserializes an index key.
    /// </summary>
    public static SqlValue[] DeserializeIndexKey(ReadOnlySpan<byte> buf)
    {
        var reader = new Core.ByteReader(buf);
        var count = (int)reader.ReadVarUInt();
        var arr = new SqlValue[count];
        for (int i = 0; i < count; i++)
            arr[i] = reader.ReadValue();
        return arr;
    }

    /// <summary>
    /// Writes an index leaf cell: [keyLength varint] [keyBytes] [rowid varint].
    /// </summary>
    public static int WriteIndexLeafCell(Span<byte> dest, ReadOnlySpan<byte> keyBytes, long rowId)
    {
        var writer = new Core.ByteWriter(256);
        writer.WriteVarUInt((ulong)keyBytes.Length);
        writer.WriteBytes(keyBytes);
        writer.WriteVarInt(rowId);
        var arr = writer.ToArray();
        arr.CopyTo(dest);
        return arr.Length;
    }

    /// <summary>
    /// Reads an index leaf cell. Returns (keyOffset, keyLength, rowId).
    /// </summary>
    public static (int keyOffset, int keyLength, long rowId) ReadIndexLeafCell(ReadOnlySpan<byte> buf)
    {
        var reader = new Core.ByteReader(buf);
        var keyLen = (int)reader.ReadVarUInt();
        var keyOffset = reader.Position;
        _ = reader.ReadBytes(keyLen);
        var rowId = reader.ReadVarInt();
        return (keyOffset, keyLen, rowId);
    }

    /// <summary>
    /// Writes an index interior cell: [leftChildPageId (4 bytes)] [keyBytesLength varint] [keyBytes].
    /// </summary>
    public static void WriteIndexInteriorCell(Span<byte> dest, uint leftChildPageId, ReadOnlySpan<byte> keyBytes)
    {
        BinaryPrimitives.WriteUInt32LittleEndian(dest.Slice(0, 4), leftChildPageId);
        var writer = new Core.ByteWriter(256);
        writer.WriteVarUInt((ulong)keyBytes.Length);
        writer.WriteBytes(keyBytes);
        var arr = writer.ToArray();
        arr.CopyTo(dest.Slice(4));
    }

    /// <summary>
    /// Reads an index interior cell. Returns (leftChildPageId, keyOffset, keyLength).
    /// </summary>
    public static (uint leftChildPageId, int keyOffset, int keyLength) ReadIndexInteriorCell(ReadOnlySpan<byte> buf)
    {
        var left = BinaryPrimitives.ReadUInt32LittleEndian(buf.Slice(0, 4));
        var reader = new Core.ByteReader(buf.Slice(4));
        var keyLen = (int)reader.ReadVarUInt();
        var keyOffset = 4 + reader.Position;
        return (left, keyOffset, keyLen);
    }
}
