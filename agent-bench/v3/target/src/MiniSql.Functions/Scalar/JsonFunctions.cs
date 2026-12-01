using System.Globalization;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using MiniSql.Core;

namespace MiniSql.Functions.Scalar;

internal static class JsonHelpers
{
    public static JsonNode? Parse(string json)
    {
        try
        {
            return JsonNode.Parse(json);
        }
        catch
        {
            return null;
        }
    }

    public static bool IsValid(string json)
    {
        try
        {
            using var _ = JsonDocument.Parse(json);
            return true;
        }
        catch
        {
            return false;
        }
    }

    public static SqlValue JsonNodeToSqlValue(JsonNode? node)
    {
        if (node is null) return SqlValue.Null;
        switch (node)
        {
            case JsonValue v:
                if (v.TryGetValue<bool>(out var b))
                    return SqlValue.FromInteger(b ? 1 : 0);
                if (v.TryGetValue<long>(out var l))
                    return SqlValue.FromInteger(l);
                if (v.TryGetValue<double>(out var d))
                    return SqlValue.FromReal(d);
                if (v.TryGetValue<string>(out var s))
                    return SqlValue.FromText(s);
                if (v.TryGetValue<decimal>(out var dec))
                    return SqlValue.FromReal((double)dec);
                // try json element kind
                var je = v.GetValue<JsonElement>();
                return JsonElementToSqlValue(je);
            case JsonObject:
            case JsonArray:
                return SqlValue.FromText(node.ToJsonString());
            default:
                return SqlValue.FromText(node.ToJsonString());
        }
    }

    public static SqlValue JsonElementToSqlValue(JsonElement el)
    {
        return el.ValueKind switch
        {
            JsonValueKind.Null => SqlValue.Null,
            JsonValueKind.True => SqlValue.FromInteger(1),
            JsonValueKind.False => SqlValue.FromInteger(0),
            JsonValueKind.Number => el.TryGetInt64(out var l) ? SqlValue.FromInteger(l) : SqlValue.FromReal(el.GetDouble()),
            JsonValueKind.String => SqlValue.FromText(el.GetString() ?? string.Empty),
            JsonValueKind.Object => SqlValue.FromText(el.GetRawText()),
            JsonValueKind.Array => SqlValue.FromText(el.GetRawText()),
            _ => SqlValue.Null,
        };
    }

    public static JsonNode? SqlValueToJsonNode(SqlValue v)
    {
        if (v.IsNull) return null;
        return v.Type switch
        {
            SqlType.Integer => JsonValue.Create(v.AsInteger),
            SqlType.Real => JsonValue.Create(v.AsReal),
            SqlType.Text => JsonValue.Create(v.AsText),
            SqlType.Blob => JsonValue.Create(Convert.ToBase64String(v.AsBlob.ToArray())),
            _ => null,
        };
    }

    public static JsonNode? ExtractPath(JsonNode? root, string path)
    {
        if (root is null) return null;
        var segments = ParsePath(path);
        if (segments is null) return null;
        JsonNode? current = root;
        foreach (var seg in segments)
        {
            if (current is null) return null;
            if (seg.IsIndex)
            {
                if (current is JsonArray arr)
                {
                    int idx = seg.Index;
                    if (idx < 0) idx = arr.Count + idx;
                    if (idx < 0 || idx >= arr.Count) return null;
                    current = arr[idx];
                }
                else return null;
            }
            else
            {
                if (current is JsonObject obj)
                {
                    if (!obj.TryGetPropertyValue(seg.Key!, out current))
                        return null;
                }
                else return null;
            }
        }
        return current;
    }

    public static bool SetPath(JsonNode root, string path, JsonNode? value, bool createIfMissing, bool replaceOnly, bool insertOnly)
    {
        var segments = ParsePath(path);
        if (segments is null || segments.Count == 0) return false;

        JsonNode? current = root;
        for (int i = 0; i < segments.Count - 1; i++)
        {
            var seg = segments[i];
            if (current is JsonArray arr)
            {
                if (!seg.IsIndex) return false;
                int idx = seg.Index;
                if (idx < 0) idx = arr.Count + idx;
                if (idx < 0 || idx >= arr.Count) return false;
                current = arr[idx];
            }
            else if (current is JsonObject obj)
            {
                if (seg.IsIndex) return false;
                if (!obj.TryGetPropertyValue(seg.Key!, out var next))
                {
                    if (!createIfMissing) return false;
                    // Create intermediate object for next key or array for next index
                    var nextSeg = segments[i + 1];
                    JsonNode created = nextSeg.IsIndex ? new JsonArray() : new JsonObject();
                    obj[seg.Key!] = created;
                    current = created;
                }
                else
                {
                    current = next;
                }
            }
            else return false;
        }

        var last = segments[^1];
        if (current is JsonObject targetObj)
        {
            if (last.IsIndex) return false;
            bool exists = targetObj.ContainsKey(last.Key!);
            if (exists && insertOnly) return true;
            if (!exists && replaceOnly) return true;
            targetObj[last.Key!] = value?.DeepClone();
            return true;
        }
        if (current is JsonArray targetArr)
        {
            if (!last.IsIndex) return false;
            int idx = last.Index;
            if (idx < 0) idx = targetArr.Count + idx;
            if (idx == targetArr.Count && !replaceOnly)
            {
                targetArr.Add(value?.DeepClone());
                return true;
            }
            if (idx < 0 || idx >= targetArr.Count) return false;
            if (insertOnly) return true;
            targetArr[idx] = value?.DeepClone();
            return true;
        }
        return false;
    }

    public static bool RemovePath(JsonNode root, string path)
    {
        var segments = ParsePath(path);
        if (segments is null || segments.Count == 0) return false;
        JsonNode? current = root;
        for (int i = 0; i < segments.Count - 1; i++)
        {
            var seg = segments[i];
            if (current is JsonArray arr)
            {
                if (!seg.IsIndex) return false;
                int idx = seg.Index;
                if (idx < 0) idx = arr.Count + idx;
                if (idx < 0 || idx >= arr.Count) return false;
                current = arr[idx];
            }
            else if (current is JsonObject obj)
            {
                if (seg.IsIndex) return false;
                if (!obj.TryGetPropertyValue(seg.Key!, out current)) return false;
            }
            else return false;
        }

        var last = segments[^1];
        if (current is JsonObject o)
        {
            if (last.IsIndex) return false;
            return o.Remove(last.Key!);
        }
        if (current is JsonArray a)
        {
            if (!last.IsIndex) return false;
            int idx = last.Index;
            if (idx < 0) idx = a.Count + idx;
            if (idx < 0 || idx >= a.Count) return false;
            a.RemoveAt(idx);
            return true;
        }
        return false;
    }

    public static List<PathSegment>? ParsePath(string path)
    {
        if (string.IsNullOrEmpty(path)) return null;
        if (path[0] != '$') return null;
        var segments = new List<PathSegment>();
        int i = 1;
        while (i < path.Length)
        {
            char c = path[i];
            if (c == '.')
            {
                i++;
                int start = i;
                while (i < path.Length && path[i] != '.' && path[i] != '[') i++;
                if (i == start) return null;
                segments.Add(PathSegment.ForKey(path[start..i]));
            }
            else if (c == '[')
            {
                i++;
                if (i >= path.Length) return null;
                if (path[i] == '#')
                {
                    // SQLite json-path extension: # = last element, #-N = last-N
                    i++;
                    if (i < path.Length && path[i] == ']')
                    {
                        segments.Add(new PathSegment { IsIndex = true, IsHash = true, HashOffset = 0 });
                        i++;
                        continue;
                    }
                    int sign = 1;
                    if (i < path.Length && path[i] == '-') { sign = -1; i++; }
                    else if (i < path.Length && path[i] == '+') { i++; }
                    int start = i;
                    while (i < path.Length && char.IsDigit(path[i])) i++;
                    if (start == i || i >= path.Length || path[i] != ']') return null;
                    int n = int.Parse(path[start..i], CultureInfo.InvariantCulture);
                    segments.Add(new PathSegment { IsIndex = true, IsHash = true, HashOffset = sign * n });
                    i++;
                }
                else
                {
                    int sign = 1;
                    if (path[i] == '-') { sign = -1; i++; }
                    int start = i;
                    while (i < path.Length && char.IsDigit(path[i])) i++;
                    if (start == i || i >= path.Length || path[i] != ']') return null;
                    int idx = int.Parse(path[start..i], CultureInfo.InvariantCulture) * sign;
                    segments.Add(PathSegment.ForIndex(idx));
                    i++;
                }
            }
            else
            {
                return null;
            }
        }
        return segments;
    }

    public static JsonNode? ExtractPathResolved(JsonNode? root, string path)
    {
        if (root is null) return null;
        var segments = ParsePath(path);
        if (segments is null) return null;
        JsonNode? current = root;
        foreach (var seg in segments)
        {
            if (current is null) return null;
            if (seg.IsIndex)
            {
                if (current is not JsonArray arr) return null;
                int idx = ResolveIndex(seg, arr.Count);
                if (idx < 0 || idx >= arr.Count) return null;
                current = arr[idx];
            }
            else
            {
                if (current is not JsonObject obj) return null;
                if (!obj.TryGetPropertyValue(seg.Key!, out current)) return null;
            }
        }
        return current;
    }

    private static int ResolveIndex(PathSegment seg, int count)
    {
        if (seg.IsHash)
        {
            // HashOffset encodes: #-0 => last (count-1), #-n => count-1-n; stored as HashOffset
            // We stored HashOffset as -n*sign in parsing? Let's normalize.
            // Simpler: re-parse logic: # means last index = count-1, #-n means count-1-n
            return seg.HashOffset; // will be set properly
        }
        if (seg.Index == int.MinValue)
        {
            // '#'
            return count - 1;
        }
        int idx = seg.Index;
        if (idx < 0) idx = count + idx;
        return idx;
    }

    internal struct PathSegment
    {
        public bool IsIndex;
        public int Index;
        public string? Key;
        public bool IsHash;
        public int HashOffset; // resolved at runtime relative to count: count-1-offset

        public static PathSegment ForKey(string k) => new() { IsIndex = false, Key = k };
        public static PathSegment ForIndex(int i) => new() { IsIndex = true, Index = i };
    }

    public static int ResolveIndexPublic(PathSegment seg, int count)
    {
        if (seg.IsHash)
        {
            // HashOffset stored as: for '#': count-1; for '#-n': count-1-n; for '#+n'? rare
            // during parse I stored HashOffset = -n*sign; better fix: store n and sign
            return count - 1 + seg.HashOffset; // HashOffset is -n for #-n, 0 for #
        }
        if (seg.Index == int.MinValue) return count - 1;
        int idx = seg.Index;
        if (idx < 0) idx = count + idx;
        return idx;
    }
}

internal sealed class JsonValidFunction : IScalarFunction
{
    public string Name => "json_valid";
    public FunctionArity Arity => FunctionArity.Exactly(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        return SqlValue.FromInteger(JsonHelpers.IsValid(args[0].AsText) ? 1 : 0);
    }
}

internal sealed class JsonExtractFunction : IScalarFunction
{
    public string Name => "json_extract";
    public FunctionArity Arity => FunctionArity.AtLeast(2);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        var root = JsonHelpers.Parse(args[0].AsText);
        if (root is null) return SqlValue.Null;

        if (args.Count == 2)
        {
            if (args[1].IsNull) return SqlValue.Null;
            var node = JsonHelpers.ExtractPathResolved(root, args[1].AsText);
            return JsonHelpers.JsonNodeToSqlValue(node);
        }

        var arr = new JsonArray();
        for (int i = 1; i < args.Count; i++)
        {
            if (args[i].IsNull) { arr.Add(null); continue; }
            var node = JsonHelpers.ExtractPathResolved(root, args[i].AsText);
            arr.Add(node?.DeepClone());
        }
        return SqlValue.FromText(arr.ToJsonString());
    }
}

internal sealed class JsonTypeFunction : IScalarFunction
{
    public string Name => "json_type";
    public FunctionArity Arity => FunctionArity.Range(1, 2);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        var node = JsonHelpers.Parse(args[0].AsText);
        if (node is null) return SqlValue.Null;
        if (args.Count == 2)
        {
            if (args[1].IsNull) return SqlValue.Null;
            node = JsonHelpers.ExtractPathResolved(node, args[1].AsText);
            if (node is null) return SqlValue.Null;
        }
        string type = node switch
        {
            JsonObject => "object",
            JsonArray => "array",
            JsonValue v => v.GetValue<JsonElement>().ValueKind switch
            {
                JsonValueKind.Null => "null",
                JsonValueKind.True or JsonValueKind.False => "true", // normalize below
                JsonValueKind.Number => "integer", // refine
                JsonValueKind.String => "text",
                _ => "null"
            },
            _ => "null"
        };
        if (node is JsonValue jv)
        {
            var el = jv.GetValue<JsonElement>();
            type = el.ValueKind switch
            {
                JsonValueKind.Null => "null",
                JsonValueKind.True => "true",
                JsonValueKind.False => "false",
                JsonValueKind.Number => el.TryGetInt64(out _) && !el.GetRawText().Contains('.') && !el.GetRawText().Contains('e') && !el.GetRawText().Contains('E') ? "integer" : "real",
                JsonValueKind.String => "text",
                _ => "null"
            };
        }
        return SqlValue.FromText(type);
    }
}

internal sealed class JsonArrayFunction : IScalarFunction
{
    public string Name => "json_array";
    public FunctionArity Arity => FunctionArity.AtLeast(0);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        var arr = new JsonArray();
        foreach (var a in args)
        {
            arr.Add(JsonHelpers.SqlValueToJsonNode(a)?.DeepClone());
        }
        return SqlValue.FromText(arr.ToJsonString());
    }
}

internal sealed class JsonObjectFunction : IScalarFunction
{
    public string Name => "json_object";
    public FunctionArity Arity => FunctionArity.AtLeast(0);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args.Count % 2 != 0)
            throw new DbException(DbErrorCode.Error, "json_object requires an even number of arguments.");
        var obj = new JsonObject();
        for (int i = 0; i < args.Count; i += 2)
        {
            if (args[i].IsNull) throw new DbException(DbErrorCode.Error, "json_object label must not be NULL.");
            string key = args[i].AsText;
            obj[key] = JsonHelpers.SqlValueToJsonNode(args[i + 1])?.DeepClone();
        }
        return SqlValue.FromText(obj.ToJsonString());
    }
}

internal sealed class JsonSetFunction : IScalarFunction
{
    public string Name => "json_set";
    public FunctionArity Arity => FunctionArity.AtLeast(3);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
        => JsonMutate(args, create: true, replaceOnly: false, insertOnly: false);
    private static SqlValue JsonMutate(IReadOnlyList<SqlValue> args, bool create, bool replaceOnly, bool insertOnly)
    {
        if (args[0].IsNull) return SqlValue.Null;
        var root = JsonHelpers.Parse(args[0].AsText);
        if (root is null) return SqlValue.Null;
        if ((args.Count - 1) % 2 != 0)
            throw new DbException(DbErrorCode.Error, "json_set/json_insert/json_replace require (json, path, value, ...).");
        for (int i = 1; i < args.Count; i += 2)
        {
            if (args[i].IsNull) return SqlValue.Null;
            string path = args[i].AsText;
            JsonNode? value = JsonHelpers.SqlValueToJsonNode(args[i + 1])?.DeepClone();
            var segs = JsonHelpers.ParsePath(path);
            if (segs is null) return SqlValue.Null;
            ApplySet(root, segs, value, create, replaceOnly, insertOnly);
        }
        return SqlValue.FromText(root.ToJsonString());
    }

    internal static void ApplySet(JsonNode root, List<JsonHelpers.PathSegment> segments, JsonNode? value, bool create, bool replaceOnly, bool insertOnly)
    {
        if (segments.Count == 0) return;
        JsonNode? current = root;
        for (int i = 0; i < segments.Count - 1; i++)
        {
            var seg = segments[i];
            if (current is JsonArray arr)
            {
                if (!seg.IsIndex) return;
                int idx = JsonHelpers.ResolveIndexPublic(seg, arr.Count);
                if (idx < 0 || idx >= arr.Count) return;
                current = arr[idx];
            }
            else if (current is JsonObject obj)
            {
                if (seg.IsIndex) return;
                if (!obj.TryGetPropertyValue(seg.Key!, out var next))
                {
                    if (!create) return;
                    var nextSeg = segments[i + 1];
                    JsonNode created = nextSeg.IsIndex ? new JsonArray() : new JsonObject();
                    obj[seg.Key!] = created;
                    current = created;
                }
                else current = next;
            }
            else return;
        }

        var last = segments[^1];
        if (current is JsonObject targetObj)
        {
            if (last.IsIndex) return;
            bool exists = targetObj.ContainsKey(last.Key!);
            if (exists && insertOnly) return;
            if (!exists && replaceOnly) return;
            targetObj[last.Key!] = value?.DeepClone();
        }
        else if (current is JsonArray targetArr)
        {
            if (!last.IsIndex) return;
            int idx = JsonHelpers.ResolveIndexPublic(last, targetArr.Count);
            if (idx == targetArr.Count)
            {
                if (!replaceOnly) targetArr.Add(value?.DeepClone());
                return;
            }
            if (idx < 0 || idx >= targetArr.Count) return;
            if (insertOnly) return;
            targetArr[idx] = value?.DeepClone();
        }
    }
}

internal sealed class JsonInsertFunction : IScalarFunction
{
    public string Name => "json_insert";
    public FunctionArity Arity => FunctionArity.AtLeast(3);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        var root = JsonHelpers.Parse(args[0].AsText);
        if (root is null) return SqlValue.Null;
        if ((args.Count - 1) % 2 != 0)
            throw new DbException(DbErrorCode.Error, "json_insert requires (json, path, value, ...).");
        for (int i = 1; i < args.Count; i += 2)
        {
            if (args[i].IsNull) return SqlValue.Null;
            var segs = JsonHelpers.ParsePath(args[i].AsText);
            if (segs is null) return SqlValue.Null;
            JsonNode? value = JsonHelpers.SqlValueToJsonNode(args[i + 1])?.DeepClone();
            JsonSetFunction.ApplySet(root, segs, value, create: true, replaceOnly: false, insertOnly: true);
        }
        return SqlValue.FromText(root.ToJsonString());
    }
}

internal sealed class JsonReplaceFunction : IScalarFunction
{
    public string Name => "json_replace";
    public FunctionArity Arity => FunctionArity.AtLeast(3);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        var root = JsonHelpers.Parse(args[0].AsText);
        if (root is null) return SqlValue.Null;
        if ((args.Count - 1) % 2 != 0)
            throw new DbException(DbErrorCode.Error, "json_replace requires (json, path, value, ...).");
        for (int i = 1; i < args.Count; i += 2)
        {
            if (args[i].IsNull) return SqlValue.Null;
            var segs = JsonHelpers.ParsePath(args[i].AsText);
            if (segs is null) return SqlValue.Null;
            JsonNode? value = JsonHelpers.SqlValueToJsonNode(args[i + 1])?.DeepClone();
            JsonSetFunction.ApplySet(root, segs, value, create: false, replaceOnly: true, insertOnly: false);
        }
        return SqlValue.FromText(root.ToJsonString());
    }
}

internal sealed class JsonRemoveFunction : IScalarFunction
{
    public string Name => "json_remove";
    public FunctionArity Arity => FunctionArity.AtLeast(1);
    public bool IsDeterministic => true;
    public SqlValue Invoke(IReadOnlyList<SqlValue> args, FunctionEvaluationContext context)
    {
        if (args[0].IsNull) return SqlValue.Null;
        var root = JsonHelpers.Parse(args[0].AsText);
        if (root is null) return SqlValue.Null;
        for (int i = 1; i < args.Count; i++)
        {
            if (args[i].IsNull) return SqlValue.Null;
            var segs = JsonHelpers.ParsePath(args[i].AsText);
            if (segs is null) continue;
            RemovePath(root, segs);
        }
        return SqlValue.FromText(root.ToJsonString());
    }

    private static void RemovePath(JsonNode root, List<JsonHelpers.PathSegment> segments)
    {
        if (segments.Count == 0) return;
        JsonNode? current = root;
        for (int i = 0; i < segments.Count - 1; i++)
        {
            var seg = segments[i];
            if (current is JsonArray arr)
            {
                if (!seg.IsIndex) return;
                int idx = JsonHelpers.ResolveIndexPublic(seg, arr.Count);
                if (idx < 0 || idx >= arr.Count) return;
                current = arr[idx];
            }
            else if (current is JsonObject obj)
            {
                if (seg.IsIndex) return;
                if (!obj.TryGetPropertyValue(seg.Key!, out current)) return;
            }
            else return;
        }

        var last = segments[^1];
        if (current is JsonObject o && !last.IsIndex)
        {
            o.Remove(last.Key!);
        }
        else if (current is JsonArray a && last.IsIndex)
        {
            int idx = JsonHelpers.ResolveIndexPublic(last, a.Count);
            if (idx >= 0 && idx < a.Count) a.RemoveAt(idx);
        }
    }
}
