using MiniSql.Core;
using MiniSql.Wire.Client;
using MiniSql.Wire.Messages;
using MiniSql.Wire.Protocol;
using MiniSql.Wire.Server;
using Xunit;

namespace MiniSql.Wire.Tests;

public class ServerSessionTests
{
    [Fact]
    public void Connect_WithoutAuth_ReadyState()
    {
        var (client, serverTask, _, pipe) = TestHelpers.StartSession();
        Assert.True(client.IsConnected);
        Assert.Equal('I', client.TransactionStatus);
        client.Close();
        serverTask.Wait(TimeSpan.FromSeconds(5));
        pipe.Dispose();
    }

    [Fact]
    public void Connect_WithAuth_Succeeds()
    {
        var opts = new ServerOptions { Password = "secret" };
        var cOpts = new WireClientOptions { User = "alice", Database = "db", Password = "secret" };
        var (client, serverTask, _, pipe) = TestHelpers.StartSession(opts, cOpts);
        Assert.True(client.IsConnected);
        client.Close();
        serverTask.Wait(TimeSpan.FromSeconds(5));
        pipe.Dispose();
    }

    [Fact]
    public void Connect_WithAuth_WrongPassword_Fails()
    {
        var db = new FakeDatabase();
        var pipe = new DuplexPipe();
        var session = new WireServerSession(pipe.EndpointB, db, new ServerOptions { Password = "secret" });
        var serverTask = Task.Run(() => session.Run());
        var client = new WireClient(pipe.EndpointA, new WireClientOptions { Password = "wrong" });

        var ex = Assert.Throws<DbException>(() => client.Connect());
        Assert.Equal(DbErrorCode.Protocol, ex.Code);
        client.Dispose();
        serverTask.Wait(TimeSpan.FromSeconds(5));
        pipe.Dispose();
    }

    [Fact]
    public void Connect_AuthRequired_NoPasswordConfigured_Fails()
    {
        var db = new FakeDatabase();
        var pipe = new DuplexPipe();
        var session = new WireServerSession(pipe.EndpointB, db, new ServerOptions { Password = "secret" });
        var serverTask = Task.Run(() => session.Run());
        var client = new WireClient(pipe.EndpointA, new WireClientOptions { Password = null });

        var ex = Assert.Throws<DbException>(() => client.Connect());
        Assert.Equal(DbErrorCode.Protocol, ex.Code);
        client.Dispose();
        serverTask.Wait(TimeSpan.FromSeconds(5));
        pipe.Dispose();
    }

    [Fact]
    public void Connect_RejectsWrongUser()
    {
        var db = new FakeDatabase();
        var pipe = new DuplexPipe();
        var session = new WireServerSession(pipe.EndpointB, db, new ServerOptions { RequiredUser = "bob" });
        var serverTask = Task.Run(() => session.Run());
        var client = new WireClient(pipe.EndpointA, new WireClientOptions { User = "alice" });

        var ex = Assert.Throws<DbException>(() => client.Connect());
        Assert.Equal(DbErrorCode.Protocol, ex.Code);
        client.Dispose();
        serverTask.Wait(TimeSpan.FromSeconds(5));
        pipe.Dispose();
    }

    [Fact]
    public void Query_ReturnsRows()
    {
        var db = new FakeDatabase();
        db.EnqueueResult(new QueryResult(
            new[] { new ResultColumn("id", SqlType.Integer), new ResultColumn("name", SqlType.Text) },
            new[] { new Row(SqlValue.FromInteger(1), SqlValue.FromText("a")), new Row(SqlValue.FromInteger(2), SqlValue.FromText("b")) },
            0));

        var (client, serverTask, _, pipe) = TestHelpers.StartSession(db: db);
        var result = client.Query("SELECT id, name FROM t");
        Assert.Equal(2, result.Columns.Count);
        Assert.Equal(2, result.Rows.Count);
        Assert.Equal(1L, result.Rows[0][0].AsInteger);
        Assert.Equal("b", result.Rows[1][1].AsText);
        client.Close();
        serverTask.Wait(TimeSpan.FromSeconds(5));
        pipe.Dispose();
    }

    [Fact]
    public void Query_Error_ReturnsDbExceptionAndReady()
    {
        var db = new FakeDatabase();
        db.EnqueueHandler((_, _) => throw DbException.Syntax("bad sql"));

        var (client, serverTask, _, pipe) = TestHelpers.StartSession(db: db);
        var ex = Assert.Throws<DbException>(() => client.Query("BAD"));
        Assert.Equal(DbErrorCode.Syntax, ex.Code);
        // session should still be usable
        db.EnqueueResult(QueryResult.Affected(0));
        var ok = client.Query("SELECT 1");
        Assert.NotNull(ok);
        client.Close();
        serverTask.Wait(TimeSpan.FromSeconds(5));
        pipe.Dispose();
    }

    [Fact]
    public void Prepared_Execute_Roundtrip()
    {
        var db = new FakeDatabase();
        db.Handler = (sql, p) =>
        {
            if (sql.Contains("?"))
            {
                long v = p is { Count: > 0 } ? p[0].AsInteger : 0;
                return TestHelpers.ScalarInt(v * 2);
            }
            return QueryResult.Affected(0);
        };

        var (client, serverTask, _, pipe) = TestHelpers.StartSession(db: db);
        var result = client.ExecutePrepared("SELECT ? * 2", new SqlValue[] { SqlValue.FromInteger(21) });
        Assert.Single(result.Rows);
        Assert.Equal(42L, result.Rows[0][0].AsInteger);
        client.Close();
        serverTask.Wait(TimeSpan.FromSeconds(5));
        pipe.Dispose();
    }

    [Fact]
    public void TransactionStatus_TracksBeginCommit()
    {
        var db = new FakeDatabase();
        db.Handler = (sql, _) =>
        {
            var v = sql.Trim().ToUpperInvariant();
            if (v == "BEGIN") return QueryResult.Affected(0);
            if (v == "COMMIT") return QueryResult.Affected(0);
            return QueryResult.Affected(0);
        };

        var (client, serverTask, _, pipe) = TestHelpers.StartSession(db: db);
        Assert.Equal('I', client.TransactionStatus);
        client.Query("BEGIN");
        Assert.Equal('T', client.TransactionStatus);
        client.Query("COMMIT");
        Assert.Equal('I', client.TransactionStatus);
        client.Close();
        serverTask.Wait(TimeSpan.FromSeconds(5));
        pipe.Dispose();
    }

    [Fact]
    public void Terminate_EndsServerSession()
    {
        var (client, serverTask, _, pipe) = TestHelpers.StartSession();
        client.Close();
        var state = serverTask.Wait(TimeSpan.FromSeconds(5)) ? serverTask.Result : SessionState.Ready;
        Assert.Equal(SessionState.Terminated, state);
        pipe.Dispose();
    }

    [Fact]
    public void MultipleQueries_SameConnection()
    {
        var db = new FakeDatabase();
        int n = 0;
        db.Handler = (_, _) => TestHelpers.ScalarInt(++n);
        var (client, serverTask, _, pipe) = TestHelpers.StartSession(db: db);

        for (int i = 1; i <= 20; i++)
        {
            var r = client.Query("SELECT 1");
            Assert.Equal((long)i, r.Rows[0][0].AsInteger);
        }

        client.Close();
        serverTask.Wait(TimeSpan.FromSeconds(5));
        pipe.Dispose();
    }

    [Fact]
    public void Execute_MaxRows_LimitsReturnedRows()
    {
        var db = new FakeDatabase();
        db.Handler = (_, _) => new QueryResult(
            new[] { new ResultColumn("n", SqlType.Integer) },
            Enumerable.Range(1, 10).Select(i => new Row(SqlValue.FromInteger(i))).ToList(),
            0);

        var (client, serverTask, _, pipe) = TestHelpers.StartSession(db: db);
        var r = client.ExecutePrepared("SELECT n FROM t", maxRows: 3);
        Assert.Equal(3, r.Rows.Count);
        Assert.Equal(1L, r.Rows[0][0].AsInteger);
        Assert.Equal(3L, r.Rows[2][0].AsInteger);
        client.Close();
        serverTask.Wait(TimeSpan.FromSeconds(5));
        pipe.Dispose();
    }
}
