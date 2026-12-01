# agent-bench v2: Rust-Workspace „depot“ / Rust workspace "depot"

**Zweck (DE).** v2 des Token-Benchmarks für Coding-Agents (omp, Claude Code, Codex, aider, später **mc**):
dieselbe Idee wie v1 (10 Aufgaben, versteckte Checks, Referenzlösungen), aber in einer großen
**Rust**-Codebasis. Die Codebasis ist absichtlich zu groß, um sie komplett in ein 320k-Kontextfenster zu laden:
präzises Suchen gewinnt, ungenaues Lesen kostet Tokens. Ähnlich benannte, korrekte Stellen in anderen
Crates (mehrere CSV-Writer, Caches, Rabatt-/Steuer-Rechner, Zeit-Buckets) dienen als Distraktoren.

**Purpose (EN).** v2 of the coding-agent token benchmark: same idea as v1 (10 tasks, hidden checks,
reference solutions) on a large **Rust** codebase, deliberately too big to load whole into a 320k window.

Roadmap: v1 = TypeScript (shopkeep), **v2 = Rust (dieses Repo / this repo)**, v3 = C#/.NET, v4 = Assembly.

## Aufbau / layout

| Pfad / path | Inhalt / contents |
|---|---|
| `target/` | Cargo-Workspace **depot** (Lager- & Fulfillment-Backoffice), nur `std`, keine crates.io-Dependencies, offline baubar. **~37.9k LOC Rust in `src/`** (+5.2k LOC Integrationstests, ≈1.2 MB Quelltext ≈ 300k Tokens), 481 Tests auf der Basis. 11 Crates: `depot-core` (Money, Ids, Clock, Fehler), `catalog`, `inventory`, `orders`, `billing`, `shipping`, `store` (JSON/CSV/WAL-Repository/TTL-Cache/Query-Parser), `auth` (SHA-256/HMAC/PBKDF2, RBAC, Sessions, Rate-Limits), `reporting`, `scheduler` (Cron, Queue, Retry, DAG-Workflows), `api` (HTTP/1.1-Parser, Router, Middleware). Jeder Lauf startet vom Git-Tag `bench-base`. |
| `tasks/NN.md` | Die 10 Aufgaben mit Frontmatter (`id`, `difficulty`, `category`, `checks`). Nur der Text unter dem Frontmatter geht an den Agenten. / Only the body goes to the agent. |
| `checks/NN/` | Versteckte Tests, Pfade gespiegelt zu `target/` (z. B. `checks/04/crates/depot-billing/tests/hidden_04.rs`); werden erst nach dem Agenten hineinkopiert. / Hidden tests, copied into `target/` after the agent. |
| `solutions/NN.patch` | Referenzlösungen (`patch -p1` in `target/`). |
| `bench/verify-tasks.sh` | Selbsttest ohne Tokens: Basis-Suite grün, versteckte Checks scheitern auf der Basis, Lösung lässt sich anwenden, mit Lösung alles grün. |
| `XL-SPEC.md`, `XL-wN.md` | Bauanleitung, mit der die omp-Worker die Crates geschrieben haben (Dokumentation der Entstehung). |

## Die 10 Aufgaben / the 10 tasks

| # | Crate | Aufgabe / task | Schw. | Art |
|---|---|---|---|---|
| 01 | catalog | Promotions: Mindestbestellwert inklusiv, gestapelte Rabatte reihenfolgeunabhängig und ≤ Zwischensumme | 3 | bugfix |
| 02 | inventory | Race Condition: parallele Reservierungen überverkaufen | 4 | concurrency |
| 03 | orders | Ungültiger Statusübergang Shipped→Paid, Erstattung ignoriert Zeilenrabatt | 2 | bugfix |
| 04 | billing | CSV-Export: Felder mit Zeilenumbrüchen nicht RFC-4180-gequotet | 2 | bugfix |
| 05 | shipping | Volumengewicht auf 100 g aufrunden, abrechenbares Gewicht | 2 | bugfix |
| 06 | store | TTL-Cache: Ablauf genau am Ablaufzeitpunkt, LRU-Recency bei `get` | 2 | bugfix |
| 07 | auth | RBAC: explizites Deny schlägt geerbtes Wildcard-Allow | 3 | bugfix |
| 08 | reporting | ISO-Wochen um den Jahreswechsel | 3 | bugfix |
| 09 | scheduler | Cron: Schritte auf Bereichen (`10-50/15`) und `start/step` | 3 | bugfix |
| 10 | api | Chunked Uploads: Trailer bereitstellen, unsichere Trailer ablehnen, Body-Limit über alle Chunks | 4 | feature |

Eine Aufgabe gilt als bestanden, wenn alle versteckten Tests und die komplette Testsuite
(`cargo test --workspace`, inkl. der Tests des Agenten) grün sind und keine ursprüngliche Testdatei gelöscht wurde.
/ A task passes when all hidden tests and the full suite are green and no original test file was deleted.

## Ausführen / run

Voraussetzungen / requirements: Rust ≥ 1.80 (stable), `patch`, `git`.

```sh
cd target && cargo build --workspace && cargo test --workspace   # Basis: grün / base: green
cd .. && bench/verify-tasks.sh                                 # erwartet / expect "ALL OK"
bench/verify-tasks.sh 04                                       # eine Aufgabe / a single task
```

`verify-tasks.sh` nutzt ein gemeinsames `CARGO_TARGET_DIR` (Default `/tmp/agent-bench-v2-target`), damit
Rebuilds inkrementell bleiben. Achtung: Kopien von `target/` immer mit frischen mtimes anlegen (`cp -r`,
nicht `cp -a`), sonst hält Cargo alte Artefakte für aktuell.
/ Always copy `target/` with fresh mtimes (`cp -r`, not `cp -a`) when sharing a target dir.

Runner/Meter-Proxy/Adapter: wie in v1 (`agent-bench/v1/bench/`); der v1-Runner ruft `bun test` auf und muss für
v2 auf `cargo test --workspace` + `checks/NN/` → `target/` umgestellt werden (offen).
/ The v1 runner/meter proxy is reused; its test step still needs switching to cargo (open item).

## Entstehung / how it was built

Die Crates wurden von 10 parallelen omp-Workern (Oh My Pi, headless) über das Gateway `ai.tnt-flo.fyi`
mit ausschließlich kostenlosen Modellen geschrieben (gpt-6-luna, mimo-2.6-pro, claude-haiku-5-5,
deepseek-v4.1-flash, glm-5.3-flash), jeder in einem eigenen Git-Worktree und nur in seinem eigenen
Crate. Übernommen wurde nur das eigene Crate jedes Workers. Danach kuratiert: Build/Tests grün, Bugs
geplant, Checks geschrieben, Harness verifiziert.
