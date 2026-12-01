using MiniSql.Core;
using MiniSql.Execution.Expressions;
using MiniSql.Execution.Plan;
using MiniSql.Execution.Tables;
using Xunit;
using ExecutionContext = MiniSql.Execution.Plan.ExecutionContext;

namespace MiniSql.Execution.Tests;

public class Hidden08
{
    private static ExecutionContext Setup()
    {
        var store = new TableStore();
        var t = store.CreateTable("t", new[]
        {
            new TableColumnDef("v", null, TypeAffinity.Integer),
        });
        long?[] vals = { 3, null, 1, 5, null, 2 };
        for (int i = 0; i < vals.Length; i++)
            t.Insert(new[] { vals[i] is long v ? SqlValue.FromInteger(v) : SqlValue.Null });
        return new ExecutionContext(store);
    }

    private static string Order(PlanNode node, ExecutionContext ctx)
    {
        var outp = new List<string>();
        node.Open(ctx);
        try { Row? r; while ((r = node.Next(ctx)) != null) outp.Add(r[r.Count - 1].IsNull ? "N" : r[r.Count - 1].AsInteger.ToString()); }
        finally { node.Close(ctx); }
        return string.Join(",", outp);
    }

    public static IEnumerable<object[]> Cases() => new[]
    {
        new object[] { SortDirection.Ascending, NullOrdering.Default, "N,N,1,2,3,5" },
        new object[] { SortDirection.Descending, NullOrdering.Default, "5,3,2,1,N,N" },
        new object[] { SortDirection.Descending, NullOrdering.NullsLast, "5,3,2,1,N,N" },
        new object[] { SortDirection.Descending, NullOrdering.NullsFirst, "N,N,5,3,2,1" },
        new object[] { SortDirection.Ascending, NullOrdering.NullsLast, "1,2,3,5,N,N" },
        new object[] { SortDirection.Ascending, NullOrdering.NullsFirst, "N,N,1,2,3,5" },
    };

    [Theory]
    [MemberData(nameof(Cases))]
    public void SortNode_NullPlacement(SortDirection dir, NullOrdering nulls, string expected)
    {
        var ctx = Setup();
        var node = new SortNode(new TableScanNode("t"), new[] { new SortKey(new ColumnExpr("v"), dir, nulls) });
        Assert.Equal(expected, Order(node, ctx));
    }

    [Theory]
    [MemberData(nameof(Cases))]
    public void ExternalMergeSort_NullPlacement_WithSpills(SortDirection dir, NullOrdering nulls, string expected)
    {
        var ctx = Setup();
        var node = new ExternalMergeSortNode(new TableScanNode("t"), new[] { new SortKey(new ColumnExpr("v"), dir, nulls) }, spillLimitRows: 2);
        Assert.Equal(expected, Order(node, ctx));
    }
}
