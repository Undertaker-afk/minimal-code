# Worker w7 — project `MiniSql.Catalog`

Your directories: `target/src/MiniSql.Catalog/` and `target/tests/MiniSql.Catalog.Tests/` (currently stubs). You own them completely; write nothing else.

## Scope
Schema catalog and type system. Modules: table/column/index/view/trigger definitions, column constraints (PRIMARY KEY incl. AUTOINCREMENT, NOT NULL, UNIQUE, CHECK, DEFAULT, COLLATE, REFERENCES with ON DELETE/UPDATE actions), a catalog with case-insensitive name lookup, schema versioning (schema cookie), DDL validation (duplicate names, unknown columns in indexes, multiple primary keys), ALTER TABLE (rename table/column, add/drop column) with dependent index/view updates, type affinity application on insert (SQLite rules: numeric text -> INTEGER/REAL etc.), constraint checking for a row (NOT NULL, CHECK via a small predicate evaluator you define, UNIQUE via an in-memory key set), foreign key checks against in-memory parent tables, collations (BINARY, NOCASE, RTRIM) with a registry, and serialisation of the catalog to a 'sqlite_schema'-like table of rows using ByteWriter.

Design the namespace/module structure first (write it as an overview XML doc comment on a public static
class `MiniSql.Catalog.ComponentInfo` in ComponentInfo.cs), then implement module by module with tests.
Aim for ~3,500-4,200 lines total.
