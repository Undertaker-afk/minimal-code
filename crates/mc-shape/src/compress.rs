//! Command-specific compressors, selected by command line and output sniffing
//! (PLAN §7.5, step 4). Compressors only remove output the model will never
//! need verbatim; failures and diagnostics stay byte-for-byte intact.

/// A pluggable, tool-specific output compressor.
pub trait Compressor {
    /// Stable name for the ledger.
    fn name(&self) -> &'static str;

    /// Shape already-sanitised output. Must be a pure function.
    fn compress(&self, input: &str) -> String;
}

/// Keep `error[…]` / `warning:` blocks with their spans; drop build progress.
pub struct CargoRustc;

const CARGO_NOISE: &[&str] = &[
    "Compiling ",
    "Checking ",
    "Downloading ",
    "Downloaded ",
    "Updating ",
    "Locking ",
    "Adding ",
    "Removing ",
    "Finished ",
    "Running ",
    "Blocking waiting",
];

impl Compressor for CargoRustc {
    fn name(&self) -> &'static str {
        "cargo/rustc"
    }

    fn compress(&self, input: &str) -> String {
        input
            .split('\n')
            .filter(|line| {
                let trimmed = line.trim_start();
                !CARGO_NOISE.iter().any(|p| trimmed.starts_with(p))
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Keep failure details and the final summary from cargo test.
pub struct CargoTest;

/// Keep failure details and the final summary from nextest.
pub struct Nextest;

fn is_failure_header(trimmed: &str) -> bool {
    trimmed.starts_with("failures:")
        || trimmed.starts_with("Failures:")
        || trimmed.starts_with("---- ")
        || trimmed.starts_with("thread '")
        || trimmed.starts_with("FAIL ")
        || trimmed.starts_with("FAIL [")
}

fn compress_test_output(input: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut capturing = false;

    for line in input.split('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with("test result:") || trimmed.starts_with("Summary ") {
            out.push(line);
            capturing = false;
            continue;
        }
        if is_failure_header(trimmed) {
            out.push(line);
            capturing = true;
            continue;
        }
        if capturing {
            // A passing test after a failure block closes it.
            if trimmed.starts_with("test ") && trimmed.ends_with(" ok") {
                capturing = false;
                continue;
            }
            out.push(line);
            continue;
        }
        if trimmed.starts_with("test ")
            && (trimmed.contains("FAILED") || trimmed.contains("ignored"))
        {
            out.push(line);
        }
    }

    out.join("\n")
}

impl Compressor for CargoTest {
    fn name(&self) -> &'static str {
        "cargo test"
    }

    fn compress(&self, input: &str) -> String {
        compress_test_output(input)
    }
}

impl Compressor for Nextest {
    fn name(&self) -> &'static str {
        "nextest"
    }

    fn compress(&self, input: &str) -> String {
        compress_test_output(input)
    }
}

/// Keep pytest's FAILURES section, failed tests and the final tally.
pub struct Pytest;

fn is_pytest_summary(trimmed: &str) -> bool {
    let first = trimmed.as_bytes().first().is_some_and(u8::is_ascii_digit);
    first
        && [
            "failed", "passed", "error", "skipped", "warnings", "warning",
        ]
        .iter()
        .any(|word| trimmed.contains(word))
        && trimmed.contains(" in ")
}

impl Compressor for Pytest {
    fn name(&self) -> &'static str {
        "pytest"
    }

    fn compress(&self, input: &str) -> String {
        let mut out: Vec<&str> = Vec::new();
        let mut capturing = false;

        for line in input.split('\n') {
            let trimmed = line.trim();
            if trimmed.starts_with('=') && trimmed.contains("FAILURES") {
                capturing = true;
                out.push(line);
                continue;
            }
            if trimmed.starts_with('=') && trimmed.contains("short test summary") {
                capturing = false;
                out.push(line);
                continue;
            }
            if trimmed.starts_with("FAILED ") || trimmed.starts_with("ERROR ") {
                out.push(line);
                continue;
            }
            if is_pytest_summary(trimmed) {
                out.push(line);
                continue;
            }
            if capturing {
                out.push(line);
            }
        }

        out.join("\n")
    }
}

/// Keep Jest/Vitest failure blocks and summary counters; drop passing suites.
pub struct JestVitest;

impl Compressor for JestVitest {
    fn name(&self) -> &'static str {
        "jest/vitest"
    }

    fn compress(&self, input: &str) -> String {
        let mut out: Vec<&str> = Vec::new();
        let mut in_detail = false;

        for line in input.split('\n') {
            let trimmed = line.trim();
            let is_bullet = trimmed.starts_with('●');
            let is_summary = ["Test Suites:", "Tests:", "Snapshots:", "Time:"]
                .iter()
                .any(|p| trimmed.starts_with(p));

            if trimmed.starts_with("FAIL ") && !trimmed.starts_with("FAILED ") {
                out.push(line);
                in_detail = false;
                continue;
            }
            if is_bullet {
                out.push(line);
                in_detail = true;
                continue;
            }
            if is_summary {
                out.push(line);
                in_detail = false;
                continue;
            }
            if in_detail && (line.starts_with(' ') || line.starts_with('\t') || trimmed.is_empty())
            {
                out.push(line);
                continue;
            }
            in_detail = false;
        }

        out.join("\n")
    }
}

/// Group TypeScript diagnostics by file and keep the final tally.
pub struct Tsc;

/// Parse `src/a.ts(3,5): error TS2322: …` into file + indented detail.
fn parse_tsc_diagnostic(line: &str) -> Option<(String, String)> {
    let close = line.find("): error TS")?;
    let open = line[..close].rfind('(')?;
    if open == 0 {
        return None;
    }
    Some((line[..open].to_string(), line[open..].to_string()))
}

impl Compressor for Tsc {
    fn name(&self) -> &'static str {
        "tsc"
    }

    fn compress(&self, input: &str) -> String {
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        let mut trailing: Vec<&str> = Vec::new();

        for line in input.split('\n') {
            if line.is_empty() {
                continue;
            }
            if let Some((file, detail)) = parse_tsc_diagnostic(line) {
                if let Some(group) = groups.iter_mut().find(|(f, _)| f == &file) {
                    group.1.push(detail);
                } else {
                    groups.push((file, vec![detail]));
                }
            } else {
                trailing.push(line);
            }
        }

        let mut out: Vec<String> = Vec::new();
        for (file, details) in groups {
            let noun = if details.len() == 1 {
                "error"
            } else {
                "errors"
            };
            out.push(format!("{file} ({} {noun})", details.len()));
            out.extend(details.into_iter().map(|d| format!("  {d}")));
        }
        out.extend(trailing.into_iter().map(str::to_string));
        out.join("\n")
    }
}

/// Drop package-manager progress, audit and funding noise.
pub struct NpmPnpm;

fn is_package_noise(trimmed: &str) -> bool {
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("npm notice")
        || lower.contains("funding")
        || lower.contains("npm fund")
        || (lower.starts_with("added ") && lower.contains("package"))
        || lower.starts_with("audited ")
        || lower.contains('█')
        || lower.contains('░')
}

impl Compressor for NpmPnpm {
    fn name(&self) -> &'static str {
        "npm/pnpm"
    }

    fn compress(&self, input: &str) -> String {
        input
            .split('\n')
            .filter(|line| !is_package_noise(line.trim()))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Identity compressor for unknown commands: the generic steps already ran.
pub struct Generic;

impl Compressor for Generic {
    fn name(&self) -> &'static str {
        "generic"
    }

    fn compress(&self, input: &str) -> String {
        input.to_string()
    }
}

fn basename(token: &str) -> String {
    let name = token.rsplit(['/', '\\']).next().unwrap_or(token);
    name.strip_suffix(".exe")
        .unwrap_or(name)
        .to_ascii_lowercase()
}

/// Pick a compressor from the command line, falling back to output sniffing.
pub fn select_compressor(command: Option<&str>, output: &str) -> &'static dyn Compressor {
    let tokens: Vec<String> = command
        .unwrap_or("")
        .split_whitespace()
        .map(basename)
        .collect();
    let first = tokens.first().map(String::as_str).unwrap_or("");
    let has = |needle: &str| tokens.iter().any(|t| t == needle);

    if first.contains("nextest") || has("nextest") {
        return &Nextest;
    }
    if first == "cargo" && has("test") {
        return &CargoTest;
    }
    if first == "cargo" || first == "rustc" {
        return &CargoRustc;
    }
    if first == "pytest" || first == "py.test" || (first.starts_with("python") && has("pytest")) {
        return &Pytest;
    }
    if first == "jest" || first == "vitest" || has("jest") || has("vitest") {
        return &JestVitest;
    }
    if first == "tsc" || has("tsc") {
        return &Tsc;
    }
    if matches!(first, "npm" | "pnpm" | "yarn" | "bun") {
        return &NpmPnpm;
    }

    let lower = output.to_ascii_lowercase();
    if lower.contains("short test summary info") {
        return &Pytest;
    }
    if lower.contains("test suites:") || lower.contains("tests:") && lower.contains("●") {
        return &JestVitest;
    }
    if lower.contains("tests run:") && lower.contains("summary") {
        return &Nextest;
    }
    if lower.contains("error ts") || lower.contains("found ") && lower.contains(" errors") {
        return &Tsc;
    }
    if lower.contains("test result:") {
        return &CargoTest;
    }
    if lower.contains("error[e") || lower.contains("error: could not compile") {
        return &CargoRustc;
    }
    if lower.contains("npm ") || lower.contains("pnpm ") {
        return &NpmPnpm;
    }

    &Generic
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::*;

    #[test]
    fn cargo_build_drops_noise_keeps_errors() {
        let out = CargoRustc.compress(CARGO_BUILD_NOISE);
        assert!(out.contains("error[E0308]: mismatched types"));
        assert!(out.contains("  --> src/main.rs:3:9"));
        assert!(out.contains("warning: unused variable: `y`"));
        assert!(!out.contains("Compiling mc-shape"));
        assert!(!out.contains("Downloading crates"));
    }

    #[test]
    fn cargo_test_keeps_failures_and_result() {
        let out = CargoTest.compress(CARGO_TEST_FAIL);
        assert!(out.contains("test tests::add ... FAILED"));
        assert!(out.contains("thread 'tests::add' panicked"));
        assert!(out.contains("test result: FAILED. 1 passed; 1 failed"));
        assert!(!out.contains("... ok"));
    }

    #[test]
    fn nextest_keeps_failures_and_summary() {
        let out = Nextest.compress(NEXTEST_FAIL);
        assert!(out.contains("FAIL [   0.002s]"));
        assert!(out.contains("panicked at src/lib.rs"));
        assert!(out.contains("Summary ["));
        assert!(!out.contains("PASS ["));
    }

    #[test]
    fn pytest_keeps_failures_and_tally() {
        let out = Pytest.compress(PYTEST_FAIL);
        assert!(out.contains("short test summary info"));
        assert!(out.contains("FAILED tests/test_math.py::test_add"));
        assert!(out.contains("1 failed, 2 passed in 0.12s"));
        assert!(!out.contains("test session starts"));
    }

    #[test]
    fn jest_keeps_failures_and_counters() {
        let out = JestVitest.compress(JEST_FAIL);
        assert!(out.contains("FAIL src/math.test.ts"));
        assert!(out.contains("● adds numbers"));
        assert!(out.contains("Test Suites: 1 failed"));
        assert!(out.contains("Tests:       1 failed"));
        assert!(!out.contains("PASS src/ok.test.ts"));
    }

    #[test]
    fn tsc_groups_by_file() {
        let out = Tsc.compress(TSC_DIAGS);
        assert!(out.contains("src/a.ts (2 errors)"));
        assert!(out.contains("  (3,5): error TS2322"));
        assert!(out.contains("  (10,2): error TS1005"));
        assert!(out.contains("src/b.ts (1 error)"));
        assert!(out.contains("Found 3 errors in 2 files."));
        assert!(out.find("src/a.ts").unwrap() < out.find("src/b.ts").unwrap());
    }

    #[test]
    fn npm_drops_progress_funding_audit() {
        let out = NpmPnpm.compress(NPM_INSTALL);
        assert!(out.contains("> mc-shape@0.0.1 test"));
        assert!(out.contains("npm ERR! missing script"));
        assert!(!out.contains("funding"));
        assert!(!out.contains("added 42 packages"));
        assert!(!out.contains("audited 43 packages"));
    }

    #[test]
    fn selection_by_command() {
        assert_eq!(
            select_compressor(Some("cargo build"), "").name(),
            "cargo/rustc"
        );
        assert_eq!(
            select_compressor(Some("cargo test -p mc-shape"), "").name(),
            "cargo test"
        );
        assert_eq!(
            select_compressor(Some("cargo nextest run"), "").name(),
            "nextest"
        );
        assert_eq!(
            select_compressor(Some("python -m pytest"), "").name(),
            "pytest"
        );
        assert_eq!(
            select_compressor(Some("npx vitest run"), "").name(),
            "jest/vitest"
        );
        assert_eq!(
            select_compressor(Some("./node_modules/.bin/tsc --noEmit"), "").name(),
            "tsc"
        );
        assert_eq!(
            select_compressor(Some("pnpm install"), "").name(),
            "npm/pnpm"
        );
        assert_eq!(select_compressor(Some("echo hi"), "").name(), "generic");
    }

    #[test]
    fn selection_by_output_sniffing() {
        assert_eq!(
            select_compressor(None, CARGO_BUILD_NOISE).name(),
            "cargo/rustc"
        );
        assert_eq!(
            select_compressor(None, CARGO_TEST_FAIL).name(),
            "cargo test"
        );
        assert_eq!(select_compressor(None, PYTEST_FAIL).name(), "pytest");
        assert_eq!(select_compressor(None, JEST_FAIL).name(), "jest/vitest");
        assert_eq!(select_compressor(None, TSC_DIAGS).name(), "tsc");
        assert_eq!(
            select_compressor(None, "just some text\n").name(),
            "generic"
        );
    }
}
