using System.Text;
using MiniSql.Transactions;
using Xunit;

namespace MiniSql.Transactions.Tests;

public class Hidden04
{
    private static byte[] B(string s) => Encoding.UTF8.GetBytes(s);
    private static string S(VersionedValue v) => Encoding.UTF8.GetString(v.Value!);

    [Fact]
    public void GarbageCollect_KeepsVersionVisibleToOldestSnapshot()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("k", B("v1"), 1, 1, 0);
        store.CommitWrite("k", B("v2"), 2, 10, 1);
        store.GarbageCollect(5);
        var old = store.Read("k", 5, 99, IsolationLevel.Snapshot);
        Assert.NotNull(old);
        Assert.Equal("v1", S(old!));
        Assert.Equal("v2", S(store.Read("k", 20, 99, IsolationLevel.Snapshot)!));
    }

    [Fact]
    public void GarbageCollect_KeepsEveryVersionNewerThanOldestSnapshot()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("k", B("v1"), 1, 1, 0);
        store.CommitWrite("k", B("v2"), 2, 5, 1);
        store.CommitWrite("k", B("v3"), 3, 8, 5);
        store.CommitWrite("k", B("v4"), 4, 12, 8);
        int removed = store.GarbageCollect(6);
        Assert.Equal(1, removed); // only v1 (ended at 5) is unreachable
        Assert.Equal("v2", S(store.Read("k", 6, 99, IsolationLevel.Snapshot)!));
        Assert.Equal("v3", S(store.Read("k", 9, 99, IsolationLevel.Snapshot)!));
        Assert.Equal("v4", S(store.Read("k", 12, 99, IsolationLevel.Snapshot)!));
    }

    [Fact]
    public void GarbageCollect_StillPrunesFullyObsoleteVersions()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("k", B("v1"), 1, 1, 0);
        store.CommitWrite("k", B("v2"), 2, 3, 1);
        store.CommitWrite("k", B("v3"), 3, 4, 3);
        Assert.Equal(2, store.GarbageCollect(10));
        Assert.Equal(1, store.VersionCount);
        Assert.Equal("v3", S(store.Read("k", 10, 99, IsolationLevel.Snapshot)!));
    }
}
