//! The honest guarantee level shown to the user (PLAN.md §19.3).

use std::fmt;

/// What actually constrains the commands of a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Guarantee {
    /// An OS sandbox is active: file writes and the network are enforced by the kernel and a policy proxy, not by
    /// the agent.
    Jailed,
    /// Only approval rules and allowlists. Either sandboxed mode is off, or the sandbox could not start (a
    /// sandboxed run then fails instead of falling back).
    RulesOnly,
}

impl Guarantee {
    /// `jailed` or `rules_only`, the spelling a UI shows.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Jailed => "jailed",
            Self::RulesOnly => "rules_only",
        }
    }
}

impl fmt::Display for Guarantee {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
