# Design-Recherche (28.11.2026)

Quellen sind überwiegend Blogs und Zweitquellen. Produktdetails vor dem
Übernehmen an offiziellen Seiten prüfen. Gelesen wurden Suchergebnisse,
keine Screenshots der Apps.

## 1. Vorbilder

- **Raycast** (KI-Launcher): KI steckt in der Befehlsleiste, dunkle Oberfläche
  mit abgestuften Flächen, Tastenkürzel überall.
  [Design-Analyse](https://aiskill.market/blog/inside-raycasts-design-system),
  [Verlauf der Launcher](https://www.x2q.net/post/history-of-application-launchers-launchy-to-raycast/)
- **GitHub Copilot App**: Startseite zeigt laufende Sitzungen, offene Issues
  und Pull Requests; Chat und Ergebnisprüfung sind getrennt.
  [Bericht](https://www.helpnetsecurity.com/2026/06/08/github-copilot-app-ai-coding-agents/)
- **Weitere Agenten-Apps**: Trend zur Zentrale für mehrere parallele Agenten.
  [Vergleich](https://runpane.com/desktop-agent-managers)
- **Nothing** (Dot-Matrix): kein offizielles Designsystem gefunden. Rot wird in
  Community-Quellen unterschiedlich beschrieben, Hex-Werte sind Schätzungen.
  [Markenübersicht](https://madegooddesigns.com/nothing-brand-guidelines/).
  Laut [Hypebeast](https://hypebeast.com/2026/8/nothing-os-5-0-updates-android-17-info)
  nutzt Nothing OS 5.0 die Punktschrift nur noch als Akzent.

## 2. Laws of UX ([lawsofux.com](https://lawsofux.com/index.md))

| Gesetz | Bedeutung | Für unsere App |
| --- | --- | --- |
| Jakob | Nutzer erwarten Bekanntes | Enter sendet, Shift+Enter neue Zeile (übliche Chat-Bedienung) |
| Hick | Mehr Optionen, längere Entscheidung | Höchstens 3 bis 4 Beispiel-Vorschläge |
| Fitts | Große, nahe Ziele trifft man leichter | Senden-Button und Vorschläge nah am Feld, nicht zu klein |
| Doherty | Reaktion unter 400 ms | Nach dem Senden sofort die Nachricht und einen Ladezustand zeigen |

Die Spalte "Für unsere App" ist meine Ableitung.

## 3. Eingabefeld und leere Startseite

- 3 bis 5 konkrete Beispiel-Vorschläge statt nur eines leeren Felds.
- Kurz sagen, was die KI nicht kann. Nicht überladen.
- Weitere Muster: Slash-Befehle (`/`), Datei-Anhänge als kleine Marken.
- Quellen: [AYDesign](https://www.aydesign.ai/blog/ai-prompt-input-ui-design-patterns-2026),
  [nextbuild](https://nextbuild.co/blog/ai-blank-prompt-problem-ux-fix),
  [Prompt Starters](https://aiuxplayground.com/pattern/prompt-starters).
  Zahlen zur Wirkung aus solchen Quellen sind nicht unabhängig belegt.

## 4. Dark Mode und Farben

- Text mindestens 4,5:1 Kontrast, großer Text 3:1 (WCAG AA).
- Höhere Ebenen werden heller, Schatten wirken im Dunkeln kaum.
- Wenige, sparsam eingesetzte Akzentfarben.
- Quellen: [Material](https://m2.material.io/design/color/dark-theme),
  [Apple](https://developer.apple.com/design/human-interface-guidelines/dark-mode.md),
  [Zeplin](https://blog.zeplin.io/dark-mode-color-palette)

Grundfarben (Vorschlag): Hintergrund `#0A0A0A`, Fläche `#141414`,
angehoben `#1F1F1F`, Text `#FAFAFA`, Nebentext `#A3A3A3`.

| Akzent | Hex | Kontrast auf `#0A0A0A` (berechnet) |
| --- | --- | --- |
| Monochrom (heute) | `#FAFAFA` | etwa 19:1 |
| Signalrot | `#D71921` | etwa 3,8:1: nicht für kleinen Text; weiß darauf etwa 5,2:1 |
| LED-Bernstein | `#FFB000` | etwa 10,8:1 |

## 5. Verbesserungen, nach Priorität

1. Senden einbauen: Enter, Chatverlauf, Eintrag unter "Letzte Chats".
2. Drei Beispiel-Vorschläge unter dem Eingabefeld.
3. Ein Akzent (Signalrot) nur für Senden-Button und aktiven Zustand.
4. Rahmen des Eingabefelds ohne Cursor stärker: heute rechnerisch etwa 1,9:1,
   WCAG nennt 3:1 für Merkmale, die zum Erkennen eines Bedienelements nötig sind.
5. Befehlspalette mit `Strg+K` für Suchen und Neuer Chat.
6. Hinweis, dass noch keine KI angeschlossen ist, sichtbar statt nur im Tooltip.

Punktschrift weiterhin nur für die Überschrift.

## 6. Gelernt von Conduit

Conduit ist eine Windows-App für KI-Coding-Tools, gebaut mit GPUI Kit
([Seite](https://gpui-kit.com/apps/conduit/),
[Anleitung](https://github.com/Leo-Lee-j/conduit/blob/main/docs/usage.md),
auf Chinesisch, sinngemäß übersetzt). Screenshots wurden nicht angesehen.
Lizenz GPL-3.0: Ideen übernehmen ja, keinen Code kopieren.

| Idee | Sinnvoll für uns |
| --- | --- |
| Nachrichten warten in einer Schlange, solange die KI antwortet | mit KI |
| Pfeil "zum Neuesten springen", wenn man hochgescrollt hat | bald |
| Slash-Befehle (`/new`, `/help`, `/stop`) | bald |
| `@` hängt eine Datei an | mit Agent |
| Zusammenfassung geänderter Dateien über dem Eingabefeld, Klick öffnet Diff | mit Agent |
| Freigaben mit "einmal erlauben" und "ablehnen" samt Befehl | mit Agent |
| Laufende Sitzungen stehen oben, anpinnen und archivieren | mit Agent |
| Fehlende Token-Zahlen als "unbekannt" zeigen, nicht raten | mit KI |

## 7. Entscheidungen von Chef (28.11.2026)

- Kein roter Akzent. Die App bleibt schwarz-weiß (Vorschlag 3 verworfen).
- Keine Demotexte: keine Beispiel-Vorschläge, Platzhalter-Antworten oder
  "bald"-Einträge (Vorschläge 2 und 6 verworfen).
- Umgesetzt: Senden mit Chatverlauf, deutlicherer Rahmen, Strg+K.

## 8. Syntax-Highlighting für Code

GPUI Kit 0.11.0 bringt es mit; beides ist standardmäßig aus
([Editor](https://gpui-kit.com/component/editor/),
[TextView](https://gpui-kit.com/component/text-view/)). Im installierten
Quellcode (`gpui-component/src/text/mod.rs`) setzt die Markdown-Ansicht der
Komponenten selbst einen Highlighter. Noch nicht ausprobiert.

| Weg | Vorteile | Nachteile |
| --- | --- | --- |
| A. `tree-sitter` + einzelne Sprachen | liest die Code-Struktur, meist genauer | jede Sprache einzeln einschalten, Programm wächst je Sprache |
| B. `syntect` | etwa 200 Sprachen mit einem Schalter, wenige MB | arbeitet mit Textmustern, ohne Code-Struktur |
| C. eigener Highlighter | volle Kontrolle | viel Arbeit, kein Grund dafür |

Zum Vergleich der Bibliotheken gibt es nur Erfahrungsberichte, die sich teils
widersprechen, keinen verlässlichen Benchmark:
[tsugiki](https://github.com/tsugiki/tsugiki/issues/153),
[gpui-kit PR 3512](https://github.com/longbridge/gpui-kit/pull/3512).
Ein Bericht meldet bei `syntect` Sicherheitshinweise zu Unterpaketen
(RUSTSEC-2025-0141, RUSTSEC-2024-0320); nicht selbst geprüft.

**Empfehlung:** Weg A mit Rust, TOML, Bash, JSON, Python, JavaScript,
TypeScript, HTML und CSS. Die Antworten dann mit der Markdown-Ansicht
anzeigen. Das sollte auch Code im Satz und Listen darstellen. Ein
Kopier-Button ist nicht eingebaut, lässt sich aber über `code_block_actions`
ergänzen.

```toml
gpui-kit = { version = "0.11.0", features = ["tree-sitter-rust", "tree-sitter-toml", "tree-sitter-bash"] }
```

## 9. Umgesetzt (28.11.2026)

- Highlighting: `syntect` (Chef will möglichst jede Sprache), Markdown-Ansicht
  mit Kopier-Button. `yaml-rust` aus dem Bericht ist bei uns nicht eingebunden,
  `bincode` 1.3.3 schon (über `syntect`).
- Hintergrund der Startseite: eigene Perlin-Noise-Animation in Schwarz-Weiß,
  30 Bilder pro Sekunde, nach der öffentlichen Beschreibung von
  [OriginKit Dot Matrix](https://www.originkit.dev/components/dotmatrix?preset=base).
  Kein Code übernommen; Lizenztext nicht gefunden.
- Messung (Release, großes Fenster, im Vordergrund): etwa 48 % eines Kerns auf
  der Startseite bei 12 Kernen.

## 10. motion.dev/examples (angesehen am 28.11.2026)

Galerie für Web-Animationen (React, JavaScript, Vue, Svelte). Alle vier
geöffneten Beispiele waren kostenpflichtig (Motion+). Dort standen keine Werte
für Dauer, Federung oder Easing, und der Beispielcode war nicht sichtbar. Laut
[Nutzungsbedingungen](https://motion.dev/terms) gilt die Code-Lizenz für Käufer.
Kein Code übernommen; die Bibliothek läuft im Web, nicht in GPUI.

Ideen für uns, selbst nachzubauen:

| Idee | Wann |
| --- | --- |
| [Schreibmaschine](https://motion.dev/examples/js-typewriter-natural-typing) für eintreffende KI-Antworten | mit KI |
| [Skeleton Shimmer](https://motion.dev/examples/react-skeleton-shimmer) als Ladezustand | mit KI |
| [Kopier-Button](https://motion.dev/examples/vue-copy-button) mit Häkchen-Animation | Häkchen gibt es schon |
| [Gestapelte Hinweise](https://motion.dev/examples/vue-toast-stack) für "fertig" und "Freigabe nötig" | mit Agent |

Nicht für Strg+K: oft per Tastatur ausgelöste Dinge nicht animieren.

## 11. Linear (angesehen am 28.11.2026)

Quellen: [linear.app](https://linear.app),
[A calmer interface for a product in motion](https://linear.app/now/behind-the-latest-design-refresh) (März 2026),
[How we redesigned the Linear UI, Teil 2](https://linear.app/now/how-we-redesigned-the-linear-ui) (2024).
Übernommen sind nur Gestaltungsideen, keine Farben, Grafiken oder Texte.

| Idee bei Linear | Bei uns |
| --- | --- |
| Was nur zur Orientierung dient, tritt zurück; die Seitenleiste ist gedimmt | Rahmen dunkler als die Seite, ruhende Zeilen gedämpft |
| Struktur soll man spüren, nicht sehen: weniger und weichere Linien | Keine Linien an Titelleiste und Seitenleiste; die Seite ist eine abgerundete Fläche |
| Icons und Beschriftungen exakt ausgerichtet | Logo, Icons und Gruppenüberschrift beginnen auf einer Linie |

Bewusst nicht übernommen: kleinere Icons und dichtere Zeilen. Chef fand die
Buttons zu klein.
