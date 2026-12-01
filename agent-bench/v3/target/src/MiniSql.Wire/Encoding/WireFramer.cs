using MiniSql.Core;
using MiniSql.Wire.Messages;

namespace MiniSql.Wire.Encoding;

/// <summary>
/// Reads and writes length-prefixed wire frames over a <see cref="Stream"/>.
/// Frame format: [uint32 little-endian total length][byte type][payload bytes...]
/// where total length = 1 (type) + payload length.
/// </summary>
public sealed class WireFramer
{
    private readonly Stream _stream;
    private readonly int _maxPayloadBytes;
    private readonly byte[] _headerBuf = new byte[4];

    /// <summary>Creates a framer over a stream.</summary>
    /// <param name="stream">The underlying stream.</param>
    /// <param name="maxPayloadBytes">Maximum allowed payload size.</param>
    public WireFramer(Stream stream, int maxPayloadBytes = WireConstants.DefaultMaxMessageBytes)
    {
        _stream = stream ?? throw new ArgumentNullException(nameof(stream));
        if (maxPayloadBytes <= 0 || maxPayloadBytes > WireConstants.HardMaxMessageBytes)
            throw new ArgumentOutOfRangeException(nameof(maxPayloadBytes));
        _maxPayloadBytes = maxPayloadBytes;
    }

    public int MaxPayloadBytes => _maxPayloadBytes;
    public Stream InnerStream => _stream;

    /// <summary>Writes a message frame to the stream.</summary>
    public void WriteMessage(WireMessage message)
    {
        ArgumentNullException.ThrowIfNull(message);
        byte[] frame = message.Encode(_maxPayloadBytes);
        _stream.Write(frame, 0, frame.Length);
        _stream.Flush();
    }

    /// <summary>Writes a message frame to the stream asynchronously.</summary>
    public async Task WriteMessageAsync(WireMessage message, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(message);
        byte[] frame = message.Encode(_maxPayloadBytes);
        await _stream.WriteAsync(frame, cancellationToken).ConfigureAwait(false);
        await _stream.FlushAsync(cancellationToken).ConfigureAwait(false);
    }

    /// <summary>
    /// Reads the next message from the stream. Returns null on clean EOF at frame boundary.
    /// Throws <see cref="DbException"/> on protocol/corruption/size violations.
    /// </summary>
    public WireMessage? ReadMessage()
    {
        int read = ReadExactOrEof(_headerBuf, 0, 4);
        if (read == 0) return null;
        if (read < 4)
            throw DbException.Corrupt("incomplete frame length header");

        uint totalLen = BitConverter.ToUInt32(_headerBuf, 0);
        ValidateTotalLength(totalLen);

        int remaining = (int)totalLen;
        var body = new byte[remaining];
        FillExact(body, 0, remaining);

        var type = (MessageType)body[0];
        var payload = body.AsSpan(1);
        return WireMessage.Decode(type, payload);
    }

    /// <summary>
    /// Reads the next message asynchronously. Returns null on clean EOF at frame boundary.
    /// </summary>
    public async Task<WireMessage?> ReadMessageAsync(CancellationToken cancellationToken = default)
    {
        int read = await ReadExactOrEofAsync(_headerBuf, 0, 4, cancellationToken).ConfigureAwait(false);
        if (read == 0) return null;
        if (read < 4)
            throw DbException.Corrupt("incomplete frame length header");

        uint totalLen = BitConverter.ToUInt32(_headerBuf, 0);
        ValidateTotalLength(totalLen);

        int remaining = (int)totalLen;
        var body = new byte[remaining];
        await FillExactAsync(body, 0, remaining, cancellationToken).ConfigureAwait(false);

        var type = (MessageType)body[0];
        var payload = body.AsMemory(1);
        return WireMessage.Decode(type, payload.Span);
    }

    private void ValidateTotalLength(uint totalLen)
    {
        if (totalLen < 1)
            throw new DbException(DbErrorCode.Corrupt, "frame length must include type byte");
        long payloadLen = (long)totalLen - 1;
        if (payloadLen > _maxPayloadBytes)
            throw new DbException(DbErrorCode.TooBig,
                $"frame payload {payloadLen} exceeds max {_maxPayloadBytes}");
    }

    private int ReadExactOrEof(byte[] buffer, int offset, int count)
    {
        int total = 0;
        while (total < count)
        {
            int n = _stream.Read(buffer, offset + total, count - total);
            if (n == 0) return total;
            total += n;
        }
        return total;
    }

    private void FillExact(byte[] buffer, int offset, int count)
    {
        int total = 0;
        while (total < count)
        {
            int n = _stream.Read(buffer, offset + total, count - total);
            if (n == 0) throw DbException.Corrupt("unexpected EOF in frame body");
            total += n;
        }
    }

    private async Task<int> ReadExactOrEofAsync(byte[] buffer, int offset, int count, CancellationToken ct)
    {
        int total = 0;
        while (total < count)
        {
            int n = await _stream.ReadAsync(buffer.AsMemory(offset + total, count - total), ct).ConfigureAwait(false);
            if (n == 0) return total;
            total += n;
        }
        return total;
    }

    private async Task FillExactAsync(byte[] buffer, int offset, int count, CancellationToken ct)
    {
        int total = 0;
        while (total < count)
        {
            int n = await _stream.ReadAsync(buffer.AsMemory(offset + total, count - total), ct).ConfigureAwait(false);
            if (n == 0) throw DbException.Corrupt("unexpected EOF in frame body");
            total += n;
        }
    }
}
