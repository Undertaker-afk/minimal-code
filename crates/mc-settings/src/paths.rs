//! Shared platform path resolution (PLAN.md §23.3).
//!
//! `platform()` derives the roots from the usual environment variables and appends a
//! single `minimal-code` directory. `new()` does the same for caller-supplied bases, so
//! tests and portable installs can redirect every path with two values. `app_dirs()` is
//! the escape hatch for callers that already hold the final application directories.

use std::env;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use crate::error::{Result, SettingsError};

/// Well-known application directory name below each platform base.
pub const APP_DIR: &str = "minimal-code";
/// User preference document below [`Paths::config_dir`].
pub const CONFIG_FILE: &str = "config.toml";
/// SQLite state file below [`Paths::data_dir`].
pub const DATABASE_FILE: &str = "minimal.db";

/// Resolved data and configuration roots shared by CLI, TUI and GPUI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    data_dir: PathBuf,
    config_dir: PathBuf,
}

impl Paths {
    /// Resolve roots from the current platform's environment.
    ///
    /// Windows: `%LOCALAPPDATA%` (data) and `%APPDATA%` (config); macOS:
    /// `~/Library/Application Support` for both; Linux/other: `$XDG_DATA_HOME` and
    /// `$XDG_CONFIG_HOME`, falling back to `~/.local/share` and `~/.config`.
    pub fn platform() -> Self {
        #[cfg(windows)]
        let (data_env, config_env, home_key) = ("LOCALAPPDATA", "APPDATA", "USERPROFILE");
        #[cfg(not(windows))]
        let (data_env, config_env, home_key) = ("XDG_DATA_HOME", "XDG_CONFIG_HOME", "HOME");

        let home = env::var_os(home_key).map(PathBuf::from).unwrap_or_default();
        let (data_base, config_base) = platform_bases(
            Platform::current(),
            &home,
            env::var_os(data_env),
            env::var_os(config_env),
        );
        Self::from_bases(data_base, config_base)
    }

    /// Explicit platform *bases* for tests and portable installs; `minimal-code` is appended.
    pub fn new(data_base: impl Into<PathBuf>, config_base: impl Into<PathBuf>) -> Self {
        Self::from_bases(data_base.into(), config_base.into())
    }

    /// Use these directories verbatim as the application data/config directories.
    pub fn app_dirs(data_dir: impl Into<PathBuf>, config_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            config_dir: config_dir.into(),
        }
    }

    fn from_bases(data_base: PathBuf, config_base: PathBuf) -> Self {
        Self {
            data_dir: data_base.join(APP_DIR),
            config_dir: config_base.join(APP_DIR),
        }
    }

    /// `<data root>/minimal-code`.
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// `<config root>/minimal-code`.
    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    /// User preference document: `<config root>/minimal-code/config.toml`.
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join(CONFIG_FILE)
    }

    /// SQLite state: `<data root>/minimal-code/minimal.db`.
    pub fn database_file(&self) -> PathBuf {
        self.data_dir.join(DATABASE_FILE)
    }

    /// Large transcripts, command logs and diff bodies.
    pub fn artifacts_dir(&self) -> PathBuf {
        self.data_dir.join("artifacts")
    }

    /// Content-addressed chunks shared by all projects.
    pub fn blobs_dir(&self) -> PathBuf {
        self.data_dir.join("blobs")
    }

    /// Parent of every project-local directory.
    pub fn projects_dir(&self) -> PathBuf {
        self.data_dir.join("projects")
    }

    /// `<data root>/minimal-code/projects/<id>` without validating `id`.
    pub fn project_dir(&self, id: &str) -> PathBuf {
        self.projects_dir().join(id)
    }

    /// Like [`Paths::project_dir`], but rejects ids that could escape `projects/`.
    pub fn project_dir_checked(&self, id: &str) -> Result<PathBuf> {
        if id.is_empty()
            || id == "."
            || id == ".."
            || id.contains('/')
            || id.contains('\\')
            || id.contains(std::path::MAIN_SEPARATOR)
            || id.chars().any(char::is_control)
        {
            return Err(SettingsError::InvalidProjectId(id.to_owned()));
        }
        Ok(self.project_dir(id))
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Platform {
    Windows,
    Macos,
    Unix,
}

impl Platform {
    fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else {
            Self::Unix
        }
    }
}

/// Pure helper so resolution can be tested without mutating process environment.
fn platform_bases(
    platform: Platform,
    home: &Path,
    data_env: Option<OsString>,
    config_env: Option<OsString>,
) -> (PathBuf, PathBuf) {
    match platform {
        Platform::Windows => (
            data_env
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(r"AppData\Local")),
            config_env
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(r"AppData\Roaming")),
        ),
        Platform::Macos => {
            let both = home.join("Library/Application Support");
            (both.clone(), both)
        }
        Platform::Unix => (
            data_env.map(PathBuf::from).unwrap_or_else(|| home.join(".local/share")),
            config_env.map(PathBuf::from).unwrap_or_else(|| home.join(".config")),
        ),
    }
}

/// Lexically absolutise a path so aliases of the same file share one lock.
pub(crate) fn normalise_key(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir().unwrap_or_default().join(path)
    };
    let mut out = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_bases_are_appended_and_exposed() {
        let data_base = Path::new("portable").join("data");
        let config_base = Path::new("portable").join("cfg");
        let paths = Paths::new(&data_base, &config_base);
        assert_eq!(paths.data_dir(), data_base.join(APP_DIR));
        assert_eq!(paths.config_dir(), config_base.join(APP_DIR));
        assert_eq!(paths.config_file(), config_base.join(APP_DIR).join(CONFIG_FILE));
        assert_eq!(paths.database_file(), data_base.join(APP_DIR).join(DATABASE_FILE));
    }

    #[test]
    fn layout_files_share_the_data_root() {
        let paths = Paths::app_dirs("/tmp/mc/data", "/tmp/mc/config");
        assert_eq!(paths.artifacts_dir(), Path::new("/tmp/mc/data/artifacts"));
        assert_eq!(paths.blobs_dir(), Path::new("/tmp/mc/data/blobs"));
        assert_eq!(paths.projects_dir(), Path::new("/tmp/mc/data/projects"));
        assert_eq!(paths.project_dir("abc"), Path::new("/tmp/mc/data/projects/abc"));
    }

    #[test]
    fn project_id_is_validated() {
        let paths = Paths::app_dirs("/d", "/c");
        assert!(paths.project_dir_checked("ok-id").is_ok());
        assert!(paths.project_dir_checked("").is_err());
        assert!(paths.project_dir_checked("..").is_err());
        assert!(paths.project_dir_checked("a/b").is_err());
        assert!(paths.project_dir_checked(r"a\b").is_err());
    }

    #[test]
    fn unix_resolution_honours_xdg_and_falls_back() {
        let home = Path::new("/home/u");
        let (data, config) = platform_bases(Platform::Unix, home, None, None);
        assert_eq!(data, Path::new("/home/u/.local/share"));
        assert_eq!(config, Path::new("/home/u/.config"));

        let (data, config) = platform_bases(
            Platform::Unix,
            home,
            Some(OsString::from("/xdg/data")),
            Some(OsString::from("/xdg/config")),
        );
        assert_eq!(data, Path::new("/xdg/data"));
        assert_eq!(config, Path::new("/xdg/config"));

        let paths = Paths {
            data_dir: data.join(APP_DIR),
            config_dir: config.join(APP_DIR),
        };
        assert_eq!(paths.database_file(), Path::new("/xdg/data/minimal-code/minimal.db"));
    }

    #[test]
    fn macos_uses_one_application_support_root() {
        let (data, config) = platform_bases(Platform::Macos, Path::new("/Users/u"), None, None);
        assert_eq!(data, Path::new("/Users/u/Library/Application Support"));
        assert_eq!(data, config);
    }

    #[test]
    fn normalise_key_collapses_dot_segments() {
        let raw = Path::new("a").join("b").join(".").join("c").join("..").join("d");
        let expected = Path::new("a").join("b").join("d");
        assert!(normalise_key(&raw).ends_with(&expected));
    }
}
