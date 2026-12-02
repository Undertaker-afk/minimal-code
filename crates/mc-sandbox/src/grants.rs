//! What a sandboxed command may read, run and write besides the workspace (PLAN.md §19.3).
//!
//! The workspace root is always writable (never executable). On top of it:
//!
//! * **Toolchains, read + execute**: every existing directory on `PATH`, `CARGO_HOME/bin`, `RUSTUP_HOME` (default
//!   `~/.rustup`), and on Windows the Git install the `git` on `PATH` belongs to.
//! * **Build caches, write + execute**: `CARGO_TARGET_DIR` when the host sets it (it is passed into the sandbox), and
//!   `<workspace>/node_modules` for a Node project. Test binaries and build scripts are written and run from build
//!   caches, so the usual "nothing writable is executable" rule is lifted for these paths only. The heel backend
//!   adds a private cargo target directory outside the workspace (`CARGO_TARGET_DIR` for sandboxed builds): on
//!   Windows a directory *inside* the workspace cannot be made executable, because the workspace's own "no execute"
//!   rule wins, and a build output the sandbox wrote must not land in the tree the user runs unsandboxed.
//! * **Private cargo home, write**: `CARGO_HOME` inside the sandbox points at a directory under the scratch dir, so
//!   the user's real registry cache is neither readable nor writable from the sandbox.
//!
//! Never granted, even when a caller asks or `PATH` lists it: the home directory itself, anything that contains or
//! lies under `~/.ssh`, `~/.gnupg`, cloud and container credentials, `~/.claude`, `~/.config/opencode`, other agents'
//! state, browser profiles, OS credential stores, or the mc config and data directories.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// How much a sandboxed command may do with one path. Read is included in every level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantAccess {
    /// Read only.
    Read,
    /// Read and run programs.
    ReadExec,
    /// Read and write; nothing written there can be run.
    Write,
    /// Read, write and run: a build cache.
    WriteExec,
}

/// One path grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathGrant {
    /// An existing, symlink-free absolute path.
    pub path: PathBuf,
    /// What the sandbox may do there.
    pub access: GrantAccess,
}

/// Everything the grant detection looks at, so tests can supply a fake environment.
#[derive(Clone, Debug, Default)]
pub struct GrantInputs {
    /// The workspace root.
    pub workspace: PathBuf,
    /// The user's home directory.
    pub home: Option<PathBuf>,
    /// The `PATH` value.
    pub path_var: Option<OsString>,
    /// `CARGO_HOME`, when set.
    pub cargo_home: Option<PathBuf>,
    /// `RUSTUP_HOME`, when set.
    pub rustup_home: Option<PathBuf>,
    /// `CARGO_TARGET_DIR`, when set.
    pub cargo_target_dir: Option<PathBuf>,
    /// Extra directories that must never be granted (the mc config and data directories).
    pub extra_sensitive: Vec<PathBuf>,
}

impl GrantInputs {
    /// The real environment of this process.
    pub fn from_env(workspace: &Path) -> Self {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        let home = var("USERPROFILE").or_else(|| var("HOME")).map(PathBuf::from);
        Self {
            workspace: workspace.to_path_buf(),
            home,
            path_var: var("PATH"),
            cargo_home: var("CARGO_HOME").map(PathBuf::from),
            rustup_home: var("RUSTUP_HOME").map(PathBuf::from),
            cargo_target_dir: var("CARGO_TARGET_DIR").map(PathBuf::from),
            extra_sensitive: Vec::new(),
        }
    }
}

/// The default grants for a sandbox on `inputs.workspace`. Missing paths are skipped; the result has no duplicates.
pub fn default_grants(inputs: &GrantInputs) -> Vec<PathGrant> {
    let mut out = Grants::new(inputs);
    for entry in inputs.path_var.iter().flat_map(|p| std::env::split_paths(p)) {
        if !entry.as_os_str().is_empty() {
            out.add_existing(&entry, GrantAccess::ReadExec);
        }
    }
    let home = inputs.home.as_deref();
    let cargo_home = inputs.cargo_home.clone().or_else(|| home.map(|h| h.join(".cargo")));
    if let Some(cargo_home) = &cargo_home {
        out.add_existing(&cargo_home.join("bin"), GrantAccess::ReadExec);
    }
    let rustup_home = inputs.rustup_home.clone().or_else(|| home.map(|h| h.join(".rustup")));
    if let Some(rustup_home) = &rustup_home {
        out.add_existing(rustup_home, GrantAccess::ReadExec);
    }
    if cfg!(windows)
        && let Some(root) = git_install_root(inputs.path_var.as_deref())
    {
        out.add_existing(&root, GrantAccess::ReadExec);
    }
    if let Some(home) = home {
        // Node version managers and bun keep their runtimes under the home directory.
        for rel in [".bun", ".volta/bin", ".volta/tools", ".nvm/versions"] {
            out.add_existing(&home.join(rel), GrantAccess::ReadExec);
        }
    }

    // Build caches.
    let workspace = &inputs.workspace;
    if let Some(target) = &inputs.cargo_target_dir {
        out.add_creating(target, GrantAccess::WriteExec);
    }
    if workspace.join("package.json").is_file() || workspace.join("node_modules").is_dir() {
        out.add_creating(&workspace.join("node_modules"), GrantAccess::WriteExec);
    }
    out.finish()
}

/// Paths a sandbox never gets, as absolute paths under `home` plus `extra`.
pub fn sensitive_roots(home: &Path, extra: &[PathBuf]) -> Vec<PathBuf> {
    const UNDER_HOME: &[&str] = &[
        ".ssh",
        ".gnupg",
        ".aws",
        ".azure",
        ".kube",
        ".docker",
        ".claude",
        ".claude.json",
        ".codex",
        ".gemini",
        ".config/opencode",
        ".local/share/opencode",
        ".config/gh",
        ".config/gcloud",
        ".config/google-chrome",
        ".config/chromium",
        ".config/BraveSoftware",
        ".config/microsoft-edge",
        ".mozilla",
        ".netrc",
        ".npmrc",
        ".pypirc",
        ".git-credentials",
        ".password-store",
        ".local/share/keyrings",
        "Library/Keychains",
        "Library/Cookies",
        "Library/Application Support/Google/Chrome",
        "Library/Application Support/Firefox",
        "Library/Application Support/BraveSoftware",
        "Library/Application Support/Microsoft Edge",
        "AppData/Local/Google/Chrome",
        "AppData/Local/Microsoft/Edge",
        "AppData/Local/BraveSoftware",
        "AppData/Local/Mozilla",
        "AppData/Local/Microsoft/Credentials",
        "AppData/Local/Microsoft/Vault",
        "AppData/Roaming/Mozilla",
        "AppData/Roaming/Microsoft/Credentials",
        "AppData/Roaming/Microsoft/Protect",
        "AppData/Roaming/Microsoft/Vault",
        "AppData/Roaming/gh",
    ];
    UNDER_HOME
        .iter()
        .map(|rel| home.join(rel))
        .chain(extra.iter().cloned())
        .collect()
}

/// `path` is, contains or lies under a sensitive root, or is the home directory (or one of its ancestors).
pub fn is_sensitive(path: &Path, home: Option<&Path>, extra: &[PathBuf]) -> bool {
    if path.parent().is_none() {
        return true; // a filesystem root
    }
    let Some(home) = home else {
        return extra.iter().any(|root| overlaps(path, root));
    };
    if starts_with_ci(home, path) {
        return true; // the home directory or a parent of it
    }
    sensitive_roots(home, extra).iter().any(|root| overlaps(path, root))
}

fn overlaps(path: &Path, root: &Path) -> bool {
    starts_with_ci(path, root) || starts_with_ci(root, path)
}

/// `path` equals `prefix` or lies below it. Case-insensitive where the file system is.
fn starts_with_ci(path: &Path, prefix: &Path) -> bool {
    let fold = |c: Component<'_>| {
        let text = c.as_os_str().to_string_lossy().into_owned();
        if cfg!(any(windows, target_os = "macos")) {
            text.to_lowercase()
        } else {
            text
        }
    };
    let mut path = path.components().map(fold);
    prefix
        .components()
        .map(fold)
        .all(|expected| path.next().is_some_and(|got| got == expected))
}

struct Grants<'a> {
    inputs: &'a GrantInputs,
    list: Vec<PathGrant>,
}

impl<'a> Grants<'a> {
    fn new(inputs: &'a GrantInputs) -> Self {
        Self {
            inputs,
            list: Vec::new(),
        }
    }

    /// Grant an existing directory or file, resolved and screened.
    fn add_existing(&mut self, path: &Path, access: GrantAccess) {
        let Ok(resolved) = std::fs::canonicalize(path) else {
            return;
        };
        self.push(strip_verbatim(resolved), access);
    }

    /// Grant a build cache, creating the directory when it is missing.
    fn add_creating(&mut self, path: &Path, access: GrantAccess) {
        if !path.exists() && std::fs::create_dir_all(path).is_err() {
            return;
        }
        self.add_existing(path, access);
    }

    fn push(&mut self, path: PathBuf, access: GrantAccess) {
        if is_sensitive(&path, self.inputs.home.as_deref(), &self.inputs.extra_sensitive) {
            return;
        }
        let workspace = strip_verbatim(
            std::fs::canonicalize(&self.inputs.workspace).unwrap_or_else(|_| self.inputs.workspace.clone()),
        );
        let writable = matches!(access, GrantAccess::WriteExec | GrantAccess::Write);
        // Granting execute on something under the writable workspace would let sandboxed code run what it wrote,
        // except for the build caches this module adds on purpose.
        if !writable && starts_with_ci(&path, &workspace) {
            return;
        }
        if let Some(existing) = self.list.iter_mut().find(|g| g.path == path) {
            existing.access = union(existing.access, access);
        } else {
            self.list.push(PathGrant { path, access });
        }
    }

    fn finish(self) -> Vec<PathGrant> {
        self.list
    }
}

fn union(a: GrantAccess, b: GrantAccess) -> GrantAccess {
    let write = matches!(a, GrantAccess::Write | GrantAccess::WriteExec)
        || matches!(b, GrantAccess::Write | GrantAccess::WriteExec);
    let exec = matches!(a, GrantAccess::ReadExec | GrantAccess::WriteExec)
        || matches!(b, GrantAccess::ReadExec | GrantAccess::WriteExec);
    match (write, exec) {
        (true, true) => GrantAccess::WriteExec,
        (true, false) => GrantAccess::Write,
        (false, true) => GrantAccess::ReadExec,
        (false, false) => GrantAccess::Read,
    }
}

/// Environment entries a sandboxed command needs that the scrubbed environment drops: where the Rust toolchain
/// lives, and a configured shared target directory (which [`default_grants`] makes writable).
pub fn passthrough_env() -> Vec<(OsString, OsString)> {
    [
        "RUSTUP_HOME",
        "CARGO_TARGET_DIR",
        // Not secrets, and rustc finds the Visual Studio linker through them (it runs vswhere from
        // `%ProgramFiles(x86)%`). Without them it falls back to the first `link.exe` on PATH, which on a machine
        // with Git for Windows is the msys coreutils `link`, and that cannot start inside the sandbox.
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "CommonProgramFiles",
        "CommonProgramFiles(x86)",
        "ProgramData",
        "ALLUSERSPROFILE",
        "SystemDrive",
        "windir",
        "PROCESSOR_ARCHITECTURE",
        "NUMBER_OF_PROCESSORS",
        "OS",
    ]
    .into_iter()
    .filter_map(|name| std::env::var_os(name).map(|value| (OsString::from(name), value)))
    .collect()
}

/// Adjust the environment of a command that is about to start in the sandbox: add [`passthrough_env`] (replacing any
/// entry of the same name) and, on Windows, the host's Visual Studio toolchain (see the `msvc` module).
pub fn apply_sandbox_env(env: &mut Vec<(OsString, OsString)>) {
    for (name, value) in passthrough_env() {
        env.retain(|(key, _)| !key.to_string_lossy().eq_ignore_ascii_case(&name.to_string_lossy()));
        env.push((name, value));
    }
    #[cfg(windows)]
    crate::msvc::apply(env);
}

/// `\\?\C:\x` to `C:\x`; other paths unchanged.
pub fn strip_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path
}

/// The install directory of the Git that `git` on `PATH` belongs to (Git for Windows keeps helpers, `etc` and the
/// shell under it, so the whole tree is needed to run `git status`).
fn git_install_root(path_var: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "git.exe" } else { "git" };
    let git = std::env::split_paths(path_var?)
        .map(|dir| dir.join(exe))
        .find(|p| p.is_file())?;
    git.ancestors().skip(1).take(4).find_map(|dir| {
        let marker = dir.join("etc").join("gitconfig").is_file()
            || dir.join("mingw64").is_dir()
            || dir.join("git-bash.exe").is_file();
        (marker && dir.parent().is_some()).then(|| dir.to_path_buf())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(workspace: &Path, home: &Path) -> GrantInputs {
        GrantInputs {
            workspace: workspace.to_path_buf(),
            home: Some(home.to_path_buf()),
            ..GrantInputs::default()
        }
    }

    fn has(grants: &[PathGrant], path: &Path, access: GrantAccess) -> bool {
        let want = strip_verbatim(std::fs::canonicalize(path).unwrap());
        grants.iter().any(|g| g.path == want && g.access == access)
    }

    #[test]
    fn toolchain_dirs_are_read_exec_and_credentials_are_never_granted() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let ws = tmp.path().join("ws");
        for dir in [
            ".cargo/bin",
            ".rustup/toolchains",
            ".ssh",
            ".claude",
            ".config/opencode",
            "bin",
        ] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
        }
        std::fs::create_dir_all(&ws).unwrap();
        let mut input = inputs(&ws, &home);
        input.path_var = Some(
            std::env::join_paths([
                home.join("bin"),
                home.join(".ssh"),
                home.join(".claude"),
                home.join(".config").join("opencode"),
                home.clone(),
                home.join(".config"),
                tmp.path().join("missing"),
            ])
            .unwrap(),
        );
        let grants = default_grants(&input);
        assert!(has(&grants, &home.join("bin"), GrantAccess::ReadExec));
        assert!(has(&grants, &home.join(".cargo/bin"), GrantAccess::ReadExec));
        assert!(has(&grants, &home.join(".rustup"), GrantAccess::ReadExec));
        for secret in [".ssh", ".claude", ".config/opencode"] {
            let p = std::fs::canonicalize(home.join(secret)).unwrap();
            assert!(
                !grants
                    .iter()
                    .any(|g| starts_with_ci(&g.path, &strip_verbatim(p.clone()))),
                "{secret} leaked"
            );
        }
        assert!(
            !grants
                .iter()
                .any(|g| g.path == strip_verbatim(std::fs::canonicalize(&home).unwrap())),
            "home itself"
        );
        assert!(
            !grants.iter().any(|g| g.path.ends_with(".config")),
            "a parent of opencode's directory"
        );
    }

    #[test]
    fn a_node_project_gets_a_writable_executable_node_modules_and_a_cargo_project_no_in_tree_target() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&ws).unwrap();
        // Neither project file: nothing is created.
        assert!(default_grants(&inputs(&ws, &home)).is_empty());
        assert!(!ws.join("target").exists());

        std::fs::write(ws.join("Cargo.toml"), "[package]").unwrap();
        assert!(
            default_grants(&inputs(&ws, &home)).is_empty(),
            "a Cargo project builds into a private target outside the tree"
        );
        assert!(!ws.join("target").exists());
        std::fs::write(ws.join("package.json"), "{}").unwrap();
        let grants = default_grants(&inputs(&ws, &home));
        assert!(has(&grants, &ws.join("node_modules"), GrantAccess::WriteExec));
    }

    #[test]
    fn cargo_target_dir_is_respected_wherever_it_points() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let ws = tmp.path().join("ws");
        let cache = tmp.path().join("elsewhere").join("build");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("Cargo.toml"), "[package]").unwrap();
        let mut input = inputs(&ws, &home);
        input.cargo_target_dir = Some(cache.clone());
        let grants = default_grants(&input);
        assert!(has(&grants, &cache, GrantAccess::WriteExec));
        assert!(
            !ws.join("target").exists(),
            "the default target is not created when another is configured"
        );
    }

    #[test]
    fn a_path_entry_inside_the_workspace_never_becomes_executable() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let ws = tmp.path().join("ws");
        std::fs::create_dir_all(ws.join("bin")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let mut input = inputs(&ws, &home);
        input.path_var = Some(std::env::join_paths([ws.join("bin")]).unwrap());
        assert!(default_grants(&input).is_empty());
    }

    #[test]
    fn sensitivity_covers_ancestors_descendants_homes_and_roots() {
        let home = Path::new(if cfg!(windows) { r"C:\Users\u" } else { "/home/u" });
        let at = |rel: &str| home.join(rel);
        assert!(is_sensitive(home, Some(home), &[]));
        assert!(is_sensitive(home.parent().unwrap(), Some(home), &[]));
        assert!(is_sensitive(&at(".ssh"), Some(home), &[]));
        assert!(is_sensitive(&at(".ssh/keys"), Some(home), &[]));
        assert!(
            is_sensitive(&at(".config"), Some(home), &[]),
            "contains .config/opencode"
        );
        assert!(is_sensitive(&at(".config/opencode/auth.json"), Some(home), &[]));
        assert!(is_sensitive(
            &at("AppData/Local/Google/Chrome/User Data"),
            Some(home),
            &[]
        ));
        assert!(!is_sensitive(&at(".cargo/bin"), Some(home), &[]));
        assert!(!is_sensitive(&at(".rustup"), Some(home), &[]));
        let extra = [at(".config/mc")];
        assert!(is_sensitive(&at(".config/mc/credentials"), Some(home), &extra));
        assert!(is_sensitive(
            Path::new(if cfg!(windows) { r"C:\" } else { "/" }),
            Some(home),
            &[]
        ));
    }
}
