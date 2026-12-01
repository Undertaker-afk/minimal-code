using System.Globalization;
using System.Text;
using MiniSql.Core;

namespace MiniSql.Catalog.Checks;

/// <summary>
/// Small self-contained CHECK predicate model. Supports literals, column references,
/// comparisons, logical operators, IS NULL, BETWEEN, IN, NOT, arithmetic, and parenthesized expressions.
/// </summary>
public sealed class CheckExpression
{
    private readonly Node _root;
    private readonly string _text;

    private CheckExpression(Node root, string text)
    {
        _root = root;
        _text = text;
    }

    /// <summary>Original expression text.</summary>
    public string Text => _text;

    /// <summary>Parses a CHECK expression.</summary>
    public static CheckExpression Parse(string text)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(text);
        var parser = new Parser(text);
        var node = parser.ParseExpression();
        parser.SkipWs();
        if (!parser.Eof)
            throw DbException.Syntax($"Unexpected token '{parser.CurrentTokenText()}' in CHECK expression '{text}'");
        return new CheckExpression(node, text);
    }

    /// <summary>Evaluates the expression against a row. NULL means unknown.</summary>
    public bool? Evaluate(IReadOnlyDictionary<string, SqlValue> row, StringComparer? comparer = null)
    {
        comparer ??= StringComparer.OrdinalIgnoreCase;
        return _root.Eval(row, comparer);
    }

    /// <summary>Evaluates the expression against an ordered row with column names.</summary>
    public bool? Evaluate(IReadOnlyList<string> columnNames, IReadOnlyList<SqlValue> values, StringComparer? comparer = null)
    {
        ArgumentNullException.ThrowIfNull(columnNames);
        ArgumentNullException.ThrowIfNull(values);
        var dict = new Dictionary<string, SqlValue>(StringComparer.OrdinalIgnoreCase);
        for (int i = 0; i < columnNames.Count && i < values.Count; i++)
            dict[columnNames[i]] = values[i];
        return Evaluate(dict, comparer);
    }

    /// <summary>
    /// Best-effort identifier rename for ALTER TABLE RENAME COLUMN. Only rewrites bare identifier tokens
    /// that match the old name outside string literals.
    /// </summary>
    public static string TryRenameIdentifier(string expressionText, string oldName, string newName)
    {
        if (string.IsNullOrEmpty(expressionText)) return expressionText;
        var sb = new StringBuilder(expressionText.Length + 8);
        int i = 0;
        while (i < expressionText.Length)
        {
            char ch = expressionText[i];
            if (ch == '\'')
            {
                sb.Append(ch);
                i++;
                while (i < expressionText.Length)
                {
                    sb.Append(expressionText[i]);
                    if (expressionText[i] == '\'')
                    {
                        i++;
                        if (i < expressionText.Length && expressionText[i] == '\'') { sb.Append('\''); i++; continue; }
                        break;
                    }
                    i++;
                }
                continue;
            }
            if (ch == '"')
            {
                int start = i;
                i++;
                var ident = new StringBuilder();
                bool closed = false;
                while (i < expressionText.Length)
                {
                    if (expressionText[i] == '"')
                    {
                        i++;
                        if (i < expressionText.Length && expressionText[i] == '"') { ident.Append('"'); i++; continue; }
                        closed = true;
                        break;
                    }
                    ident.Append(expressionText[i]);
                    i++;
                }
                var name = ident.ToString();
                if (closed && string.Equals(name, oldName, StringComparison.OrdinalIgnoreCase))
                    sb.Append('"').Append(newName.Replace("\"", "\"\"")).Append('"');
                else
                    sb.Append(expressionText, start, i - start);
                continue;
            }
            if (char.IsLetter(ch) || ch == '_')
            {
                int start = i;
                i++;
                while (i < expressionText.Length && (char.IsLetterOrDigit(expressionText[i]) || expressionText[i] == '_')) i++;
                var token = expressionText[start..i];
                if (string.Equals(token, oldName, StringComparison.OrdinalIgnoreCase) && !IsKeyword(token))
                    sb.Append(newName);
                else
                    sb.Append(token);
                continue;
            }
            sb.Append(ch);
            i++;
        }
        return sb.ToString();
    }

    private static bool IsKeyword(string token)
    {
        return token.Equals("NULL", StringComparison.OrdinalIgnoreCase)
            || token.Equals("TRUE", StringComparison.OrdinalIgnoreCase)
            || token.Equals("FALSE", StringComparison.OrdinalIgnoreCase)
            || token.Equals("AND", StringComparison.OrdinalIgnoreCase)
            || token.Equals("OR", StringComparison.OrdinalIgnoreCase)
            || token.Equals("NOT", StringComparison.OrdinalIgnoreCase)
            || token.Equals("IS", StringComparison.OrdinalIgnoreCase)
            || token.Equals("IN", StringComparison.OrdinalIgnoreCase)
            || token.Equals("BETWEEN", StringComparison.OrdinalIgnoreCase)
            || token.Equals("LIKE", StringComparison.OrdinalIgnoreCase)
            || token.Equals("GLOB", StringComparison.OrdinalIgnoreCase)
            || token.Equals("ESCAPE", StringComparison.OrdinalIgnoreCase)
            || token.Equals("CASE", StringComparison.OrdinalIgnoreCase)
            || token.Equals("WHEN", StringComparison.OrdinalIgnoreCase)
            || token.Equals("THEN", StringComparison.OrdinalIgnoreCase)
            || token.Equals("ELSE", StringComparison.OrdinalIgnoreCase)
            || token.Equals("END", StringComparison.OrdinalIgnoreCase);
    }

    /// <inheritdoc />
    public override string ToString() => _text;

    private abstract class Node
    {
        public abstract SqlValue EvalValue(IReadOnlyDictionary<string, SqlValue> row, StringComparer cmp);
        public virtual bool? Eval(IReadOnlyDictionary<string, SqlValue> row, StringComparer cmp) => EvalValue(row, cmp).AsTruth;
    }

    private sealed class LiteralNode : Node
    {
        private readonly SqlValue _v;
        public LiteralNode(SqlValue v) { _v = v; }
        public override SqlValue EvalValue(IReadOnlyDictionary<string, SqlValue> row, StringComparer cmp) => _v;
    }

    private sealed class ColumnNode : Node
    {
        private readonly string _name;
        public ColumnNode(string name) { _name = name; }
        public override SqlValue EvalValue(IReadOnlyDictionary<string, SqlValue> row, StringComparer cmp)
        {
            if (row.TryGetValue(_name, out var v)) return v;
            foreach (var kv in row)
            {
                if (cmp.Equals(kv.Key, _name)) return kv.Value;
            }
            return SqlValue.Null;
        }
    }

    private sealed class UnaryNode : Node
    {
        private readonly string _op;
        private readonly Node _inner;
        public UnaryNode(string op, Node inner) { _op = op; _inner = inner; }
        public override SqlValue EvalValue(IReadOnlyDictionary<string, SqlValue> row, StringComparer cmp)
        {
            var v = _inner.EvalValue(row, cmp);
            switch (_op)
            {
                case "-":
                    if (v.IsNull) return SqlValue.Null;
                    if (v.Type == SqlType.Integer) return SqlValue.FromInteger(-v.AsInteger);
                    if (v.IsNumeric) return SqlValue.FromReal(-v.AsReal);
                    return SqlValue.Null;
                case "+":
                    if (v.IsNull) return SqlValue.Null;
                    if (v.Type == SqlType.Integer) return SqlValue.FromInteger(v.AsInteger);
                    if (v.IsNumeric) return SqlValue.FromReal(v.AsReal);
                    return SqlValue.Null;
                case "NOT":
                    var t = v.AsTruth;
                    return t is null ? SqlValue.Null : SqlValue.FromBool(!t.Value);
                case "~":
                    if (v.IsNull) return SqlValue.Null;
                    return SqlValue.FromInteger(~v.AsInteger);
                default:
                    return SqlValue.Null;
            }
        }
    }

    private sealed class BinaryNode : Node
    {
        private readonly string _op;
        private readonly Node _left;
        private readonly Node _right;
        public BinaryNode(string op, Node left, Node right) { _op = op; _left = left; _right = right; }

        public override SqlValue EvalValue(IReadOnlyDictionary<string, SqlValue> row, StringComparer cmp)
        {
            if (_op.Equals("AND", StringComparison.OrdinalIgnoreCase))
            {
                var l = _left.Eval(row, cmp);
                if (l == false) return SqlValue.FromBool(false);
                var r = _right.Eval(row, cmp);
                if (r == false) return SqlValue.FromBool(false);
                if (l == true && r == true) return SqlValue.FromBool(true);
                return SqlValue.Null;
            }
            if (_op.Equals("OR", StringComparison.OrdinalIgnoreCase))
            {
                var l = _left.Eval(row, cmp);
                if (l == true) return SqlValue.FromBool(true);
                var r = _right.Eval(row, cmp);
                if (r == true) return SqlValue.FromBool(true);
                if (l == false && r == false) return SqlValue.FromBool(false);
                return SqlValue.Null;
            }

            var lv = _left.EvalValue(row, cmp);
            var rv = _right.EvalValue(row, cmp);

            switch (_op)
            {
                case "=": case "==": return CompareEq(lv, rv);
                case "!=": case "<>": return Invert(CompareEq(lv, rv));
                case "<": return CompareRel(lv, rv, c => c < 0);
                case "<=": return CompareRel(lv, rv, c => c <= 0);
                case ">": return CompareRel(lv, rv, c => c > 0);
                case ">=": return CompareRel(lv, rv, c => c >= 0);
                case "IS": return SqlValue.FromBool(IsSame(lv, rv));
                case "IS NOT": return SqlValue.FromBool(!IsSame(lv, rv));
                case "+": return Arith(lv, rv, (a, b) => a + b, (a, b) => a + b);
                case "-": return Arith(lv, rv, (a, b) => a - b, (a, b) => a - b);
                case "*": return Arith(lv, rv, (a, b) => a * b, (a, b) => a * b);
                case "/": return Div(lv, rv);
                case "%": return Mod(lv, rv);
                case "||": return Concat(lv, rv);
                default: return SqlValue.Null;
            }
        }

        private static SqlValue Invert(SqlValue v)
        {
            if (v.IsNull) return SqlValue.Null;
            return SqlValue.FromBool(!v.AsTruth!.Value);
        }

        private static bool IsSame(SqlValue a, SqlValue b)
        {
            if (a.IsNull && b.IsNull) return true;
            if (a.IsNull || b.IsNull) return false;
            if (a.Type == b.Type) return a.Equals(b);
            if (a.IsNumeric && b.IsNumeric) return a.AsReal == b.AsReal;
            return false;
        }

        private static SqlValue CompareEq(SqlValue l, SqlValue r)
        {
            if (l.IsNull || r.IsNull) return SqlValue.Null;
            if (l.IsNumeric && r.IsNumeric) return SqlValue.FromBool(NumericEquals(l, r));
            if (l.Type != r.Type) return SqlValue.FromBool(false);
            return SqlValue.FromBool(l.CompareTo(r) == 0);
        }

        private static bool NumericEquals(SqlValue l, SqlValue r)
        {
            if (l.Type == SqlType.Integer && r.Type == SqlType.Integer) return l.AsInteger == r.AsInteger;
            return l.AsReal.CompareTo(r.AsReal) == 0;
        }

        private static SqlValue CompareRel(SqlValue l, SqlValue r, Func<int, bool> pred)
        {
            if (l.IsNull || r.IsNull) return SqlValue.Null;
            if (l.IsNumeric && r.IsNumeric)
            {
                int cmp;
                if (l.Type == SqlType.Integer && r.Type == SqlType.Integer) cmp = l.AsInteger.CompareTo(r.AsInteger);
                else cmp = l.AsReal.CompareTo(r.AsReal);
                return SqlValue.FromBool(pred(cmp));
            }
            if (l.Type == r.Type)
            {
                return SqlValue.FromBool(pred(l.CompareTo(r)));
            }
            // Cross-type ordering for comparisons in CHECK: use SQL ordering.
            return SqlValue.FromBool(pred(l.CompareTo(r)));
        }

        private static SqlValue Arith(SqlValue l, SqlValue r, Func<long, long, long> li, Func<double, double, double> ld)
        {
            if (l.IsNull || r.IsNull) return SqlValue.Null;
            if (!l.IsNumeric || !r.IsNumeric)
            {
                // Try coercion for arithmetic in expressions.
                if (!TryCoerceNumeric(l, out var ln) || !TryCoerceNumeric(r, out var rn)) return SqlValue.Null;
                l = ln; r = rn;
            }
            if (l.Type == SqlType.Integer && r.Type == SqlType.Integer)
                return SqlValue.FromInteger(li(l.AsInteger, r.AsInteger));
            return SqlValue.FromReal(ld(l.AsReal, r.AsReal));
        }

        private static SqlValue Div(SqlValue l, SqlValue r)
        {
            if (l.IsNull || r.IsNull) return SqlValue.Null;
            if (!TryCoerceNumeric(l, out l) || !TryCoerceNumeric(r, out r)) return SqlValue.Null;
            var rd = r.AsReal;
            if (rd == 0.0) return SqlValue.Null;
            if (l.Type == SqlType.Integer && r.Type == SqlType.Integer)
            {
                var ri = r.AsInteger;
                if (ri == 0) return SqlValue.Null;
                return SqlValue.FromInteger(l.AsInteger / ri);
            }
            return SqlValue.FromReal(l.AsReal / rd);
        }

        private static SqlValue Mod(SqlValue l, SqlValue r)
        {
            if (l.IsNull || r.IsNull) return SqlValue.Null;
            if (!TryCoerceNumeric(l, out l) || !TryCoerceNumeric(r, out r)) return SqlValue.Null;
            var ri = r.AsInteger;
            if (ri == 0) return SqlValue.Null;
            return SqlValue.FromInteger(l.AsInteger % ri);
        }

        private static SqlValue Concat(SqlValue l, SqlValue r)
        {
            if (l.IsNull || r.IsNull) return SqlValue.Null;
            return SqlValue.FromText(l.AsText + r.AsText);
        }

        private static bool TryCoerceNumeric(SqlValue v, out SqlValue n)
        {
            if (v.IsNumeric) { n = v; return true; }
            if (v.Type == SqlType.Text)
            {
                var s = v.AsText.Trim();
                if (long.TryParse(s, NumberStyles.Integer, CultureInfo.InvariantCulture, out var i)) { n = SqlValue.FromInteger(i); return true; }
                if (double.TryParse(s, NumberStyles.Float | NumberStyles.AllowThousands, CultureInfo.InvariantCulture, out var d)) { n = SqlValue.FromReal(d); return true; }
            }
            n = SqlValue.Null;
            return false;
        }
    }

    private sealed class BetweenNode : Node
    {
        private readonly Node _value;
        private readonly Node _lo;
        private readonly Node _hi;
        private readonly bool _not;
        public BetweenNode(Node value, Node lo, Node hi, bool not) { _value = value; _lo = lo; _hi = hi; _not = not; }
        public override SqlValue EvalValue(IReadOnlyDictionary<string, SqlValue> row, StringComparer cmp)
        {
            var v = _value.EvalValue(row, cmp);
            var lo = _lo.EvalValue(row, cmp);
            var hi = _hi.EvalValue(row, cmp);
            var ge = new BinaryNode(">=", new LiteralNode(v), new LiteralNode(lo)).EvalValue(row, cmp);
            var le = new BinaryNode("<=", new LiteralNode(v), new LiteralNode(hi)).EvalValue(row, cmp);
            SqlValue res;
            if (ge.IsNull || le.IsNull)
            {
                if (ge.AsTruth == false || le.AsTruth == false) res = SqlValue.FromBool(false);
                else res = SqlValue.Null;
            }
            else res = SqlValue.FromBool(ge.AsTruth == true && le.AsTruth == true);
            if (_not)
            {
                if (res.IsNull) return SqlValue.Null;
                return SqlValue.FromBool(!res.AsTruth!.Value);
            }
            return res;
        }
    }

    private sealed class InNode : Node
    {
        private readonly Node _value;
        private readonly IReadOnlyList<Node> _items;
        private readonly bool _not;
        public InNode(Node value, IReadOnlyList<Node> items, bool not) { _value = value; _items = items; _not = not; }
        public override SqlValue EvalValue(IReadOnlyDictionary<string, SqlValue> row, StringComparer cmp)
        {
            var v = _value.EvalValue(row, cmp);
            bool sawNull = false;
            foreach (var item in _items)
            {
                var iv = item.EvalValue(row, cmp);
                var eq = new BinaryNode("=", new LiteralNode(v), new LiteralNode(iv)).EvalValue(row, cmp);
                if (eq.AsTruth == true) return SqlValue.FromBool(!_not);
                if (eq.IsNull) sawNull = true;
            }
            if (sawNull) return SqlValue.Null;
            return SqlValue.FromBool(_not);
        }
    }

    private sealed class IsNullNode : Node
    {
        private readonly Node _inner;
        private readonly bool _not;
        public IsNullNode(Node inner, bool not) { _inner = inner; _not = not; }
        public override SqlValue EvalValue(IReadOnlyDictionary<string, SqlValue> row, StringComparer cmp)
        {
            var v = _inner.EvalValue(row, cmp);
            bool isNull = v.IsNull;
            return SqlValue.FromBool(_not ? !isNull : isNull);
        }
    }

    private sealed class LikeNode : Node
    {
        private readonly Node _value;
        private readonly Node _pattern;
        private readonly bool _not;
        public LikeNode(Node value, Node pattern, bool not) { _value = value; _pattern = pattern; _not = not; }
        public override SqlValue EvalValue(IReadOnlyDictionary<string, SqlValue> row, StringComparer cmp)
        {
            var v = _value.EvalValue(row, cmp);
            var p = _pattern.EvalValue(row, cmp);
            if (v.IsNull || p.IsNull) return SqlValue.Null;
            bool match = LikeMatch(v.AsText, p.AsText);
            return SqlValue.FromBool(_not ? !match : match);
        }

        private static bool LikeMatch(string text, string pattern)
        {
            int ti = 0, pi = 0;
            int starTi = -1, starPi = -1;
            while (ti < text.Length)
            {
                if (pi < pattern.Length && (pattern[pi] == '_' || char.ToUpperInvariant(pattern[pi]) == char.ToUpperInvariant(text[ti])))
                {
                    ti++; pi++;
                }
                else if (pi < pattern.Length && pattern[pi] == '%')
                {
                    starPi = pi++;
                    starTi = ti;
                }
                else if (starPi >= 0)
                {
                    pi = starPi + 1;
                    ti = ++starTi;
                }
                else return false;
            }
            while (pi < pattern.Length && pattern[pi] == '%') pi++;
            return pi == pattern.Length;
        }
    }

    private sealed class CaseNode : Node
    {
        private readonly Node? _operand;
        private readonly IReadOnlyList<(Node when, Node then)> _whens;
        private readonly Node? _else;
        public CaseNode(Node? operand, IReadOnlyList<(Node, Node)> whens, Node? els) { _operand = operand; _whens = whens; _else = els; }
        public override SqlValue EvalValue(IReadOnlyDictionary<string, SqlValue> row, StringComparer cmp)
        {
            var op = _operand?.EvalValue(row, cmp);
            foreach (var (w, t) in _whens)
            {
                bool match;
                if (_operand is null)
                {
                    match = w.Eval(row, cmp) == true;
                }
                else
                {
                    var wv = w.EvalValue(row, cmp);
                    var eq = new BinaryNode("=", new LiteralNode(op ?? SqlValue.Null), new LiteralNode(wv)).EvalValue(row, cmp);
                    match = eq.AsTruth == true;
                }
                if (match) return t.EvalValue(row, cmp);
            }
            return _else?.EvalValue(row, cmp) ?? SqlValue.Null;
        }
    }

    private sealed class Parser
    {
        private readonly string _s;
        private int _p;

        public Parser(string s) { _s = s; _p = 0; }

        public bool Eof => _p >= _s.Length;

        public void SkipWs()
        {
            while (_p < _s.Length && char.IsWhiteSpace(_s[_p])) _p++;
        }

        public string CurrentTokenText()
        {
            SkipWs();
            if (Eof) return "<eof>";
            int start = _p;
            if (char.IsLetter(_s[_p]) || _s[_p] == '_')
            {
                while (_p < _s.Length && (char.IsLetterOrDigit(_s[_p]) || _s[_p] == '_')) _p++;
                var t = _s[start.._p]; _p = start; return t;
            }
            _p = start;
            return _s[_p].ToString();
        }

        private bool Match(string token)
        {
            SkipWs();
            if (token.Length == 1 && !char.IsLetter(token[0]))
            {
                if (_p < _s.Length && _s[_p] == token[0])
                {
                    // avoid matching '=' inside '==' '!=' '<=' '>=' '<>'
                    if (token == "=" && _p + 1 < _s.Length && (_s[_p + 1] == '=')) return false;
                    if (token == "<" && _p + 1 < _s.Length && (_s[_p + 1] == '=' || _s[_p + 1] == '>')) return false;
                    if (token == ">" && _p + 1 < _s.Length && _s[_p + 1] == '=') return false;
                    if (token == "!" && _p + 1 < _s.Length && _s[_p + 1] == '=') return false;
                    _p++; return true;
                }
                return false;
            }
            if (_p + token.Length > _s.Length) return false;
            if (!string.Equals(_s.Substring(_p, token.Length), token, StringComparison.OrdinalIgnoreCase)) return false;
            if (char.IsLetter(token[0]))
            {
                if (_p + token.Length < _s.Length && (char.IsLetterOrDigit(_s[_p + token.Length]) || _s[_p + token.Length] == '_')) return false;
            }
            _p += token.Length;
            return true;
        }

        private bool Peek(string token)
        {
            int save = _p;
            bool ok = Match(token);
            _p = save;
            return ok;
        }

        private bool PeekAny(params string[] tokens)
        {
            foreach (var t in tokens) if (Peek(t)) return true;
            return false;
        }

        public Node ParseExpression() => ParseOr();

        private Node ParseOr()
        {
            var left = ParseAnd();
            while (Match("OR"))
            {
                var right = ParseAnd();
                left = new BinaryNode("OR", left, right);
            }
            return left;
        }

        private Node ParseAnd()
        {
            var left = ParseNot();
            while (Match("AND"))
            {
                var right = ParseNot();
                left = new BinaryNode("AND", left, right);
            }
            return left;
        }

        private Node ParseNot()
        {
            if (Match("NOT"))
            {
                // NOT IN / NOT BETWEEN / NOT LIKE / NOT NULL handled in comparison; but plain NOT
                if (Peek("EXISTS")) { /* fallthrough */ }
                return new UnaryNode("NOT", ParseNot());
            }
            return ParseComparison();
        }

        private Node ParseComparison()
        {
            var left = ParseAddSub();
            SkipWs();

            if (Match("IS"))
            {
                bool not = Match("NOT");
                if (Match("NULL")) return new IsNullNode(left, not);
                var right = ParseAddSub();
                return new BinaryNode(not ? "IS NOT" : "IS", left, right);
            }

            if (Match("NOT"))
            {
                if (Match("IN")) return ParseIn(left, true);
                if (Match("BETWEEN")) return ParseBetween(left, true);
                if (Match("LIKE")) return ParseLike(left, true);
                // "NOT" consumed but not followed by recognized operator - backtrack.
                _p -= 3;
            }

            if (Match("IN")) return ParseIn(left, false);
            if (Match("BETWEEN")) return ParseBetween(left, false);
            if (Match("LIKE")) return ParseLike(left, false);

            string[] ops = ["==", "!=", "<>", "<=", ">=", "<", ">", "="];
            foreach (var op in ops)
            {
                if (Match(op))
                {
                    var right = ParseAddSub();
                    return new BinaryNode(op, left, right);
                }
            }
            return left;
        }

        private Node ParseIn(Node left, bool not)
        {
            SkipWs();
            if (!Match("(")) throw DbException.Syntax("Expected '(' after IN");
            var items = new List<Node>();
            if (!Peek(")"))
            {
                while (true)
                {
                    items.Add(ParseExpression());
                    SkipWs();
                    if (Match(",")) continue;
                    break;
                }
            }
            if (!Match(")")) throw DbException.Syntax("Expected ')' after IN list");
            return new InNode(left, items, not);
        }

        private Node ParseBetween(Node left, bool not)
        {
            var lo = ParseAddSub();
            if (!Match("AND")) throw DbException.Syntax("Expected AND in BETWEEN");
            var hi = ParseAddSub();
            return new BetweenNode(left, lo, hi, not);
        }

        private Node ParseLike(Node left, bool not)
        {
            var pattern = ParseAddSub();
            // ESCAPE not implemented; consume if present to be lenient.
            if (Match("ESCAPE")) ParseAddSub();
            return new LikeNode(left, pattern, not);
        }

        private Node ParseAddSub()
        {
            var left = ParseMulDiv();
            while (true)
            {
                SkipWs();
                if (Match("||")) { left = new BinaryNode("||", left, ParseMulDiv()); continue; }
                // + and - but be careful not to consume part of numbers; numbers handled in primary.
                int save = _p;
                if (Match("+")) { left = new BinaryNode("+", left, ParseMulDiv()); continue; }
                _p = save;
                if (Match("-")) { left = new BinaryNode("-", left, ParseMulDiv()); continue; }
                _p = save;
                break;
            }
            return left;
        }

        private Node ParseMulDiv()
        {
            var left = ParseUnary();
            while (true)
            {
                SkipWs();
                int save = _p;
                if (Match("*")) { left = new BinaryNode("*", left, ParseUnary()); continue; }
                _p = save;
                if (Match("/")) { left = new BinaryNode("/", left, ParseUnary()); continue; }
                _p = save;
                if (Match("%")) { left = new BinaryNode("%", left, ParseUnary()); continue; }
                _p = save;
                break;
            }
            return left;
        }

        private Node ParseUnary()
        {
            SkipWs();
            if (Match("-")) return new UnaryNode("-", ParseUnary());
            if (Match("+")) return new UnaryNode("+", ParseUnary());
            if (Match("~")) return new UnaryNode("~", ParseUnary());
            return ParsePrimary();
        }

        private Node ParsePrimary()
        {
            SkipWs();
            if (Eof) throw DbException.Syntax("Unexpected end of CHECK expression");

            if (Match("("))
            {
                var e = ParseExpression();
                if (!Match(")")) throw DbException.Syntax("Expected ')'");
                return e;
            }

            if (Match("NULL")) return new LiteralNode(SqlValue.Null);
            if (Match("TRUE")) return new LiteralNode(SqlValue.FromInteger(1));
            if (Match("FALSE")) return new LiteralNode(SqlValue.FromInteger(0));

            if (Match("CASE")) return ParseCase();

            char ch = _s[_p];
            if (ch == '\'') return ParseString();
            if (ch == '"') return ParseQuotedIdentifier();
            if (char.IsDigit(ch) || (ch == '.' && _p + 1 < _s.Length && char.IsDigit(_s[_p + 1]))) return ParseNumber();
            if (char.IsLetter(ch) || ch == '_') return ParseIdentifierOrKeyword();

            throw DbException.Syntax($"Unexpected character '{ch}' in CHECK expression");
        }

        private Node ParseCase()
        {
            Node? operand = null;
            if (!Peek("WHEN"))
            {
                operand = ParseExpression();
            }
            var whens = new List<(Node, Node)>();
            while (Match("WHEN"))
            {
                var w = ParseExpression();
                if (!Match("THEN")) throw DbException.Syntax("Expected THEN in CASE");
                var t = ParseExpression();
                whens.Add((w, t));
            }
            if (whens.Count == 0) throw DbException.Syntax("CASE requires at least one WHEN");
            Node? els = null;
            if (Match("ELSE")) els = ParseExpression();
            if (!Match("END")) throw DbException.Syntax("Expected END in CASE");
            return new CaseNode(operand, whens, els);
        }

        private Node ParseString()
        {
            if (_s[_p] != '\'') throw DbException.Syntax("Expected string literal");
            _p++;
            var sb = new StringBuilder();
            while (_p < _s.Length)
            {
                char c = _s[_p++];
                if (c == '\'')
                {
                    if (_p < _s.Length && _s[_p] == '\'') { sb.Append('\''); _p++; continue; }
                    return new LiteralNode(SqlValue.FromText(sb.ToString()));
                }
                sb.Append(c);
            }
            throw DbException.Syntax("Unterminated string literal");
        }

        private Node ParseQuotedIdentifier()
        {
            _p++; // opening "
            var sb = new StringBuilder();
            while (_p < _s.Length)
            {
                char c = _s[_p++];
                if (c == '"')
                {
                    if (_p < _s.Length && _s[_p] == '"') { sb.Append('"'); _p++; continue; }
                    return new ColumnNode(sb.ToString());
                }
                sb.Append(c);
            }
            throw DbException.Syntax("Unterminated quoted identifier");
        }

        private Node ParseNumber()
        {
            int start = _p;
            bool hasDot = false, hasExp = false;
            while (_p < _s.Length)
            {
                char c = _s[_p];
                if (char.IsDigit(c)) { _p++; continue; }
                if (c == '.' && !hasDot && !hasExp) { hasDot = true; _p++; continue; }
                if ((c == 'e' || c == 'E') && !hasExp)
                {
                    hasExp = true; _p++;
                    if (_p < _s.Length && (_s[_p] == '+' || _s[_p] == '-')) _p++;
                    continue;
                }
                break;
            }
            var num = _s[start.._p];
            if (!hasDot && !hasExp && long.TryParse(num, NumberStyles.Integer, CultureInfo.InvariantCulture, out var i))
                return new LiteralNode(SqlValue.FromInteger(i));
            if (double.TryParse(num, NumberStyles.Float, CultureInfo.InvariantCulture, out var d))
                return new LiteralNode(SqlValue.FromReal(d));
            throw DbException.Syntax($"Invalid number '{num}'");
        }

        private Node ParseIdentifierOrKeyword()
        {
            int start = _p;
            while (_p < _s.Length && (char.IsLetterOrDigit(_s[_p]) || _s[_p] == '_')) _p++;
            var ident = _s[start.._p];
            // Keywords that are literals were handled above.
            return new ColumnNode(ident);
        }
    }
}
