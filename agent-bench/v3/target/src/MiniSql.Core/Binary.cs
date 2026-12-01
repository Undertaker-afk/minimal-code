using System.Buffers.Binary;
using System.Text;

namespace MiniSql.Core;

/// <summary>Growable little-endian binary writer with SQLite-style varints.</summary>
public sealed class ByteWriter
{
    private byte[] _buf;
    public int Length { get; private set; }

    public ByteWriter(int capacity = 64) { _buf = new byte[Math.Max(capacity, 8)]; }

    private void Ensure(int extra)
    {
        if (Length + extra <= _buf.Length) return;
        Array.Resize(ref _buf, Math.Max(_buf.Length * 2, Length + extra));
    }

    public void WriteByte(byte b) { Ensure(1); _buf[Length++] = b; }
    public void WriteBytes(ReadOnlySpan<byte> bytes) { Ensure(bytes.Length); bytes.CopyTo(_buf.AsSpan(Length)); Length += bytes.Length; }
    public void WriteUInt16(ushort v) { Ensure(2); BinaryPrimitives.WriteUInt16LittleEndian(_buf.AsSpan(Length), v); Length += 2; }
    public void WriteUInt32(uint v) { Ensure(4); BinaryPrimitives.WriteUInt32LittleEndian(_buf.AsSpan(Length), v); Length += 4; }
    public void WriteInt64(long v) { Ensure(8); BinaryPrimitives.WriteInt64LittleEndian(_buf.AsSpan(Length), v); Length += 8; }
    public void WriteDouble(double v) => WriteInt64(BitConverter.DoubleToInt64Bits(v));

    /// <summary>Unsigned LEB128 varint.</summary>
    public void WriteVarUInt(ulong v)
    {
        while (v >= 0x80) { WriteByte((byte)(v | 0x80)); v >>= 7; }
        WriteByte((byte)v);
    }

    /// <summary>Zig-zag encoded signed varint.</summary>
    public void WriteVarInt(long v) => WriteVarUInt((ulong)((v << 1) ^ (v >> 63)));

    public void WriteString(string s)
    {
        var bytes = Encoding.UTF8.GetBytes(s);
        WriteVarUInt((ulong)bytes.Length);
        WriteBytes(bytes);
    }

    /// <summary>Writes a tagged SqlValue (type byte + payload).</summary>
    public void WriteValue(SqlValue v)
    {
        WriteByte((byte)v.Type);
        switch (v.Type)
        {
            case SqlType.Integer: WriteVarInt(v.AsInteger); break;
            case SqlType.Real: WriteDouble(v.AsReal); break;
            case SqlType.Text: WriteString(v.AsText); break;
            case SqlType.Blob: { var b = v.AsBlob; WriteVarUInt((ulong)b.Length); WriteBytes(b); break; }
        }
    }

    public ReadOnlySpan<byte> Span => _buf.AsSpan(0, Length);
    public byte[] ToArray() => _buf.AsSpan(0, Length).ToArray();
}

/// <summary>Reader counterpart to <see cref="ByteWriter"/>; throws Corrupt on truncated input.</summary>
public ref struct ByteReader
{
    private readonly ReadOnlySpan<byte> _data;
    public int Position { get; private set; }

    public ByteReader(ReadOnlySpan<byte> data) { _data = data; Position = 0; }

    public int Remaining => _data.Length - Position;
    public bool AtEnd => Position >= _data.Length;

    private ReadOnlySpan<byte> Take(int n)
    {
        if (n < 0 || Position + n > _data.Length) throw DbException.Corrupt($"truncated record at offset {Position}");
        var s = _data.Slice(Position, n);
        Position += n;
        return s;
    }

    public byte ReadByte() => Take(1)[0];
    public ReadOnlySpan<byte> ReadBytes(int n) => Take(n);
    public ushort ReadUInt16() => BinaryPrimitives.ReadUInt16LittleEndian(Take(2));
    public uint ReadUInt32() => BinaryPrimitives.ReadUInt32LittleEndian(Take(4));
    public long ReadInt64() => BinaryPrimitives.ReadInt64LittleEndian(Take(8));
    public double ReadDouble() => BitConverter.Int64BitsToDouble(ReadInt64());

    public ulong ReadVarUInt()
    {
        ulong result = 0;
        for (int shift = 0; shift < 64; shift += 7)
        {
            byte b = ReadByte();
            result |= (ulong)(b & 0x7F) << shift;
            if ((b & 0x80) == 0) return result;
        }
        throw DbException.Corrupt("varint too long");
    }

    public long ReadVarInt()
    {
        ulong u = ReadVarUInt();
        return (long)(u >> 1) ^ -(long)(u & 1);
    }

    public string ReadString()
    {
        int n = checked((int)ReadVarUInt());
        return Encoding.UTF8.GetString(Take(n));
    }

    public SqlValue ReadValue()
    {
        var t = (SqlType)ReadByte();
        return t switch
        {
            SqlType.Null => SqlValue.Null,
            SqlType.Integer => SqlValue.FromInteger(ReadVarInt()),
            SqlType.Real => SqlValue.FromReal(ReadDouble()),
            SqlType.Text => SqlValue.FromText(ReadString()),
            SqlType.Blob => SqlValue.FromBlob(Take(checked((int)ReadVarUInt())).ToArray()),
            _ => throw DbException.Corrupt($"unknown value tag {(byte)t}"),
        };
    }
}

/// <summary>CRC-32 (IEEE 802.3, reflected, poly 0xEDB88320) for page and frame checksums.</summary>
public static class Crc32
{
    private static readonly uint[] Table = BuildTable();

    private static uint[] BuildTable()
    {
        var t = new uint[256];
        for (uint i = 0; i < 256; i++)
        {
            uint c = i;
            for (int k = 0; k < 8; k++) c = (c & 1) != 0 ? 0xEDB88320u ^ (c >> 1) : c >> 1;
            t[i] = c;
        }
        return t;
    }

    public static uint Compute(ReadOnlySpan<byte> data, uint seed = 0)
    {
        uint c = seed ^ 0xFFFFFFFFu;
        foreach (var b in data) c = Table[(c ^ b) & 0xFF] ^ (c >> 8);
        return c ^ 0xFFFFFFFFu;
    }
}
