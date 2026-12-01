# Worker w8 — project `MiniSql.Wire`

Your directories: `target/src/MiniSql.Wire/` and `target/tests/MiniSql.Wire.Tests/` (currently stubs). You own them completely; write nothing else.

## Scope
Client/server wire protocol. Modules: a length-prefixed binary framing over Stream with message types (Startup, Auth, Query, Prepare, Bind, Execute, Describe, RowDescription, DataRow, CommandComplete, Error, Ready, Terminate), message encode/decode via ByteWriter/ByteReader with strict validation, a protocol state machine for the server session (startup -> auth -> ready -> in-transaction / failed-transaction states), authentication (password with salted challenge using HMAC-SHA256 from System.Security.Cryptography), a server that serves sessions over a caller-supplied Stream pair against Core.IDatabase (tests use an in-memory fake IDatabase and in-memory duplex pipes; a TcpListener host class may exist but tests must not open sockets), a client library (connect, query, prepared statements, transactions, error mapping back to DbException), backpressure/max-message-size limits, and connection pooling in the client.

Design the namespace/module structure first (write it as an overview XML doc comment on a public static
class `MiniSql.Wire.ComponentInfo` in ComponentInfo.cs), then implement module by module with tests.
Aim for ~3,500-4,200 lines total.
