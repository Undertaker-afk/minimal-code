using MiniSql.Catalog;
using MiniSql.Catalog.Schema;
using MiniSql.Core;

namespace MiniSql.Catalog.Tests;

public class CatalogTests
{
    private static TableDef MakeSimpleTable(string name = "T", bool pk = true)
    {
        var cols = new List<ColumnDef>
        {
            new("Id", "INTEGER", isPrimaryKey: pk),
            new("Name", "TEXT"),
        };
        return new TableDef(name, cols);
    }

    [Fact]
    public void CreateTable_BasicLookup()
    {
        var cat = new MiniSql.Catalog.Catalog();
        Assert.Equal(0, cat.SchemaVersion);
        var t = cat.CreateTable(MakeSimpleTable());
        Assert.Equal(1, cat.SchemaVersion);
        Assert.True(cat.HasTable("T"));
        Assert.True(cat.HasTable("t"));
        Assert.True(cat.HasObject("T"));
        Assert.Same(t, cat.GetTable("T"));
        Assert.True(cat.TryGetTable("T", out var found));
        Assert.Same(t, found);
        Assert.Single(cat.TableNames());
        Assert.Single(cat.Tables);
    }

    [Fact]
    public void CreateTable_DuplicateThrows_IfNotExistsReturnsExisting()
    {
        var cat = new MiniSql.Catalog.Catalog();
        var t = cat.CreateTable(MakeSimpleTable());
        var ex = Record.Exception(() => cat.CreateTable(MakeSimpleTable()));
        Assert.NotNull(ex);
        var t2 = cat.CreateTable(MakeSimpleTable(), ifNotExists: true);
        Assert.Same(t, t2);
        Assert.Equal(1, cat.SchemaVersion);
    }

    [Fact]
    public void CreateTable_DuplicateObjectNameWithIndexRejected()
    {
        var cat = new MiniSql.Catalog.Catalog();
        cat.CreateTable(MakeSimpleTable());
        var idx = new IndexDef("T", "Other", [new IndexColumn("X")]);
        var other = new TableDef("Other", [new ColumnDef("X", "INTEGER")]);
        cat.CreateTable(other);
        var ex = Record.Exception(() => cat.CreateIndex(idx));
        Assert.NotNull(ex);
    }

    [Fact]
    public void DropTable_RemovesTableIndexesTriggers()
    {
        var cat = new MiniSql.Catalog.Catalog();
        var table = MakeSimpleTable();
        table.AddIndex(new IndexDef("IX_T_Name", "T", [new IndexColumn("Name")]));
        cat.CreateTable(table);
        cat.CreateTrigger(new TriggerDef("TR_T", "T", TriggerTiming.After, TriggerEvent.Insert, "BEGIN SELECT 1; END"));

        Assert.True(cat.TryGetIndex("IX_T_Name", out _));
        Assert.True(cat.HasTrigger("TR_T"));

        bool dropped = cat.DropTable("T");
        Assert.True(dropped);
        Assert.False(cat.HasTable("T"));
        Assert.False(cat.TryGetIndex("IX_T_Name", out _));
        Assert.False(cat.HasTrigger("TR_T"));
        Assert.Equal(3, cat.SchemaVersion); // create table + create trigger + drop table
    }

    [Fact]
    public void DropTable_IfExists()
    {
        var cat = new MiniSql.Catalog.Catalog();
        Assert.False(cat.DropTable("Nope", ifExists: true));
        var ex2 = Record.Exception(() => cat.DropTable("Nope")); Assert.NotNull(ex2);
    }

    [Fact]
    public void CreateAndDropIndex()
    {
        var cat = new MiniSql.Catalog.Catalog();
        cat.CreateTable(MakeSimpleTable());
        var idx = cat.CreateIndex(new IndexDef("IX_T_Name", "T", [new IndexColumn("Name")], isUnique: true));
        Assert.True(cat.TryGetIndex("IX_T_Name", out _));
        Assert.Same(idx, cat.GetIndex("IX_T_Name"));
        Assert.True(cat.TryGetIndex("ix_t_name", out var found));
        Assert.Same(idx, found);
        Assert.True(idx.IsUnique);

        var ex = Record.Exception(() => cat.CreateIndex(new IndexDef("IX_T_Name", "T", [new IndexColumn("Name")])));
        Assert.NotNull(ex);
        var same = cat.CreateIndex(new IndexDef("IX_T_Name", "T", [new IndexColumn("Name")]), ifNotExists: true);
        Assert.Same(idx, same);

        Assert.True(cat.DropIndex("IX_T_Name"));
        Assert.False(cat.TryGetIndex("IX_T_Name", out _));
        Assert.False(cat.DropIndex("IX_T_Name", ifExists: true));
        var ex2 = Record.Exception(() => cat.DropIndex("IX_T_Name")); Assert.NotNull(ex2);
    }

    [Fact]
    public void CreateIndex_ValidatesTargetTableAndColumns()
    {
        var cat = new MiniSql.Catalog.Catalog();
        cat.CreateTable(MakeSimpleTable());
        Assert.ThrowsAny<Exception>(() => cat.CreateIndex(new IndexDef("IX", "Missing", [new IndexColumn("Id")])));
        Assert.ThrowsAny<Exception>(() => cat.CreateIndex(new IndexDef("IX", "T", [new IndexColumn("Nope")])));
    }

    [Fact]
    public void ImplicitUniqueIndexCreatedForUniqueColumn()
    {
        var cat = new MiniSql.Catalog.Catalog();
        var table = new TableDef("T", [
            new ColumnDef("Id", "INTEGER", isPrimaryKey: true),
            new ColumnDef("Email", "TEXT", isUnique: true),
        ]);
        var t = cat.CreateTable(table);
        Assert.Contains(t.Indexes, i => i.IsUnique && i.IsImplicit && i.Columns.Any(c => c.ColumnName == "Email"));
        Assert.Contains(cat.Indexes, i => i.IsImplicit && i.TableName == "T");
    }

    [Fact]
    public void CreateAndDropView()
    {
        var cat = new MiniSql.Catalog.Catalog();
        var v = cat.CreateView(new ViewDef("V", "SELECT 1 AS C", ["C"]));
        Assert.True(cat.HasView("v"));
        Assert.Same(v, cat.GetView("V"));
        Assert.True(cat.TryGetView("V", out var found));
        Assert.Same(v, found);
        Assert.True(cat.HasObject("V"));
        Assert.ThrowsAny<Exception>(() => cat.CreateView(new ViewDef("V", "SELECT 2")));
        var same = cat.CreateView(new ViewDef("V", "SELECT 2"), ifNotExists: true);
        Assert.Same(v, same);

        Assert.True(cat.DropView("V"));
        Assert.False(cat.HasView("V"));
        Assert.False(cat.DropView("V", ifExists: true));
        var ex2 = Record.Exception(() => cat.DropView("V")); Assert.NotNull(ex2);
    }

    [Fact]
    public void CreateAndDropTrigger()
    {
        var cat = new MiniSql.Catalog.Catalog();
        cat.CreateTable(MakeSimpleTable());
        var tr = cat.CreateTrigger(new TriggerDef("TR", "T", TriggerTiming.Before, TriggerEvent.Insert, "BEGIN SELECT 1; END"));
        Assert.True(cat.HasTrigger("tr"));
        Assert.Same(tr, cat.GetTrigger("TR"));
        Assert.True(cat.TryGetTrigger("TR", out var found));
        Assert.Same(tr, found);

        Assert.ThrowsAny<Exception>(() => cat.CreateTrigger(new TriggerDef("TR", "T", TriggerTiming.Before, TriggerEvent.Insert, "BEGIN SELECT 2; END")));
        var same = cat.CreateTrigger(new TriggerDef("TR", "T", TriggerTiming.Before, TriggerEvent.Insert, "BEGIN SELECT 2; END"), ifNotExists: true);
        Assert.Same(tr, same);

        Assert.True(cat.DropTrigger("TR"));
        Assert.False(cat.HasTrigger("TR"));
        Assert.False(cat.DropTrigger("TR", ifExists: true));
        var ex2 = Record.Exception(() => cat.DropTrigger("TR")); Assert.NotNull(ex2);
    }

    [Fact]
    public void CreateTrigger_RequiresTargetTableOrView()
    {
        var cat = new MiniSql.Catalog.Catalog();
        Assert.ThrowsAny<Exception>(() => cat.CreateTrigger(new TriggerDef("TR", "Missing", TriggerTiming.Before, TriggerEvent.Insert, "BEGIN SELECT 1; END")));
        cat.CreateView(new ViewDef("V", "SELECT 1"));
        var tr = cat.CreateTrigger(new TriggerDef("TRV", "V", TriggerTiming.InsteadOf, TriggerEvent.Delete, "BEGIN SELECT 1; END"));
        Assert.Equal("V", tr.TableName);
    }

    [Fact]
    public void RenameTable_UpdatesCatalogAndTriggers()
    {
        var cat = new MiniSql.Catalog.Catalog();
        cat.CreateTable(MakeSimpleTable());
        cat.CreateIndex(new IndexDef("IX_T_Name", "T", [new IndexColumn("Name")]));
        cat.CreateTrigger(new TriggerDef("TR_T", "T", TriggerTiming.After, TriggerEvent.Insert, "BEGIN SELECT 1; END"));

        cat.RenameTable("T", "T2");
        Assert.False(cat.HasTable("T"));
        Assert.True(cat.HasTable("T2"));
        Assert.Equal("T2", cat.GetIndex("IX_T_Name").TableName);
        Assert.Equal("T2", cat.GetTrigger("TR_T").TableName);
        Assert.True(cat.GetTable("T2").Indexes.Any(i => i.Name == "IX_T_Name"));
    }

    [Fact]
    public void RenameTable_RejectsExistingName()
    {
        var cat = new MiniSql.Catalog.Catalog();
        cat.CreateTable(MakeSimpleTable("A"));
        cat.CreateTable(MakeSimpleTable("B"));
        var ex2 = Record.Exception(() => cat.RenameTable("A", "B")); Assert.NotNull(ex2);
    }

    [Fact]
    public void RenameColumn_UpdatesTable()
    {
        var cat = new MiniSql.Catalog.Catalog();
        cat.CreateTable(MakeSimpleTable());
        cat.CreateIndex(new IndexDef("IX_T_Name", "T", [new IndexColumn("Name")]));

        cat.RenameColumn("T", "Name", "DisplayName");
        var t = cat.GetTable("T");
        Assert.False(t.HasColumn("Name"));
        Assert.True(t.HasColumn("DisplayName"));
        Assert.Equal("DisplayName", cat.GetIndex("IX_T_Name").Columns[0].ColumnName);
    }

    [Fact]
    public void AddColumn_And_DropColumn()
    {
        var cat = new MiniSql.Catalog.Catalog();
        cat.CreateTable(MakeSimpleTable());
        var col = cat.AddColumn("T", new ColumnDef("Age", "INTEGER", hasDefault: true, defaultValue: SqlValue.FromInteger(0)));
        Assert.Equal("Age", col.Name);
        Assert.True(cat.GetTable("T").HasColumn("Age"));

        Assert.True(cat.DropColumn("T", "Age"));
        Assert.False(cat.GetTable("T").HasColumn("Age"));
        Assert.False(cat.DropColumn("T", "Age"));
    }

    [Fact]
    public void AddColumn_RejectsDuplicateOrPk()
    {
        var cat = new MiniSql.Catalog.Catalog();
        cat.CreateTable(MakeSimpleTable());
        Assert.ThrowsAny<Exception>(() => cat.AddColumn("T", new ColumnDef("Name", "TEXT")));
        Assert.ThrowsAny<Exception>(() => cat.AddColumn("T", new ColumnDef("X", "INTEGER", isPrimaryKey: true)));
        Assert.ThrowsAny<Exception>(() => cat.AddColumn("T", new ColumnDef("Y", "INTEGER", isUnique: true)));
    }

    [Fact]
    public void BuildForeignKeySnapshot_Empty()
    {
        var cat = new MiniSql.Catalog.Catalog();
        cat.CreateTable(MakeSimpleTable());
        var snapshot = cat.BuildForeignKeySnapshot();
        Assert.NotNull(snapshot);
    }
}
