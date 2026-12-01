using MiniSql.Core;
using MiniSql.Execution.Expressions;
using MiniSql.Execution.Plan;
using MiniSql.Execution.Tables;
using Xunit;
using ExecutionContext = MiniSql.Execution.Plan.ExecutionContext;

namespace MiniSql.Execution.Tests;

public class JoinTests
{
    private static (ExecutionContext ctx, TableStore store) Setup()
    {
        var store = new TableStore();
        var left = store.CreateTable("left_t", new[]
        {
            new TableColumnDef("id", null, TypeAffinity.Integer, true, true),
            new TableColumnDef("name", null, TypeAffinity.Text),
        });
        left.Insert(new[] { SqlValue.FromInteger(1), SqlValue.FromText("a") });
        left.Insert(new[] { SqlValue.FromInteger(2), SqlValue.FromText("b") });
        left.Insert(new[] { SqlValue.FromInteger(3), SqlValue.FromText("c") });

        var right = store.CreateTable("right_t", new[]
        {
            new TableColumnDef("rid", null, TypeAffinity.Integer, true, true),
            new TableColumnDef("lid", null, TypeAffinity.Integer),
            new TableColumnDef("val", null, TypeAffinity.Integer),
        });
        right.Insert(new[] { SqlValue.FromInteger(10), SqlValue.FromInteger(1), SqlValue.FromInteger(100) });
        right.Insert(new[] { SqlValue.FromInteger(20), SqlValue.FromInteger(2), SqlValue.FromInteger(200) });
        right.Insert(new[] { SqlValue.FromInteger(30), SqlValue.FromInteger(4), SqlValue.FromInteger(400) });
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
    public void NestedLoopJoin_Inner()
    {
        var (ctx, _) = Setup();
        var join = new NestedLoopJoinNode(
            new TableScanNode("left_t"),
            new TableScanNode("right_t"),
            JoinType.Inner,
            new BinaryExpr(BinaryOperator.Equal, new ColumnExpr("id"), new ColumnExpr("lid")));
        var rows = Drain(join, ctx).OrderBy(r => r[0].AsInteger).ToList();
        Assert.Equal(2, rows.Count);
        // left_t: rowid,id,name? TableScanNode default includeRowId=true -> [rowid,id,name]
        // right_t: [rowid,rid,lid,val]
        Assert.Equal(1L, rows[0][1].AsInteger); // id
        Assert.Equal("a", rows[0][2].AsText);
        Assert.Equal(1L, rows[0][5].AsInteger); // lid
        Assert.Equal(100L, rows[0][6].AsInteger); // val
    }

    [Fact]
    public void NestedLoopJoin_Left()
    {
        var (ctx, _) = Setup();
        var join = new NestedLoopJoinNode(
            new TableScanNode("left_t"),
            new TableScanNode("right_t"),
            JoinType.Left,
            new BinaryExpr(BinaryOperator.Equal, new ColumnExpr("id"), new ColumnExpr("lid")));
        var rows = Drain(join, ctx).OrderBy(r => r[1].AsInteger).ToList();
        Assert.Equal(3, rows.Count);
        var c = rows.Single(r => r[1].AsInteger == 3);
        Assert.True(c[3].IsNull); // right rowid null
        Assert.True(c[4].IsNull); // rid null
    }

    [Fact]
    public void NestedLoopJoin_Cross()
    {
        var (ctx, _) = Setup();
        var join = new NestedLoopJoinNode(
            new TableScanNode("left_t"),
            new TableScanNode("right_t"),
            JoinType.Cross,
            null);
        var rows = Drain(join, ctx);
        Assert.Equal(9, rows.Count); // 3 x 3
    }

    [Fact]
    public void HashJoinNode_Inner()
    {
        var (ctx, _) = Setup();
        var join = new HashJoinNode(
            new TableScanNode("left_t"),
            new TableScanNode("right_t"),
            JoinType.Inner,
            new Expr[] { new ColumnExpr("id") },
            new Expr[] { new ColumnExpr("lid") });
        var rows = Drain(join, ctx).OrderBy(r => r[1].AsInteger).ToList();
        Assert.Equal(2, rows.Count);
        Assert.Equal(1L, rows[0][1].AsInteger);
        Assert.Equal(2L, rows[1][1].AsInteger);
        Assert.Equal(100L, rows[0][6].AsInteger);
    }

    [Fact]
    public void HashJoinNode_Left()
    {
        var (ctx, _) = Setup();
        var join = new HashJoinNode(
            new TableScanNode("left_t"),
            new TableScanNode("right_t"),
            JoinType.Left,
            new Expr[] { new ColumnExpr("id") },
            new Expr[] { new ColumnExpr("lid") });
        var rows = Drain(join, ctx).OrderBy(r => r[1].AsInteger).ToList();
        Assert.Equal(3, rows.Count);
        var unmatched = rows.Single(r => r[1].AsInteger == 3);
        Assert.True(unmatched[4].IsNull);
    }

    [Fact]
    public void SetOp_Union_UnionAll_Intersect_Except()
    {
        var store = new TableStore();
        var a = store.CreateTable("a", new[] { new TableColumnDef("x", null, TypeAffinity.Integer) });
        a.Insert(new[] { SqlValue.FromInteger(1) });
        a.Insert(new[] { SqlValue.FromInteger(2) });
        a.Insert(new[] { SqlValue.FromInteger(2) });
        var b = store.CreateTable("b", new[] { new TableColumnDef("x", null, TypeAffinity.Integer) });
        b.Insert(new[] { SqlValue.FromInteger(2) });
        b.Insert(new[] { SqlValue.FromInteger(3) });

        PlanNode ScanX(string table) => new ProjectNode(new TableScanNode(table), new[] { new ProjectItem(new ColumnExpr("x"), "x") });
        List<long> Vals(List<Row> rows) => rows.Select(r => r[0].AsInteger).OrderBy(x => x).ToList();

        var ctx1 = new ExecutionContext(store);
        var u = Drain(new SetOpNode(ScanX("a"), ScanX("b"), SetOpKind.Union), ctx1);
        Assert.Equal(new long[] { 1, 2, 3 }, Vals(u));

        var ctx2 = new ExecutionContext(store);
        var ua = Drain(new SetOpNode(ScanX("a"), ScanX("b"), SetOpKind.UnionAll), ctx2);
        Assert.Equal(new long[] { 1, 2, 2, 2, 3 }, Vals(ua));

        var ctx3 = new ExecutionContext(store);
        var inter = Drain(new SetOpNode(ScanX("a"), ScanX("b"), SetOpKind.Intersect), ctx3);
        Assert.Equal(new long[] { 2 }, Vals(inter));

        var ctx4 = new ExecutionContext(store);
        var exc = Drain(new SetOpNode(ScanX("a"), ScanX("b"), SetOpKind.Except), ctx4);
        Assert.Equal(new long[] { 1 }, Vals(exc));
    }
}
