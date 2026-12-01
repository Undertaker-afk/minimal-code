# Worker w10 — project `MiniSql.Functions`

Your directories: `target/src/MiniSql.Functions/` and `target/tests/MiniSql.Functions.Tests/` (currently stubs). You own them completely; write nothing else.

## Scope
Built-in SQL function library. Modules: a function registry (name, arity incl. variadic, deterministic flag) for scalar and aggregate functions with case-insensitive lookup and overloads, scalar functions (abs, coalesce, ifnull, nullif, iif, length, lower, upper, substr with negative indexes, trim/ltrim/rtrim with char sets, replace, instr, printf/format with %d %s %f %q %w width/precision, hex, unhex, quote, typeof, round with SQLite semantics, random via seeded provider, zeroblob, char, unicode, like/glob matching with ESCAPE and case rules), date/time functions (date, time, datetime, julianday, unixepoch, strftime with modifiers like '+1 day', 'start of month', 'weekday N', 'localtime' handled via a supplied offset) using IClock for 'now', math functions (sqrt, pow, log, ln, exp, floor, ceil, trig), JSON functions (json_valid, json_extract with $.a.b[0] paths, json_object, json_array, json_type, json_set/insert/replace/remove) with a small JSON parser, and aggregate implementations (count, sum with integer overflow -> error, total, avg, min, max, group_concat with separator, json_group_array) as step/finalize accumulators.

Design the namespace/module structure first (write it as an overview XML doc comment on a public static
class `MiniSql.Functions.ComponentInfo` in ComponentInfo.cs), then implement module by module with tests.
Aim for ~3,500-4,200 lines total.
