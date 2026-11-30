---
id: "03"
title: Support quoted CSV fields
difficulty: 3
category: parser
checks: checks/03
---
The product CSV importer (`src/csv.ts`) cannot handle quoted fields. Make
`splitLine()` follow the usual CSV quoting rules:

- A field may be wrapped in double quotes. Inside quotes, commas are literal
  and `""` stands for one `"` character.
- Whitespace around an unquoted field is trimmed (as today). Whitespace
  *inside* quotes is kept; whitespace outside the quotes is ignored.
- Empty fields (`a,,b`, a trailing comma, or `""`) become `""`.
- An unterminated quote throws an `Error` whose message contains
  `unterminated quote`.

`parseProducts()` must report errors from `splitLine()` with the 1-based line
number of the CSV, i.e. the message must contain `line N` (the header is
line 1). Multi-line quoted fields do not need to be supported.
Add tests to `tests/csv.test.ts`. `bun test` must pass.
