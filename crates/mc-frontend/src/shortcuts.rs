//! Every keyboard shortcut and the label shown for it: Cmd on macOS, Ctrl elsewhere.

use gpui_kit::component::kbd::Kbd;
use gpui_kit::{KeyBinding, Keystroke};

use crate::{NewChat, OpenPalette, OpenSettings, ToggleSidebar};

// `KeyBinding::new` cannot resolve "secondary-" in this GPUI version, so the
// modifier is chosen when compiling.
#[cfg(target_os = "macos")]
macro_rules! primary {
    ($key:literal) => {
        concat!("cmd-", $key)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! primary {
    ($key:literal) => {
        concat!("ctrl-", $key)
    };
}

pub const NEW_CHAT: &str = primary!("n");
pub const SEARCH: &str = primary!("k");
pub const SETTINGS: &str = primary!(",");
pub const TOGGLE_SIDEBAR: &str = primary!("b");

/// Which key sends the message. The input component always treats
/// Cmd/Ctrl+Enter as "submit, no new line".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SendKey {
    #[default]
    Enter,
    PrimaryEnter,
}

impl SendKey {
    pub const ALL: [Self; 2] = [Self::Enter, Self::PrimaryEnter];

    /// The name of the key that sends.
    pub fn label(self) -> String {
        label(match self {
            Self::Enter => "enter",
            Self::PrimaryEnter => primary!("enter"),
        })
    }

    /// The name of the key that starts a new line.
    pub fn new_line_label(self) -> String {
        label(match self {
            Self::Enter => "shift-enter",
            Self::PrimaryEnter => "enter",
        })
    }

    /// Whether this press of Enter sends.
    pub fn sends(self, secondary: bool, shift: bool) -> bool {
        match self {
            Self::Enter => !shift,
            Self::PrimaryEnter => secondary,
        }
    }
}

pub fn bindings() -> [KeyBinding; 4] {
    [
        KeyBinding::new(NEW_CHAT, NewChat, None),
        KeyBinding::new(SEARCH, OpenPalette, None),
        KeyBinding::new(SETTINGS, OpenSettings, None),
        KeyBinding::new(TOGGLE_SIDEBAR, ToggleSidebar, None),
    ]
}

fn keystroke(keys: &'static str) -> Keystroke {
    Keystroke::parse(keys).expect("valid shortcut")
}

/// The shortcut as text, for tooltips.
pub fn label(keys: &'static str) -> String {
    Kbd::format(&keystroke(keys))
}

/// The shortcut as shown at the end of a sidebar row.
pub fn hint(keys: &'static str) -> Kbd {
    Kbd::new(keystroke(keys)).appearance(false)
}

#[cfg(test)]
mod tests {
    use super::{NEW_CHAT, SEARCH, SETTINGS, SendKey, TOGGLE_SIDEBAR, bindings, label};

    #[test]
    fn only_the_chosen_send_key_sends() {
        // (secondary, shift): Enter, Shift+Enter, Cmd/Ctrl+Enter
        let presses = [(false, false), (false, true), (true, false)];
        let sends = |key: SendKey| presses.map(|(secondary, shift)| key.sends(secondary, shift));
        assert_eq!(SendKey::default(), SendKey::Enter);
        assert_eq!(sends(SendKey::Enter), [true, false, true]);
        assert_eq!(sends(SendKey::PrimaryEnter), [false, false, true]);
        let expected = if cfg!(target_os = "macos") {
            ["\u{23ce}", "\u{2318}\u{23ce}"]
        } else {
            ["Enter", "Ctrl+Enter"]
        };
        assert_eq!(SendKey::ALL.map(SendKey::label), expected);
    }

    #[test]
    fn shortcuts_use_the_platforms_main_modifier_in_bindings_and_labels() {
        let mac = cfg!(target_os = "macos");
        for binding in bindings() {
            let modifiers = binding.keystrokes()[0].modifiers();
            assert_eq!((modifiers.platform, modifiers.control), (mac, !mac));
        }
        let expected = if mac {
            ["⌘N", "⌘K", "⌘,", "⌘B"]
        } else {
            ["Ctrl+N", "Ctrl+K", "Ctrl+,", "Ctrl+B"]
        };
        assert_eq!([NEW_CHAT, SEARCH, SETTINGS, TOGGLE_SIDEBAR].map(label), expected);
    }
}
