# Worker w1 — project `MiniSql.Sql`

Your directories: `target/src/MiniSql.Sql/` and `target/tests/MiniSql.Sql.Tests/` (currently stubs). You own them completely; write nothing else.

## Scope
SQL front end. Modules: tokenizer (keywords, identifiers incl. "quoted" and [bracketed], string literals with '' escapes, blob X'..', numbers incl. hex and exponent, comments -- and /* */, positions line/column), a full AST (statements: SELECT with joins/compound UNION/INTERSECT/EXCEPT/CTE WITH/subqueries/GROUP BY/HAVING/ORDER BY/LIMIT OFFSET/window functions OVER; INSERT incl. UPSERT ON CONFLICT and RETURNING, UPDATE, DELETE, CREATE/DROP TABLE/INDEX/VIEW with constraints, ALTER TABLE, BEGIN/COMMIT/ROLLBACK/SAVEPOINT, PRAGMA, EXPLAIN), a recursive-descent parser with correct operator precedence (OR < AND < NOT < comparison < || < + - < * / % < unary, BETWEEN, IN, LIKE/GLOB with ESCAPE, IS [NOT] NULL, CASE, CAST, COLLATE), parameter placeholders (? ?NNN :name @name $name), good error messages via DbException.Syntax with line/column, an AST visitor/rewriter base class, and a SQL pretty-printer that round-trips (parse(print(ast)) == ast).

Design the namespace/module structure first (write it as an overview XML doc comment on a public static
class `MiniSql.Sql.ComponentInfo` in ComponentInfo.cs), then implement module by module with tests.
Aim for ~3,500-4,200 lines total.
