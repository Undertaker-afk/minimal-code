//! Made-up chats for reviewing the design. Loaded only with `--mock`.

use crate::activity::Activity;
use crate::chat::{Chat, Chats, Message};

/// The newest chat comes last; it is open when the app starts.
pub fn chats() -> Chats {
    Chats::with(vec![
        chat(
            "Rezept-App Ideen",
            vec![
                Message::user("Hast du Ideen für eine kleine Rezept-App?"),
                Message::assistant(
                    "Klar. Fang klein an:\n\n\
                     1. Rezepte anlegen und anzeigen\n\
                     2. Nach Zutaten suchen\n\
                     3. Portionen umrechnen\n\n\
                     Die Einkaufsliste kann später dazukommen.",
                ),
            ],
        ),
        chat(
            "Warum baut mein Rust-Projekt so langsam, obwohl es klein ist?",
            vec![
                Message::user(
                    "Warum baut mein Rust-Projekt so langsam, obwohl es klein ist? \
                     Der erste Build hat mehrere Minuten gedauert, danach geht es viel \
                     schneller. Ist da etwas falsch eingestellt?",
                ),
                Message::assistant(
                    "Das ist normal. Beim ersten Build übersetzt Cargo auch alle \
                     Bibliotheken, die dein Projekt benutzt. Eine grafische Oberfläche \
                     bringt davon sehr viele mit.\n\n\
                     Danach werden nur noch die geänderten Teile neu gebaut. Ein \
                     Release-Build dauert länger, läuft dafür aber schneller.",
                ),
                Message::user("Was ist der Unterschied zwischen Debug und Release?"),
                Message::assistant(
                    "Ein Debug-Build ist schnell gebaut und gut zur Fehlersuche. Der \
                     Compiler optimiert dabei kaum.\n\n\
                     Ein Release-Build wird stark optimiert. Das Bauen dauert länger, \
                     das Programm läuft aber deutlich schneller. Gerade bei einer \
                     grafischen Oberfläche merkt man das.\n\n\
                     ```bash\n\
                     cargo run\n\
                     cargo run --release\n\
                     ```",
                ),
                Message::user("Kann ich den Debug-Build trotzdem etwas schneller machen?"),
                Message::assistant(
                    "Ja. Du kannst nur die Bibliotheken optimieren lassen. Dein eigener \
                     Code bleibt dann gut zu untersuchen. Trag das in `Cargo.toml` ein:\n\n\
                     ```toml\n\
                     [profile.dev.package.\"*\"]\n\
                     opt-level = 2\n\
                     ```\n\n\
                     Der erste Build danach dauert länger, weil alle Bibliotheken neu \
                     gebaut werden.",
                ),
                Message::user("Muss ich danach alles neu bauen?"),
                Message::assistant(
                    "Cargo erledigt das beim nächsten Start selbst. Du musst nichts \
                     löschen.\n\n\
                     Spätere Builds sind wieder kurz, solange sich an den Bibliotheken \
                     nichts ändert.",
                ),
                Message::user("Alles klar, ich probiere es aus."),
            ],
        ),
        chat(
            "Fehler im Parser",
            vec![
                Message::user("Mein Parser stürzt bei leerer Eingabe ab. Kannst du helfen?"),
                Message::assistant(
                    "Die Ursache ist wahrscheinlich dieser Zugriff:\n\n\
                     ```rust\n\
                     fn first_word(line: &str) -> &str {\n    \
                         line.split_whitespace().next().unwrap()\n\
                     }\n\
                     ```\n\n\
                     Bei einer leeren Zeile gibt es kein erstes Wort, und `unwrap` bricht \
                     ab. So bleibt die Funktion stabil:\n\n\
                     ```rust\n\
                     fn first_word(line: &str) -> Option<&str> {\n    \
                         line.split_whitespace().next()\n\
                     }\n\
                     ```",
                ),
                Message::user("Super. Schreibst du mir auch einen Test dafür?"),
                Message::assistant(
                    "Gern:\n\n\
                     ```rust\n\
                     #[test]\n\
                     fn empty_line_has_no_first_word() {\n    \
                         assert_eq!(first_word(\"   \"), None);\n\
                     }\n\
                     ```\n\n\
                     Der Test prüft eine Zeile, die nur aus Leerzeichen besteht.",
                ),
                Message::user(
                    "Jetzt soll der Parser auch Befehle mit Argumenten verstehen, \
                     zum Beispiel `open datei.txt`.",
                ),
                Message::assistant(
                    "Dann lohnt sich ein eigener Typ für Befehle. So kann der Compiler \
                     prüfen, dass du keinen Fall vergisst:\n\n\
                     ```rust\n\
                     #[derive(Debug, PartialEq)]\n\
                     enum Command<'a> {\n    \
                         Open(&'a str),\n    \
                         Help,\n    \
                         Unknown(&'a str),\n\
                     }\n\n\
                     fn parse(line: &str) -> Option<Command<'_>> {\n    \
                         let mut words = line.split_whitespace();\n    \
                         let name = words.next()?;\n    \
                         Some(match name {\n        \
                             \"open\" => Command::Open(words.next()?),\n        \
                             \"help\" => Command::Help,\n        \
                             other => Command::Unknown(other),\n    \
                         })\n\
                     }\n\
                     ```\n\n\
                     `None` bedeutet hier: Die Zeile ist leer, oder bei `open` fehlt \
                     der Dateiname.",
                ),
                Message::user("Kann man die beiden Fälle unterscheiden?"),
                Message::assistant(
                    "Ja. Gib statt `Option` ein `Result` zurück und beschreibe die \
                     Fehler mit einem zweiten Typ:\n\n\
                     ```rust\n\
                     #[derive(Debug, PartialEq)]\n\
                     enum ParseError {\n    \
                         Empty,\n    \
                         MissingFileName,\n\
                     }\n\n\
                     // In parse():\n\
                     let name = words.next().ok_or(ParseError::Empty)?;\n\
                     let file = words.next().ok_or(ParseError::MissingFileName)?;\n\
                     ```\n\n\
                     So kannst du für jeden Fehler eine eigene, verständliche Meldung \
                     anzeigen.",
                ),
                Message::user("Wie teste ich alle Fälle, ohne viel zu wiederholen?"),
                Message::assistant(
                    "Mit einer kleinen Tabelle aus Eingaben und erwarteten Ergebnissen:\n\n\
                     ```rust\n\
                     #[test]\n\
                     fn parses_commands() {\n    \
                         let cases = [\n        \
                             (\"help\", Ok(Command::Help)),\n        \
                             (\"open a.txt\", Ok(Command::Open(\"a.txt\"))),\n        \
                             (\"open\", Err(ParseError::MissingFileName)),\n        \
                             (\"\", Err(ParseError::Empty)),\n    \
                         ];\n    \
                         for (input, expected) in cases {\n        \
                             assert_eq!(parse(input), expected, \"input: {input:?}\");\n    \
                         }\n\
                     }\n\
                     ```\n\n\
                     Für einen neuen Fall brauchst du dann nur eine weitere Zeile.",
                ),
                Message::user("Und was ist mit Dateinamen, die Leerzeichen enthalten?"),
                Message::assistant(
                    "Dafür reicht das Trennen an Leerzeichen nicht mehr. Die einfachste \
                     Lösung ist, nach dem Befehlsnamen den ganzen Rest als Dateinamen zu \
                     nehmen:\n\n\
                     ```rust\n\
                     let (name, rest) = line\n    \
                         .trim()\n    \
                         .split_once(' ')\n    \
                         .unwrap_or((line.trim(), \"\"));\n\
                     let file = rest.trim();\n\
                     ```\n\n\
                     Willst du später mehrere Argumente erlauben, brauchst du \
                     Anführungszeichen. Dann ist eine fertige Bibliothek meist die \
                     bessere Wahl.",
                ),
                Message::user("Danke!"),
                Message::user("Bau das bitte direkt in meine Dateien ein."),
                Message::activity(Activity::Thinking, "Denkt nach …"),
                Message::activity(Activity::Subagent, "Subagent prüft die Tests …"),
                Message::activity(Activity::Editing, "Bearbeitet src/parser.rs …"),
                Message::activity(Activity::Searching, "Durchsucht das Web …"),
            ],
        ),
    ])
}

fn chat(title: &str, messages: Vec<Message>) -> Chat {
    Chat::titled(title, messages)
}

/// Made-up provider numbers for the status panel.
pub fn usage() -> crate::status::Usage {
    use std::time::Duration;
    crate::status::Usage {
        context_used: 84_000,
        context_max: 1_000_000,
        five_hour: 0.09,
        five_hour_reset: Duration::from_secs(50 * 60),
        weekly: 0.23,
        weekly_reset: Duration::from_secs(3 * 3600),
        cost_usd: 0.24,
        model: "claude-sonnet-5-5",
        cache_hit: 0.92,
        last_turn: Duration::from_secs(20),
    }
}
