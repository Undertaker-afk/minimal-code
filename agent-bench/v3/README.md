# agent-bench v3: C#/.NET „MiniSql“ / C#/.NET "MiniSql"

**Zweck (DE).** v3 des Token-Benchmarks für Coding-Agents (omp, Claude Code, Codex, aider, später **mc**):
dieselbe Idee wie v1/v2 (10 Aufgaben, versteckte Checks, Referenzlösungen), diesmal in einer großen
**C#/.NET**-Codebasis: einer eingebetteten SQL-Datenbank im Stil von SQLite („mini-SQLite“). Die Codebasis ist
absichtlich zu groß für ein 320k-Kontextfenster: präzises Suchen gewinnt, ungenaues Lesen kostet Tokens.
Ähnliche, korrekte Stellen in anderen Projekten (mehrere Sortier-/Vergleichsfunktionen, Tokenizer, Header-Parser,
Zustandsautomaten) dienen als Distraktoren.

**Purpose (EN).** v3 of the coding-agent token benchmark: same idea as v1/v2 (10 tasks, hidden checks,
reference solutions) on a large **C#/.NET** codebase, an embedded SQLite-style SQL database, deliberately too big
to load whole into a 320k window.

Roadmap: v1 = TypeScript (shopkeep), v2 = Rust (depot), **v3 = C#/.NET (dieses Repo / this repo)**, v4 = Assembly.

## Aufbau / layout

| Pfad / path | Inhalt / contents |
|---|---|
| `target/` | .NET-10-Solution `MiniSql.slnx`, nur BCL + xUnit, keine weiteren NuGet-Abhängigkeiten. **~35.7k LOC C# in `src/`** (+9.4k LOC Tests, ≈1.3 MB Quelltext), 745 xUnit-Tests auf der Basis. 11 Projekte: `MiniSql.Core` (Werte, Fehler), `Sql` (Tokenizer, Parser, AST), `Planner` (logische Pläne, Rewriter), `Execution` (Plan-Knoten, Sortierung, Joins), `Storage` (Pager, Seiten, B-Baum, Overflow), `Wal` (Write-Ahead-Log, Checkpoints, Recovery), `Transactions` (MVCC, Locks), `Catalog` (Schema, Kollationen), `Functions` (Skalar-/Aggregatfunktionen), `Wire` (Netzwerkprotokoll, Auth), `Cli` (Shell, Statement-Splitter). Jeder Lauf startet vom Git-Tag `bench-base`. |
| `tasks/NN.md` | Die 10 Aufgaben mit Frontmatter (`id`, `title`, `difficulty`, `category`, `checks`). Nur der Text unter dem Frontmatter geht an den Agenten. / Only the body goes to the agent. |
| `checks/NN/` | Versteckte xUnit-Tests, Pfade gespiegelt zu `target/` (z. B. `checks/04/tests/MiniSql.Transactions.Tests/Hidden04.cs`); werden erst nach dem Agenten hineinkopiert. / Hidden tests, copied into `target/` after the agent. |
| `solutions/NN.patch` | Referenzlösungen (`patch -p1` in `target/`); `solutions/NOTES.md` beschreibt Bug und Fix je Aufgabe. |
| `bench/verify-tasks.sh` | Selbsttest ohne Tokens: Basis-Suite grün, versteckte Checks scheitern auf der Basis, Lösung lässt sich anwenden, mit Lösung alles grün. |
| `XL-SPEC.md`, `XL-wN.md` | Bauanleitung, mit der die omp-Worker die Projekte geschrieben haben (Dokumentation der Entstehung). |

## Die 10 Aufgaben / the 10 tasks

| # | Projekt / project | Aufgabe / task | Schw. | Art |
|---|---|---|---|---|
| 01 | Functions | `LIKE` mit abschließendem `%`, `substr` mit negativem Start / trailing-wildcard LIKE, negative substr start | 2 | bugfix |
| 02 | Wal | Commit-Sequenz beginnt nach Wiederöffnen des WAL von vorn / commit sequence restarts after reopen | 2 | bugfix |
| 03 | Wire | Fehlgeschlagener Transaktionszustand geht während der Verarbeitung verloren / failed-transaction state lost while processing | 3 | bugfix |
| 04 | Transactions | MVCC-GC verwirft Versionen, die ein aktiver Snapshot noch braucht / GC drops versions still visible to a snapshot | 3 | bugfix |
| 05 | Cli | Shell klebt Transaktionsskripte zu einem Statement zusammen (`BEGIN;`, `CASE … END` in Triggern) / splitter glues transaction scripts | 3 | bugfix |
| 06 | Sql | Blob-Literale `X'..'` und Reals mit Punkt am Ende (`5.`) im Tokenizer / blob literals and trailing-dot reals | 2 | bugfix |
| 07 | Catalog | `NOCASE` soll sich wie in SQLite verhalten (nur ASCII falten) / NOCASE must fold ASCII only, like SQLite | 2 | bugfix |
| 08 | Execution | `ORDER BY … DESC` setzt NULLs ans falsche Ende (auch External-Merge-Sort) / DESC puts NULLs on the wrong end | 2 | bugfix |
| 09 | Planner | `LIMIT` wird unter `WHERE` geschoben und liefert zu wenige Zeilen / LIMIT pushed below a filter | 2 | bugfix |
| 10 | Storage | Datenbanken mit Nicht-Standard-Seitengröße lassen sich nicht wieder öffnen / non-default page size cannot be reopened | 3 | bugfix |

Eine Aufgabe gilt als bestanden, wenn alle versteckten Tests und die komplette Testsuite
(`dotnet test MiniSql.slnx`, inkl. der Tests des Agenten) grün sind und keine ursprüngliche Testdatei gelöscht wurde.
/ A task passes when all hidden tests and the full suite are green and no original test file was deleted.

## Ausführen / run

Voraussetzungen / requirements: .NET SDK 10, `patch`, `git`, `python3`.

```sh
cd target && dotnet build MiniSql.slnx && dotnet test MiniSql.slnx   # Basis: grün / base: green
cd .. && bench/verify-tasks.sh                                     # erwartet / expect "ALL OK"
bench/verify-tasks.sh 04                                           # eine Aufgabe / a single task
```

Empfohlen in Sandboxes / recommended in sandboxes: `MSBUILDDISABLENODEREUSE=1 DOTNET_CLI_USE_MSBUILD_SERVER=0 DOTNET_NOLOGO=1`
(keine hängenden MSBuild-Knoten / no lingering MSBuild nodes). Ein kompletter `verify-tasks.sh`-Lauf dauert ca. 5–6 Minuten.

Runner/Meter-Proxy/Adapter: wie in v1 (`agent-bench/v1/bench/`); der Test-Schritt muss für v3 auf
`dotnet test MiniSql.slnx` + `checks/NN/` → `target/` umgestellt werden (offen).
/ The v1 runner/meter proxy is reused; its test step still needs switching to `dotnet test` (open item).

## Entstehung / how it was built

Die Projekte wurden von 10 parallelen omp-Workern (Oh My Pi, headless) über das Gateway `ai.tnt-flo.fyi`
mit ausschließlich kostenlosen Modellen geschrieben (gpt-6-luna, mimo-2.6-pro, claude-haiku-5-5,
deepseek-v4.1-flash, glm-5.3-flash), jeder in einem eigenen Git-Worktree und nur in seinem eigenen
Projekt. Übernommen wurde nur ein grüner Stand (Build ohne Fehler, alle Tests grün) des eigenen Projekts.
Danach kuratiert: kleine Build-/Testfehler von Hand behoben, Bugs geplant bzw. vorhandene Bugs als Aufgaben
genutzt, versteckte Checks geschrieben, Harness verifiziert.
/ Written by 10 parallel headless omp workers using free models only, one project each; only green states were
merged, then curated by hand (small fixes, planted bugs, hidden checks, verified harness).

## Bekannte Grenzen / known limitations

- `Storage`: Der Tabellen-B-Baum (`TableBTree`) läuft beim Einfügen von einigen hundert Zeilen in einen
  Stack-Overflow (Split-Logik der inneren Seiten). Die Aufgaben meiden diesen Pfad.
  / The table B-tree stack-overflows after a few hundred inserts; no task touches it.
- Seitengröße 64 KiB ist nicht darstellbar (`ushort` im Header bzw. `FreeEnd`), unterstützt sind 512–32768.
  / A 64 KiB page size cannot be represented; 512–32768 are supported.
- Der Build zeigt einige Nullable-Warnungen (CS8601/CS8625), aber keine Fehler. / The build has some nullable warnings, no errors.
- Die Projekte sind eher lose gekoppelt; es gibt keine durchgehende End-to-End-SQL-Engine über alle Schichten.
  / The projects are loosely coupled; there is no full end-to-end engine across all layers.
