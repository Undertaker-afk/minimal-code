using MiniSql.Planner.ExpressionTree;
using MiniSql.Planner.LogicalPlans;

namespace MiniSql.Planner.Explain;

/// <summary>
/// Renders a logical plan as a human-readable indented EXPLAIN text.
/// </summary>
public static class ExplainPlan
{
    public static string Render(Plan plan, int indent = 0)
    {
        var ind = new string(' ', indent * 2);
        return plan switch
        {
            TableScan ts => $"{ind}SCAN TABLE {ts.TableName}\n",
            IndexScan iscan => $"{ind}SEARCH TABLE {iscan.TableName} USING INDEX {iscan.IndexName}\n",
            Filter f => $"{ind}FILTER ({ExprFormatter.Format(f.Predicate)})\n" + Render(f.Input, indent + 1),
            Project p => $"{ind}PROJECT [{string.Join(", ", p.OutputExpressions.Select(e => e == null ? "*" : ExprFormatter.Format(e)))}]\n" + Render(p.Input, indent + 1),
            Join j => $"{ind}JOIN {j.JoinType} ({j.Algorithm})\n" +
                      (j.Predicate != null ? $"{ind}  ON ({ExprFormatter.Format(j.Predicate)})\n" : "") +
                      string.Concat(j.Inputs.Select(inp => Render(inp, indent + 1))),
            Aggregate a => $"{ind}AGGREGATE\n" +
                           (a.GroupByExpressions.Count > 0 ? $"{ind}  GROUP BY [{string.Join(", ", a.GroupByExpressions.Where(g => g != null).Select(g => ExprFormatter.Format(g!)))}]\n" : "") +
                           $"{ind}  AGG [{string.Join(", ", a.Aggregates.Select(x => $"{ExprFormatter.Format(x.Aggr)} AS {x.Alias}"))}]\n" +
                           Render(a.Input, indent + 1),
            Sort s => $"{ind}SORT [{string.Join(", ", s.OrderByExpressions.Select(o => $"{ExprFormatter.Format(o.Expr)}{(o.Descending ? " DESC" : "")}"))}]\n" + Render(s.Input, indent + 1),
            Limit l => $"{ind}LIMIT {l.RowCount?.ToString() ?? "NULL"} OFFSET {l.Offset?.ToString() ?? "0"}\n" + Render(l.Input, indent + 1),
            Distinct d => $"{ind}DISTINCT [{string.Join(", ", (d.DistinctExpressions ?? Array.Empty<Expr>()).Select(ExprFormatter.Format))}]\n" + Render(d.Input, indent + 1),
            Union u => $"{ind}UNION{(u.All ? " ALL" : "")}\n" + Render(u.Left, indent + 1) + Render(u.Right, indent + 1),
            Values v => $"{ind}VALUES (rows={v.Rows.Count})\n",
            _ => $"{ind}UNKNOWN\n",
        };
    }
}