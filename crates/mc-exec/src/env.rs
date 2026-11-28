//! Environment allowlist (PLAN.md §18.2).
//!
//! Children do not inherit the parent environment. Secrets never cross unless
//! the caller lists them in `extra`.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};

/// Parent variables copied into every child, when set.
pub const ALLOWLIST: &[&str] = &[
    "PATH",
    "HOME",
    "USERPROFILE",
    "TEMP",
    "TMP",
    "LANG",
    "SystemRoot",
    "ComSpec",
    "PATHEXT",
];

/// Build a child's environment.
///
/// `parent` is the process environment (`std::env::vars_os`). `extra` is the
/// caller / project-declared set and overrides the allowlist. Hygiene
/// variables are applied last, so a caller cannot turn colour or pagers back on.
/// `tty` selects `TERM`: `dumb` for pipes, `xterm-256color` for a PTY.
pub fn child_env<I, K, V>(parent: I, extra: &[(K, V)], tty: bool) -> Vec<(OsString, OsString)>
where
    I: IntoIterator<Item = (OsString, OsString)>,
    K: AsRef<OsStr>,
    V: AsRef<OsStr>,
{
    let parent = env_map(parent);
    let mut out: BTreeMap<String, (OsString, OsString)> = BTreeMap::new();

    for name in ALLOWLIST {
        let key = env_key(OsStr::new(name));
        if let Some(value) = parent.get(&key) {
            out.insert(key, (OsString::from(*name), value.clone()));
        }
    }

    for (key, value) in extra {
        let key_ref = key.as_ref();
        out.insert(
            env_key(key_ref),
            (key_ref.to_os_string(), value.as_ref().to_os_string()),
        );
    }

    let forced: &[(&str, &str)] = &[
        ("NO_COLOR", "1"),
        ("CI", "1"),
        ("GIT_PAGER", "cat"),
        ("PAGER", "cat"),
        ("GIT_EDITOR", "true"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("PYTHONUNBUFFERED", "1"),
        ("CARGO_TERM_COLOR", "never"),
    ];
    for (key, value) in forced {
        out.insert(env_key(OsStr::new(key)), ((*key).into(), (*value).into()));
    }
    let term = if tty { "xterm-256color" } else { "dumb" };
    out.insert(env_key(OsStr::new("TERM")), ("TERM".into(), term.into()));

    out.into_values().collect()
}

fn env_map<I>(parent: I) -> BTreeMap<String, OsString>
where
    I: IntoIterator<Item = (OsString, OsString)>,
{
    parent
        .into_iter()
        .map(|(key, value)| (env_key(&key), value))
        .collect()
}

fn env_key(key: &OsStr) -> String {
    key.to_string_lossy().to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parent(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(k, v)| (OsString::from(*k), OsString::from(*v)))
            .collect()
    }

    fn get<'a>(env: &'a [(OsString, OsString)], key: &str) -> Option<&'a str> {
        env.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .and_then(|(_, v)| v.to_str())
    }

    #[test]
    fn scrub_drops_secrets_and_forces_hygiene() {
        let env = child_env(
            parent(&[
                ("PATH", "/usr/bin"),
                ("HOME", "/home/me"),
                ("SECRET_TOKEN", "hunter2"),
                ("USERNAME", "floga"),
                ("LANG", "en_US.UTF-8"),
            ]),
            &[("MC_EXEC_EXTRA", "from-caller"), ("NO_COLOR", "0")],
            false,
        );

        assert_eq!(get(&env, "PATH"), Some("/usr/bin"));
        assert_eq!(get(&env, "HOME"), Some("/home/me"));
        assert_eq!(get(&env, "LANG"), Some("en_US.UTF-8"));
        assert_eq!(get(&env, "MC_EXEC_EXTRA"), Some("from-caller"));
        assert_eq!(get(&env, "SECRET_TOKEN"), None);
        assert_eq!(get(&env, "USERNAME"), None);
        assert_eq!(get(&env, "NO_COLOR"), Some("1"));
        assert_eq!(get(&env, "CI"), Some("1"));
        assert_eq!(get(&env, "TERM"), Some("dumb"));
        assert_eq!(get(&env, "GIT_PAGER"), Some("cat"));
        assert_eq!(get(&env, "PAGER"), Some("cat"));
        assert_eq!(get(&env, "GIT_EDITOR"), Some("true"));
        assert_eq!(get(&env, "GIT_TERMINAL_PROMPT"), Some("0"));
        assert_eq!(get(&env, "PYTHONUNBUFFERED"), Some("1"));
        assert_eq!(get(&env, "CARGO_TERM_COLOR"), Some("never"));
    }

    #[test]
    fn tty_term_is_a_terminal_name() {
        let env = child_env(parent(&[("PATH", "/bin")]), &[] as &[(&str, &str)], true);
        assert_eq!(get(&env, "TERM"), Some("xterm-256color"));
    }

    #[test]
    fn windows_allowlist_is_case_insensitive() {
        let env = child_env(
            parent(&[("path", "C:\\Windows"), ("systemroot", "C:\\Windows")]),
            &[] as &[(&str, &str)],
            false,
        );
        assert_eq!(get(&env, "PATH"), Some("C:\\Windows"));
        assert_eq!(get(&env, "SystemRoot"), Some("C:\\Windows"));
    }
}
