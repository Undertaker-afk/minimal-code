//! Shell selection (PLAN.md §18.3).
//!
//! Windows: `pwsh.exe`, then `powershell.exe`, invoked as
//! `-NoProfile -NonInteractive -EncodedCommand` (UTF-16LE base64) so the
//! command is not re-quoted. Git Bash is opt-in. Elsewhere: `sh -c`, then `bash -c`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    Pwsh,
    WindowsPowerShell,
    Sh,
    Bash,
    /// Git for Windows `bash.exe`, only when [`crate::Config::git_bash`] is set.
    GitBash,
    /// `cmd.exe`: the shell of sandboxed commands on Windows. PowerShell and Git Bash cannot start inside an
    /// AppContainer (PowerShell loses its drive provider; msys fails with 0xc0000142).
    Cmd,
}

impl ShellKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ShellKind::Pwsh => "pwsh",
            ShellKind::WindowsPowerShell => "powershell",
            ShellKind::Sh => "sh",
            ShellKind::Bash => "bash",
            ShellKind::GitBash => "git-bash",
            ShellKind::Cmd => "cmd",
        }
    }
}

impl std::fmt::Display for ShellKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Shell the session will use, suitable for the one-line disclosure to the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellInfo {
    pub kind: ShellKind,
    pub path: PathBuf,
}

impl ShellInfo {
    /// One line, for example `shell: powershell (C:\Windows\System32\...)`.
    pub fn summary(&self) -> String {
        format!("shell: {} ({})", self.kind, self.path.display())
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ShellOptions {
    pub git_bash: bool,
}

impl ShellInfo {
    pub fn resolve(options: ShellOptions) -> Result<Self, Error> {
        #[cfg(windows)]
        {
            resolve_windows(options)
        }
        #[cfg(not(windows))]
        {
            let _ = options;
            resolve_unix()
        }
    }
}

/// Program and arguments that run `cmd` in a fresh shell.
pub fn invocation(shell: &ShellInfo, cmd: &str) -> (PathBuf, Vec<OsString>) {
    match shell.kind {
        ShellKind::Pwsh | ShellKind::WindowsPowerShell => {
            let encoded = encode_powershell(cmd);
            (
                shell.path.clone(),
                vec![
                    OsString::from("-NoProfile"),
                    OsString::from("-NonInteractive"),
                    OsString::from("-EncodedCommand"),
                    OsString::from(encoded),
                ],
            )
        }
        ShellKind::Sh | ShellKind::Bash | ShellKind::GitBash => {
            (shell.path.clone(), vec![OsString::from("-c"), OsString::from(cmd)])
        }
        ShellKind::Cmd => (
            shell.path.clone(),
            vec![OsString::from("/d"), OsString::from("/c"), OsString::from(cmd)],
        ),
    }
}

/// How one sandboxed command is started.
pub struct SandboxShell {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// A helper script the caller must delete when the command is over.
    pub script: Option<PathBuf>,
}

/// The shell sandboxed commands use, for the one-line disclosure to the model.
///
/// Windows: `cmd.exe`. Elsewhere: the same `sh`/`bash` as unsandboxed commands.
pub fn sandbox_shell(host: &ShellInfo) -> ShellInfo {
    #[cfg(windows)]
    {
        let _ = host;
        let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        ShellInfo {
            kind: ShellKind::Cmd,
            path: root.join("System32").join("cmd.exe"),
        }
    }
    #[cfg(not(windows))]
    {
        host.clone()
    }
}

/// Program, arguments and helper script that run `cmd` in the sandbox shell.
///
/// The sandbox starts programs by building one command line with C-runtime quoting, which `cmd.exe` does not
/// parse, so on Windows the command goes into a batch file in `scratch` (readable from the sandbox) and `cmd /c`
/// runs that file. `unique` keeps concurrent commands apart.
pub fn sandbox_invocation(host: &ShellInfo, cmd: &str, scratch: &Path, unique: u64) -> std::io::Result<SandboxShell> {
    let shell = sandbox_shell(host);
    if shell.kind == ShellKind::Cmd {
        std::fs::create_dir_all(scratch)?;
        let script = scratch.join(format!("run-{}-{unique}.cmd", std::process::id()));
        // The body is the model's command, with Windows line ends. No `cd`: the process already starts in the
        // working directory, and the container may not change directory into it.
        let body = format!("@echo off\r\n{}\r\n", normalize_newlines(&interactive_percent(cmd)));
        std::fs::write(&script, body)?;
        // `call`: starting the batch file as the /c command itself makes cmd create a process for it, which the
        // AppContainer refuses ("Access is denied"); `call` runs it inside the same cmd.exe.
        let args = vec![
            OsString::from("/d"),
            OsString::from("/c"),
            OsString::from("call"),
            script.clone().into_os_string(),
        ];
        return Ok(SandboxShell {
            program: shell.path,
            args,
            script: Some(script),
        });
    }
    let (program, args) = invocation(&shell, cmd);
    Ok(SandboxShell {
        program,
        args,
        script: None,
    })
}

/// The command as `cmd /c "<command>"` would read it, written so that a batch file reads it the same way.
///
/// In a batch file `%` is special where it is not at the prompt: `%{http_code}` or `%1` would be mangled, and a
/// literal percent needs `%%`. `%NAME%` stays (variable expansion works in both), every other `%` is doubled.
fn interactive_percent(cmd: &str) -> String {
    let bytes = cmd.as_bytes();
    let mut out = String::with_capacity(cmd.len() + 8);
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            // Copy up to the next percent sign (always on a char boundary: '%' is ASCII).
            let end = cmd[i..].find('%').map_or(cmd.len(), |at| i + at);
            out.push_str(&cmd[i..end]);
            i = end;
            continue;
        }
        let name_end = cmd[i + 1..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '(' | ')')))
            .map(|at| i + 1 + at);
        match name_end {
            Some(end) if end > i + 1 && bytes[end] == b'%' && !bytes[i + 1].is_ascii_digit() => {
                out.push_str(&cmd[i..=end]);
                i = end + 1;
            }
            _ => {
                out.push_str("%%");
                i += 1;
            }
        }
    }
    out
}

/// Every line ending of `text` as CRLF, which is what `cmd.exe` expects in a batch file.
fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

/// UTF-16LE base64 of the PowerShell script, including the UTF-8 prelude and
/// `$LASTEXITCODE` propagation.
pub fn encode_powershell(cmd: &str) -> String {
    let script = powershell_script(cmd);
    STANDARD.encode(utf16_le(&script))
}

pub fn powershell_script(cmd: &str) -> String {
    // ProgressPreference first: Windows PowerShell otherwise writes a CLIXML
    // "Preparing modules for first use" record to the redirected stderr pipe.
    format!(
        "$ProgressPreference = 'SilentlyContinue'\n\
         $OutputEncoding = [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false\n\
         [Console]::InputEncoding = New-Object System.Text.UTF8Encoding $false\n\
         {cmd}\n\
         if ($null -eq $LASTEXITCODE) {{ exit 0 }} else {{ exit $LASTEXITCODE }}\n"
    )
}

fn utf16_le(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

#[cfg(windows)]
fn resolve_windows(options: ShellOptions) -> Result<ShellInfo, Error> {
    if options.git_bash {
        if let Some(path) = find_on_path("bash.exe") {
            return Ok(ShellInfo {
                kind: ShellKind::GitBash,
                path,
            });
        }
        return Err(Error::ShellNotFound);
    }
    if let Some(path) = find_on_path("pwsh.exe") {
        return Ok(ShellInfo {
            kind: ShellKind::Pwsh,
            path,
        });
    }
    if let Some(path) = find_on_path("powershell.exe") {
        return Ok(ShellInfo {
            kind: ShellKind::WindowsPowerShell,
            path,
        });
    }
    if let Some(root) = std::env::var_os("SystemRoot") {
        let fallback = PathBuf::from(root).join("System32\\WindowsPowerShell\\v1.0\\powershell.exe");
        if fallback.is_file() {
            return Ok(ShellInfo {
                kind: ShellKind::WindowsPowerShell,
                path: fallback,
            });
        }
    }
    Err(Error::ShellNotFound)
}

#[cfg(not(windows))]
fn resolve_unix() -> Result<ShellInfo, Error> {
    for (kind, candidate) in [
        (ShellKind::Sh, std::path::Path::new("/bin/sh")),
        (ShellKind::Bash, std::path::Path::new("/bin/bash")),
        (ShellKind::Bash, std::path::Path::new("/usr/bin/bash")),
    ] {
        if candidate.is_file() {
            return Ok(ShellInfo {
                kind,
                path: candidate.to_path_buf(),
            });
        }
    }
    if let Some(path) = find_on_path("sh") {
        return Ok(ShellInfo {
            kind: ShellKind::Sh,
            path,
        });
    }
    if let Some(path) = find_on_path("bash") {
        return Ok(ShellInfo {
            kind: ShellKind::Bash,
            path,
        });
    }
    Err(Error::ShellNotFound)
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        // Windows CreateProcess also searches PATHEXT; callers pass the extension.
        if cfg!(windows) && !name.contains('.') {
            let with_ext = dir.join(format!("{name}.exe"));
            if with_ext.is_file() {
                return Some(with_ext);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoded_command_roundtrip_contains_prelude_and_body() {
        let encoded = encode_powershell("Write-Output 'hello-mc-exec'");
        let bytes = STANDARD.decode(encoded).expect("base64");
        assert_eq!(bytes.len() % 2, 0);
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        let script = String::from_utf16(&units).expect("utf-16");
        assert!(script.starts_with("$ProgressPreference"));
        assert!(script.contains("UTF8Encoding"));
        assert!(script.contains("Write-Output 'hello-mc-exec'"));
        assert!(script.contains("exit $LASTEXITCODE"));
    }

    #[test]
    fn invocation_uses_encoded_command_on_windows() {
        let shell = ShellInfo {
            kind: ShellKind::WindowsPowerShell,
            path: PathBuf::from("powershell.exe"),
        };
        let (program, args) = invocation(&shell, "exit 7");
        assert_eq!(program, PathBuf::from("powershell.exe"));
        assert_eq!(args[0], "-NoProfile");
        assert_eq!(args[1], "-NonInteractive");
        assert_eq!(args[2], "-EncodedCommand");
        assert!(!args[3].is_empty());
    }

    #[test]
    fn invocation_uses_dash_c_for_sh() {
        let shell = ShellInfo {
            kind: ShellKind::Sh,
            path: PathBuf::from("/bin/sh"),
        };
        let (program, args) = invocation(&shell, "echo hi");
        assert_eq!(program, PathBuf::from("/bin/sh"));
        assert_eq!(args, vec![OsString::from("-c"), OsString::from("echo hi")]);
    }

    #[test]
    fn sandbox_shell_is_cmd_with_a_script_on_windows_and_the_host_shell_elsewhere() {
        let host = ShellInfo {
            kind: ShellKind::Sh,
            path: PathBuf::from("/bin/sh"),
        };
        let scratch = std::env::temp_dir().join(format!("mc-exec-shell-test-{}", std::process::id()));
        let shell = sandbox_invocation(&host, "echo hi\necho there", &scratch, 7).unwrap();
        if cfg!(windows) {
            let script = shell.script.clone().expect("a batch file on Windows");
            assert_eq!(shell.args.len(), 4);
            assert_eq!(shell.args[2], "call");
            assert_eq!(shell.args[3], script.clone().into_os_string());
            let text = std::fs::read_to_string(&script).unwrap();
            assert!(text.starts_with("@echo off\r\n"));
            assert!(text.contains("echo hi\r\necho there\r\n"));
            std::fs::remove_dir_all(&scratch).unwrap();
        } else {
            assert_eq!(shell.program, PathBuf::from("/bin/sh"));
            assert_eq!(
                shell.args,
                vec![OsString::from("-c"), OsString::from("echo hi\necho there")]
            );
            assert!(shell.script.is_none());
        }
    }

    #[test]
    fn percent_signs_read_the_same_in_a_batch_file_as_at_the_prompt() {
        // Variables expand in both; a format specifier or a positional parameter must stay literal.
        assert_eq!(
            interactive_percent("echo %PATH% %USERPROFILE%"),
            "echo %PATH% %USERPROFILE%"
        );
        assert_eq!(
            interactive_percent("curl -w \"%{http_code}\" http://x"),
            "curl -w \"%%{http_code}\" http://x"
        );
        assert_eq!(interactive_percent("echo 100%"), "echo 100%%");
        assert_eq!(interactive_percent("echo %1 %*"), "echo %%1 %%*");
        assert_eq!(interactive_percent("echo %%"), "echo %%%%");
        assert_eq!(
            interactive_percent("echo %ProgramFiles(x86)%"),
            "echo %ProgramFiles(x86)%"
        );
        assert_eq!(interactive_percent("echo héllo %X% ünï"), "echo héllo %X% ünï");
        assert_eq!(interactive_percent("no percent"), "no percent");
    }

    #[test]
    fn resolve_finds_a_shell() {
        let shell = ShellInfo::resolve(ShellOptions { git_bash: false }).expect("shell");
        assert!(shell.path.is_file() || cfg!(unix));
        assert!(!shell.summary().is_empty());
    }
}
