# Worker w9 — project `MiniSql.Cli`

Your directories: `target/src/MiniSql.Cli/` and `target/tests/MiniSql.Cli.Tests/` (currently stubs). You own them completely; write nothing else.

## Scope
Command-line shell (Exe). Modules: a REPL loop over TextReader/TextWriter (testable), statement splitting that respects quotes, comments and BEGIN...END trigger bodies, multi-line input with continuation prompts, dot-commands (.tables .schema .mode .headers .output .read .import CSV .dump .timer .help .quit .nullvalue .separator .width), output modes (list, csv with RFC-4180 quoting, tsv, column with width computation, box/table drawing, json, markdown, insert statements), a CSV importer with header detection, a .dump generator producing re-loadable SQL, command history with search, argument parsing for the executable, and an in-memory fake IDatabase for tests. Program.cs stays the entry point.

Design the namespace/module structure first (write it as an overview XML doc comment on a public static
class `MiniSql.Cli.ComponentInfo` in ComponentInfo.cs), then implement module by module with tests.
Aim for ~3,500-4,200 lines total.
