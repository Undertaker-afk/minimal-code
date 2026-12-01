namespace MiniSql.Sql;

/// <summary>
/// MiniSql.Sql: the SQL front end for MiniSql.
///
/// <para><b>Modules</b></para>
/// <list type="bullet">
/// <item>
/// <description>
/// <b>Tokenization</b> (<c>MiniSql.Sql</c>): <see cref="TokenKind"/>, <see cref="Token"/>,
/// <see cref="SourceSpan"/>, <see cref="Tokenizer"/>. The tokenizer recognizes SQL keywords,
/// identifiers (plain, "double-quoted", [bracketed], `backtick`), string literals with '' escapes,
/// blob literals X'..', integer/hex/real/exponent numbers, parameters (? ?NNN :name @name $name),
/// operators/punctuation, and -- / /* */ comments while tracking 1-based line/column positions.
/// </description>
/// </item>
/// <item>
/// <description>
/// <b>AST</b> (<c>MiniSql.Sql.Ast</c>): immutable-ish expression and statement node hierarchy.
/// Expressions cover literals, identifiers, bind parameters, unary/binary operators, BETWEEN, IN,
/// LIKE/GLOB with ESCAPE, IS [NOT] NULL, CASE, CAST, COLLATE, EXISTS, subqueries, function calls,
/// and window functions with OVER (PARTITION BY / ORDER BY / frame). Statements cover SELECT with
/// WITH/CTE, joins, compound UNION/INTERSECT/EXCEPT, GROUP BY/HAVING, ORDER BY, LIMIT/OFFSET,
/// INSERT with UPSERT ON CONFLICT and RETURNING, UPDATE, DELETE, CREATE/DROP TABLE/INDEX/VIEW with
/// constraints, ALTER TABLE, BEGIN/COMMIT/ROLLBACK/SAVEPOINT/RELEASE, PRAGMA, and EXPLAIN.
/// </description>
/// </item>
/// <item>
/// <description>
/// <b>Parser</b> (<c>MiniSql.Sql</c>): <see cref="Parser"/> is a recursive-descent parser with
/// correct operator precedence (OR &lt; AND &lt; NOT &lt; comparison/equality &lt; || &lt; + -
/// &lt; * / % &lt; unary, with postfix BETWEEN/IN/LIKE/GLOB/IS/CAST/COLLATE). It produces AST nodes
/// and reports syntax errors as <see cref="MiniSql.Core.DbException"/> with
/// <see cref="MiniSql.Core.DbErrorCode.Syntax"/> and line/column.
/// </description>
/// </item>
/// <item>
/// <description>
/// <b>Visitor / Rewriter</b> (<c>MiniSql.Sql.Ast</c>): <see cref="Ast.SqlAstVisitor{T}"/> and
/// <see cref="Ast.SqlAstRewriter"/> support structured traversal and transformation.
/// </description>
/// </item>
/// <item>
/// <description>
/// <b>Pretty printer</b> (<c>MiniSql.Sql</c>): <see cref="SqlPrinter"/> renders AST back to SQL.
/// Round-trip property: parse(print(ast)) is structurally equivalent to ast.
/// </description>
/// </item>
/// </list>
/// </summary>
public static class ComponentInfo
{
    /// <summary>Component name.</summary>
    public static string Name => "MiniSql.Sql";

    /// <summary>Short description.</summary>
    public static string Description => "SQL tokenizer, parser, AST, visitor/rewriter, and pretty printer.";
}
