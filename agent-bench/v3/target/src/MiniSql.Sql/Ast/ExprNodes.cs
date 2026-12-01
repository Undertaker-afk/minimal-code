using System.Globalization;
using System.Text;

namespace MiniSql.Sql.Ast;

/// <summary>Literal NULL.</summary>
public sealed record LiteralNullExpr : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitLiteralNull(this);
}

/// <summary>Literal integer (stored as long; parser captures original text for exactness).</summary>
public sealed record LiteralIntegerExpr(long Value, string? RawText = null) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitLiteralInteger(this);
}

/// <summary>Literal floating point.</summary>
public sealed record LiteralRealExpr(double Value, string? RawText = null) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitLiteralReal(this);
}

/// <summary>Literal string.</summary>
public sealed record LiteralStringExpr(string Value) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitLiteralString(this);
}

/// <summary>Literal blob X'...'. Hex is normalized uppercase with no prefix.</summary>
public sealed record LiteralBlobExpr(string Hex) : Expr
{
    public byte[] ToBytes()
    {
        if (Hex.Length == 0) return Array.Empty<byte>();
        var bytes = new byte[Hex.Length / 2];
        for (int i = 0; i < bytes.Length; i++)
            bytes[i] = byte.Parse(Hex.AsSpan(i * 2, 2), NumberStyles.HexNumber, CultureInfo.InvariantCulture);
        return bytes;
    }

    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitLiteralBlob(this);
}

/// <summary>Boolean literal (TRUE/FALSE keywords, represented as integer semantics in SQL).</summary>
public sealed record LiteralBoolExpr(bool Value) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitLiteralBool(this);
}

/// <summary>CURRENT_DATE/TIME/TIMESTAMP literal-style keyword.</summary>
public sealed record CurrentTimeExpr(string Keyword) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitCurrentTime(this);
}

/// <summary>A bind parameter: ?, ?NNN, :name, @name, $name.</summary>
public sealed record BindParamExpr(string Name) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitBindParam(this);
}

/// <summary>Identifier reference, optionally table-qualified.</summary>
public sealed record IdentifierExpr(string? Table, string Name) : Expr
{
    public IdentifierExpr(string name) : this(null, name) { }
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitIdentifier(this);
}

/// <summary>Wildcard <c>*</c> or <c>table.*</c>.</summary>
public sealed record StarExpr(string? Table = null) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitStar(this);
}

/// <summary>Unary operator expression.</summary>
public sealed record UnaryExpr(UnaryOp Op, Expr Operand) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitUnary(this);
}

/// <summary>Unary operators.</summary>
public enum UnaryOp
{
    Negate,
    Plus,
    BitNot,
    Not,
}

/// <summary>Binary operator expression.</summary>
public sealed record BinaryExpr(BinaryOp Op, Expr Left, Expr Right) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitBinary(this);
}

/// <summary>Binary operators.</summary>
public enum BinaryOp
{
    Or,
    And,
    Equal,
    NotEqual,
    Is,
    IsNot,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    BitAnd,
    BitOr,
    ShiftLeft,
    ShiftRight,
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
    Concat,
}

/// <summary>expr [NOT] BETWEEN low AND high.</summary>
public sealed record BetweenExpr(Expr Operand, Expr Low, Expr High, bool Not) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitBetween(this);
}

/// <summary>expr [NOT] IN (values...)</summary>
public sealed record InListExpr(Expr Operand, IReadOnlyList<Expr> Items, bool Not) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitInList(this);
}

/// <summary>expr [NOT] IN (select ...)</summary>
public sealed record InSelectExpr(Expr Operand, SelectStmt Select, bool Not) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitInSelect(this);
}

/// <summary>expr [NOT] IN table_name / table_function(...) - represented as identifier target.</summary>
public sealed record InTableExpr(Expr Operand, QualifiedName Table, bool Not) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitInTable(this);
}

/// <summary>expr [NOT] LIKE/GLOB/REGEXP/MATCH pattern [ESCAPE escape].</summary>
public sealed record LikeExpr(Expr Operand, Expr Pattern, Expr? Escape, LikeOp Op, bool Not) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitLike(this);
}

/// <summary>LIKE-family operator.</summary>
public enum LikeOp
{
    Like,
    Glob,
    Regexp,
    Match,
}

/// <summary>IS [NOT] NULL / ISNULL / NOTNULL postfix tests.</summary>
public sealed record IsNullExpr(Expr Operand, bool Not) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitIsNull(this);
}

/// <summary>CASE [operand] WHEN ... THEN ... [ELSE ...] END.</summary>
public sealed record CaseExpr(Expr? Operand, IReadOnlyList<CaseWhen> Whens, Expr? ElseExpr) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitCase(this);
}

/// <summary>A WHEN branch in a CASE expression.</summary>
public sealed record CaseWhen(Expr WhenExpr, Expr ThenExpr);

/// <summary>CAST(expr AS type-name).</summary>
public sealed record CastExpr(Expr Operand, TypeName TypeName) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitCast(this);
}

/// <summary>SQL type name as written in CAST/column definitions.</summary>
public sealed record TypeName(string Name, long? Arg1 = null, long? Arg2 = null)
{
    public override string ToString()
    {
        if (Arg1 is null) return Name;
        return Arg2 is null ? $"{Name}({Arg1.Value})" : $"{Name}({Arg1.Value},{Arg2.Value})";
    }
}

/// <summary>expr COLLATE collation-name.</summary>
public sealed record CollateExpr(Expr Operand, string Collation) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitCollate(this);
}

/// <summary>Function call, optionally DISTINCT and/or with window OVER clause.</summary>
public sealed record FunctionCallExpr(string Name, IReadOnlyList<Expr> Arguments, bool Distinct, bool StarArg, WindowSpec? Over) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitFunctionCall(this);
}

/// <summary>EXISTS (select).</summary>
public sealed record ExistsExpr(SelectStmt Select, bool Not) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitExists(this);
}

/// <summary>Scalar subquery (select).</summary>
public sealed record SubqueryExpr(SelectStmt Select) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitSubquery(this);
}

/// <summary>RAISE(...) expression used in triggers/constraints; parsed for completeness.</summary>
public sealed record RaiseExpr(RaiseAction Action, string? Message) : Expr
{
    public override T Accept<T>(ISqlAstVisitor<T> visitor) => visitor.VisitRaise(this);
}

/// <summary>RAISE action.</summary>
public enum RaiseAction
{
    Ignore,
    Rollback,
    Abort,
    Fail,
}
