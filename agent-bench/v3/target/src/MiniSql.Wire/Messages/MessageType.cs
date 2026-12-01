namespace MiniSql.Wire.Messages;

/// <summary>
/// Wire message type identifiers. Single byte on the wire.
/// </summary>
public enum MessageType : byte
{
    /// <summary>Client → Server: protocol version, user, database.</summary>
    Startup = (byte)'S',

    /// <summary>Server → Client: auth challenge with salt.</summary>
    AuthChallenge = (byte)'C',

    /// <summary>Client → Server: auth response with HMAC proof.</summary>
    AuthResponse = (byte)'R',

    /// <summary>Server → Client: authentication succeeded.</summary>
    AuthOk = (byte)'K',

    /// <summary>Client → Server: simple SQL query.</summary>
    Query = (byte)'Q',

    /// <summary>Client → Server: prepare a named statement.</summary>
    Prepare = (byte)'P',

    /// <summary>Client → Server: bind parameters to a prepared statement/portal.</summary>
    Bind = (byte)'B',

    /// <summary>Client → Server: execute a bound portal/statement.</summary>
    Execute = (byte)'E',

    /// <summary>Client → Server: describe a statement or portal.</summary>
    Describe = (byte)'D',

    /// <summary>Server → Client: row/column metadata.</summary>
    RowDescription = (byte)'T',

    /// <summary>Server → Client: a single data row.</summary>
    DataRow = (byte)'r',

    /// <summary>Server → Client: command completed with tag and affected count.</summary>
    CommandComplete = (byte)'c',

    /// <summary>Server → Client: error response.</summary>
    Error = (byte)'X',

    /// <summary>Server → Client: session ready for next command.</summary>
    Ready = (byte)'Z',

    /// <summary>Client → Server: terminate the session.</summary>
    Terminate = (byte)'.',
}
