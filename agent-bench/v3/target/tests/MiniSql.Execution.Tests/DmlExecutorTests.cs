using MiniSql.Core;
using MiniSql.Execution.Dml;
using MiniSql.Execution.Expressions;
using MiniSql.Execution.Plan;
using MiniSql.Execution.Tables;
using Xunit;
using ExecutionContext = MiniSql.Execution.Plan.ExecutionContext;

namespace MiniSql.Execution.Tests;

public class DmlExecutorTests
{
    private static (ExecutionContext ctx, TableStore store, InMemoryTable t) Setup()
    {
        var store = new TableStore();
        var t = store.CreateTable("items", new[]
        {
            new TableColumnDef("id", null, TypeAffinity.Integer, isPrimaryKey: true, isRowIdAlias: true),
            new TableColumnDef("name", null, TypeAffinity.Text),
            new TableColumnDef("qty", null, TypeAffinity.Integer),
        });
        return (new ExecutionContext(store), store, t);
    }

    [Fact]
    public void Insert_Values_And_Returning()
    {
        var (ctx, _, _) = Setup();
        var ins = new InsertExecutor("items",
            InsertSource.Values(new[]
            {
                new Expr[] { new LiteralExpr(SqlValue.FromInteger(1)), new LiteralExpr(SqlValue.FromText("apple")), new LiteralExpr(SqlValue.FromInteger(5)) },
                new Expr[] { new LiteralExpr(SqlValue.FromInteger(2)), new LiteralExpr(SqlValue.FromText("banana")), new LiteralExpr(SqlValue.FromInteger(3)) },
            }),
            returning: new[] { new ProjectItem(new ColumnExpr("id"), "id"), new ProjectItem(new ColumnExpr("name"), "name") });

        var res = ins.Execute(ctx);
        Assert.Equal(2, res.RowsAffected);
        Assert.Equal(2, res.LastInsertRowId);
        Assert.Equal(2, res.ReturningRows.Count);
        Assert.Equal(1L, res.ReturningRows[0][0].AsInteger); Assert.Equal("apple", res.ReturningRows[0][1].AsText);
        
    }

    [Fact]
    public void Insert_WithTargetColumns_And_Defaults()
    {
        var (ctx, store, _) = Setup();
        var ins = new InsertExecutor("items",
            InsertSource.Values(new[]
            {
                new Expr[] { new LiteralExpr(SqlValue.FromInteger(10)), new LiteralExpr(SqlValue.FromText("pear")) },
            }),
            targetColumns: new[] { "id", "name" });
        var res = ins.Execute(ctx);
        Assert.Equal(1, res.RowsAffected);
        var row = store.GetTable("items").Get(10);
        Assert.NotNull(row);
        Assert.True(row!.Values[2].IsNull); // qty defaulted to null
    }

    [Fact]
    public void Insert_FromQuery()
    {
        var store = new TableStore();
        var src = store.CreateTable("src", new[]
        {
            new TableColumnDef("id", null, TypeAffinity.Integer, true, true),
            new TableColumnDef("name", null, TypeAffinity.Text),
        });
        src.Insert(new[] { SqlValue.FromInteger(1), SqlValue.FromText("x") });
        src.Insert(new[] { SqlValue.FromInteger(2), SqlValue.FromText("y") });
        var dst = store.CreateTable("dst", new[]
        {
            new TableColumnDef("id", null, TypeAffinity.Integer, true, true),
            new TableColumnDef("name", null, TypeAffinity.Text),
        });
        var ctx = new ExecutionContext(store);
        var query = new ProjectNode(new TableScanNode("src"), new[]
        {
            new ProjectItem(new ColumnExpr("id"), "id"),
            new ProjectItem(new ColumnExpr("name"), "name"),
        });
        var ins = new InsertExecutor("dst", InsertSource.FromQuery(query));
        var res = ins.Execute(ctx);
        Assert.Equal(2, res.RowsAffected);
        Assert.Equal(2, dst.Count);
    }

    [Fact]
    public void Update_WithWhere_And_Returning()
    {
        var (ctx, store, t) = Setup();
        t.Insert(new[] { SqlValue.FromInteger(1), SqlValue.FromText("a"), SqlValue.FromInteger(1) });
        t.Insert(new[] { SqlValue.FromInteger(2), SqlValue.FromText("b"), SqlValue.FromInteger(2) });
        t.Insert(new[] { SqlValue.FromInteger(3), SqlValue.FromText("c"), SqlValue.FromInteger(3) });

        var upd = new UpdateExecutor("items",
            new[] { new UpdateAssignment("qty", new LiteralExpr(SqlValue.FromInteger(99))) },
            where: new BinaryExpr(BinaryOperator.GreaterOrEqual, new ColumnExpr("id"), new LiteralExpr(SqlValue.FromInteger(2))),
            returning: new[] { new ProjectItem(new ColumnExpr("id"), "id") });
        var res = upd.Execute(ctx);
        Assert.Equal(2, res.RowsAffected);
        Assert.Equal(99L, store.GetTable("items").Get(2)!.Values[2].AsInteger);
        Assert.Equal(1L, store.GetTable("items").Get(1)!.Values[2].AsInteger);
        Assert.Equal(2, res.ReturningRows.Count);
    }

    [Fact]
    public void Update_NoWhere_UpdatesAll()
    {
        var (ctx, store, t) = Setup();
        t.Insert(new[] { SqlValue.FromInteger(1), SqlValue.FromText("a"), SqlValue.FromInteger(1) });
        t.Insert(new[] { SqlValue.FromInteger(2), SqlValue.FromText("b"), SqlValue.FromInteger(2) });
        var upd = new UpdateExecutor("items", new[] { new UpdateAssignment("name", new LiteralExpr(SqlValue.FromText("z"))) });
        var res = upd.Execute(ctx);
        Assert.Equal(2, res.RowsAffected);
        Assert.Equal("z", store.GetTable("items").Get(1)!.Values[1].AsText);
        Assert.Equal("z", store.GetTable("items").Get(2)!.Values[1].AsText);
    }

    [Fact]
    public void Delete_WithWhere_And_Returning()
    {
        var (ctx, store, t) = Setup();
        t.Insert(new[] { SqlValue.FromInteger(1), SqlValue.FromText("a"), SqlValue.FromInteger(1) });
        t.Insert(new[] { SqlValue.FromInteger(2), SqlValue.FromText("b"), SqlValue.FromInteger(2) });
        t.Insert(new[] { SqlValue.FromInteger(3), SqlValue.FromText("c"), SqlValue.FromInteger(3) });

        var del = new DeleteExecutor("items",
            where: new BinaryExpr(BinaryOperator.Equal, new ColumnExpr("id"), new LiteralExpr(SqlValue.FromInteger(2))),
            returning: new[] { new ProjectItem(new ColumnExpr("name"), "name") });
        var res = del.Execute(ctx);
        Assert.Equal(1, res.RowsAffected);
        Assert.Null(store.GetTable("items").Get(2));
        Assert.Equal(2, store.GetTable("items").Count);
        Assert.Single(res.ReturningRows);
        Assert.Equal("b", res.ReturningRows[0][0].AsText);
    }

    [Fact]
    public void Delete_NoWhere_DeletesAll()
    {
        var (ctx, store, t) = Setup();
        t.Insert(new[] { SqlValue.FromInteger(1), SqlValue.FromText("a"), SqlValue.FromInteger(1) });
        t.Insert(new[] { SqlValue.FromInteger(2), SqlValue.FromText("b"), SqlValue.FromInteger(2) });
        var del = new DeleteExecutor("items");
        var res = del.Execute(ctx);
        Assert.Equal(2, res.RowsAffected);
        Assert.Equal(0, store.GetTable("items").Count);
    }
}
