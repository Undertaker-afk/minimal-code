# Plan: Frontend an `mc-runtime` anbinden

Stand 2026-11-29, Basis `a2a1783`. Nur Plan, noch nichts verdrahtet. Erst nach Freigabe umsetzen.
Grundlage: `docs/frontend-integration.md` (Backend-Plan), geprüft gegen den Code. Abweichungen stehen in Abschnitt 6.

## 1. Kurzfassung

- **Empfehlung:** `mc_runtime::ChatView` + `apply` direkt als Zustand jedes Chats nutzen, kein eigener Adapter.
  Das Frontend behält nur UI-Zustand (Entwurf, aufgeklappte Tools, Changes-Panel) und rendert aus `DisplayRow`.
- **Erster Schritt:** Schritt 1 + 2a (Abhängigkeit, dann Werkzeug- und Abschlusszeilen aus `ChatView`,
  gespeist von `fixtures::build_turn`). Kein Provider, kein Netz.
- **Testen ohne echtes Modell:** `--mock` spielt Event-Listen durch denselben Reducer. Live-Tests öffnen eine echte
  `Session` mit `mc_agent::testing::ScriptedProvider` (öffentlich, nicht nur `cfg(test)`) in einem Temp-Ordner.
- **Größte Risiken:** (1) `Session` ist nicht `Clone` und `SessionHandle` lässt sich nicht teilen: Event-Pumpe
  und blockierende Aufrufe sind unbequem (Abschnitt 4). (2) Wiedergeöffnete Chats: Das Backend liefert nur
  Modell-Transkript, kein Replay in `ChatView`; Änderungen und Undo überleben kein Resume. (3) Ein neuer Nutzer
  hat per Default `allow_write` und `allow_shell` aus: Der erste echte Chat kann nichts bearbeiten und nichts ausführen.

## 2. Probe-Build (verworfen, nicht committet)

`mc-runtime = { path = "../mc-runtime" }` in `mc-frontend`, dann `cargo check -p mc-frontend` (Windows, 3 Jobs).

| Punkt | Ergebnis |
|---|---|
| Baut? | Ja, ohne Fehler und Warnungen. `Cargo.lock` ändert nur eine Zeile: keine Versionskonflikte |
| Zeit | ~69 s statt ~6 s für den ersten Check (gemeinsames Target, 3 Jobs). Release-Build nicht gemessen |
| Crates | ~105 neue Einträge im Baum; 125 Crates geprüft, 37 kompiliert (Build-Skripte, Proc-Macros) |
| Schwer | `tree-sitter` + 11 Grammatiken (C), `libsqlite3-sys` (gebündeltes C), `tiktoken-rs`, `portable-pty`, `grep-*`, `ignore` |
| Neue Duplikate | `toml` 0.8/0.9, `fancy-regex` 0.13/0.16, `thiserror` 1/2, `hashbrown` 0.15, `bit-set`/`bit-vec`, `rustc-hash` 1/2, `windows-sys` 0.60/0.61; Linux: `zbus` 4 (keyring) neben 5 und 6 (GPUI) |
| Feature `os-keyring` | In `mc-runtime` **Default an** (der Backend-Plan sagt „off“). Windows: `windows-native`. macOS: `apple-native` (Systemframework). Linux: `async-secret-service` + `crypto-rust`, reines Rust, kein `libdbus` zum Bauen. Zur Laufzeit braucht Linux einen Secret-Service (gnome-keyring/KWallet); ohne ihn kommt `CredentialStatus::StoreUnavailable`. CI-Tests müssen einen In-Memory-`CredentialStore` nutzen |
| Lizenzen | Alle neuen Windows-Crates in `deny.toml` erlaubt (Sonderfälle: `encoding_rs` „(Apache/MIT) AND BSD-3“, `foldhash` Zlib, `xxhash-rust` BSL-1.0). `cargo deny` ist lokal nicht installiert, Linux/macOS-Crates nicht geprüft |

## 3. Lückenliste: Frontend-Typ → Backend-Ersatz

| Frontend heute | Ersatz im Backend | Abweichung / fehlt |
|---|---|---|
| `Chat.messages` / `Author` / `Message` (`chat.rs:30`, `:43`) | `ChatView.rows: Vec<DisplayRow>` (`desktop.rs:283`, `:364`) | `DisplayRow` hat keine Zeit und keine Dateinamen am User-Eintrag. Eigene Prompts trägt der Host mit `push_prompt` ein (`desktop.rs:439`), die Session echot sie nicht |
| `run::ToolCall` / `ToolState` (`run.rs:6`, `:13`) | `ToolRow` / `ToolRowState` (`desktop.rs:293`, `:313`) | Backend hat zusätzlich `Streaming`, `elapsed`, `command_state`, `executed`, `tokens`, `preview`. `summary` und `expanded` bleiben UI-Zustand (Map nach `call_id`). `output` wächst bei `ToolProgress` unbegrenzt: Anzeige weiter mit `run::bounded` (`run.rs:150`) |
| `Author::Activity` (Mock) | abgeleitet aus `ToolRowState::Running` + `ToolKind::from_name`, `ChatView.thinking` | Subagent-Zeile hat kein Event (B12 offen) |
| `run::FinishReason` / `BudgetKind` (`run.rs:107`, `:115`) | `mc_agent::FinishReason` in `DisplayRow::Outcome` | 1:1. Nicht aus `mc_runtime` re-exportiert: `mc-agent` als direkte Abhängigkeit oder Re-Export (Frage B2) |
| Resume-Knopf (`run.rs:141` `can_resume`) | `Session::continue_run` (`session.rs:1448`) | Gleiche Regel wie `finish_can_continue` im Backend |
| `approval::Approval` / `Decision` (`approval.rs:5`, `:12`) | `ApprovalPrompt` (`desktop.rs:335`), `respond_approval` (`session.rs:1562`), `ApprovalOutcome` (`approval.rs:118`) | `Stopped` ↔ `Cancelled`. Zuordnung zur Werkzeugzeile über `call_id`. Default bleibt `Remember::Once` |
| `changes::ChangedFile::from_patch` (`changes.rs:31`) | `ChatView.changes: Vec<UncommittedChange>` (`mc-changes/src/lib.rs:89`) | Zähler aus `added_lines`/`removed_lines` nehmen, nicht aus dem (gekürzten) Patch zählen. Mehrere Einträge pro Pfad möglich (ein Eintrag pro Aufruf): fürs Panel nach Pfad gruppieren. `patch` ist leer bei Nicht-UTF-8 |
| Undo (deaktiviert) | `undo_call` / `undo_path` (`session.rs:1314`, `:1323`) | Datei-IO auf dem Aufrufer-Thread, hält den Session-Lock. `RunInFlight` während eines Laufs. Nie `rollback_uncommitted` |
| `Chats` / `ChatId(usize)` (`chat.rs:119`, `:255`) | `SqliteChatStore` + `ChatRecord.chat_id: String` (`chat_store.rs:203`) | `ChatId` bleibt nur View-Schlüssel. `chat_id` = `SessionOptions.id` = Session-ID |
| Projektgruppen | `ChatRecord.workspace`, `WorkspaceFilter` | Leere Projekte („New project“ ohne Chat) kennt der Store nicht: bleiben lokal oder brauchen eigene Tabelle |
| `Chat.updated` (Zeitangaben) | `ChatRecord.updated_at_ms` | Snapshot-Saves heben `updated_at_ms` auch ohne neue Nachricht (z. B. Moduswechsel) |
| `ChatStatus` (`chat.rs:112`) | `ChatView.run_state` (`AwaitingApproval`, `AwaitingInput`) und letzte `Outcome` | Für nicht geöffnete Chats fehlt ein Status im `ChatRecord` (Frage B6) |
| Titel aus erster Zeile | `SessionEvent::ChatTitled` | Die Session benennt den Store **nicht** um; der Host muss `rename` aufrufen |
| Strg+K-Suche (lokal) | `SqliteChatStore::search` (`chat_store.rs:507`) | Blockierendes SQLite: im Hintergrund |
| Entwurf + Anhänge (`chat.rs:12`) | `UserInput::{Text, File, Image}`, `submit` (`session.rs:1478`) | `submit` liest Dateien auf dem Aufrufer-Thread. Entwürfe speichert das Backend nicht: bleiben lokal |
| `settings::Settings` mit `api_key` (`settings.rs:36`) | `RuntimeSettings` (`settings.rs:74`), `set_provider_api_key` (`:281`), `CredentialStatus` (`:56`) | Schlüssel darf nicht im UI-Zustand bleiben. Ein Anbieter heute, Backend hat eine Map. Keyring-Aufrufe können blockieren (macOS-Dialog) |
| Models.dev-Lader (`settings/catalog.rs:102`) | `mc_runtime::Catalog` (`catalog.rs:274`) | Backend-Katalog hat keine Anbieter-Infos (Name, Basis-URL, Key-Variable, Doku), keine Tools/Reasoning/Images-Flags, kein „deprecated“; sein Fetcher folgt keinen Redirects (30 s). Empfehlung: eigenen Lader vorerst behalten |
| Modellwahl → Laufzeit | `HostConfig::from_settings` (`settings.rs:339`) | Verlangt das Modell in einer `ModelRegistry` (`models.toml`). Ein in Models.dev gewähltes Modell gibt sonst `UnknownModel` (Frage B3) |
| `mock.rs` | `fixtures::build_turn` (`fixtures.rs:43`) + eigene Event-Listen | Mock-Stopp = synthetische Events (`RunState` Cancelled, `Finished(Interrupted)`) |

## 4. Verträge, die der Plan einhält

- **Threads.** Nie auf dem UI-Thread: `open`/`resume`/`shutdown`/`set_model` (über `SessionHandle`/`BridgeFuture`),
  `undo_*`, `submit` mit Dateien, `respond_approval` mit `Remember::Project` (schreibt `config.toml`), alle
  `SqliteChatStore`- und `RuntimeSettings`-Aufrufe, Keyring, Probe. Kurz, aber unter dem Session-Lock: `prompt`,
  `steer`, `cancel`, `queue*`, `set_mode`. Jeder Save klont dabei den ganzen Snapshot samt Transkript.
- **Problem:** `Session` ist nicht `Clone`, `SessionHandle` hat kein `into_parts`. Bis das Backend das ändert
  (Frage B1): Handle im App-Zustand, Pumpe per `std::future::poll_fn` + `this.update(...)` in einem GPUI-Task,
  pro Batch einmal `cx.notify()`. Die blockierenden Aufrufe brauchen das Teilen wirklich.
- **IDs.** Chat = `chat_id` (String, = Session-ID). Werkzeugzeile = `call_id`. Freigabe = `ApprovalId`, Frage = `QuestionId`.
  `RunId` beginnt pro Session bei 1 und bleibt beim Resume stabil.
- **Reihenfolge.** `RunStarted` → `RunState(Running)` → Agent-Events → terminaler `RunState` → `Finished`.
  `QueuedPromptStarted` vor dem nächsten `RunStarted`. `ChatTitled` kann nach `Finished` kommen.
  `ChangesUpdated` direkt nach dem `ToolResult` eines `edit`/`write`.
- **Geheimnisse.** API-Schlüssel nur im Passwortfeld, beim Speichern als `SecretString` an `set_provider_api_key`
  (Hintergrund), Feld danach leeren. Danach zeigt die UI nur `CredentialStatus`. `Settings::api_key` im Frontend fällt weg.
  Probe mit `probe_saved_provider`, damit der Schlüssel nicht wieder durch die UI läuft. Kein `Debug`, kein Log mit Schlüssel.
- **Freigaben.** Default bleibt „fragen“. Enter gibt nie frei (wie heute). `allow_shell` aus = `run` ist gar nicht registriert.
  „Für dieses Projekt merken“ (`Remember::Project`) schreibt den **exakt ausgeführten Befehl** (bei Bearbeitung den
  bearbeiteten) in die Nutzer-`config.toml` unter `command_allowlists[<Projektpfad>]`. Er gilt danach still in jedem neuen Chat
  dieses Ordners, über Neustarts hinweg, solange `allow_shell` an ist. Entfernen nur über `forget_project_command` oder die Datei.
- **Undo.** Pro Aufruf `undo_call`, pro Datei `undo_path`. Während eines Laufs deaktiviert. `UndoFailure::Conflict` am
  genannten Pfad zeigen, nichts wurde geändert. Nach einem Resume gibt es kein Undo für alte Änderungen (Snapshot hat keine Changes).
- **Lebensdauer.** Eine Session pro benutztem Chat; beim Chatwechsel läuft sie weiter. Chat löschen: erst
  `shutdown_on` abwarten, **dann** `SqliteChatStore::delete`. Sonst legt ein später Snapshot-Save den Chat wieder an
  (`save_snapshot` macht INSERT, `chat_store.rs:840`). App schließen: alle `shutdown_on` mit Zeitlimit, dann
  `DesktopRuntime` droppen (Sessions vor der Runtime). Nur Drop = Lauf abgebrochen, letzter Snapshot evtl. verloren.

## 5. Schritte

Jeder Schritt lässt die App lauffähig und `cargo test -p mc-frontend` grün. Aufwand: S < 1 Tag, M 1–3 Tage, L > 3 Tage.

**Voraussetzung:** Die laufende Virtualisierung des Verlaufs (`chat_view.rs`, `run_view.rs`, `main.rs`) ist gemergt.
Schritt 2 baut das Rendern um und würde sonst kollidieren.

### Schritt 1: Abhängigkeit und Laufzeit (S) — erledigt
- **Du bekommst:** nichts Sichtbares. Die App startet wie bisher.
- **Dateien:** `Cargo.toml` (`mc-runtime`, `mc-agent`), `main.rs` (`DesktopRuntime` als GPUI-Global, erst bei der ersten Session starten; beim Beenden nach den Sessions droppen).
- **Risiko:** Compile-Zeit (Abschnitt 2), Keyring-Entscheidung.
- **Abnahme:** `cargo check`/`test -p mc-frontend` grün, Start ohne `--mock` und mit `--mock` unverändert.

### Schritt 2: Mock läuft durch den Backend-Reducer (L, in drei PRs)
- **Du bekommst:** gleiches Aussehen, aber jeder Mock-Chat ist jetzt eine Event-Liste wie vom echten Backend.
- **2a Werkzeuge und Abschluss:** `Chat` hält `view: ChatView` + UI-Map nach `call_id`. `run_view.rs` liest `ToolRow`/`Outcome`.
  `run::ToolCall`, `ToolState`, `FinishReason`, `BudgetKind` fallen weg. Dateien: `chat.rs`, `run.rs`, `run_view.rs`, `chat_view.rs`, `mock.rs`.
- **2b Freigaben:** `approval_view.rs` liest `ApprovalPrompt`; Mock-Antwort erzeugt `ApprovalResolved`. `approval.rs` fällt weg.
- **2c Änderungen:** `changes.rs`/`changes_view.rs` aus `UncommittedChange` (Zähler aus `added_lines`/`removed_lines`).
- **Risiko:** Mock-Subagent-Zeile entfällt (kein Event, B12). Zeilen-Keys der Virtualisierung: `rows` ist append-only, aber `push_assistant` hängt Text an eine bestehende Zeile.
- **Abnahme:** Test `apply_all(build_turn())` → eine `run`-Zeile mit Exit 0 und `Succeeded`, Freigabe `Allowed`, eine geänderte Datei, `Outcome(Done)`. Mock-Stopp-Test wie heute (`approval.rs`-Test portiert). Sichtprüfung `--mock`, `--mock --show diff`.

### Schritt 3: Echte Session mit Skript-Provider (M)
- **Du bekommst:** den echten Agenten-Ablauf (Threads, Freigabe, Edit, Stopp) in einem Projektordner, ohne Netz.
- **Dateien:** neu `session_bridge.rs` (öffnen, Pumpe, Shutdown), `main.rs` (`send` → `push_prompt` + `prompt`, Stop → `cancel`), `approval_view.rs` (`respond_approval` mit `Remember::Once`), `tests/live.rs`.
- **Risiko:** Event-Pumpe ohne teilbare Session (B1). `HostConfig::new` lässt Schreiben an, `from_settings` nicht.
- **Abnahme:** Integrationstest mit `tempfile` + `ScriptedProvider`: Prompt → Text, Freigabe beantwortet, Datei geändert, `Finished`, `shutdown_on` liefert `Closed`. Optional Dev-Flag (Entscheidung 6).

### Schritt 4: Einstellungen, Schlüssel, echter Anbieter (L)
- **Du bekommst:** den ersten echten Chat mit deinem Anbieter; Einstellungen bleiben nach Neustart.
- **Dateien:** `settings.rs` (laden/speichern über `RuntimeSettings`, Anbieterliste, Schlüssel nur als Status, „Test connection“, Schalter für Schreiben/Befehle), `settings/catalog.rs` (bleibt Auswahlhilfe), `session_bridge.rs` (`host_config`).
- **Risiko:** `ModelRegistry`-Lücke (B3). Keyring blockiert. Revision-Konflikte beim Speichern.
- **Abnahme:** Test mit In-Memory-`CredentialStore`: Schlüssel speichern → Status `Configured`, kein Schlüssel in `Settings`, im UI-Zustand oder in `Debug`. Probe-Fehler zeigt die `ProbeFailure`-Art.

### Schritt 5: Steuern während des Laufs (M)
- **Du bekommst:** Enter lenkt um (`steer`), Tab reiht ein (`queue`), Warteschlange mit Entfernen/Verschieben, „Resume“ (`continue_run`), Anhänge werden gesendet.
- **Dateien:** `composer.rs`, `main.rs`, `attachments.rs`, neue Warteschlangen-Leiste.
- **Risiko:** `submit` liest Dateien blockierend (B1). `SteerUndelivered` muss in den Entwurf zurück.
- **Abnahme:** Skript-Tests für Steer, Queue, Continue, abgelehnten Anhang (`AttachmentError` am Chip).

### Schritt 6: Änderungen und Undo (M)
- **Du bekommst:** echte Diffs im Panel und funktionierendes Undo pro Aufruf und pro Datei.
- **Dateien:** `changes_view.rs`, `session_bridge.rs`.
- **Risiko:** Undo-IO im Hintergrund braucht teilbare Session (B1).
- **Abnahme:** Skript-Test: Edit → `ChangesUpdated`, `undo_path` stellt Datei her; Konflikt (Datei extern geändert) → Meldung am Pfad, nichts geändert; während Lauf deaktiviert.

### Schritt 7: Gespeicherte Chats (L)
- **Du bekommst:** Chats überleben einen Neustart; Umbenennen, Löschen, Archivieren, Suche über alle Chats.
- **Dateien:** `chat.rs`, `sidebar.rs`, `chat_management.rs`, `main.rs` (Strg+K → `search`), `session_bridge.rs` (`resume_from_store`).
- **Risiko:** Kein Replay in `ChatView` (B4), keine Changes nach Resume (B5), Status geschlossener Chats (B6), Wiederanlage nach Löschen (B7). **Betroffen von Backend-Arbeit, die noch nicht gepusht ist:** Checkliste im SQLite-Store, offene Fragen/Freigaben beim Resume. Bis dahin kommt ein unterbrochener Lauf als `failed` zurück, Warteschlange gehalten, keine alte Freigabekarte zeigen.
- **Abnahme:** Test mit `SqliteChatStore::open_in_memory`: anlegen, Lauf, `shutdown`, `reopen`, Zeilen sichtbar; Löschen nach Shutdown bleibt gelöscht; `ChatTitled` benennt im Store um.

### Schritt 8: Modus, Modell, Kosten (S–M)
- **Du bekommst:** Plan/Build-Schalter, Modellwahl, $ und Cache-Quote in der Titelleiste, Hinweise bei Budget/Guard.
- **Dateien:** `main.rs` (Titelleiste), `chat_view.rs` (`Notice`-Zeilen).
- **Abnahme:** Skript-Test `set_mode` → `ModeChanged`; `set_model` über die Bridge, Fehler lässt altes Modell.

### Später (nach Backend)
- `ask`-Dialog (`QuestionAsked`, `answer_question`; API da, Resume offener Fragen in Arbeit).
- Checkliste oben im Chat (`ChecklistChanged` da, Speicherung im Store in Arbeit).
- Subagent-Zeilen und Task-Verlauf (B12, nicht da).
- Live-Vorschau beim Bearbeiten (`ToolPreview`; Datei/Version/Zeilen sind in Arbeit, noch nicht auf `ToolPreview.tag` bauen).
- `/`- und `@`-Auswahl aus `mc_runtime::composer`.

## 6. Abweichungen vom Backend-Plan (`docs/frontend-integration.md`)

- §4: „keyring feature off by default“ stimmt nicht; `os-keyring` ist Default in `mc-runtime`.
- §8: „Steuermethoden kehren sofort zurück“ stimmt nur teilweise: `submit` liest Dateien, `respond_approval` mit `Project` schreibt eine Datei, und jeder Aufruf wartet, solange `undo_*` den Lock hält.
- §5.1: `open_blocking` nimmt keine ID und keinen Store; für gespeicherte Chats `SessionHandle::open` mit `SessionOptions { id, store }`.
- B13: „uncommitted changes across resume“ ist aufgeführt, aber der Snapshot hat kein Feld dafür.
- Neue Nutzer: `from_settings` übernimmt `allow_write`/`allow_shell` = aus.

## 7. Offene Entscheidungen für dich

1. **Keyring:** `os-keyring` an lassen (Empfehlung; sicherer Speicher, Linux braucht zur Laufzeit einen Secret-Service, dritte `zbus`-Version) oder aus (Schlüssel nur per Umgebungsvariable)?
2. **Zustand:** `ChatView`/`apply` direkt nutzen (Empfehlung: weniger Code, Backend testet die Event-Logik, neue Events landen dort) oder eigener Adapter (volle Kontrolle über Form und Zeitstempel, aber doppelte Logik)?
3. **„Für Projekt merken“** schon in v1? Empfehlung: nein, nur „Allow once“ und „Für diesen Chat“; Projekt erst mit Liste zum Entfernen in den Einstellungen.
4. **Rechte für neue Nutzer:** Schreiben und Befehle standardmäßig aus lassen und in den Einstellungen anbieten (Empfehlung, mit klarem Hinweis im Chat, wenn ein Werkzeug abgelehnt wird)?
5. **Models.dev:** eigenen Lader behalten (Empfehlung) oder auf `mc_runtime::Catalog` umstellen, sobald der Anbieter-Infos hat?
6. **Dev-Flag** (z. B. `--scripted`) für eine Skript-Session in der App, oder nur in Tests?
7. **Hintergrund-Chats:** Sessions beim Chatwechsel weiterlaufen lassen (Empfehlung) oder nur eine aktive Session?

## 8. Fragen und Wünsche an den Backend-Entwickler

1. **B1** `Session: Clone` (ist schon ein `Arc`) oder `SessionHandle::into_parts() -> (Session, SessionEvents)`. Nötig für die Event-Pumpe und blockierende Aufrufe im Hintergrund.
2. **B2** `mc_agent`-Typen (`AgentEvent`, `FinishReason`, `BudgetKind`, `CommandState`, `InjectKind`, `PatchEvent`) aus `mc_runtime` re-exportieren, oder ist eine direkte `mc-agent`-Abhängigkeit gewollt?
3. **B3** Woher bekommt die Desktop-App ihre `ModelRegistry`, wenn das Modell aus Models.dev oder den Settings kommt? Helfer aus `Catalog` + `Settings`?
4. **B4** Replay für wiedergeöffnete Chats, z. B. `ChatView::from_snapshot(&SessionSnapshot)`. `TranscriptRecord` hat keine Exit-Codes, Freigaben oder Changes.
5. **B5** Uncommitted Changes über Resume behalten (in B13 genannt, nicht umgesetzt)?
6. **B6** Letzter Abschlussgrund oder Status im `ChatRecord` für die Seitenleiste ohne `reopen`.
7. **B7** `save_snapshot` legt einen gelöschten Chat neu an. Vertrag „erst Shutdown, dann Delete“ bestätigen oder Saves für gelöschte IDs ablehnen.
8. **B8** Soll die Session bei `ChatTitled` den Store selbst umbenennen, oder bleibt das beim Host?
9. **B9** Doku-Korrekturen aus Abschnitt 6.
10. **B10** Für einen späteren gemeinsamen Katalog: Anbieter-Infos und Fähigkeits-Flags in `mc_runtime::catalog`; Redirect-Verhalten des Fetchers.
11. **B11** Zeitplan und endgültige API der ungepushten Arbeit (B12, Checkliste im Store, offene Fragen/Freigaben beim Resume, Edit-Vorschau mit Datei/Version/Zeilen).

## 9. Nicht geprüft

- `cargo deny` (nicht installiert), Lizenzen der Linux/macOS-only-Crates, Release-Compile-Zeit, Build auf Linux/macOS.
- Dass `ScriptedProvider` alle Abläufe aus Schritt 3–8 abdeckt (nur in `mc-runtime/tests` gesehen).
- Dass Fehlermeldungen des Backends nie Schlüssel enthalten (nur die Doku-Aussage gelesen).
- Ob models.dev Redirects nutzt (relevant für den Backend-Fetcher).
