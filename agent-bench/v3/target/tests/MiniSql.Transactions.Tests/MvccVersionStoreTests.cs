using MiniSql.Core;
using Xunit;

namespace MiniSql.Transactions.Tests;

public class MvccVersionStoreTests
{
    private static byte[] B(string s) => System.Text.Encoding.UTF8.GetBytes(s);
    private static string S(VersionedValue v) => System.Text.Encoding.UTF8.GetString(v.Value);

    [Fact]
    public void Read_NoVersions_ReturnsNull()
    {
        using var store = new MvccVersionStore();
        Assert.Null(store.Read("k", 1, 1, IsolationLevel.Snapshot));
    }

    [Fact]
    public void CommitWrite_ThenReadVisible()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("k", B("v1"), 1, 10, 0);
        var v = store.Read("k", 20, 2, IsolationLevel.Snapshot);
        Assert.NotNull(v);
        Assert.Equal("v1", S(v!));
    }

    [Fact]
    public void Snapshot_IgnoresWritesCommittedAfterSnapshot()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("k", B("v1"), 1, 5, 0);
        store.CommitWrite("k", B("v2"), 2, 15, 10);
        var v = store.Read("k", 10, 3, IsolationLevel.Snapshot);
        Assert.NotNull(v);
        Assert.Equal("v1", S(v!));
    }

    [Fact]
    public void ReadCommitted_SeesCommittedAtOrBeforeReadSnapshot()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("k", B("v1"), 1, 5, 0);
        var v = store.Read("k", 10, 2, IsolationLevel.ReadCommitted);
        Assert.NotNull(v);
        Assert.Equal("v1", S(v!));
    }

    [Fact]
    public void DeletedVersion_ReturnsNull()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("k", B("v1"), 1, 5, 0);
        store.CommitDelete("k", 2, 10, 5);
        var v = store.Read("k", 20, 3, IsolationLevel.Snapshot);
        Assert.Null(v);
    }

    [Fact]
    public void DeleteThenRewrite_SeesNewVersion()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("k", B("v1"), 1, 5, 0);
        store.CommitDelete("k", 2, 10, 5);
        store.CommitWrite("k", B("v3"), 3, 15, 10);
        var v = store.Read("k", 20, 4, IsolationLevel.Snapshot);
        Assert.NotNull(v);
        Assert.Equal("v3", S(v!));
    }

    [Fact]
    public void HasWriteConflict_DetectsCommittedNewer()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("k", B("v1"), 1, 5, 0);
        store.CommitWrite("k", B("v2"), 2, 15, 10);
        Assert.True(store.HasWriteConflict("k", 10, 3));
        Assert.False(store.HasWriteConflict("k", 20, 3));
    }

    [Fact]
    public void HasWriteConflict_IgnoresOwnTx()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("k", B("v1"), 1, 5, 0);
        store.CommitWrite("k", B("v2"), 1, 15, 10);
        Assert.False(store.HasWriteConflict("k", 10, 1));
    }

    [Fact]
    public void GarbageCollect_KeepsVisibleBoundary()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("k", B("v1"), 1, 1, 0);
        store.CommitWrite("k", B("v2"), 2, 5, 1);
        store.CommitWrite("k", B("v3"), 3, 10, 5);
        int removed = store.GarbageCollect(10);
        Assert.True(removed >= 0);
        var v = store.Read("k", 20, 99, IsolationLevel.Snapshot);
        Assert.NotNull(v);
        Assert.Equal("v3", S(v!));
    }

    [Fact]
    public void RemoveVersion_RemovesSpecificCommit()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("k", B("v1"), 1, 1, 0);
        store.CommitWrite("k", B("v2"), 2, 5, 1);
        bool removed = store.RemoveVersion("k", 2, 5);
        Assert.True(removed);
        var v = store.Read("k", 20, 99, IsolationLevel.Snapshot);
        Assert.NotNull(v);
        Assert.Equal("v1", S(v!));
    }

    [Fact]
    public void Clear_RemovesAll()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("a", B("1"), 1, 1, 0);
        store.CommitWrite("b", B("2"), 1, 1, 0);
        store.Clear();
        Assert.Null(store.Read("a", 10, 2, IsolationLevel.Snapshot));
        Assert.Null(store.Read("b", 10, 2, IsolationLevel.Snapshot));
        Assert.Equal(0, store.KeyCount);
    }

    [Fact]
    public void MultipleKeys_Independent()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("a", B("1"), 1, 1, 0);
        store.CommitWrite("b", B("2"), 1, 1, 0);
        store.CommitWrite("a", B("1b"), 2, 5, 1);
        Assert.Equal("1b", S(store.Read("a", 10, 3, IsolationLevel.Snapshot)!));
        Assert.Equal("2", S(store.Read("b", 10, 3, IsolationLevel.Snapshot)!));
    }

    [Fact]
    public void CommitWrite_SameKeyMultipleVersions_NewestWins()
    {
        using var store = new MvccVersionStore();
        for (int i = 1; i <= 5; i++)
            store.CommitWrite("k", B($"v{i}"), i, i, i - 1);
        Assert.Equal("v5", S(store.Read("k", 10, 99, IsolationLevel.Snapshot)!));
        Assert.Equal("v3", S(store.Read("k", 3, 99, IsolationLevel.Snapshot)!));
    }

    [Fact]
    public void HasWriteConflict_NoKey_ReturnsFalse()
    {
        using var store = new MvccVersionStore();
        Assert.False(store.HasWriteConflict("missing", 0, 1));
    }

    [Fact]
    public void Dispose_ThenUse_Throws()
    {
        var store = new MvccVersionStore();
        store.Dispose();
        Assert.Throws<ObjectDisposedException>(() => store.Read("k", 1, 1, IsolationLevel.Snapshot));
    }

    [Fact]
    public void CommitDelete_MarksInvisible()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("k", B("v1"), 1, 1, 0);
        store.CommitDelete("k", 2, 2, 1);
        Assert.Null(store.Read("k", 5, 3, IsolationLevel.Snapshot));
        Assert.Equal("v1", S(store.Read("k", 1, 3, IsolationLevel.Snapshot)!));
    }

    [Fact]
    public void VersionCount_TracksNodes()
    {
        using var store = new MvccVersionStore();
        Assert.Equal(0, store.VersionCount);
        store.CommitWrite("k", B("v1"), 1, 1, 0);
        Assert.Equal(1, store.VersionCount);
        store.CommitWrite("k", B("v2"), 2, 2, 1);
        Assert.Equal(2, store.VersionCount);
    }

    [Fact]
    public void RemoveVersion_ReopensPreviousEndTimestamp()
    {
        using var store = new MvccVersionStore();
        store.CommitWrite("k", B("v1"), 1, 1, 0);
        store.CommitWrite("k", B("v2"), 2, 5, 1);
        // v2 closes v1 at 5; removing v2 should reopen v1
        store.RemoveVersion("k", 2, 5);
        var v = store.Read("k", 10, 99, IsolationLevel.Snapshot);
        Assert.NotNull(v);
        Assert.Equal("v1", S(v!));
    }
}
