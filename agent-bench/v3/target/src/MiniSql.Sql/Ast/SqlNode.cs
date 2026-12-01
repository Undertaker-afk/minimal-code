namespace MiniSql.Sql.Ast;

/// <summary>Base interface for all SQL AST nodes.</summary>
public interface ISqlNode
{
    /// <summary>Accepts a strongly-typed AST visitor.</summary>
    T Accept<T>(ISqlAstVisitor<T> visitor);
}

/// <summary>Base record for expression nodes.</summary>
public abstract record Expr : ISqlNode
{
    /// <summary>Source span for diagnostics/round-trip metadata.</summary>
    public SourceSpan Span { get; init; }

    /// <inheritdoc />
    public abstract T Accept<T>(ISqlAstVisitor<T> visitor);
}

/// <summary>Base record for statement nodes.</summary>
public abstract record Stmt : ISqlNode
{
    /// <summary>Source span for diagnostics/round-trip metadata.</summary>
    public SourceSpan Span { get; init; }

    /// <inheritdoc />
    public abstract T Accept<T>(ISqlAstVisitor<T> visitor);
}
