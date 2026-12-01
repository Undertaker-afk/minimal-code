using MiniSql.Core;
using MiniSql.Execution.Expressions;
using MiniSql.Execution.Plan;
using MiniSql.Execution.Tables;
using Xunit;
using ExecutionContext = MiniSql.Execution.Plan.ExecutionContext;

namespace MiniSql.Execution.Tests;

public class PlanNodeTests
{
    private static (ExecutionContext ctx, InMemoryTable table) MakeCtx()
    {
        var store = new TableStore();
        var t = store.CreateTable("t", new[]
        {
            new TableColumnDef("id", null, TypeAffinity.Integer, true, true),
            new TableColumnDef("name", null, TypeAffinity.Text),
            new TableColumnDef("val", null, TypeAffinity.Integer),
        });
        t.Insert(new[] { SqlValue.FromInteger(1), SqlValue.FromText("a"), SqlValue.FromInteger(10) });
        t.Insert(new[] { SqlValue.FromInteger(2), SqlValue.FromText("b"), SqlValue.FromInteger(20) });
        t.Insert(new[] { SqlValue.FromInteger(3), SqlValue.FromText("c"), SqlValue.FromInteger(30) });
        return (new ExecutionContext(store), t);
    }

    private static List<Row> Drain(PlanNode node, ExecutionContext ctx)
    {
        var rows = new List<Row>();
        node.Open(ctx);
        try
        {
            Row? r;
            while ((r = node.Next(ctx)) != null) rows.Add(r);
        }
        finally { node.Close(ctx); }
        return rows;
    }

    [Fact]
    public void TableScanNode_ScansAllRows()
    {
        var (ctx, _) = MakeCtx();
        var scan = new TableScanNode("t");
        var rows = Drain(scan, ctx);
        Assert.Equal(3, rows.Count);
        Assert.Equal(4, scan.OutputColumns.Count);
        Assert.Equal("rowid", scan.OutputColumns[0].Name);
        Assert.Equal(1L, rows[0][0].AsInteger);
    }

    [Fact]
    public void FilterNode_FiltersRows()
    {
        var (ctx, _) = MakeCtx();
        var scan = new TableScanNode("t");
        var pred = new BinaryExpr(BinaryOperator.Greater, new ColumnExpr("val"), new LiteralExpr(SqlValue.FromInteger(15)));
        var filter = new FilterNode(scan, pred);
        var rows = Drain(filter, ctx);
        Assert.Equal(2, rows.Count);
        Assert.Equal(2L, rows[0][1].AsInteger);
        Assert.Equal(3L, rows[1][1].AsInteger);
    }

    [Fact]
    public void ProjectNode_ProjectsExpressions()
    {
        var (ctx, _) = MakeCtx();
        var scan = new TableScanNode("t");
        var items = new[]
        {
            new ProjectItem(new ColumnExpr("name"), "name"),
            new ProjectItem(new BinaryExpr(BinaryOperator.Multiply, new ColumnExpr("val"), new LiteralExpr(SqlValue.FromInteger(2))), "doubled"),
        };
        var proj = new ProjectNode(scan, items);
        var rows = Drain(proj, ctx);
        Assert.Equal(3, rows.Count);
        Assert.Equal(2, proj.OutputColumns.Count);
        Assert.Equal("name", proj.OutputColumns[0].Name);
        Assert.Equal("a", rows[0][0].AsText);
        Assert.Equal(20L, rows[0][1].AsInteger);
    }

    [Fact]
    public void ProjectNode_Wildcard_Expands()
    {
        var (ctx, _) = MakeCtx();
        var scan = new TableScanNode("t");
        var proj = new ProjectNode(scan, new[] { new ProjectItem(WildcardExpr.Instance, "*") });
        var rows = Drain(proj, ctx);
        Assert.Equal(4, rows[0].Count);
        Assert.Equal(4, proj.OutputColumns.Count);
    }

    [Fact]
    public void LimitNode_Limit_And_Offset()
    {
        var (ctx, _) = MakeCtx();
        var scan = new TableScanNode("t");
        var limit = new LimitNode(scan, new LiteralExpr(SqlValue.FromInteger(1)), new LiteralExpr(SqlValue.FromInteger(1)));
        var rows = Drain(limit, ctx);
        Assert.Single(rows);
        Assert.Equal(2L, rows[0][1].AsInteger);
    }

    [Fact]
    public void DistinctNode_RemovesDuplicates()
    {
        var store = new TableStore();
        var t = store.CreateTable("d", new[] { new TableColumnDef("x", null, TypeAffinity.Integer) });
        t.Insert(new[] { SqlValue.FromInteger(1) });
        t.Insert(new[] { SqlValue.FromInteger(1) });
        t.Insert(new[] { SqlValue.FromInteger(2) });
        var ctx = new ExecutionContext(store);
        var scan = new TableScanNode("d");
        var proj = new ProjectNode(scan, new[] { new ProjectItem(new ColumnExpr("x"), "x") });
        var distinct = new DistinctNode(proj);
        var rows = Drain(distinct, ctx);
        Assert.Equal(2, rows.Count);
    }

    [Fact]
    public void SortNode_OrdersRows()
    {
        var store = new TableStore();
        var t = store.CreateTable("s", new[]
        {
            new TableColumnDef("id", null, TypeAffinity.Integer, true, true),
            new TableColumnDef("v", null, TypeAffinity.Integer),
        });
        t.Insert(new[] { SqlValue.FromInteger(1), SqlValue.FromInteger(30) });
        t.Insert(new[] { SqlValue.FromInteger(2), SqlValue.FromInteger(10) });
        t.Insert(new[] { SqlValue.FromInteger(3), SqlValue.FromInteger(20) });
        var ctx = new ExecutionContext(store);
        var scan = new TableScanNode("s");
        var sort = new SortNode(scan, new[] { new SortKey(new ColumnExpr("v"), SortDirection.Ascending) });
        var rows = Drain(sort, ctx);
        Assert.Equal(3, rows.Count);
        Assert.Equal(10L, rows[0][2].AsInteger);
        Assert.Equal(20L, rows[1][2].AsInteger);
        Assert.Equal(30L, rows[2][2].AsInteger);
    }

    [Fact]
    public void ExecutionContext_StepLimit_And_Counts()
    {
        var (ctx, _) = MakeCtx();
        ctx.StepLimit = 5;
        for (int i = 0; i < 5; i++) ctx.Step();
        Assert.Equal(5, ctx.Steps);
        Assert.ThrowsAny<Exception>(() => ctx.Step());
        ctx.CountProducedRow();
        Assert.Equal(1, ctx.RowsProduced);
    }
}
