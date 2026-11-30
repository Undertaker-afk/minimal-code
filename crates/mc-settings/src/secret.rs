//! A redacting wrapper for secret values (PLAN.md §22.1.2 item 4).
//!
//! `SecretString` has no `Serialize`, and its `Debug` and `Display` print a fixed marker, so a secret that ends up
//! in a struct that is logged, serialized into an event or formatted into an error cannot leak by accident. The one
//! way to read the value is the explicit [`SecretString::expose`]. The buffer is zeroized on drop.

use std::fmt;

use zeroize::Zeroize;

/// Text marker printed in place of every secret.
pub const REDACTED: &str = "[REDACTED]";

/// A secret value (API key, token). Never printed, never serialized.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    /// Wrap a secret.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The secret itself. Call only at the point of use (an HTTP header, a keychain write).
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// True when the secret is empty or only whitespace.
    pub fn is_blank(&self) -> bool {
        self.0.trim().is_empty()
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretString({REDACTED})")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SecretString {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_and_display_never_show_the_value() {
        let secret = SecretString::new("sk-live-12345");
        assert!(!format!("{secret:?}").contains("sk-live"));
        assert!(!format!("{secret}").contains("sk-live"));
        assert!(!format!("{secret:#?}").contains("sk-live"));
        assert_eq!(secret.expose(), "sk-live-12345");
    }

    #[test]
    fn nested_debug_stays_redacted() {
        #[derive(Debug)]
        #[allow(dead_code)]
        struct Holder {
            key: Option<SecretString>,
        }
        let text = format!(
            "{:?}",
            Holder {
                key: Some("sk-nested".into())
            }
        );
        assert!(!text.contains("sk-nested"));
        assert!(text.contains(REDACTED));
    }

    #[test]
    fn blank_detection() {
        assert!(SecretString::new("  \n").is_blank());
        assert!(!SecretString::new("x").is_blank());
    }
}
