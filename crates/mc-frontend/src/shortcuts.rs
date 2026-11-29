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
    use super::{NEW_CHAT, SEARCH, SETTINGS, TOGGLE_SIDEBAR, bindings, label};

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
