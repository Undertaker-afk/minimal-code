# Sandboxed `run`

PLAN.md §19.3 says what the sandbox is for. This page says what it does today, what it cannot do, and how a front-end
talks to it. Code: `crates/mc-sandbox` (policy, backend seam, heel backend), `crates/mc-exec` (starts commands in a
backend), `crates/mc-tools` (`RunTool::with_sandbox`), `crates/mc-runtime` (`SandboxControl`, network approvals, the
`RuntimeSettings` API), `crates/mc-settings` (the fields).

Allow and deny are enforced by the OS sandbox and a policy proxy, **not** by agent-side checks. In sandboxed mode a
command cannot reach the network except through a proxy whose policy we control, and cannot write outside the
workspace and its build caches.

## Modes and status

| Setting | Meaning |
|---|---|
| `sandbox_mode = "unsandboxed"` (default, also when absent) | `run` works exactly as before. Status `rules_only`. |
| `sandbox_mode = "sandboxed"` | `run` starts every command inside the OS sandbox. |

A session can override the saved mode (`SessionOverrides::sandbox_mode`, `Session::set_sandbox_mode`). A project's
`.mc/config.toml` cannot set it.

**Status is honest.** `Guarantee::Jailed` (`"jailed"`) only while the OS sandbox is actually running. Everything else
is `Guarantee::RulesOnly` (`"rules_only"`): unsandboxed mode, sandboxed mode before the first command started the
sandbox, and sandboxed mode after a failed start. **If sandboxed mode is on and the sandbox cannot start, the command
fails with a clear error; nothing falls back to running unsandboxed.**

`SandboxControl::status()` returns `{ mode, guarantee, state, audit_log }` where `state` is `Off`, `NotStarted`,
`Active { backend }` or `Failed(reason)`. It never blocks. `SandboxControl::start()` starts the sandbox now (blocking;
call it from a blocking thread) so a status line settles before the first command.

## What is writable, readable, executable

Inside the sandbox (Windows AppContainer, Linux Landlock + seccomp, macOS `sandbox-exec`, through heel 0.10.7):

* **Writable:** the workspace root, and nothing else except the build caches and the private cargo home below. The
  workspace is never executable.
* **Readable and runnable ("toolchains"):** every existing directory on `PATH`; `CARGO_HOME/bin`; `RUSTUP_HOME`
  (default `~/.rustup`); on Windows the Git for Windows install that `git` belongs to; `~/.bun`, `~/.volta`,
  `~/.nvm/versions`. System directories are readable by default.
* **Build caches, writable and runnable:** `CARGO_TARGET_DIR` when the host sets it (it is passed into the sandbox);
  `<workspace>/node_modules` for a Node project; and a **private cargo target directory outside the workspace** that
  sandboxed `cargo` uses by default. The private cargo home (`CARGO_HOME`) is also outside the workspace and writable.
  Both live under `<data dir>/sandbox/<workspace hash>/`, together with the command scripts and the audit log.
  Why outside the workspace: on Windows a directory inside the workspace cannot be made executable (the workspace's own
  "nothing writable is executable" rule wins; we tested it), and a build output the sandbox wrote must not land in the
  tree the user later runs unsandboxed.
* **Never granted**, even when `PATH` lists it or a caller asks: the home directory itself or any parent of it,
  `~/.ssh`, `~/.gnupg`, cloud and container credentials (`.aws`, `.azure`, `.kube`, `.docker`, `gcloud`, `gh`),
  `~/.claude`, `~/.codex`, `~/.gemini`, `~/.config/opencode`, `.netrc`/`.npmrc`/`.pypirc`/`.git-credentials`, browser
  profiles, OS credential stores (Windows `Credentials`/`Protect`/`Vault`, macOS `Keychains`), and the mc config and
  data directories. A `PATH` entry inside the workspace is never made executable.
* The environment is the existing scrubbed allowlist (PLAN.md §18.2), plus `RUSTUP_HOME`, `CARGO_TARGET_DIR` when set,
  the `ProgramFiles*`/`windir`-style variables rustc needs on Windows, and on Windows `PATH`/`LIB`/`INCLUDE` for the
  host's Visual Studio C++ toolchain (see limits). `HTTP_PROXY`/`HTTPS_PROXY` point at the policy proxy.
* Timeouts, background jobs (`bg`), `wait N`, output capture and shaping are unchanged. A `tty` is refused in sandboxed
  mode (`run` never asks for one).

### The shell

Sandboxed commands run in **`cmd.exe` on Windows** and in the usual `sh`/`bash` elsewhere. PowerShell 5.1 cannot find its
drive provider inside an AppContainer and Git Bash dies with `0xc0000142`. The command is written to a batch file in
the backend's script directory and started with `cmd /d /c call <file>` (starting the file directly as the `/c`
command is denied). A lone `%` is doubled so a batch file reads the command the way the prompt would
(`curl -w "%{http_code}"` works; `%PATH%` still expands). The model is told once, in a system note, that commands run
in the sandbox and which shell it is.

## Network policy

Every connection of a sandboxed command goes through heel's local proxy (`HTTP(S)_PROXY`), which asks
`NetworkPolicyEngine::decide(host, port)` for each request. The kernel blocks everything that does not go through the
proxy. Order, first match wins:

1. **Blocked destinations, always**: loopback, private (10/8, 172.16/12, 192.168/16), link-local, `169.254.169.254`
   and other cloud metadata endpoints, carrier-grade NAT, multicast/reserved, IPv6 unique-local/link-local/embedded
   IPv4, `localhost`, `*.internal`/`*.local`/`*.localdomain`/`*.home.arpa`, single-label names, and sloppy numeric
   spellings (`127.1`, `2130706433`). A name that **resolves** to a blocked address is blocked too. Not even an allow
   rule changes this.
2. **User deny list** (`network_deny`). Deny wins over every allow.
3. **Allow lists**: the built-in defaults and the user list (`network_allow`).
   Defaults (`mc_sandbox::DEFAULT_ALLOW`, kept small): `crates.io`, `static.crates.io`, `index.crates.io`,
   `registry.npmjs.org`, `pypi.org`, `files.pythonhosted.org`, `github.com`, `*.github.com`,
   `objects.githubusercontent.com`, `codeload.github.com`.
   A rule is a host name or `*.suffix`; `*.example.com` matches subdomains but **not** `example.com`. Matching ignores
   case and a trailing dot; ports are not part of a rule.
4. **This run's earlier answers** for the host, so it is asked about at most once per run (and concurrent connections to
   the same new host raise one question).
5. **Ask the user** (below). No answer in `network_ask_timeout_secs` (default 120) means deny. No one to ask (no asker,
   no active run, session closed, run cancelled) means deny.

Every decision is appended, before the connection is opened or refused, to
`<data dir>/sandbox/<workspace hash>/network-audit.jsonl` (heel's `Audited` log: `timestamp`, `host`, `port`,
`allowed`).

## The network approval

A network question uses the existing approval flow: `SessionEvent::ApprovalRequested(ApprovalRequest)` and
`SessionEvent::ApprovalResolved`, answered with `Session::respond_approval(run, id, reply)`.

```rust
pub struct ApprovalRequest {
    pub kind: ApprovalKind,       // Command (default) | Network(NetworkTarget { host, port })
    pub id: ApprovalId,
    pub run: RunId,               // the active run
    pub call_id: String,          // tool-call id of the `run` call that is waiting
    pub command: String,          // for Network: the sandboxed command that opened the connection, verbatim
    pub reason: Option<String>,   // for Network: "network access to host:port"
    pub cwd: PathBuf,             // for Network: the workspace root
}
```

Answer with a `NetworkAnswer` (it converts into `ApprovalReply`):

| Answer | Effect |
|---|---|
| `AllowOnce` | the connection passes; remembered for this run |
| `AllowAlways` | passes now; the exact host is added to `network_allow` and saved to the user settings |
| `DenyOnce` | refused (the proxy answers 403); remembered for this run |
| `DenyAlways` | refused now; the host is added to `network_deny` and saved |

A front-end that only knows allow and deny keeps working: `ApprovalReply::deny()` is `DenyOnce`, `allow()` is
`AllowOnce`, `Remember::Project` is `AllowAlways`. An edited command is `ApprovalError::WrongKind`, and a
`NetworkAnswer` for a command request is `WrongKind`; both leave the request pending. A request is withdrawn
(`ApprovalResolved` with `ApprovalOutcome::Cancelled`) when the run is cancelled or ends, or when the policy's timeout
fires; an answer after that is `ApprovalError::Stale`. Network questions are not saved in session snapshots (the
connection cannot outlive a restart). While one is pending the run shows as awaiting approval.

HTTPS gives the host and port, never a URL or a path. Several hosts may be asked about one after another; the engine
raises one question at a time.

## Settings and API

`config.toml` (user document only):

```toml
sandbox_mode = "sandboxed"               # absent = "unsandboxed"
network_allow = ["files.example.com", "*.cdn.example.com"]
network_deny = ["tracker.example.com"]
network_ask_timeout_secs = 120           # 1..=3600, absent = 120
```

`RuntimeSettings` (like the retry settings; a change reaches every running host's next command):
`sandbox_mode()`, `set_sandbox_mode(SandboxMode)`, `network_rules() -> (allow, deny)`,
`set_network_rules(allow, deny)` (validated; nothing is written when an entry is malformed),
`set_network_ask_timeout_secs(Option<u64>)`. `mc_runtime::DEFAULT_NETWORK_ALLOW` lists the built-in defaults for a UI.

Per session: `Session::sandbox() -> Option<Arc<SandboxControl>>` (`None` for hosts without settings, such as the CLI and
TUI, which stay unsandboxed), `Session::set_sandbox_mode(Option<SandboxMode>)`, and on the control `mode()`,
`status()`, `guarantee()`, `start()`, `set_session_mode(..)`, `engine().rules()`.

## Known limits

Observed on Windows 11 (build 26200) with heel 0.10.7 unless noted. Linux and macOS compile but the sandbox itself was
not run there.

* **Windows needs administrator rights for the proxy.** heel registers an AppContainer loopback exemption for its
  proxy, and says that needs elevation (`NetworkIsolationSetAppContainerConfig`). The development machine's shell was
  elevated, so this was **not tested without elevation**. Without it the sandbox fails to start and `run` reports it;
  nothing runs unsandboxed. This is the opposite of "no admin install" for network filtering; crabpot (below) is the
  planned answer.
* **The host's loopback services are reachable.** The exemption is for the whole container, not one port, so a
  sandboxed command can connect to `127.0.0.1:<any port>` on the host directly (a dev server, a database). The proxy
  cannot see or stop it. Recorded by the ignored test `a_service_on_the_hosts_loopback_is_reachable_directly_or_not`.
  Other destinations bypassing the proxy fail (tested: a direct connection to an allowlisted IP).
* **The exemption table is shared.** heel edits one machine-wide table by read-modify-write when a command starts or
  ends. Inside one process we serialise those edits; two processes (two sessions, another heel user) starting at the
  same moment can still lose an entry, and a command whose entry was lost cannot reach the proxy.
* **Programs that ignore `HTTP(S)_PROXY` get no network.** `curl.exe`, `git`, `cargo`, npm and pip honour it. A tool
  that opens raw sockets does not work.
* **TLS inside the sandbox on Windows works for the tested clients.** `curl.exe` (Schannel) fetched
  `https://index.crates.io/config.json` through the proxy (HTTP 200), and `cargo build` downloaded `itoa` from crates.io
  and built it. PLAN.md §19.3 expected Schannel clients to fail; on this build they do not.
  Run the ignored tests to check a machine: `cargo test -p mc-exec --test sandbox -- --ignored`.
* **`cmd.exe` only, on Windows** (see above). Commands written for PowerShell fail.
* **Visual Studio is found on the host and injected.** Inside the container rustc cannot see the Visual Studio instance,
  so it falls back to the first `link.exe` on `PATH`, which on a machine with Git for Windows is the msys coreutils
  `link` (it cannot start: `0xc0000142`). The sandbox environment gets the MSVC `bin` directory first on `PATH` plus
  `LIB` and `INCLUDE` for the newest installed toolchain and Windows SDK (`vswhere` on the host). Without Visual
  Studio, Rust builds that need a linker fail as they do outside the sandbox.
* **Executables written inside the workspace cannot run on Windows**, including `node_modules` native modules and
  `.bin` shims. Rust is handled by the private target directory; `node_modules` is granted write + execute, which was
  not tested.
* **Cost grows with the number of files in a writable tree.** Windows applies ACLs per file (about 100 µs each, once
  at start and once at teardown; the 62 000-entry cargo registry took about 8 s each way). The workspace and
  `CARGO_TARGET_DIR` are the large ones: a huge shared `CARGO_TARGET_DIR` delays the first sandboxed command of a
  session accordingly. Read-only toolchain grants were instant. The user's cargo registry is therefore **not** granted:
  sandboxed builds use a private cargo home and download crates again (through the allowlisted proxy), once.
* **The sandbox is created at the first sandboxed command**, not when the session opens, and grants are fixed while it
  lives. If a build cache the workspace now needs appears later (`package.json` after the start), the next command
  starts a fresh sandbox, but only when no command is still running in the old one.
* **`git`** works (`git status` tested). A repository owned by another user may trip git's safe-directory check; the
  user's `~/.gitconfig` is not readable in the sandbox.
* **Files outside the workspace** (path dependencies in `../other`) are not readable; the model must copy or vendor.
* **Linux/macOS** need heel's requirements (Linux kernel 6.7+ for Landlock ABI 4; a restricted
  user namespace policy fails the start with a clear error). On Unix heel sets `TMPDIR` to the workspace, so temporary
  files land there.
* **Goal mode's verify command runs unsandboxed.** It is the user's own command, approved when the goal starts, and
  `mc-runtime` runs it directly (`run_verify`); only the model's `run` tool is sandboxed.
* The audit log records host, port and verdict only (heel's format), not why.

## Backends and crabpot

Callers only see two traits in `mc-sandbox`: `SandboxBackend` (`name`, `guarantee`, `scratch_dir`, `spawn`) and
`SandboxChild` (`id`, stdin/stdout/stderr, `try_wait`, `kill`). `HeelBackend` implements them; `Unavailable` is the
backend for builds without the `heel` feature and always fails.

**Crabpot** is the planned second backend: a port of Anthropic's sandbox-runtime for Windows with a separate sandbox
user and WFP filters, installed once by an administrator. It would remove the per-session ACL cost, the loopback
exemption (and so the reachable-localhost limit and the elevation requirement at run time), and the need for
`cmd.exe`. It is **not implemented**. Adding it means implementing the two traits and choosing it where
`SandboxControl` builds its backend (`mc-runtime/src/sandbox.rs`, the `Starter`); `mc-exec`, `mc-tools` and the
front-ends do not change. The policy engine, the approval flow, the settings and the status type are backend-neutral.

## Tests

* `cargo test -p mc-sandbox` (policy order, wildcards, blocked addresses, timeout, per-run memory, always-answers,
  grants and credential screening) and `crates/mc-sandbox/tests/heel_windows.rs` (backend on Windows).
* `crates/mc-exec/tests/sandbox.rs` (Windows): writes inside/outside the workspace, unreadable credentials, unknown
  host asks and deny/allow behave, allowlist and denylist, metadata address, direct connection fails, `git status`,
  `cargo build`. Ignored (real network or a recorded limit): HTTPS and HTTP through the proxy, a cargo dependency
  fetch, host loopback.
* `mc-runtime` unit tests for the network approval kind, the timeout and the settings API.
