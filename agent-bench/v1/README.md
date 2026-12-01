# agent-bench: Token-Benchmark für Coding-Agents / token benchmark for coding agents

**Zweck (DE).** Dieses Repo kalibriert bestehende Coding-Agents (omp, Claude Code, Codex, aider) und
später **mc** ([minimal-code](https://github.com/Undertaker-afk/minimal-code)) auf denselben 10 Aufgaben in
derselben mittelgroßen Codebasis. Gemessen wird, wo die Tokens hingehen (Kategorien aus PLAN.md §2.6/§13.1:
Startup-/Preamble-Steuer, Tool-Definitionen, Tool-Ergebnisse, Replay vs. neue Inhalte, Output, Reasoning,
Cache, Turns, Tool-Calls, $, Zeit). So sieht man, was mc von den anderen übernehmen sollte und wo mc's eigene
Methoden (LinePatch-Koordinaten, kein Replay, kein Echo, Summary-first-Reads, …) gewinnen.

**Purpose (EN).** Calibrates existing coding agents (omp, Claude Code, Codex, aider) and later **mc**
(minimal-code) on the same 10 tasks in the same medium-sized codebase, attributing tokens to the PLAN.md
§2.6/§13.1 categories, to decide what mc should copy and where its own design wins.

**Codebasis-Größe & 320k-Kontext (DE).** v1 ist eine TypeScript-Codebasis mit ~21k LOC (≈203k o200k-Tokens in `src/`). Das ist absichtlich zu groß, um sie komplett in ein 320k-Kontextfenster zu laden: Agents müssen gezielt suchen, und ähnlich benannte, korrekte Distraktoren (andere `calculateTotals`, CSV-Splitter, Caches, Fehlerklassen mit anderen Namen) bestrafen ungenaues Lesen mit Tokens. Wer weniger/billigere Tokens für dieselbe bestandene Aufgabe braucht, gewinnt. Die Erweiterung von ~12k auf ~21k LOC (14 neue Bounded Contexts: giftcards, loyalty, subscriptions, carriers, pickup, routing, addresses, stores, pos, forecasting, pricing-ops, integrations, edi, filedrops) wurde von parallelen omp-Workern (gpt-6-luna) erzeugt und danach kuratiert (nur typsaubere, getestete, verdrahtete Kontexte übernommen; toter Code entfernt).

**Roadmap:** v1 = TypeScript (~20k LOC, dieses Repo). Geplant: **v2 Rust**, **v3 C#**, **v4 Assembly** — gleiche Idee (10 Aufgaben steigender Schwierigkeit, versteckte Checks, Referenzlösungen), andere Sprache/Toolchain.

**Codebase size & 320k context (EN).** v1 is TypeScript, ~21k LOC (≈203k o200k tokens in `src/`), deliberately too large to load whole into a 320k window next to an agent transcript; precise search wins, sloppy reading costs tokens. Roadmap: v2 Rust, v3 C#, v4 Assembly.

## Aufbau / Layout

| Pfad / path | Inhalt / contents |
|---|---|
| `target/` | Das Zielprojekt **shopkeep**: Commerce-Backend + Storefront (TypeScript/Bun, keine Dependencies). 334 Module / ~21.1k LOC in `src/` (Backend 275 Dateien / 17.5k LOC in 30+ Bounded Contexts, Frontend `src/web` 59 Dateien / 3.6k LOC + 1.7k LOC CSS), 498 Tests in < 1 s. ≈ 203k o200k-Tokens TS in `src/` (+ 77k Tests ≈ 290k): der ganze Baum passt gerade NICHT mehr sinnvoll neben einen Agent-Verlauf in ein 320k-Kontextfenster. Stand für jeden Lauf = Git-Tag `bench-base`. / Target project (~21k LOC, ~203k o200k tokens of src); every run starts from tag `bench-base`. |
| `prompts/NN-*.md` | Die 10 Aufgaben mit Frontmatter (`id`, `difficulty`, `checks`). Nur der Text unter dem Frontmatter geht an den Agenten. / Only the body goes to the agent. |
| `checks/NN/` | Versteckte Tests, werden erst nach dem Agenten nach `tests/hidden/` kopiert. / Hidden tests, copied in after the agent finishes. |
| `solutions/NN.patch` | Referenzlösungen (bestehen alle Checks). / Reference solutions. |
| `bench/run.ts`, `bench/run.sh` | Runner. |
| `bench/meter-proxy.ts` | Lokaler Proxy, der Token-Usage aus jeder Antwort mitschreibt (OpenAI Chat, OpenAI Responses, Anthropic; Stream und Nicht-Stream). Loggt nie Bodies oder Header. / Local proxy that records usage from every response; never logs bodies or headers. |
| `bench/attribution.ts` | Token-Zuordnung (o200k-Schätzung) nur im Speicher; geloggt werden nur Zahlen und Tool-Namen. |
| `bench/prices.json` | Preistabelle für geschätzte $ (PLAN §2.1; Flash-Modelle als Platzhalter 0). |
| `bench/verify-tasks.sh` | Selbsttest: jede versteckte Prüfung scheitert auf der Basis und besteht mit der Referenzlösung. |
| `bench/adapters/<agent>.sh` | Ein Adapter pro Agent: `omp`, `claude`, `aider`, `codex`, `mc` (Stub für minimal-code), plus `reference` (wendet die Lösung an) und `noop` (tut nichts). |
| `results/` | `<agent>-<model>.json` + `.md`, Details pro Lauf in `results/runs/` (Diff, Agent-Log, Meter-Log, Check-Log). |

## Die 10 Aufgaben / the 10 tasks

| # | Aufgabe / task | Schwierigkeit | Check (versteckt / hidden) |
|---|---|---|---|
| 01 | Methode `calcualteTotals` → `calculateTotals` umbenennen | 1 | neue Methode existiert, alte nicht, kein `calcualte` mehr in src/tests/README |
| 02 | `formatMoney` für negative Beträge | 2 | `-150 → "-€1.50"`, Gruppierung, positive unverändert |
| 03 | CSV: Felder in Anführungszeichen | 3 | Kommas/`""` in Quotes, Trimmen, leere Felder, Fehler `unterminated quote`, `line N` |
| 04 | Rabatt-Bugs aus Support-Ticket | 4 | `minSubtotal` inklusiv, Total ≥ 0 mit gedeckeltem Rabatt, Reihenfolge egal |
| 05 | TTL für den LRU-Cache | 5 | Fake-Clock: Default-/Per-Entry-TTL, `size`, `prune()`, Kapazität, LRU |
| 06 | `GET /products` mit Filter/Sortierung/Pagination | 6 | Seitenobjekt, Filter, `q`, 3 Sortierungen, 8 Fälle → 400 |
| 07 | Buy-X-get-Y-Rabatt + `parseDiscount` + `POST /carts/:id/discounts` | 7 | Rechnung, Validierung (12 ungültige Inputs), 200/400/409, Checkout-Total |
| 08 | Race Condition: Überverkauf bei parallelem Checkout | 8 | kein Overselling, Write-Reihenfolge, fehlerhafter Write blockiert nicht, SKUs parallel |
| 09 | Typisierte Fehlerklassen + einheitliche HTTP-Fehler | 9 | `errors.ts`-Klassen, typisierte Throws in allen Modulen, `{error:{code,message}}`, 500 ohne Leak |
| 10 | Persistenz (`Store`/`FileStore`), Neustart, `Idempotency-Key` | 10 | atomare Writes, keine verlorenen Updates, Bestand/Bestellungen nach Neustart, Idempotenz auch parallel |

Die Codebasis enthält absichtlich ähnliche, aber korrekte Stellen (z. B. `calculateTotal`/`computeTotals`/`calcLineTotals`,
ein zweiter CSV-Reader, ein TTL-Map- und Mutex-Util, `formatPrice`/`formatCurrency`), damit Suchen nicht Glückssache ist.
/ The codebase deliberately contains similar-looking correct code as distractors.

Eine Aufgabe gilt als bestanden, wenn **alle versteckten Tests und die komplette Testsuite**
(inkl. der Tests des Agenten) grün sind und keine der ursprünglichen Testdateien gelöscht wurde.
/ A task passes when all hidden tests and the full suite are green and no original test file was deleted.

## Ausführen / run

Voraussetzungen / requirements: `bun` ≥ 1.1, `git`, der jeweilige Agent (z. B. `bun install -g @oh-my-pi/pi-coding-agent`).

```sh
# Key: aus Datei (Standard) oder Env / key from file (default) or env
#   /workspace/secrets/ai-gateway-omp-bench.key   (chmod 600, nie committen / never commit)
export BENCH_API_KEY_FILE=/workspace/secrets/ai-gateway-omp-bench.key

# omp, Modell vom Gateway, Aufgaben 01 und 02 / omp, gateway model, tasks 01 and 02
bun bench/run.ts --agent omp --model glm-5.3-flash --prompts 01,02
# alle 10 / all 10
bench/run.sh omp glm-5.3-flash all
# andere Agents / other agents
bun bench/run.ts --agent claude --model claude-haiku-5-5 --prompts 01
```

Optionen / options: `--prompts 01,02|all`, `--runs N` (Wiederholungen, Bericht mit Mittelwert/Median; PLAN §13.3 empfiehlt ≥ 3), `--fresh` (alte Ergebnisse verwerfen), `--timeout <s>` (default 1800), `--upstream <url>`
(default `https://ai.tnt-flo.fyi`), `--port` (Proxy, default 18080), `--label` (Name der
Ergebnisdatei), `--keep` (Arbeitsverzeichnis behalten). omp-Adapter: `BENCH_THINKING`,
`BENCH_CONTEXT_WINDOW`, `BENCH_MAX_TOKENS`.

Ergebnisse werden pro Agent+Modell zusammengeführt, man kann also Aufgaben einzeln nachholen.
/ Results are merged per agent+model, so tasks can be run one at a time.

### Harness prüfen / validate the harness (0 Tokens)

```sh
bench/verify-tasks.sh                             # erwartet / expect "ALL OK"
bun bench/run.ts --agent reference --model none   # erwartet / expect 10/10 PASS
bun bench/run.ts --agent noop --model none        # erwartet / expect 10/10 FAIL
MOCK_PORT=18999 bun bench/dev/mock-openai.ts &    # Offline-Mock für Adapter-Tests
BENCH_API_KEY=dummy bun bench/run.ts --agent omp --model mock-model --upstream http://127.0.0.1:18999 --prompts 01 --label mock
```

## Storefront starten / run the shop

```sh
cd target && bun run start            # http://localhost:3000  (PORT=… zum Ändern)
```

Ein Prozess liefert API und Frontend (Vanilla-TS-SPA, beim Start mit `Bun.build` gebündelt, strikte CSP,
lokale SVG-Bilder). Demo-Daten: 50 Produkte, Kunden, Bestellungen; Admin-Login wird beim Start ausgegeben
(`ADMIN_EMAIL`/`ADMIN_PASSWORD` überschreiben). Routen / routes: `/shop`, `/shop/p/:sku`, `/cart`, `/checkout`,
`/orders/:id`, `/login`, `/account` (Profil, Adressen, Bestellungen, Benachrichtigungen, Datenschutz),
`/admin` (Bestellungen, Kunden, Analytics, Audit, Feature-Flags). Das Frontend funktioniert auf der Basis
und nach jeder der 10 Lösungen (Array oder Seitenobjekt bei `/products`, Promo-Feld nutzt
`POST /carts/:id/discounts` falls vorhanden, beide Fehlerformate).

## Screenshots der Storefront / storefront screenshots

| Seite / page | Bild / image |
|---|---|
| account addresses | ![account addresses](screenshots/shot-account-addresses.png) |
| account notifications | ![account notifications](screenshots/shot-account-notifications.png) |
| account orders | ![account orders](screenshots/shot-account-orders.png) |
| account privacy | ![account privacy](screenshots/shot-account-privacy.png) |
| account | ![account](screenshots/shot-account.png) |
| admin analytics mobile | ![admin analytics mobile](screenshots/shot-admin-analytics-mobile.png) |
| admin analytics | ![admin analytics](screenshots/shot-admin-analytics.png) |
| admin audit | ![admin audit](screenshots/shot-admin-audit.png) |
| admin customers | ![admin customers](screenshots/shot-admin-customers.png) |
| admin flags | ![admin flags](screenshots/shot-admin-flags.png) |
| admin orders | ![admin orders](screenshots/shot-admin-orders.png) |
| after place | ![after place](screenshots/shot-after-place.png) |
| cart | ![cart](screenshots/shot-cart.png) |
| checkout | ![checkout](screenshots/shot-checkout.png) |
| login | ![login](screenshots/shot-login.png) |
| order paid | ![order paid](screenshots/shot-order-paid.png) |
| product | ![product](screenshots/shot-product.png) |
| shop mobile | ![shop mobile](screenshots/shot-shop-mobile.png) |
| shop mobile2 | ![shop mobile2](screenshots/shot-shop-mobile2.png) |
| shop | ![shop](screenshots/shot-shop.png) |

## Wie gemessen wird / how tokens are measured

1. Der Runner exportiert `target/` aus dem Tag `bench-base` in ein frisches Temp-Verzeichnis
   (eigenes Git-Repo mit einem Commit). / Fresh export of `target/` at `bench-base`.
2. Der Agent spricht **nur** mit `http://127.0.0.1:18080` (Meter-Proxy) → Gateway. Der Proxy
   summiert `input` (inkl. Cache), `cacheRead`, `cacheWrite`, `output`, `reasoning` und zählt
   Requests. Bei OpenAI-Streams erzwingt er `stream_options.include_usage`.
   / The agent only talks to the meter proxy, which sums usage from every response.
3. Pro Request schätzt der Proxy (o200k, nur im Speicher) die Kategorien unten; geloggt werden nur Zahlen
   und Tool-Namen, nie Bodies, Header oder Keys. / Per request the proxy estimates the categories below.
4. Zusätzlich schreibt der Adapter, falls möglich, die eigene Zählung des Agenten nach
   `agent-usage.json` (Gegenprobe). / Adapters also save the agent's own usage for cross-checking.
5. Danach: Diff sichern, versteckte Tests + volle Suite laufen lassen.

### Ledger-Spalten / ledger columns (results/<agent>-<label>.md/.json)

| Spalte / column | Bedeutung / meaning | PLAN |
|---|---|---|
| Input / Cached / Output / Reasoning | vom Provider gemeldet (Input inkl. Cache) / provider-reported | §13.1 `in/cr/out/think` |
| Req | Requests = Turns inkl. Nebenanfragen / requests incl. side calls | §2.3 |
| Preamble est. | System-Prompt + Tool-Definitionen des ersten agentischen Requests (Startup-Steuer) | §2.6 #9, §7.9 |
| Tool results est. | Tokens der Tool-Ergebnisse (nach Tool im JSON: `ledger.est.toolResultsByName`) | §2.6 #4, #8, #10 |
| Tool args est. | Output-Tokens in Tool-Call-Argumenten (Edit-Payload) | §2.6 #3, §5.4 |
| $ | geschätzt aus `bench/prices.json` | §13 L12 |
| JSON: `newTokens` / `replayTokens` | erstmals gesendete vs. erneut gesendete Konversationsteile | §2.2/§2.3 |
| JSON: `toolCalls` | Aufrufe und Argument-Tokens je Tool | §13.1 `call` |
| JSON: `ttftMsMedian`, `wallMs` | Latenz / Wandzeit | §2.2 |

**Hinweis omp:** omp schickt beim Start ~7 kleine Probe-Requests (Modell-Capability-Check,
„17 × 23“) zusätzlich zum eigentlichen Gespräch. Der Proxy zählt sie mit (das ist realer
Verbrauch), omps eigene Zählung nicht. / omp sends ~7 tiny capability probes at startup; the meter
counts them, omp's own usage does not.

## Neuen Agenten hinzufügen / adding an agent

`bench/adapters/<name>.sh` anlegen. Vertrag / contract: cwd = `$BENCH_WORKDIR`, Aufgabe aus
`$BENCH_PROMPT_FILE`, Modell `$BENCH_MODEL`, Basis-URL `$BENCH_BASE_URL` (ohne `/v1`), Key
`$BENCH_API_KEY`; optional `$BENCH_OUT_DIR/agent-usage.json`; `--version` gibt die Version aus.
Wichtig: der Agent darf nur über `$BENCH_BASE_URL` gehen, sonst fehlen Tokens.

## Fairness

- Alle Agenten starten vom selben Commit (`bench-base`); `checks/` liegt nie im Arbeitsverzeichnis.
- Der omp-Adapter nutzt ein isoliertes Agent-Verzeichnis (keine Skills/Memory/Extensions des Users).
- Tokens ≠ Kosten: Cache-Reads sind meist billiger; deshalb werden sie getrennt ausgewiesen.
- `bench-base` zeigt auf die v1-Basis (334 Module, ~21k LOC). Frühere Basen: `2cc0af5` (237 Module, ~12k LOC) und
  `d2b24e7` (11 Dateien); `git tag -f bench-base <sha>` stellt sie wieder her. / Previous bases: `2cc0af5`, `d2b24e7`.
- Live-Läufe brauchen einen Gateway-Key in `/workspace/secrets/ai-gateway-omp-bench.key` (0600, nie committen).
