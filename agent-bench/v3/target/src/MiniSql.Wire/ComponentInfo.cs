namespace MiniSql.Wire;

/// <summary>
/// Component overview for MiniSql.Wire.
/// This library implements the client/server wire protocol for MiniSql,
/// an embedded SQL database in the spirit of SQLite.
///
/// Modules
/// -------
/// - Framing: length-prefixed binary messages over Stream with strict validation.
/// - Messages: Startup, Auth, Query, Prepare, Bind, Execute, Describe, RowDescription,
///   DataRow, CommandComplete, Error, Ready, Terminate.
///   Encode/decode via ByteWriter/ByteReader with validation.
/// - Protocol: state machine session lifecycle (startup → auth → ready →
///   in-transaction / failed-transaction).
/// - Auth: salted challenge HMAC-SHA256 using System.Security.Cryptography.
/// - Server: serves sessions over a caller-supplied Stream pair against Core.IDatabase.
/// - Client: connect, query, prepared statements, transactions, error mapping to DbException.
/// - Backpressure: max-message-size limits.
/// - Connection pooling: in the client library.
/// </summary>
/// <remarks>
/// Namespaces: MiniSql.Wire.Encoding, MiniSql.Wire.Messages, MiniSql.Wire.Protocol,
/// MiniSql.Wire.Server, MiniSql.Wire.Client.
/// </remarks>
public static class ComponentInfo { }