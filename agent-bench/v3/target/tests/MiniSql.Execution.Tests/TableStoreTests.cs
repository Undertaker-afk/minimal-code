using MiniSql.Core;
using MiniSql.Execution.Tables;
using Xunit;

namespace MiniSql.Execution.Tests;

public class TableStoreTests
{
    private static TableColumnDef Col(string name, TypeAffinity aff = TypeAffinity.Integer, bool pk = false, bool rowIdAlias = false)
        => new(name, null, aff, pk, rowIdAlias);

    private static InMemoryTable MakeTable()
    {
        return new InMemoryTable("t", new[]
        {
            Col("id", TypeAffinity.Integer, pk: true, rowIdAlias: true),
            Col("name", TypeAffinity.Text),
            Col("score", TypeAffinity.Real),
        });
    }

    [Fact]
    public void TableColumnDef_Properties()
    {
        var c = new TableColumnDef("id", SqlType.Integer, TypeAffinity.Integer, isPrimaryKey: true, isRowIdAlias: true);
        Assert.Equal("id", c.Name);
        Assert.Equal(SqlType.Integer, c.DeclaredType);
        Assert.Equal(TypeAffinity.Integer, c.Affinity);
        Assert.True(c.IsPrimaryKey);
        Assert.True(c.IsRowIdAlias);
    }

    [Fact]
    public void TableRow_Clone_And_ToRow()
    {
        var row = new TableRow(5, new[] { SqlValue.FromInteger(5), SqlValue.FromText("a") });
        Assert.Equal(5, row.RowId);
        var clone = row.Clone();
        Assert.Equal(5, clone.RowId);
        clone.Values[1] = SqlValue.FromText("b");
        Assert.Equal("a", row.Values[1].AsText);
        var r = row.ToRow();
        Assert.Equal(2, r.Count);
        Assert.Equal(5L, r[0].AsInteger);
    }

    [Fact]
    public void InMemoryTable_Insert_Get_Scan_Delete()
    {
        var t = MakeTable();
        var r1 = t.Insert(new[] { SqlValue.FromInteger(10), SqlValue.FromText("alice"), SqlValue.FromReal(9.5) });
        Assert.Equal(10, r1.RowId);
        Assert.Equal(1, t.Count);
        var got = t.Get(10);
        Assert.NotNull(got);
        Assert.Equal("alice", got!.Values[1].AsText);

        var all = t.ScanAll().ToList();
        Assert.Single(all);
        Assert.Equal(10, all[0].RowId);

        Assert.True(t.Delete(10));
        Assert.Null(t.Get(10));
        Assert.Equal(0, t.Count);
        Assert.False(t.Delete(10));
    }

    [Fact]
    public void InMemoryTable_AutoRowId_And_NextRowId()
    {
        var t = MakeTable();
        var r1 = t.Insert(new[] { SqlValue.Null, SqlValue.FromText("a"), SqlValue.FromReal(1) });
        var r2 = t.Insert(new[] { SqlValue.Null, SqlValue.FromText("b"), SqlValue.FromReal(2) });
        Assert.Equal(1, r1.RowId);
        Assert.Equal(2, r2.RowId);
        Assert.Equal(3, t.NextRowId);
        t.SetNextRowId(10);
        Assert.Equal(10, t.NextRowId);
        var r3 = t.Insert(new[] { SqlValue.Null, SqlValue.FromText("c"), SqlValue.FromReal(3) });
        Assert.Equal(10, r3.RowId);
    }

    [Fact]
    public void InMemoryTable_Update_And_UpdateRow()
    {
        var t = MakeTable();
        t.Insert(new[] { SqlValue.FromInteger(1), SqlValue.FromText("a"), SqlValue.FromReal(1.0) });
        var updated = t.UpdateRow(1, new[] { SqlValue.FromInteger(1), SqlValue.FromText("b"), SqlValue.FromReal(2.0) });
        Assert.NotNull(updated);
        Assert.Equal("b", t.Get(1)!.Values[1].AsText);
        Assert.True(t.Update(1, new[] { SqlValue.FromInteger(1), SqlValue.FromText("c"), SqlValue.FromReal(3.0) }));
        Assert.Equal("c", t.Get(1)!.Values[1].AsText);
        Assert.False(t.Update(999, new[] { SqlValue.FromInteger(999), SqlValue.FromText("x"), SqlValue.FromReal(0) }));
        Assert.Null(t.UpdateRow(999, new[] { SqlValue.FromInteger(999), SqlValue.FromText("x"), SqlValue.FromReal(0) }));
    }

    [Fact]
    public void InMemoryTable_ColumnIndex_Lookup()
    {
        var t = MakeTable();
        Assert.Equal(0, t.GetColumnIndex("id"));
        Assert.Equal(1, t.GetColumnIndex("name"));
        Assert.Equal(-1, t.GetColumnIndex("missing"));
        Assert.Equal(2, t.GetRequiredColumnIndex("score"));
        Assert.ThrowsAny<Exception>(() => t.GetRequiredColumnIndex("nope"));
    }

    [Fact]
    public void InMemoryTable_AllocateRowId()
    {
        var t = MakeTable();
        Assert.Equal(1, t.AllocateRowId());
        Assert.Equal(2, t.AllocateRowId());
        Assert.Equal(3, t.NextRowId);
    }

    [Fact]
    public void IndexKey_Equality_And_Hash()
    {
        var a = new IndexKey(new[] { SqlValue.FromInteger(1), SqlValue.FromText("x") });
        var b = new IndexKey(new[] { SqlValue.FromInteger(1), SqlValue.FromText("x") });
        var c = new IndexKey(new[] { SqlValue.FromInteger(2), SqlValue.FromText("x") });
        Assert.Equal(a, b);
        Assert.True(a.Equals((object)b));
        Assert.NotEqual(a, c);
        Assert.Equal(a.GetHashCode(), b.GetHashCode());
    }

    [Fact]
    public void IndexKeyComparer_Compare_And_Create()
    {
        var cmp = IndexKeyComparer.Instance;
        var k1 = new IndexKey(new[] { SqlValue.FromInteger(1) });
        var k2 = new IndexKey(new[] { SqlValue.FromInteger(2) });
        Assert.True(cmp.Compare(k1, k2) < 0);
        Assert.True(cmp.Compare(k2, k1) > 0);
        Assert.Equal(0, cmp.Compare(k1, new IndexKey(new[] { SqlValue.FromInteger(1) })));

        var descCmp = IndexKeyComparer.Create(new[] { new IndexKeyColumn(0, Descending: true) });
        Assert.True(descCmp.Compare(k1, k2) > 0);
    }

    [Fact]
    public void InMemoryIndex_Add_Remove_Lookup_Scan()
    {
        var idx = new InMemoryIndex("idx", "t", new[] { new IndexKeyColumn(0) }, unique: false);
        idx.Add(new IndexKey(new[] { SqlValue.FromInteger(10) }), 1);
        idx.Add(new IndexKey(new[] { SqlValue.FromInteger(20) }), 2);
        idx.Add(new IndexKey(new[] { SqlValue.FromInteger(10) }), 3);

        var hits = idx.Lookup(new IndexKey(new[] { SqlValue.FromInteger(10) }));
        Assert.Equal(2, hits.Count);
        Assert.Contains(1L, hits);
        Assert.Contains(3L, hits);

        var all = idx.ScanAll().ToList();
        Assert.Equal(3, all.Count);

        var range = idx.ScanRange(new IndexKey(new[] { SqlValue.FromInteger(10) }), true,
            new IndexKey(new[] { SqlValue.FromInteger(20) }), false).ToList();
        Assert.Equal(2, range.Count);

        Assert.True(idx.Remove(new IndexKey(new[] { SqlValue.FromInteger(10) }), 1));
        Assert.Single(idx.Lookup(new IndexKey(new[] { SqlValue.FromInteger(10) })));
    }

    [Fact]
    public void InMemoryTable_CreateIndex_And_Unique_Constraint()
    {
        var t = MakeTable();
        t.Insert(new[] { SqlValue.FromInteger(1), SqlValue.FromText("alice"), SqlValue.FromReal(1) });
        t.Insert(new[] { SqlValue.FromInteger(2), SqlValue.FromText("bob"), SqlValue.FromReal(2) });

        var idx = t.CreateIndex("idx_name", new[] { new IndexKeyColumn(1) }, unique: true);
        Assert.Same(idx, t.GetIndex("idx_name"));
        Assert.True(t.Indexes.ContainsKey("idx_name"));

        Assert.ThrowsAny<Exception>(() =>
            t.Insert(new[] { SqlValue.FromInteger(3), SqlValue.FromText("alice"), SqlValue.FromReal(3) }));
    }

    [Fact]
    public void TableStore_BasicOperations()
    {
        var store = new TableStore();
        var t = new InMemoryTable("users", new[]
        {
            new TableColumnDef("id", null, TypeAffinity.Integer, true, true),
            new TableColumnDef("name", null, TypeAffinity.Text),
        });
        store.AddTable(t);
        Assert.True(store.TableNames().Contains("users"));
        Assert.Equal(t, store.GetTable("users"));
        Assert.ThrowsAny<Exception>(() => store.GetTable("missing"));
        Assert.True(store.DropTable("users"));
        Assert.DoesNotContain("users", store.TableNames());
        Assert.False(store.DropTable("users"));
    }
}
