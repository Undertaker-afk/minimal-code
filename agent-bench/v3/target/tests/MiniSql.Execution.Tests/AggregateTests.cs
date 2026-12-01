using MiniSql.Core;
using MiniSql.Execution.Expressions;
using MiniSql.Execution.Plan;
using MiniSql.Execution.Tables;
using Xunit;
using ExecutionContext = MiniSql.Execution.Plan.ExecutionContext;

namespace MiniSql.Execution.Tests;

public class AggregateTests
{
    private static (ExecutionContext ctx, TableStore store) Setup()
    {
        var store = new TableStore();
        var t = store.CreateTable("nums", new[]
        {
            new TableColumnDef("id", null, TypeAffinity.Integer, true, true),
            new TableColumnDef("grp", null, TypeAffinity.Text),
            new TableColumnDef("val", null, TypeAffinity.Integer),
        });
        t.Insert(new[] { SqlValue.FromInteger(1), SqlValue.FromText("a"), SqlValue.FromInteger(10) });
        t.Insert(new[] { SqlValue.FromInteger(2), SqlValue.FromText("a"), SqlValue.FromInteger(20) });
        t.Insert(new[] { SqlValue.FromInteger(3), SqlValue.FromText("b"), SqlValue.FromInteger(5) });
        t.Insert(new[] { SqlValue.FromInteger(4), SqlValue.FromText("b"), SqlValue.Null });
        t.Insert(new[] { SqlValue.FromInteger(5), SqlValue.FromText("b"), SqlValue.FromInteger(15) });
        return (new ExecutionContext(store), store);
    }

    private static List<Row> Drain(PlanNode node, ExecutionContext ctx)
    {
        var rows = new List<Row>();
        node.Open(ctx);
        try { Row? r; while ((r = node.Next(ctx)) != null) rows.Add(r); }
        finally { node.Close(ctx); }
        return rows;
    }

    [Fact]
    public void HashAggregate_GroupBy_Count_Sum_Avg_Min_Max()
    {
        var (ctx, _) = Setup();
        var scan = new TableScanNode("nums");
        var agg = new HashAggregateNode(scan,
            groupKeys: new Expr[] { new ColumnExpr("grp") },
            aggregates: new[]
            {
                new AggregateSpec(AggregateFunctionKind.Count, new Expr[] { new ColumnExpr("val") }, "cnt"),
                new AggregateSpec(AggregateFunctionKind.Sum, new Expr[] { new ColumnExpr("val") }, "sum"),
                new AggregateSpec(AggregateFunctionKind.Avg, new Expr[] { new ColumnExpr("val") }, "avg"),
                new AggregateSpec(AggregateFunctionKind.Min, new Expr[] { new ColumnExpr("val") }, "min"),
                new AggregateSpec(AggregateFunctionKind.Max, new Expr[] { new ColumnExpr("val") }, "max"),
            });
        var rows = Drain(agg, ctx).OrderBy(r => r[0].AsText).ToList();
        Assert.Equal(2, rows.Count);

        var a = rows[0]; // grp=a
        Assert.Equal("a", a[0].AsText);
        Assert.Equal(2L, a[1].AsInteger); // count(val) excludes null? count(expr) excludes null
        Assert.Equal(30L, a[2].AsInteger);
        Assert.Equal(15.0, a[3].AsReal, 6);
        Assert.Equal(10L, a[4].AsInteger);
        Assert.Equal(20L, a[5].AsInteger);

        var b = rows[1]; // grp=b, val has null
        Assert.Equal("b", b[0].AsText);
        Assert.Equal(2L, b[1].AsInteger); // null excluded
        Assert.Equal(20L, b[2].AsInteger);
        Assert.Equal(10.0, b[3].AsReal, 6);
        Assert.Equal(5L, b[4].AsInteger);
        Assert.Equal(15L, b[5].AsInteger);
    }

    [Fact]
    public void HashAggregate_CountStar_And_NoGroup()
    {
        var (ctx, _) = Setup();
        var scan = new TableScanNode("nums");
        var agg = new HashAggregateNode(scan,
            groupKeys: Array.Empty<Expr>(),
            aggregates: new[]
            {
                new AggregateSpec(AggregateFunctionKind.Count, Array.Empty<Expr>(), "c", isStar: true),
                new AggregateSpec(AggregateFunctionKind.Sum, new Expr[] { new ColumnExpr("val") }, "s"),
            });
        var rows = Drain(agg, ctx);
        Assert.Single(rows);
        Assert.Equal(5L, rows[0][0].AsInteger);
        Assert.Equal(50L, rows[0][1].AsInteger);
    }

    [Fact]
    public void HashAggregate_CountDistinct_ViaNode()
    {
        var store = new TableStore();
        var t = store.CreateTable("t", new[]
        {
            new TableColumnDef("id", null, TypeAffinity.Integer, true, true),
            new TableColumnDef("v", null, TypeAffinity.Integer),
        });
        t.Insert(new[] { SqlValue.FromInteger(1), SqlValue.FromInteger(1) });
        t.Insert(new[] { SqlValue.FromInteger(2), SqlValue.FromInteger(1) });
        t.Insert(new[] { SqlValue.FromInteger(3), SqlValue.FromInteger(2) });
        var ctx = new ExecutionContext(store);
        var scan = new TableScanNode("t");
        var agg = new HashAggregateNode(scan, Array.Empty<Expr>(),
            new[] { new AggregateSpec(AggregateFunctionKind.Count, new Expr[] { new ColumnExpr("v") }, "cd", isDistinct: true) });
        var rows = Drain(agg, ctx);
        Assert.Single(rows);
        Assert.Equal(2L, rows[0][0].AsInteger);
    }

    [Fact]
    public void StreamAggregate_Grouped()
    {
        var store = new TableStore();
        var t = store.CreateTable("t", new[]
        {
            new TableColumnDef("id", null, TypeAffinity.Integer, true, true),
            new TableColumnDef("grp", null, TypeAffinity.Integer),
            new TableColumnDef("val", null, TypeAffinity.Integer),
        });
        // pre-sorted by grp for stream aggregate
        t.Insert(new[] { SqlValue.FromInteger(1), SqlValue.FromInteger(1), SqlValue.FromInteger(10) });
        t.Insert(new[] { SqlValue.FromInteger(2), SqlValue.FromInteger(1), SqlValue.FromInteger(20) });
        t.Insert(new[] { SqlValue.FromInteger(3), SqlValue.FromInteger(2), SqlValue.FromInteger(5) });
        var ctx = new ExecutionContext(store);
        var scan = new TableScanNode("t");
        // Sort to be sure
        var sort = new SortNode(scan, new[] { new SortKey(new ColumnExpr("grp"), SortDirection.Ascending) });
        var agg = new StreamAggregateNode(sort,
            groupKeys: new Expr[] { new ColumnExpr("grp") },
            aggregates: new[] { new AggregateSpec(AggregateFunctionKind.Sum, new Expr[] { new ColumnExpr("val") }, "s") });
        var rows = Drain(agg, ctx);
        Assert.Equal(2, rows.Count);
        Assert.Equal(1L, rows[0][0].AsInteger);
        Assert.Equal(30L, rows[0][1].AsInteger);
        Assert.Equal(2L, rows[1][0].AsInteger);
        Assert.Equal(5L, rows[1][1].AsInteger);
    }
}
