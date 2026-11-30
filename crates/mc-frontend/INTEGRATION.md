# Plan: Frontend an `mc-runtime` anbinden

Stand 2026-11-30. Phase 1 (Schritte 1, 2a–2c, 3) ist umgesetzt. Grundlage: `docs/frontend-integration.md`
(Backend-Plan, besonders §8 „Contract notes“ und „Answers for the frontend“), geprüft gegen den Code.

## 1. Kurzfassung

- **Zustand:** Jeder Chat hält `mc_runtime::ChatView` und faltet Events mit `mc_runtime::apply`
  (`chat.rs`). Daneben nur UI-Zustand: Dateinamen an eigenen Nachrichten, Endzeiten der Läufe, aufgeklappte
  Werkzeuge und Gruppen, Changes-Panel, Entwurf. Kein eigener Adapter.
- **Mock:** `--mock` sieht aus wie vorher, aber jeder Chat ist eine Event-Liste durch denselben Reducer
  (`mock.rs`). Ohne Session erzeugen „Allow once“/„Deny“ und Stopp die Events, die das Backend senden würde.
- **Echte Session:** Das versteckte Flag `--scripted` öffnet eine echte `Session` mit
  `mc_agent::testing::ScriptedProvider` in einem frischen Temp-Ordner (`session_bridge.rs`): Text streamt, ein
  harmloser Befehl (`echo scripted-ok`) fragt nach Freigabe, `notes.txt` wird neu geschrieben, Stopp, Abschluss.
  Kein Netz, keine Schlüssel.
- **Ohne Flags** verhält sich die App wie bisher: keine Session, keine Runtime, keine Schreibzugriffe, kein Netz
  außer dem Models.dev-Katalog auf der Providers-Seite.
- **Nächster Schritt:** Schritt 4 (Einstellungen, Schlüssel, echter Anbieter).

## 2. Umgesetzt (Phase 1)

| Schritt | Ergebnis |
|---|---|
| 1 | `mc-runtime` als Abhängigkeit, `os-keyring` bleibt an (Default). Die `DesktopRuntime` startet erst mit der ersten Session |
| 2a+2b | Verlauf, Werkzeuge, Abschluss und Freigaben aus `ChatView`. `run::ToolCall`, `ToolState`, `FinishReason`, `BudgetKind` und `approval.rs` sind weg. Freigabekarte aus `ApprovalPrompt`, unter dem Werkzeugschritt ihres `call_id`. `Notice`-Zeilen werden als gedämpfte Hinweise gezeigt. In einem Commit, weil Freigaben Teil desselben Reducers sind |
| 2c | Changes-Karte und Panel aus `ChatView.changes`: eine Vorschau pro Datei, Zähler aus `added_lines`/`removed_lines`, mehrere Edits einer Datei als ein Diff (erstes `before` → letztes `after`). Leerer Patch (kein UTF-8) zeigt die Datei ohne Hunks. Die Karte folgt dem Aufruf aus `changes_call` |
| 3 | `session_bridge.rs`: Runtime als GPUI-Global, `SessionHandle::open` ohne UI-Blockade, `into_parts`, eine Pumpe pro Session, `prompt`/`cancel`/`respond_approval` (immer „once“), Shutdown beim Löschen und Beenden |

**Tests (ohne Netz):** Reducer mit `fixtures::build_turn` (eine `run`-Zeile mit Exit 0 und `Succeeded`,
Freigabe `Allowed`, eine geänderte Datei, `Outcome(Done)`, identisch zum Backend-Reducer); Mock-Freigabe (nur eine
Antwort, Stopp → `Cancelled`) und Mock-Stopp portiert; Integrationstest mit echter Session und Skript-Provider im
Temp-Ordner: Prompt → gestreamter Text, Freigabe beantwortet, Datei auf der Platte geändert, `Finished(Done)`,
zweiter Prompt → Stopp → `Interrupted`, Shutdown liefert `Closed`; abgelehnte Freigabe führt nichts aus.

## 3. Verträge, die das Frontend einhält

- **Threads** (§8): Nichts Blockierendes auf dem UI-Thread. `SessionHandle::open` läuft auf der Runtime, das
  `BridgeFuture` wird in einem GPUI-Task abgewartet. `prompt`, `cancel`, `respond_approval` mit `Remember::Once`
  kehren sofort zurück. `submit` (Dateien), `undo_*`, `Remember::Project`, Store und Settings werden noch nicht
  benutzt.
- **Pumpe:** Pro Session ein GPUI-Task: wartet per `SessionEvents::poll_recv` (ohne Tokio-Kontext), nimmt mit
  `drain` alles Angekommene dazu, faltet das Paket und ruft einmal `cx.notify()`. Streaming hängt Text an die
  letzte Zeile an; die Zeilenliste der Virtualisierung entsteht pro Bild, nicht pro Token (`rows` über 2000 Zeilen:
  ~0,1 ms im Debug-Test).
- **IDs:** Werkzeugzeile = `call_id`, Freigabe = `ApprovalId` (Karte über `call_id` am Werkzeugschritt).
  `ChatId(usize)` bleibt reiner View-Schlüssel, bis Chats gespeichert werden (Schritt 7).
- **Titel:** `ChatTitled` setzt den Titel in der UI; das Frontend ruft nie `rename` dafür auf.
- **Lebensdauer:** Eine Session pro Chat, beim Chatwechsel läuft sie weiter. Chat löschen: erst Session-Shutdown
  (im Hintergrund), dann aus der Liste. App beenden (`on_app_quit`): alle Sessions mit Zeitlimit 3 s herunterfahren,
  danach die `DesktopRuntime` droppen. Das wartet kurz, aber erst wenn das Fenster schon zu ist.
- **Freigaben:** Default „fragen“. Nur „Allow once“ (nur per Maus/Touch, nie per Enter oder Tastatur-Default) und
  „Deny“. Kein „Für dieses Projekt merken“.
- **Anzeige-Grenzen** bleiben im Frontend (`run::bounded`, `changes::bounded_patch`).

## 4. Nächste Schritte

Jeder Schritt lässt die App lauffähig und `cargo test -p mc-frontend` grün. Aufwand: S < 1 Tag, M 1–3 Tage, L > 3 Tage.

### Schritt 4: Einstellungen, Schlüssel, echter Anbieter (L)
- **Du bekommst:** den ersten echten Chat mit deinem Anbieter; Einstellungen bleiben nach Neustart.
- **Dateien:** `settings.rs` (laden/speichern über `RuntimeSettings`, Schlüssel nur als `CredentialStatus`,
  „Test connection“ mit `probe_saved_provider`, Schalter für Schreiben/Befehle), `session_bridge.rs`
  (`HostConfig::from_catalog` statt Skript-Host, `approve_commands = true`), neuer Chat öffnet eine Session.
- **Hinweis:** `from_settings`/`from_catalog` übernehmen `allow_write`/`allow_shell` = aus. Ohne Schalter kann der erste
  echte Chat nichts bearbeiten und nichts ausführen.
- **Risiko:** Keyring kann blockieren (macOS-Dialog), also im Hintergrund. Revision-Konflikte beim Speichern.
- **Abnahme:** Test mit In-Memory-`CredentialStore`: Schlüssel speichern → `Configured`, kein Schlüssel in
  `Settings`, UI-Zustand oder `Debug`. Probe-Fehler zeigt die `ProbeFailure`-Art.

### Schritt 5: Steuern während des Laufs (M)
- Enter lenkt um (`steer`), Tab reiht ein (`queue`), Warteschlange mit Entfernen/Verschieben, „Resume“
  (`continue_run`), Anhänge werden gesendet (`submit` im Hintergrund; heute bleiben Anhänge in Session-Chats nur Chips).
- **Risiko:** `SteerUndelivered` muss in den Entwurf zurück.
- **Abnahme:** Skript-Tests für Steer, Queue, Continue, abgelehnten Anhang (`AttachmentError` am Chip).

### Schritt 6: Undo (M)
- Undo pro Aufruf (`undo_call`) und pro Datei (`undo_path`), im Hintergrund über einen `Session`-Klon; während
  eines Laufs deaktiviert; `UndoFailure::Conflict` am Pfad zeigen. Das offene Panel folgt `ChangesUpdated` schon
  (`ChangesPanel::set_files`).
- **Abnahme:** Skript-Test: Edit → `ChangesUpdated`, `undo_path` stellt die Datei her; Konflikt → Meldung, nichts geändert.

### Schritt 7: Gespeicherte Chats (L)
- Chats überleben einen Neustart; Umbenennen, Löschen, Archivieren, Suche über alle Chats.
- **Dateien:** `chat.rs`, `sidebar.rs`, `chat_management.rs`, `main.rs` (Strg+K → `search`), `session_bridge.rs`
  (`SqliteChatStore` im Hintergrund, `resume_from_store`, geschlossene Chats per `ChatView::from_snapshot`).
- Seitenleiste ohne geöffnete Session: `ChatRecord.status`, bei verlorenem Prozess `status.at_rest()`.
- Offene Freigaben/Fragen kommen nach dem Resume als neue Events (`pending_prompts`); die Antwort startet einen neuen Lauf.
- **Abnahme:** Test mit `SqliteChatStore::open_in_memory`: anlegen, Lauf, Shutdown, wieder öffnen, Zeilen sichtbar;
  gelöschter Chat bleibt gelöscht; `ChatTitled` ohne `rename`.

### Schritt 8: Modus, Modell, Kosten (S–M)
- Plan/Build-Schalter (`set_mode`), Modellwahl (`set_model` über die Runtime), Hinweise bei Budget/Guard.
- **Abnahme:** Skript-Test `set_mode` → `ModeChanged`; `set_model`-Fehler lässt das alte Modell.

### Später
- `ask`-Dialog (`QuestionAsked`, `answer_question`), Checkliste oben im Chat (`ChecklistChanged`),
  Subagent-Zeilen (`ChatView.tasks`), Live-Vorschau beim Bearbeiten (`ToolPreview`), `/`- und `@`-Auswahl aus
  `mc_runtime::composer`.

## 5. Entscheidungen (getroffen)

1. `os-keyring` bleibt an.
2. `ChatView`/`apply` direkt als Zustand, kein eigener Adapter.
3. Freigaben: nur „Allow once“ und „Deny“; „Für Projekt merken“ erst mit Liste zum Entfernen in den Einstellungen.
4. Hintergrund-Chats: Sessions laufen beim Chatwechsel weiter.
5. Dev-Flag `--scripted` für eine Skript-Session in der App.
6. Models.dev: eigener Lader bleibt vorerst (Auswahlhilfe in den Einstellungen).

## 6. Offene Punkte

- **Mock-Abweichung:** Kurze Mock-Antworten enden ohne Abschlusszeile (nur `RunState::Finished`, kein
  `Finished`-Event), damit `--mock` aussieht wie vorher. Ein echter Lauf hat immer eine.
- **`run`-Ausgabe (Backend, ungeklärt):** Im Integrationstest unter `cargo test` auf Windows enthält das Ergebnis von
  `echo scripted-ok` nur die Kopfzeile (`exit 0 · 0.4s`, `mc-tools/src/run.rs:273`), keine Befehlsausgabe und kein
  `ToolProgress`. Nicht geprüft, ob das in der laufenden App auch so ist.
- **Gemeinsames Build-Verzeichnis:** Worktrees desselben Repos teilen in einem gemeinsamen `CARGO_TARGET_DIR`
  Fingerprints (gleiche relative Pfade). Ein Build in einem Worktree kann den eines anderen als „Fresh“ markieren,
  dann prüft Cargo veraltete Quellen. Pro Worktree ein eigenes Unterverzeichnis verwenden.
- **Nicht geprüft:** Sichtprüfung der App (nicht gestartet), `cargo deny`, Builds auf Linux/macOS, Release-Compile-Zeit.
