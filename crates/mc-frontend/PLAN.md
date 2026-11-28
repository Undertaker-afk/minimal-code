# Frontend: minimal code

Grundlage: Abschnitt 12 und 21 in `../../PLAN.md`. Noch nicht mit dem Backend verbunden.

## Starten

- Normal (im Repo-Ordner): `cargo run --release -p mc-frontend`
- Mit Beispiel-Chats und Beispielzahlen zum Design-Prüfen: `cargo run --release -p mc-frontend -- --mock`
- Tests: `cargo test -p mc-frontend`
- Ohne `--release` reagiert die App sehr träge.

## Aufbau (`src/`)

| Datei | Inhalt |
| --- | --- |
| `theme.rs` | Design-Tokens: Farben, Rundungen, Abstände, Schriftgrößen, Schriften |
| `main.rs` | App-Zustand, Titelleiste, Tastenkürzel, Strg+K-Menü, Fenster |
| `sidebar.rs` | Seitenleiste mit Logo, Neuer Chat, Suchen, Letzte Chats |
| `sidebar_size.rs` | Breite und Ausblenden der Seitenleiste |
| `chat_view.rs` | Startseite und Chatansicht |
| `composer.rs` | Eingabefeld |
| `status.rs` | Statusanzeige über dem Eingabefeld |
| `chat.rs` | Chats und Nachrichten (nur im Speicher) |
| `activity.rs` | Kleine Punkt-Animationen: Denken, Subagent, Bearbeiten, Suchen |
| `dot_matrix.rs` | Animierter Hintergrund der Startseite, Logo, Milchglas |
| `mock.rs` | Beispiel-Chats und Beispielzahlen, nur mit `--mock` |

## Designregeln

- Nur Dark Mode, schwarz-weiß, kein Akzent.
- Werte nur aus `theme.rs`, keine losen Zahlen für Farben, Ecken, Abstände.
- Der Rahmen (Titelleiste, Seitenleiste) ist dunkler als die Seite und tritt zurück.
- Alle Texte in der App sind Englisch.
- Klickflächen groß genug: Zeilen 40 hoch (`control` in `theme.rs`).
- Rundungen: 6 klein (Buttons, Zeilen), 10 mittel (Nachrichten, Code), 22 Eingabefeld.
- Schriften: DM Sans, Code in JetBrains Mono. Punktschrift nur für das Logo.
- Punktraster nur auf der Startseite.
- Icons nur Lucide über `IconName`. GPUI Kit liefert davon 106 mit
  (`gpui-kit-assets/default-icons.txt`).
- Keine Demotexte. Fehlende Werte als „–“.

## Tastenkürzel

Ctrl+N neuer Chat · Ctrl+K suchen · Strg+B Seitenleiste · Enter senden ·
Shift+Enter neue Zeile · Esc schließt das Menü

## Nächste Schritte

1. Agenten-Kern anbinden: Ereignisse für Text, Werkzeuge, Verbrauch, Freigaben.
2. Statusanzeige mit echten Zahlen füllen.
3. Steuern während die KI arbeitet: Esc, Enter, Tab, `/btw` (§21.5).
4. `ask` als Pop-up, `plan` als Checkliste (§21.2).
5. Sitzungen speichern, fortsetzen, verzweigen (§21.8).
6. Diff-Ansicht, Freigaben, Worktree pro Sitzung (§21.7, §21.10).

Offener Punkt: Der Original-Plan nennt `tree-sitter` für Syntax. Die Anzeige
im Chat nutzt `syntect` (möglichst jede Sprache); der Agenten-Kern kann bei
`tree-sitter` bleiben.

## Lizenzen

DM Sans und JetBrains Mono: SIL OFL 1.1 (`assets/fonts/`). Lucide: ISC/MIT
(`LICENSE-LUCIDE` in `gpui-kit-assets`). Punkt-Animationen: laut Website MIT,
Lizenzdatei nicht gefunden. Vor einer Veröffentlichung prüfen.
