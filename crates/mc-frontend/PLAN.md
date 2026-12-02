# Frontend: minimal code

Grundlage: Abschnitt 12 und 21 in `../../PLAN.md`. Mit dem Backend (`mc-runtime`) verbunden, Stand und nächste Schritte: [INTEGRATION.md](INTEGRATION.md). Einen echten Anbieter gibt es noch nicht (Schritt 4).

## Starten

- Normal (im Repo-Ordner): `cargo run --release -p mc-frontend`
- Mit Beispiel-Chats zum Design-Prüfen: `cargo run --release -p mc-frontend -- --mock`
- Einstellungsdialog direkt öffnen: `cargo run --release -p mc-frontend -- --mock --show settings`
- Helles Design beim Start: `cargo run --release -p mc-frontend -- --theme light --mock --show settings`
- Änderungsansicht direkt öffnen: `cargo run --release -p mc-frontend -- --mock --show diff`
- Echte Session ohne Netz (Entwickler-Flag): `cargo run --release -p mc-frontend -- --scripted`. Öffnet einen Chat mit einer echten `mc_runtime::Session` in einem frischen Temp-Ordner (`mc-scripted-…`), angetrieben von einem Skript-Provider: erster Prompt liest `notes.txt`, fragt vor `echo scripted-ok`, schreibt die Datei neu und streamt eine Antwort; zweiter Prompt wartet, bis Stopp gedrückt wird; danach endet jeder Lauf mit einem Fehler (Skript leer). Der Ordner wird beim Beenden gelöscht
- Tests: `cargo test -p mc-frontend`
- Ohne `--release` reagiert die App sehr träge.

## Aufbau (`src/`)

| Datei | Inhalt |
| --- | --- |
| `theme.rs` | Design-Tokens: umschaltbare Farbpaletten, Rundungen, Abstände, Schriftgrößen, Schriften |
| `main.rs` | App-Zustand, Titelleiste, Tastenkürzel, Strg+K-Menü, Fenster |
| `sidebar.rs` | Seitenleiste mit Logo, Aktionen und einklappbaren Projektgruppen |
| `sidebar_size.rs` | Breite und Ausblenden der Seitenleiste |
| `settings.rs` | Durchsuchbarer Einstellungsdialog für Design und Anbieter, nur im Arbeitsspeicher |
| `settings/catalog.rs` | Models.dev-Katalog: einmaliger HTTPS-Abruf, tolerantes Parsen mit Grenzen, Einträge für die Auswahllisten |
| `chat_view.rs` | Startseite und Chatansicht; virtualisierter Verlauf (`MessageScroller`): nur sichtbare Zeilen werden gebaut, er folgt neuen Zeilen nur am Ende, jeder Chat behält seine Leseposition |
| `composer.rs` | Eingabefeld; Senden wird während eines aktiven Laufs zu Stopp |
| `attachments.rs` | Dateien anhängen per Dialog, Ziehen aufs Fenster oder Einfügen (nur die Pfade, eingefügte Bilder im Speicher, noch kein Versand); Meldungen bei Fehlern |
| `chat.rs` | Chats mit stabilen Chat-IDs und Entwürfen (nur im Speicher). Der Verlauf ist `mc_runtime::ChatView`, gefaltet aus Session-Events mit `mc_runtime::apply`; daneben nur UI-Zustand (Dateinamen, Endzeiten, aufgeklappte Werkzeuge). Ohne Session antwortet und stoppt ein Mock-Lauf mit den Events, die das Backend senden würde |
| `chat_management.rs` | Dialoge zum Umbenennen und Löschen |
| `shortcuts.rs` | Einziger Ort für Tastenkürzel und ihre Beschriftung: Cmd auf macOS, sonst Ctrl |
| `run.rs` | Wörter und Anzeigegrenzen für die Werkzeugzeilen und Abschlussgründe des Backends; Ziel eines Aufrufs (Pfad, Befehl, Muster) aus seinen Argumenten |
| `run_view.rs` | Zusammengefasste Werkzeugschritte mit einer aktuellen Aktivitätszeile, scrollbaren Details, Exit-Code und Laufabschluss, Hinweiszeilen des Backends; Fortsetzen noch deaktiviert |
| `session_bridge.rs` | Echte Sessions: gemeinsame `DesktopRuntime` (erst mit der ersten Session gestartet, als GPUI-Global), Öffnen ohne UI-Blockade, eine Event-Pumpe pro Session (wartet, nimmt alles Angekommene als ein Paket, zeichnet einmal neu), Shutdown beim Löschen eines Chats und beim Beenden (Sessions vor der Runtime); Skript-Provider für `--scripted`; Integrationstest mit echter Session |
| `approval_view.rs` | Freigabekarte aus `ApprovalPrompt` (unter dem Werkzeugschritt ihres Aufrufs) mit vollständigem Befehl und Arbeitsordner, horizontal scrollbar; „Allow once“ nur per Klick oder Tippen |
| `changes.rs` | `UncommittedChange` des Backends als Vorschau, eine pro Datei (mehrere Edits einer Datei als ein Diff); Zähler vom Backend, begrenzte Patch-Vorschau, Test für Zeilen-/Byte-Limits |
| `changes_view.rs` | Ruhige Changes-Karte im Verlauf und Panel rechts neben dem Chat mit dem virtualisierten Diff aus GPUI Component: einklappbare Dateien, Unified/Split, Zeilenumbruch, Syntaxfarben, hervorgehobene Wörter |
| `activity.rs` | Kleine Punkt-Animationen: Denken, Subagent, Bearbeiten, Suchen; jede fordert ihre Bilder selbst an, pausiert bei inaktivem Fenster |
| `status_delay.rs` | Laufanzeige ohne Flackern: erscheint erst nach 400 ms, bleibt mindestens 400 ms; Freigaben und Fehler sofort |
| `dot_matrix.rs` | Animierter Hintergrund der Startseite, Logo, Milchglas |
| `mock.rs` | Beispiel-Chats, nur mit `--mock`: Prompts plus Session-Events, durch denselben Reducer gespielt |

Mit `--mock` öffnet „Parser crash“ einen aktiven Lauf mit Werkzeugaufrufen;
Stopp beendet ihn mit denselben Events wie das Backend. Der Build-Chat zeigt einen fehlgeschlagenen Befehl
mit Exit-Code und einen gestoppten Lauf, der Rezept-Chat einen fertigen Lauf.
Ohne `--mock` erzeugt Senden weiterhin nur die eigene Nachricht.
Der Mock-Chat „Command approval“ zeigt eine offene Befehlsfreigabe. „Deny“ und „Allow once“
erzeugen im Mock das `ApprovalResolved` des Backends; Stopp schließt die Anfrage ohne Freigabe.
Im Mock wird nichts ausgeführt; mit `--scripted` antwortet die echte Session. Es gibt keine dauerhafte Freigabe. Der vollständige Befehl
und Arbeitsordner bleiben ohne Textbegrenzung lesbar, lange Zeilen sind scrollbar.
Aufeinanderfolgende Werkzeugschritte teilen sich eine aufklappbare Zusammenfassung.
Fehlgeschlagene Schritte und offene Freigaben bleiben im Verlauf sichtbar.
Lange Werkzeugausgaben werden für die Anzeige begrenzt: Anfang und Ende bleiben
sichtbar (Fehler stehen meist am Ende), dazwischen steht, wie viele Zeilen fehlen.
„Copy output“ kopiert die ganze Ausgabe. Werkzeugschritte sind ruhige, ganz
klickbare Karten: Verb, Dateiname hell, Ordner gedämpft, Pfade und Befehle in
Code-Schrift. Ein Lauf endet mit einer dünnen Linie und z. B. „Finished · 14:32“
(Ortszeit über `chrono`, das GPUI schon mitbringt; Datum nur an anderen Tagen).
Die Zeit wird beim Laufende genommen; Mock-Chats tragen ihre Startzeit.
Unter jeder Antwort und jeder eigenen Nachricht kopiert ein Knopf den Text
(Antworten als Markdown) und zeigt kurz einen Haken; er ist immer sichtbar und
per Tab erreichbar. Lange eigene Nachrichten zeigen sechs Zeilen mit
„Show more“ / „Show less“ (nur im Speicher).

Im Mock-Chat „Parser crash“ zeigt die Changes-Karte die Gesamtzahlen, je
Datei einen Chip (Name, +/−, Pfad im Tooltip; ab 7 Dateien 6 Chips und
„N more“) und „Review changes“. Ein Datei-Chip öffnet das Panel bei dieser
Datei und klappt sie auf. Ab zwei Dateien stehen dieselben Chips unter dem
Panel-Kopf (höchstens zwei Reihen hoch, dann scrollbar). „Review changes“
öffnet rechts ein Panel; reicht die Seite nicht für Chat
und Panel (z. B. beim kleinsten Fenster 760×480), füllt es die ganze Seite.
Neben dem Chat lässt sich seine Breite am linken Rand ziehen (mindestens 340,
der Chat behält 320). Die Seitenleiste reicht von 200 bis 640.
X und Esc schließen es. Es gehört zu seinem Chat: Beim Wechseln bleibt es dort,
beim Löschen verschwindet es. Jede Datei lässt sich einklappen; die Form des
Icons unterscheidet neu, geändert, gelöscht und umbenannt. Der Diff hat
Zeilennummern, farbige Syntax, grün bzw. rot hervorgehobene Zeilen und Wörter,
aufklappbare unveränderte Zeilen, „Unified“/„Split“ und „Wrap“. Zeilen, die
der Patch nicht enthält, werden nur gezählt. Ligaturen sind in Diff und Chat
aus. Die Wort-Hervorhebung rechnet `changes.rs` selbst (`similar`), weil die
eingebaute die neutralen Theme-Farben nähme. Pro Datei werden höchstens 400
Patch-Zeilen / 48.000 Bytes geparst und angezeigt; gekürzte Ansichten tragen
einen „truncated“-Hinweis, die Zähler bleiben vollständig. Ohne `--mock` gibt
es keine Änderungen, auch bei `--show diff`.

## Chat-Verwaltung

Die linke Seitenleiste gruppiert Chats nach vollständigem Projektpfad. Die
Chats stehen nach Erstellungsdatum absteigend. Der neueste Chat jeder Gruppe
bestimmt die Reihenfolge der Gruppen. Chats ohne
Ordner stehen unter „No project“. Ein Klick auf den Gruppenkopf klappt ihn
ein oder aus. Öffnen und Erstellen klappen die betroffene Gruppe auf. Das Plus
am Projektkopf öffnet die Startseite mit diesem Ordner. Die Mock-Chats sind
auf zwei Projekte und „No project“ verteilt.

„New project“ (Ordner-Plus neben „New chat“) öffnet den Ordnerdialog des
Systems. Das Projekt erscheint sofort ganz oben, auch ohne Chats, und die
Startseite öffnet sich mit diesem Ordner. Ein vorhandener Ordner wird nicht
doppelt angelegt und behält seinen Platz. Abbrechen ändert nichts. Alles nur
im Speicher.

Jede Chat-Zeile zeigt das Alter der letzten Nachricht („now“, „5m“, „2h“,
„3d“). Status-Symbole sind vorerst entfernt; der Status steht nur im Tooltip
und im Screenreader-Namen: Waiting for approval, Running oder Failed (letzter
Lauf endete mit Fehler). Rangfolge in dieser Reihenfolge. Der
„…“-Knopf erscheint nur bei Hover, Fokus in der Zeile oder beim offenen Chat.
Der Titel-Tooltip erscheint nur, wenn der Titel gekürzt ist.

Ein Projekt zeigt höchstens 6 Chats, danach „Show more“ / „Show less“. Der
offene Chat ist immer dabei (er nimmt sonst den sechsten Platz ein).

„Pin“ / „Unpin“ im Zeilenmenü und per Rechtsklick: Angepinnte Chats stehen nur
in der Gruppe „Pinned“ ganz oben, ohne Grenze. Das Projekt behält Platz und
Kopf; eine leere Gruppe „No project“ verschwindet. Lösen klappt das Projekt
auf. Nur im Speicher.

Im Zeilenmenü und per Rechtsklick lassen sich Chats umbenennen oder löschen.
Beim Umbenennen speichert Enter. Esc bricht ab und leere Namen werden abgewiesen.
Löschen erfordert einen Klick zur Bestätigung. Enter löscht nie. Beim Löschen
des geöffneten Chats erscheint die Startseite mit ihrem Entwurf. Datei-Auswahl,
Freigaben und Werkzeugdetails verwenden stabile Chat-IDs, auch wenn sich die
Reihenfolge der verbleibenden Einträge nach dem Löschen verschiebt.

Strg+K zeigt die Gruppen „Actions“ (mit Tastenkürzeln) und „Chats“ (mit
Projektnamen). Es durchsucht vollständige Titel, Projektnamen sowie Nachrichten
von Nutzer und Assistent und markiert Treffer in der Zeile neutral.

Die Titelleiste zeigt den offenen Chat als Pfad („Projekt / Titel“). Auf der
Startseite hängt die Projektwahl als Leiste unten am Eingabefeld.

Dateien lassen sich aufs Fenster ziehen oder in das Eingabefeld einfügen,
Bilder aus der Zwischenablage ebenso; Text wird normal eingefügt. Auf der
Startseite wird ein gezogener Ordner zum Projekt, im Chat werden Ordner
abgelehnt. Scheitert ein Datei- oder Ordnerdialog, erscheint eine neutrale
Meldung mit festem Text.

## Einstellungen

Der Einstellungsdialog sucht nach Kategorien und Einstellungsnamen. Unter
„Appearance“ wechselt das Design sofort zwischen Dark und Light. Unter
„Providers“ übernimmt erst „Save“ die geprüfte URL, den optionalen
API-Schlüssel und den Modellnamen. Der Entwurf bleibt beim Kategorienwechsel
erhalten. Solange ein Entwurf ungespeichert ist, schließen Esc und das X den
Dialog nicht: Die Leiste am unteren Rand bietet „Save“ und „Discard“ an. Es gibt keine Speicherung auf der Festplatte und keine
Backend-Verbindung.

Beim ersten Öffnen von „Providers“ lädt die App einmal pro Lauf
`https://models.dev/api.json` im Hintergrund (nur HTTPS, auch bei Weiterleitungen,
60 s Zeitlimit, höchstens 24 MB, keine Nutzerdaten). Bei einem Fehler gibt es
„Retry“; die Felder darunter funktionieren immer, auch offline. Die durchsuchbare
Anbieterliste füllt die Basis-URL (nur wenn sie die URL-Prüfung besteht), zeigt
Schlüsselvariable und Doku-Link als Text und leert ein eingetipptes
API-Schlüsselfeld mit Hinweis. Die Modellliste zeigt Kontext, Preis pro 1M Tokens
und Tools/Reasoning/Images, unbekannt als „–“; veraltete Modelle sind ausgeblendet.
„Custom“ lässt alles manuell. Logos werden nicht geladen.

## Designregeln

- Dark (Standard) und Light, jeweils schwarz-weiß ohne Akzent. In Diffs markieren Grün und Rot hinzugefügte und entfernte Zeilen, Vorzeichen und Zähler. Die Farben sind auf die Diff-Ansicht und die Änderungszähler begrenzt; Code behält farbige Syntax.
- Werte nur aus `theme.rs`, keine losen Zahlen für Farben, Ecken, Abstände.
- Der Rahmen (Titelleiste, Seitenleiste) ist dunkler als die Seite und tritt zurück.
- Alle Texte in der App sind Englisch.
- Klickflächen groß genug: Zeilen 40 hoch (`control` in `theme.rs`).
- Rundungen: 6 klein (Buttons, Zeilen), 10 mittel (Nachrichten, Code), 22 Eingabefeld.
- Schriften: Geist, Code in Geist Mono. Punktschrift nur für das Logo.
- Punktraster nur auf der Startseite.
- Icons nur Lucide über `IconName`. GPUI Kit liefert davon 106 mit
  (`gpui-kit-assets/default-icons.txt`).
- Keine Demotexte. Fehlende Werte als „–“.

## Tastenkürzel

Auf macOS gilt Cmd statt Ctrl.

Ctrl+N neuer Chat · Ctrl+K suchen/Befehle · Ctrl+, Einstellungen · Ctrl+B Seitenleiste · Enter senden ·
Shift+Enter neue Zeile · Esc schließt das Menü, die Einstellungen oder die Änderungsansicht

Menüs und Dialoge schließen auch mit einem Klick daneben. Dafür gilt dieselbe
Prüfung wie für Esc: Ungespeicherte Einstellungen bleiben offen.

Ein Klick aufs Mausrad startet Autoscroll wie im Browser (`autoscroll.rs`; unter
Linux aus, dort fügt die mittlere Taste ein). Unter Windows zeigt der Mauszeiger
die Autoscroll-Symbole des Systems mit der Richtung; ein eigenes Symbol am
Startpunkt gibt es nicht. Es sendet normale Mausrad-Ereignisse
am Startpunkt. Klick, Taste, Mausrad oder Fensterwechsel beenden es; nach
Gedrückthalten und Ziehen endet es beim Loslassen.

## Nächste Schritte

1. Echter Anbieter mit Einstellungen und Schlüssel (INTEGRATION.md, Schritt 4).
2. Steuern während die KI arbeitet: Esc, Enter, Tab, `/btw` (§21.5).
3. `ask` als Pop-up, `plan` als Checkliste (§21.2).
4. Sitzungen speichern, fortsetzen, verzweigen (§21.8).
5. Undo der Änderungen; Worktree pro Sitzung (§21.7, §21.10).

Offener Punkt: Der Original-Plan nennt `tree-sitter` für Syntax. Die Anzeige
im Chat nutzt `syntect` (möglichst jede Sprache); der Agenten-Kern kann bei
`tree-sitter` bleiben.

## Lizenzen

Geist und Geist Mono: SIL OFL 1.1 (`assets/fonts/OFL-Geist.txt`). Lucide: ISC/MIT
(`LICENSE-LUCIDE` in `gpui-kit-assets`). Punkt-Animationen: laut Website MIT,
Lizenzdatei nicht gefunden. Vor einer Veröffentlichung prüfen.
