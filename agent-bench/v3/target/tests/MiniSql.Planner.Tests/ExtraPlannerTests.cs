using MiniSql.Core;
using MiniSql.Planner.Explain;
using MiniSql.Planner.ExpressionTree;
using MiniSql.Planner.IndexSupport;
using MiniSql.Planner.LogicalPlans;
using MiniSql.Planner.PlanBuilder;
using MiniSql.Planner.Rules;
using MiniSql.Planner.Statistics;
using MiniSql.Planner.Validation;
using Xunit;

namespace MiniSql.Planner.Tests;

public class ExtraPlannerTests
{
    [Fact]
    public void ExprEquivalence_StructurallyEqual_ColumnsIgnoreCase()
    {
        var a = new ColumnExpr(new ColumnRef("Users", "Id"));
        var b = new ColumnExpr(new ColumnRef("users", "id"));
        Assert.True(ExprEquivalence.StructurallyEqual(a, b));
    }

    [Fact]
    public void ExprEquivalence_ContainsColumn_Works()
    {
        var expr = new BinaryExpr(new ColumnExpr(new ColumnRef(null, "age")), BinaryOp.Greater, new LiteralExpr(SqlValue.FromInteger(18)));
        Assert.True(ExprEquivalence.ContainsColumn(expr, "age"));
        Assert.False(ExprEquivalence.ContainsColumn(expr, "name"));
    }

    [Fact]
    public void ExprEquivalence_IsConstantExpression()
    {
        var c = new BinaryExpr(new LiteralExpr(SqlValue.FromInteger(1)), BinaryOp.Add, new LiteralExpr(SqlValue.FromInteger(2)));
        Assert.True(ExprEquivalence.IsConstantExpression(c));
        var nc = new ColumnExpr(new ColumnRef(null, "x"));
        Assert.False(ExprEquivalence.IsConstantExpression(nc));
    }

    [Fact]
    public void ExpressionNormalizer_DoubleNegation_Removed()
    {
        var norm = new ExpressionNormalizer();
        var inner = new ColumnExpr(new ColumnRef(null, "flag"));
        var expr = new UnaryExpr(UnaryOp.Not, new UnaryExpr(UnaryOp.Not, inner));
        var res = expr.Accept(norm);
        Assert.IsType<ColumnExpr>(res);
    }

    [Fact]
    public void ExpressionNormalizer_DeMorgan_NotAnd()
    {
        var norm = new ExpressionNormalizer();
        var a = new ColumnExpr(new ColumnRef(null, "a"));
        var b = new ColumnExpr(new ColumnRef(null, "b"));
        var expr = new UnaryExpr(UnaryOp.Not, new BinaryExpr(a, BinaryOp.And, b));
        var res = expr.Accept(norm);
        Assert.IsType<BinaryExpr>(res);
        var be = (BinaryExpr)res;
        Assert.Equal(BinaryOp.Or, be.Op);
    }

    [Fact]
    public void ExpressionNormalizer_LiteralOnLeft_CommutativeFlip()
    {
        var norm = new ExpressionNormalizer();
        var col = new ColumnExpr(new ColumnRef(null, "x"));
        var lit = new LiteralExpr(SqlValue.FromInteger(5));
        var expr = new BinaryExpr(lit, BinaryOp.Greater, col);
        var res = expr.Accept(norm);
        Assert.IsType<BinaryExpr>(res);
        var be = (BinaryExpr)res;
        Assert.Equal(BinaryOp.Less, be.Op);
        Assert.IsType<ColumnExpr>(be.Left);
    }

    [Fact]
    public void ExprNodeCounter_Counts()
    {
        var expr = new BinaryExpr(
            new ColumnExpr(new ColumnRef(null, "a")),
            BinaryOp.Add,
            new LiteralExpr(SqlValue.FromInteger(1)));
        var counter = new ExprNodeCounter();
        expr.Accept(counter);
        Assert.Equal(1, counter.ColumnCount);
        Assert.Equal(1, counter.LiteralCount);
        Assert.Equal(1, counter.BinaryCount);
        Assert.True(counter.Total >= 3);
    }

    [Fact]
    public void ColumnSubstitutor_ReplacesColumn()
    {
        var expr = new ColumnExpr(new ColumnRef(null, "x"));
        var sub = new ColumnSubstitutor(c => c.Column.ColumnName == "x" ? new LiteralExpr(SqlValue.FromInteger(42)) : null);
        var res = expr.Accept(sub);
        Assert.IsType<LiteralExpr>(res);
    }

    [Fact]
    public void RuleUtilities_FoldConstants_Binary()
    {
        var expr = new BinaryExpr(new LiteralExpr(SqlValue.FromInteger(2)), BinaryOp.Add, new LiteralExpr(SqlValue.FromInteger(3)));
        var folded = RuleUtilities.FoldConstants(expr);
        Assert.IsType<LiteralExpr>(folded);
        Assert.Equal(5L, ((LiteralExpr)folded).Value.AsInteger);
    }

    [Fact]
    public void RuleUtilities_TryEvaluateConstant_Literal()
    {
        var ok = RuleUtilities.TryEvaluateConstant(new LiteralExpr(SqlValue.FromInteger(7)), out var v);
        Assert.True(ok);
        Assert.Equal(7L, v.AsInteger);
    }

    [Fact]
    public void PredicateSimplifier_AndFalse()
    {
        var sim = new PredicateSimplifier();
        var expr = new BinaryExpr(new LiteralExpr(SqlValue.FromInteger(1)), BinaryOp.And, new LiteralExpr(SqlValue.FromInteger(0)));
        var res = expr.Accept(sim);
        Assert.IsType<LiteralExpr>(res);
        Assert.Equal(0L, ((LiteralExpr)res).Value.AsInteger);
    }

    [Fact]
    public void PredicateSimplifier_DoubleNot()
    {
        var sim = new PredicateSimplifier();
        var col = new ColumnExpr(new ColumnRef(null, "x"));
        var expr = new UnaryExpr(UnaryOp.Not, new UnaryExpr(UnaryOp.Not, col));
        var res = expr.Accept(sim);
        Assert.IsType<ColumnExpr>(res);
    }

    [Fact]
    public void ConstantFoldRewriter_Simplifies()
    {
        var cf = new ConstantFoldRewriter();
        var expr = new BinaryExpr(new LiteralExpr(SqlValue.FromInteger(1)), BinaryOp.Add, new LiteralExpr(SqlValue.FromInteger(2)));
        var res = cf.Rewrite(expr);
        Assert.IsType<LiteralExpr>(res);
    }

    [Fact]
    public void PlanBuilder_FluentChain()
    {
        var plan = QueryPlanBuilder.Scan("users")
            .Filter(new BinaryExpr(new ColumnExpr(new ColumnRef(null, "age")), BinaryOp.Greater, new LiteralExpr(SqlValue.FromInteger(18))))
            .ProjectColumns("id", "name")
            .SortBy(new ColumnExpr(new ColumnRef(null, "id")))
            .Limit(10, 2)
            .Build();
        Assert.IsType<Limit>(plan);
    }

    [Fact]
    public void PlanValidator_AcceptsSimpleScan()
    {
        var plan = QueryPlanBuilder.Scan("t").Build();
        var v = new PlanValidator();
        Assert.True(v.Validate(plan));
    }

    [Fact]
    public void PlanValidator_RejectsInvalidJoin()
    {
        var bad = new Join(Array.Empty<Plan>(), JoinType.Inner, null, JoinAlgorithm.NestedLoops);
        var v = new PlanValidator();
        Assert.False(v.Validate(bad));
    }

    [Fact]
    public void StatsCatalog_AddAndGet()
    {
        var catalog = new StatsCatalog();
        catalog.SetTableStats("t1", new TableStats("t1", 1000));
        Assert.True(catalog.TryGet("t1", out var ts));
        Assert.NotNull(ts);
        Assert.Equal(1000L, ts!.RowCount);
    }

    [Fact]
    public void QueryOptimizer_Optimize_Scan()
    {
        var opt = new QueryOptimizer();
        var plan = QueryPlanBuilder.Scan("t").Build();
        var res = opt.Optimize(plan);
        Assert.NotNull(res.OptimizedPlan);
    }
}
