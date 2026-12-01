using System.Globalization;
using System.Text;
using System.Text.RegularExpressions;
using MiniSql.Core;

namespace MiniSql.Cli;

/// <summary>
/// Simple in-memory <see cref="IDatabase"/> used by CLI tests and as a default
/// offline database. It supports a small SQL subset sufficient for exercising the
/// shell: CREATE TABLE, DROP TABLE, INSERT, SELECT, DELETE, UPDATE, and basic
/// schema introspection. It is not a full SQL engine.
/// </summary>
public sealed class FakeDatabase : IDatabase
{
    private sealed class Table
    {
        public Table(string name, List<ColumnDef> columns)
        {
            Name = name;
            Columns = columns;
        }

        public string Name { get; }
        public List<ColumnDef> Columns { get; }
        public List<Row> Rows { get; } = new();
        public long NextRowId { get; set; } = 1;
    }

    private sealed record ColumnDef(string Name, SqlType? DeclaredType, string DeclaredTypeName);

    private readonly Dictionary<string, Table> _tables = new(StringComparer.OrdinalIgnoreCase);
    private bool _inTransaction;
    private bool _disposed;

    /// <summary>Creates an empty fake database.</summary>
    public FakeDatabase()
    {
    }

    /// <summary>Creates a fake database pre-populated with tables and rows.</summary>
    public FakeDatabase(IEnumerable<(string Name, IReadOnlyList<ResultColumn> Columns, IReadOnlyList<Row> Rows)> tables)
    {
        ArgumentNullException.ThrowIfNull(tables);
        foreach (var t in tables)
        {
            var cols = t.Columns.Select(c => new ColumnDef(c.Name, c.DeclaredType, c.DeclaredType?.ToString().ToUpperInvariant() ?? "TEXT")).ToList();
            var table = new Table(t.Name, cols);
            foreach (var row in t.Rows)
            {
                table.Rows.Add(NormalizeRow(row, cols.Count));
            }

            table.NextRowId = table.Rows.Count + 1;
            _tables[t.Name] = table;
        }
    }

    /// <inheritdoc />
    public bool InTransaction => _inTransaction;

    /// <summary>Optional hook invoked for each executed SQL string.</summary>
    public Action<string>? OnExecute { get; set; }

    /// <inheritdoc />
    public IReadOnlyList<string> TableNames()
    {
        ThrowIfDisposed();
        return _tables.Keys.OrderBy(k => k, StringComparer.OrdinalIgnoreCase).ToArray();
    }

    /// <summary>Returns column metadata for a table, or null if missing.</summary>
    public IReadOnlyList<ResultColumn>? GetTableColumns(string tableName)
    {
        ThrowIfDisposed();
        if (!_tables.TryGetValue(tableName, out var table))
        {
            return null;
        }

        return table.Columns.Select(c => new ResultColumn(c.Name, c.DeclaredType)).ToArray();
    }

    /// <summary>Returns all rows for a table, or null if missing.</summary>
    public IReadOnlyList<Row>? GetTableRows(string tableName)
    {
        ThrowIfDisposed();
        if (!_tables.TryGetValue(tableName, out var table))
        {
            return null;
        }

        return table.Rows.ToArray();
    }

    /// <summary>Returns the SQL CREATE statement for a table, or null.</summary>
    public string? GetSchema(string tableName)
    {
        ThrowIfDisposed();
        if (!_tables.TryGetValue(tableName, out var table))
        {
            return null;
        }

        var cols = string.Join(", ", table.Columns.Select(c => $"{QuoteIdent(c.Name)} {c.DeclaredTypeName}"));
        return $"CREATE TABLE {QuoteIdent(table.Name)} ({cols});";
    }

    /// <inheritdoc />
    public QueryResult Execute(string sql, IReadOnlyList<SqlValue>? parameters = null)
    {
        ThrowIfDisposed();
        ArgumentNullException.ThrowIfNull(sql);
        OnExecute?.Invoke(sql);

        var trimmed = StripLeadingComments(sql).Trim();
        if (trimmed.Length == 0)
        {
            return QueryResult.Affected(0);
        }

        // Strip trailing semicolon for dispatch.
        var command = TrimTrailingSemicolon(trimmed);
        var lead = FirstToken(command).ToUpperInvariant();
        try
        {
            return lead switch
            {
                "SELECT" => ExecuteSelect(command),
                "INSERT" => ExecuteInsert(command),
                "CREATE" => ExecuteCreate(command),
                "DROP" => ExecuteDrop(command),
                "DELETE" => ExecuteDelete(command),
                "UPDATE" => ExecuteUpdate(command),
                "BEGIN" => ExecuteBegin(),
                "COMMIT" => ExecuteCommit(),
                "ROLLBACK" => ExecuteRollback(),
                _ => throw new DbException(DbErrorCode.Error, $"fake database does not support SQL: {lead}"),
            };
        }
        catch (DbException)
        {
            throw;
        }
        catch (Exception ex)
        {
            throw new DbException(DbErrorCode.Error, ex.Message, ex);
        }
    }

    private QueryResult ExecuteBegin()
    {
        if (_inTransaction)
        {
            throw new DbException(DbErrorCode.Error, "transaction already active");
        }

        _inTransaction = true;
        return QueryResult.Affected(0);
    }

    private QueryResult ExecuteCommit()
    {
        if (!_inTransaction)
        {
            throw new DbException(DbErrorCode.Error, "no transaction is active");
        }

        _inTransaction = false;
        return QueryResult.Affected(0);
    }

    private QueryResult ExecuteRollback()
    {
        if (!_inTransaction)
        {
            throw new DbException(DbErrorCode.Error, "no transaction is active");
        }

        _inTransaction = false;
        return QueryResult.Affected(0);
    }

    private QueryResult ExecuteCreate(string command)
    {
        var m = Regex.Match(command,
            @"^\s*CREATE\s+TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?(?:""?([A-Za-z_][A-Za-z0-9_]*)""?|([A-Za-z_][A-Za-z0-9_]*))\s*\((.*)\)\s*$",
            RegexOptions.IgnoreCase | RegexOptions.Singleline);
        if (!m.Success)
        {
            throw new DbException(DbErrorCode.Syntax, "unsupported CREATE TABLE syntax in fake database");
        }

        var name = m.Groups[1].Success ? m.Groups[1].Value : m.Groups[2].Value;
        var ifNotExists = Regex.IsMatch(command, @"\bIF\s+NOT\s+EXISTS\b", RegexOptions.IgnoreCase);
        if (_tables.ContainsKey(name))
        {
            if (ifNotExists)
            {
                return QueryResult.Affected(0);
            }

            throw DbException.Constraint($"table {name} already exists");
        }

        var colDefs = ParseColumnDefs(m.Groups[3].Value);
        _tables[name] = new Table(name, colDefs);
        return QueryResult.Affected(0);
    }

    private QueryResult ExecuteDrop(string command)
    {
        var m = Regex.Match(command,
            @"^\s*DROP\s+TABLE\s+(?:IF\s+EXISTS\s+)?(?:""?([A-Za-z_][A-Za-z0-9_]*)""?|([A-Za-z_][A-Za-z0-9_]*))\s*$",
            RegexOptions.IgnoreCase | RegexOptions.Singleline);
        if (!m.Success)
        {
            throw new DbException(DbErrorCode.Syntax, "unsupported DROP TABLE syntax in fake database");
        }

        var name = m.Groups[1].Success ? m.Groups[1].Value : m.Groups[2].Value;
        var ifExists = Regex.IsMatch(command, @"\bIF\s+EXISTS\b", RegexOptions.IgnoreCase);
        if (!_tables.Remove(name) && !ifExists)
        {
            throw DbException.NotFound("table", name);
        }

        return QueryResult.Affected(0);
    }

    private QueryResult ExecuteInsert(string command)
    {
        var m = Regex.Match(command,
            @"^\s*INSERT\s+INTO\s+(?:""?([A-Za-z_][A-Za-z0-9_]*)""?|([A-Za-z_][A-Za-z0-9_]*))\s*(?:\(([^)]*)\)\s*)?VALUES\s*(\(.*\))\s*$",
            RegexOptions.IgnoreCase | RegexOptions.Singleline);
        if (!m.Success)
        {
            throw new DbException(DbErrorCode.Syntax, "unsupported INSERT syntax in fake database");
        }

        var name = m.Groups[1].Success ? m.Groups[1].Value : m.Groups[2].Value;
        if (!_tables.TryGetValue(name, out var table))
        {
            throw DbException.NotFound("table", name);
        }

        var targetColumns = ParseColumnNameList(m.Groups[3].Value);
        var rows = ParseValueTuples(m.Groups[4].Value);
        long affected = 0;
        long? lastId = null;
        foreach (var tuple in rows)
        {
            var row = BuildInsertRow(table, targetColumns, tuple);
            table.Rows.Add(row);
            lastId = table.NextRowId++;
            affected++;
        }

        return QueryResult.Affected(affected, lastId);
    }

    private QueryResult ExecuteSelect(string command)
    {
        // Very small SELECT subset: SELECT <cols|*> FROM <table> [WHERE <col> = <lit>] [ORDER BY <col> [ASC|DESC]] [LIMIT <n>]
        var m = Regex.Match(command,
            @"^\s*SELECT\s+(?<cols>.+?)\s+FROM\s+(?:""?(?<table>[A-Za-z_][A-Za-z0-9_]*)""?|(?<table>[A-Za-z_][A-Za-z0-9_]*))(?<tail>.*)$",
            RegexOptions.IgnoreCase | RegexOptions.Singleline);
        if (!m.Success)
        {
            // Support SELECT literal without FROM: SELECT 1;
            var lit = Regex.Match(command, @"^\s*SELECT\s+(?<expr>.+)\s*$", RegexOptions.IgnoreCase | RegexOptions.Singleline);
            if (lit.Success)
            {
                return ExecuteSelectLiteral(lit.Groups["expr"].Value.Trim());
            }

            throw new DbException(DbErrorCode.Syntax, "unsupported SELECT syntax in fake database");
        }

        var tableName = m.Groups["table"].Value;
        if (!_tables.TryGetValue(tableName, out var table))
        {
            throw DbException.NotFound("table", tableName);
        }

        var tail = m.Groups["tail"].Value;
        var where = ParseWhere(tail, table);
        var order = ParseOrderBy(tail, table);
        var limit = ParseLimit(tail);

        var selectedCols = ParseSelectColumns(m.Groups["cols"].Value, table);
        IEnumerable<Row> source = table.Rows;
        if (where is not null)
        {
            source = source.Where(where);
        }

        if (order is not null)
        {
            source = order(source);
        }

        if (limit.HasValue)
        {
            source = source.Take(limit.Value);
        }

        var resultRows = source.Select(r => ProjectRow(r, selectedCols, table)).ToArray();
        var resultCols = selectedCols.Select(c => c.Index >= 0
            ? new ResultColumn(table.Columns[c.Index].Name, table.Columns[c.Index].DeclaredType)
            : new ResultColumn(c.Label, c.Type)).ToArray();
        return new QueryResult(resultCols, resultRows);
    }

    private static QueryResult ExecuteSelectLiteral(string expr)
    {
        var parts = SplitTopLevel(expr, ',');
        var cols = new List<ResultColumn>();
        var vals = new List<SqlValue>();
        for (int i = 0; i < parts.Count; i++)
        {
            var p = parts[i].Trim();
            var v = ParseLiteral(p);
            cols.Add(new ResultColumn(ColumnLabel(p, i)));
            vals.Add(v);
        }

        return new QueryResult(cols, new[] { new Row(vals) });
    }

    private QueryResult ExecuteDelete(string command)
    {
        var m = Regex.Match(command,
            @"^\s*DELETE\s+FROM\s+(?:""?([A-Za-z_][A-Za-z0-9_]*)""?|([A-Za-z_][A-Za-z0-9_]*))(?<tail>.*)$",
            RegexOptions.IgnoreCase | RegexOptions.Singleline);
        if (!m.Success)
        {
            throw new DbException(DbErrorCode.Syntax, "unsupported DELETE syntax in fake database");
        }

        var tableName = m.Groups[1].Success ? m.Groups[1].Value : m.Groups[2].Value;
        if (!_tables.TryGetValue(tableName, out var table))
        {
            throw DbException.NotFound("table", tableName);
        }

        var where = ParseWhere(m.Groups["tail"].Value, table);
        if (where is null)
        {
            var count = table.Rows.Count;
            table.Rows.Clear();
            return QueryResult.Affected(count);
        }

        var kept = table.Rows.Where(r => !where(r)).ToList();
        var removed = table.Rows.Count - kept.Count;
        table.Rows.Clear();
        table.Rows.AddRange(kept);
        return QueryResult.Affected(removed);
    }

    private QueryResult ExecuteUpdate(string command)
    {
        var m = Regex.Match(command,
            @"^\s*UPDATE\s+(?:""?([A-Za-z_][A-Za-z0-9_]*)""?|([A-Za-z_][A-Za-z0-9_]*))\s+SET\s+(?<set>.+?)(?<tail>\s+WHERE\s+.+)?\s*$",
            RegexOptions.IgnoreCase | RegexOptions.Singleline);
        if (!m.Success)
        {
            throw new DbException(DbErrorCode.Syntax, "unsupported UPDATE syntax in fake database");
        }

        var tableName = m.Groups[1].Success ? m.Groups[1].Value : m.Groups[2].Value;
        if (!_tables.TryGetValue(tableName, out var table))
        {
            throw DbException.NotFound("table", tableName);
        }

        var assignments = ParseAssignments(m.Groups["set"].Value, table);
        var where = ParseWhere(m.Groups["tail"].Value, table);
        long affected = 0;
        for (int i = 0; i < table.Rows.Count; i++)
        {
            var row = table.Rows[i];
            if (where is not null && !where(row))
            {
                continue;
            }

            var values = row.Values.ToArray();
            foreach (var a in assignments)
            {
                values[a.ColumnIndex] = a.Value;
            }

            table.Rows[i] = new Row(values);
            affected++;
        }

        return QueryResult.Affected(affected);
    }

    private sealed record SelectCol(int Index, string Label, SqlType? Type);

    private List<SelectCol> ParseSelectColumns(string colsText, Table table)
    {
        var parts = SplitTopLevel(colsText, ',');
        var result = new List<SelectCol>(parts.Count);
        for (int i = 0; i < parts.Count; i++)
        {
            var raw = parts[i].Trim();
            if (raw == "*")
            {
                for (int c = 0; c < table.Columns.Count; c++)
                {
                    result.Add(new SelectCol(c, table.Columns[c].Name, table.Columns[c].DeclaredType));
                }

                continue;
            }

            var unquoted = UnquoteIdent(raw);
            int idx = table.Columns.FindIndex(c => string.Equals(c.Name, unquoted, StringComparison.OrdinalIgnoreCase));
            if (idx >= 0)
            {
                result.Add(new SelectCol(idx, table.Columns[idx].Name, table.Columns[idx].DeclaredType));
            }
            else
            {
                // Literal or expression fallback.
                var v = TryParseLiteral(raw, out var lit) ? lit : SqlValue.FromText(raw);
                result[^1] = new SelectCol(-1 - EncodeLiteralIndex(raw), ColumnLabel(raw, i), v.IsNull ? null : v.Type);
            }
        }

        return result;
    }

    // We encode literal expressions by storing a negative marker that we can map back through a simple cache.
    // Simpler: keep a parallel list in projection via closure is not possible with this shape. Instead,
    // re-parse literal at projection time by carrying the raw in label only when it was an expression; but
    // label may be aliased in future. For our small fake DB, keep a dictionary on instance.
    private readonly Dictionary<int, SqlValue> _literalCache = new();
    private int _literalSeq;

    private int EncodeLiteralIndex(string litOrText)
    {
        var id = ++_literalSeq;
        _literalCache[id] = TryParseLiteral(litOrText, out var lit) ? lit : SqlValue.FromText(litOrText);
        return id;
    }

    private static string ColumnLabel(string raw, int index)
    {
        var trimmed = raw.Trim();
        if (trimmed.Length == 0)
        {
            return "column" + (index + 1).ToString(CultureInfo.InvariantCulture);
        }

        return trimmed;
    }

    private Row ProjectRow(Row source, List<SelectCol> cols, Table table)
    {
        var values = new SqlValue[cols.Count];
        for (int i = 0; i < cols.Count; i++)
        {
            var c = cols[i];
            if (c.Index >= 0)
            {
                values[i] = c.Index < source.Count ? source[c.Index] : SqlValue.Null;
            }
            else
            {
                var litId = -1 - c.Index;
                values[i] = _literalCache.TryGetValue(litId, out var v) ? v : SqlValue.Null;
            }
        }

        return new Row(values);
    }

    private static Func<Row, bool>? ParseWhere(string tail, Table table)
    {
        var m = Regex.Match(tail, @"\bWHERE\s+(?<a>""?[A-Za-z_][A-Za-z0-9_]*""?)\s*(?<op>=|<>|!=)\s*(?<b>.+?)(?:\s+ORDER\s+BY\b|\s+LIMIT\b|$)",
            RegexOptions.IgnoreCase | RegexOptions.Singleline);
        if (!m.Success)
        {
            return null;
        }

        var colName = UnquoteIdent(m.Groups["a"].Value);
        int idx = table.Columns.FindIndex(c => string.Equals(c.Name, colName, StringComparison.OrdinalIgnoreCase));
        if (idx < 0)
        {
            throw DbException.NotFound("column", colName);
        }

        var op = m.Groups["op"].Value;
        var lit = ParseLiteral(m.Groups["b"].Value.Trim());
        return row =>
        {
            var left = idx < row.Count ? row[idx] : SqlValue.Null;
            int cmp = SqlValue.Compare(left, lit, StringComparer.OrdinalIgnoreCase);
            return op == "=" ? cmp == 0 : cmp != 0;
        };
    }

    private static Func<IEnumerable<Row>, IEnumerable<Row>>? ParseOrderBy(string tail, Table table)
    {
        var m = Regex.Match(tail, @"\bORDER\s+BY\s+(?<c>""?[A-Za-z_][A-Za-z0-9_]*""?)(?:\s+(?<dir>ASC|DESC))?", RegexOptions.IgnoreCase | RegexOptions.Singleline);
        if (!m.Success)
        {
            return null;
        }

        var colName = UnquoteIdent(m.Groups["c"].Value);
        int idx = table.Columns.FindIndex(c => string.Equals(c.Name, colName, StringComparison.OrdinalIgnoreCase));
        if (idx < 0)
        {
            throw DbException.NotFound("column", colName);
        }

        bool desc = string.Equals(m.Groups["dir"].Value, "DESC", StringComparison.OrdinalIgnoreCase);
        return rows => desc
            ? rows.OrderByDescending(r => idx < r.Count ? r[idx] : SqlValue.Null)
            : rows.OrderBy(r => idx < r.Count ? r[idx] : SqlValue.Null);
    }

    private static int? ParseLimit(string tail)
    {
        var m = Regex.Match(tail, @"\bLIMIT\s+(?<n>\d+)", RegexOptions.IgnoreCase);
        if (!m.Success)
        {
            return null;
        }

        return int.Parse(m.Groups["n"].Value, CultureInfo.InvariantCulture);
    }

    private sealed record Assignment(int ColumnIndex, SqlValue Value);

    private static List<Assignment> ParseAssignments(string setText, Table table)
    {
        var parts = SplitTopLevel(setText, ',');
        var list = new List<Assignment>(parts.Count);
        foreach (var part in parts)
        {
            var eq = IndexOfTopLevel(part, '=');
            if (eq < 0)
            {
                throw new DbException(DbErrorCode.Syntax, "invalid SET clause in fake database");
            }

            var colName = UnquoteIdent(part[..eq].Trim());
            int idx = table.Columns.FindIndex(c => string.Equals(c.Name, colName, StringComparison.OrdinalIgnoreCase));
            if (idx < 0)
            {
                throw DbException.NotFound("column", colName);
            }

            var value = ParseLiteral(part[(eq + 1)..].Trim());
            list.Add(new Assignment(idx, value));
        }

        return list;
    }

    private static List<ColumnDef> ParseColumnDefs(string colsText)
    {
        var parts = SplitTopLevel(colsText, ',');
        var cols = new List<ColumnDef>(parts.Count);
        foreach (var raw in parts)
        {
            var p = raw.Trim();
            if (p.Length == 0)
            {
                continue;
            }

            // Skip table constraints in fake parser.
            if (Regex.IsMatch(p, @"^(PRIMARY\s+KEY|UNIQUE|CHECK|FOREIGN\s+KEY|CONSTRAINT)\b", RegexOptions.IgnoreCase))
            {
                continue;
            }

            var tokens = TokenizeLoose(p);
            if (tokens.Count == 0)
            {
                continue;
            }

            var name = UnquoteIdent(tokens[0]);
            var typeName = tokens.Count > 1 ? string.Join(" ", tokens.Skip(1).TakeWhile(t => !IsColumnConstraintToken(t))) : "TEXT";
            if (string.IsNullOrWhiteSpace(typeName))
            {
                typeName = "TEXT";
            }

            var affinity = TypeAffinityRules.FromDeclaredType(typeName);
            var declType = affinity switch
            {
                TypeAffinity.Integer => SqlType.Integer,
                TypeAffinity.Real => SqlType.Real,
                TypeAffinity.Text => SqlType.Text,
                TypeAffinity.Blob => SqlType.Blob,
                _ => (SqlType?)null,
            };
            cols.Add(new ColumnDef(name, declType, typeName.ToUpperInvariant()));
        }

        if (cols.Count == 0)
        {
            throw new DbException(DbErrorCode.Syntax, "CREATE TABLE requires at least one column");
        }

        return cols;
    }

    private static bool IsColumnConstraintToken(string token)
    {
        return token.Equals("PRIMARY", StringComparison.OrdinalIgnoreCase)
            || token.Equals("NOT", StringComparison.OrdinalIgnoreCase)
            || token.Equals("NULL", StringComparison.OrdinalIgnoreCase)
            || token.Equals("UNIQUE", StringComparison.OrdinalIgnoreCase)
            || token.Equals("DEFAULT", StringComparison.OrdinalIgnoreCase)
            || token.Equals("CHECK", StringComparison.OrdinalIgnoreCase)
            || token.Equals("REFERENCES", StringComparison.OrdinalIgnoreCase)
            || token.Equals("COLLATE", StringComparison.OrdinalIgnoreCase);
    }

    private static List<string> ParseColumnNameList(string text)
    {
        var trimmed = text.Trim();
        if (trimmed.Length == 0)
        {
            return new List<string>();
        }

        return SplitTopLevel(trimmed, ',').Select(s => UnquoteIdent(s.Trim())).Where(s => s.Length > 0).ToList();
    }

    private static List<List<SqlValue>> ParseValueTuples(string text)
    {
        var tuples = new List<List<SqlValue>>();
        int i = 0;
        while (i < text.Length)
        {
            while (i < text.Length && char.IsWhiteSpace(text[i])) i++;
            if (i >= text.Length)
            {
                break;
            }

            if (text[i] == ',')
            {
                i++;
                continue;
            }

            if (text[i] != '(')
            {
                throw new DbException(DbErrorCode.Syntax, "expected '(' in VALUES");
            }

            int depth = 0;
            int start = i + 1;
            bool inString = false;
            for (; i < text.Length; i++)
            {
                char c = text[i];
                if (inString)
                {
                    if (c == '\'')
                    {
                        if (i + 1 < text.Length && text[i + 1] == '\'')
                        {
                            i++;
                        }
                        else
                        {
                            inString = false;
                        }
                    }

                    continue;
                }

                if (c == '\'')
                {
                    inString = true;
                }
                else if (c == '(')
                {
                    depth++;
                }
                else if (c == ')')
                {
                    depth--;
                    if (depth == 0)
                    {
                        var inner = text[start..i];
                        tuples.Add(SplitTopLevel(inner, ',').Select(p => ParseLiteral(p.Trim())).ToList());
                        i++;
                        break;
                    }
                }
            }
        }

        if (tuples.Count == 0)
        {
            throw new DbException(DbErrorCode.Syntax, "INSERT requires at least one VALUES tuple");
        }

        return tuples;
    }

    private static Row BuildInsertRow(Table table, List<string> targetColumns, List<SqlValue> tuple)
    {
        var values = Enumerable.Repeat(SqlValue.Null, table.Columns.Count).ToArray();
        if (targetColumns.Count == 0)
        {
            if (tuple.Count > table.Columns.Count)
            {
                throw new DbException(DbErrorCode.Error, "too many values in INSERT");
            }

            for (int i = 0; i < tuple.Count; i++)
            {
                values[i] = tuple[i];
            }

            return new Row(values);
        }

        if (targetColumns.Count != tuple.Count)
        {
            throw new DbException(DbErrorCode.Error, "INSERT column count does not match value count");
        }

        for (int i = 0; i < targetColumns.Count; i++)
        {
            var name = targetColumns[i];
            int idx = table.Columns.FindIndex(c => string.Equals(c.Name, name, StringComparison.OrdinalIgnoreCase));
            if (idx < 0)
            {
                throw DbException.NotFound("column", name);
            }

            values[idx] = tuple[i];
        }

        return new Row(values);
    }

    private static Row NormalizeRow(Row row, int expectedCount)
    {
        if (row.Count == expectedCount)
        {
            return row;
        }

        var vals = new SqlValue[expectedCount];
        for (int i = 0; i < expectedCount; i++)
        {
            vals[i] = i < row.Count ? row[i] : SqlValue.Null;
        }

        return new Row(vals);
    }

    private static bool TryParseLiteral(string raw, out SqlValue value)
    {
        try
        {
            value = ParseLiteral(raw);
            return true;
        }
        catch
        {
            value = SqlValue.Null;
            return false;
        }
    }

    private static SqlValue ParseLiteral(string raw)
    {
        var s = raw.Trim();
        if (s.Length == 0)
        {
            return SqlValue.Null;
        }

        if (s.Equals("NULL", StringComparison.OrdinalIgnoreCase))
        {
            return SqlValue.Null;
        }

        if (s.Equals("TRUE", StringComparison.OrdinalIgnoreCase))
        {
            return SqlValue.FromInteger(1);
        }

        if (s.Equals("FALSE", StringComparison.OrdinalIgnoreCase))
        {
            return SqlValue.FromInteger(0);
        }

        if (s.Length >= 2 && s[0] == '\'' && s[^1] == '\'')
        {
            var body = s[1..^1].Replace("''", "'");
            return SqlValue.FromText(body);
        }

        if (s.StartsWith("X'", StringComparison.OrdinalIgnoreCase) && s.EndsWith('\'') && s.Length >= 3)
        {
            var hex = s[2..^1];
            return SqlValue.FromBlob(Convert.FromHexString(hex));
        }

        if (long.TryParse(s, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out var i))
        {
            return SqlValue.FromInteger(i);
        }

        if (double.TryParse(s, NumberStyles.Float, CultureInfo.InvariantCulture, out var d))
        {
            return SqlValue.FromReal(d);
        }

        // Treat bare identifiers/expressions in literal context as text for fake-db convenience.
        return SqlValue.FromText(UnquoteIdent(s));
    }

    private static string UnquoteIdent(string s)
    {
        var t = s.Trim();
        if (t.Length >= 2)
        {
            if ((t[0] == '"' && t[^1] == '"') || (t[0] == '`' && t[^1] == '`') || (t[0] == '[' && t[^1] == ']'))
            {
                return t[1..^1];
            }
        }

        return t;
    }

    private static string QuoteIdent(string ident) => "\"" + ident.Replace("\"", "\"\"") + "\"";

    private static string FirstToken(string sql)
    {
        int i = 0;
        while (i < sql.Length && char.IsWhiteSpace(sql[i])) i++;
        int start = i;
        while (i < sql.Length && (char.IsLetterOrDigit(sql[i]) || sql[i] == '_')) i++;
        return i > start ? sql[start..i] : string.Empty;
    }

    private static string TrimTrailingSemicolon(string sql)
    {
        var s = sql.TrimEnd();
        while (s.EndsWith(';'))
        {
            s = s[..^1].TrimEnd();
        }

        return s;
    }

    private static string StripLeadingComments(string sql)
    {
        int i = 0;
        while (i < sql.Length)
        {
            while (i < sql.Length && char.IsWhiteSpace(sql[i])) i++;
            if (i + 1 < sql.Length && sql[i] == '-' && sql[i + 1] == '-')
            {
                i += 2;
                while (i < sql.Length && sql[i] != '\n') i++;
                continue;
            }

            if (i + 1 < sql.Length && sql[i] == '/' && sql[i + 1] == '*')
            {
                i += 2;
                while (i + 1 < sql.Length && !(sql[i] == '*' && sql[i + 1] == '/')) i++;
                i = Math.Min(sql.Length, i + 2);
                continue;
            }

            break;
        }

        return sql[i..];
    }

    private static List<string> SplitTopLevel(string text, char separator)
    {
        var parts = new List<string>();
        int depth = 0;
        bool inString = false;
        int start = 0;
        for (int i = 0; i < text.Length; i++)
        {
            char c = text[i];
            if (inString)
            {
                if (c == '\'' )
                {
                    if (i + 1 < text.Length && text[i + 1] == '\'')
                    {
                        i++;
                    }
                    else
                    {
                        inString = false;
                    }
                }

                continue;
            }

            if (c == '\'')
            {
                inString = true;
            }
            else if (c == '(')
            {
                depth++;
            }
            else if (c == ')')
            {
                depth = Math.Max(0, depth - 1);
            }
            else if (c == separator && depth == 0)
            {
                parts.Add(text[start..i]);
                start = i + 1;
            }
        }

        parts.Add(text[start..]);
        return parts;
    }

    private static int IndexOfTopLevel(string text, char ch)
    {
        int depth = 0;
        bool inString = false;
        for (int i = 0; i < text.Length; i++)
        {
            char c = text[i];
            if (inString)
            {
                if (c == '\'' )
                {
                    if (i + 1 < text.Length && text[i + 1] == '\'')
                    {
                        i++;
                    }
                    else
                    {
                        inString = false;
                    }
                }

                continue;
            }

            if (c == '\'') inString = true;
            else if (c == '(') depth++;
            else if (c == ')') depth = Math.Max(0, depth - 1);
            else if (c == ch && depth == 0) return i;
        }

        return -1;
    }

    private static List<string> TokenizeLoose(string text)
    {
        var tokens = new List<string>();
        var sb = new StringBuilder();
        bool inString = false;
        for (int i = 0; i < text.Length; i++)
        {
            char c = text[i];
            if (inString)
            {
                sb.Append(c);
                if (c == '\'' )
                {
                    if (i + 1 < text.Length && text[i + 1] == '\'')
                    {
                        sb.Append('\'');
                        i++;
                    }
                    else
                    {
                        inString = false;
                    }
                }

                continue;
            }

            if (c == '\'')
            {
                inString = true;
                sb.Append(c);
                continue;
            }

            if (char.IsWhiteSpace(c) || c == ',')
            {
                if (sb.Length > 0)
                {
                    tokens.Add(sb.ToString());
                    sb.Clear();
                }

                continue;
            }

            sb.Append(c);
        }

        if (sb.Length > 0)
        {
            tokens.Add(sb.ToString());
        }

        return tokens;
    }

    private void ThrowIfDisposed()
    {
        if (_disposed)
        {
            throw new ObjectDisposedException(nameof(FakeDatabase));
        }
    }

    /// <inheritdoc />
    public void Dispose()
    {
        _disposed = true;
        _tables.Clear();
        _literalCache.Clear();
    }
}
