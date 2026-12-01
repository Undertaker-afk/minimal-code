using MiniSql.Core;
using MiniSql.Wire.Client;
using MiniSql.Wire.Messages;
using MiniSql.Wire.Protocol;
using MiniSql.Wire.Server;
using Xunit;

namespace MiniSql.Wire.Tests;

public class Hidden03
{
    [Fact]
    public void FailedTransaction_BlocksCommandsUntilRollback()
    {
        var db = new FakeDatabase();
        int calls = 0;
        db.Handler = (sql, _) =>
        {
            calls++;
            var v = sql.Trim().ToUpperInvariant();
            if (v == "BEGIN") return QueryResult.Affected(0);
            if (v == "ROLLBACK") return QueryResult.Affected(0);
            if (v == "FAIL") throw DbException.Syntax("boom");
            return TestHelpers.ScalarInt(1);
        };

        var (client, serverTask, _, pipe) = TestHelpers.StartSession(db: db);
        client.Query("BEGIN");
        Assert.Equal('T', client.TransactionStatus);
        var ex = Assert.Throws<DbException>(() => client.Query("FAIL"));
        Assert.Equal(DbErrorCode.Syntax, ex.Code);
        Assert.Equal('E', client.TransactionStatus);

        var ex2 = Assert.Throws<DbException>(() => client.Query("SELECT 1"));
        Assert.Equal(DbErrorCode.Misuse, ex2.Code);

        client.Query("ROLLBACK");
        Assert.Equal('I', client.TransactionStatus);
        var ok = client.Query("SELECT 1");
        Assert.Single(ok.Rows);
        client.Close();
        serverTask.Wait(TimeSpan.FromSeconds(5));
        pipe.Dispose();
    }
}
