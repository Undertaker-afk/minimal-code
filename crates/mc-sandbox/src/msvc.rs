//! The Visual Studio C++ toolchain, found on the host so a sandboxed `cargo build` can link (Windows only).
//!
//! Inside an AppContainer neither the setup COM API nor `vswhere` can see the Visual Studio instance, so rustc does
//! not find `link.exe`, falls back to the first `link.exe` on `PATH`, and on a machine with Git for Windows that is
//! the msys coreutils `link`, which cannot start in the sandbox (exit `0xc0000142`). The host can find the toolchain,
//! so the sandbox environment gets the MSVC `bin` directory first on `PATH` plus `LIB` and `INCLUDE`, the same
//! variables a "Developer Command Prompt" sets.

#[cfg(windows)]
use std::ffi::OsString;
#[cfg(windows)]
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::sync::OnceLock;

/// What the host has installed.
#[cfg(windows)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Msvc {
    /// Directory holding the x64 `link.exe` and `cl.exe`.
    pub bin: PathBuf,
    /// `LIB` entries.
    pub lib: Vec<PathBuf>,
    /// `INCLUDE` entries.
    pub include: Vec<PathBuf>,
}

/// The newest Visual Studio C++ x64 toolchain with a Windows SDK, found once per process.
#[cfg(windows)]
pub fn detect() -> Option<&'static Msvc> {
    static FOUND: OnceLock<Option<Msvc>> = OnceLock::new();
    FOUND.get_or_init(find).as_ref()
}

#[cfg(windows)]
fn find() -> Option<Msvc> {
    if std::env::var("PROCESSOR_ARCHITECTURE").is_ok_and(|arch| !arch.eq_ignore_ascii_case("AMD64")) {
        return None;
    }
    let program_files_x86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from)?;
    let installer = program_files_x86.join("Microsoft Visual Studio").join("Installer");
    let install = vs_install_path(&installer.join("vswhere.exe"))?;
    let version = std::fs::read_to_string(install.join(r"VC\Auxiliary\Build\Microsoft.VCToolsVersion.default.txt"))
        .ok()?
        .trim()
        .to_owned();
    let tools = install.join("VC").join("Tools").join("MSVC").join(version);
    let bin = tools.join("bin").join("Hostx64").join("x64");
    if !bin.join("link.exe").is_file() {
        return None;
    }
    let mut lib = vec![tools.join("lib").join("x64")];
    let mut include = vec![tools.join("include")];
    let kits = program_files_x86.join("Windows Kits").join("10");
    let sdk = newest_sdk(&kits.join("Lib"))?;
    lib.push(kits.join("Lib").join(&sdk).join("um").join("x64"));
    lib.push(kits.join("Lib").join(&sdk).join("ucrt").join("x64"));
    for part in ["ucrt", "um", "shared"] {
        include.push(kits.join("Include").join(&sdk).join(part));
    }
    Some(Msvc { bin, lib, include })
}

#[cfg(windows)]
fn vs_install_path(vswhere: &Path) -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = std::process::Command::new(vswhere)
        .args([
            "-latest",
            "-products",
            "*",
            "-requires",
            "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
            "-property",
            "installationPath",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(PathBuf::from(line))
}

/// The highest SDK version directory that has `um\x64` libraries.
#[cfg(windows)]
fn newest_sdk(lib_dir: &Path) -> Option<String> {
    let mut versions: Vec<(Vec<u32>, String)> = std::fs::read_dir(lib_dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join("um").join("x64").is_dir())
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let parts: Option<Vec<u32>> = name.split('.').map(|p| p.parse().ok()).collect();
            parts.map(|parts| (parts, name))
        })
        .collect();
    versions.sort();
    versions.pop().map(|(_, name)| name)
}

/// Put the toolchain into a command's environment: `bin` first on `PATH`, plus `LIB` and `INCLUDE`. Does nothing
/// when no toolchain was found or the caller already set `LIB` (a Developer Command Prompt).
#[cfg(windows)]
pub fn apply(env: &mut Vec<(OsString, OsString)>) {
    let Some(msvc) = detect() else {
        return;
    };
    let position = |env: &[(OsString, OsString)], name: &str| {
        env.iter()
            .position(|(key, _)| key.to_string_lossy().eq_ignore_ascii_case(name))
    };
    if position(env, "LIB").is_some() {
        return;
    }
    let join = |paths: &[PathBuf]| std::env::join_paths(paths).unwrap_or_default();
    let mut path = vec![msvc.bin.clone()];
    if let Some(at) = position(env, "PATH") {
        path.extend(std::env::split_paths(&env[at].1));
        env.remove(at);
    }
    env.push((OsString::from("PATH"), join(&path)));
    env.push((OsString::from("LIB"), join(&msvc.lib)));
    env.push((OsString::from("INCLUDE"), join(&msvc.include)));
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn the_host_toolchain_is_found_when_visual_studio_is_installed() {
        let Some(msvc) = detect() else {
            eprintln!("no Visual Studio C++ toolchain on this machine; nothing to check");
            return;
        };
        assert!(msvc.bin.join("link.exe").is_file());
        assert!(msvc.lib.iter().all(|dir| dir.is_dir()), "{:?}", msvc.lib);
        assert!(msvc.include.iter().all(|dir| dir.is_dir()), "{:?}", msvc.include);
    }

    #[test]
    fn apply_puts_msvc_first_on_path_once_and_keeps_an_existing_lib() {
        let Some(msvc) = detect() else {
            return;
        };
        let mut env = vec![(OsString::from("Path"), OsString::from(r"C:\Windows\System32"))];
        apply(&mut env);
        let path = env.iter().find(|(k, _)| k == "PATH").map(|(_, v)| v.clone()).unwrap();
        let first = std::env::split_paths(&path).next().unwrap();
        assert_eq!(first, msvc.bin);
        assert_eq!(
            env.iter()
                .filter(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case("path"))
                .count(),
            1
        );
        assert!(env.iter().any(|(k, _)| k == "LIB") && env.iter().any(|(k, _)| k == "INCLUDE"));

        let mut already = vec![(OsString::from("LIB"), OsString::from("custom"))];
        apply(&mut already);
        assert_eq!(
            already.len(),
            1,
            "a Developer Command Prompt's own variables are left alone"
        );
    }
}
