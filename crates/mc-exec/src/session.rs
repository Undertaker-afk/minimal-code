//! Exec sessions: start, continue, kill, and background events (PLAN.md §18.1).

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use regex::Regex;

use crate::env::child_env;
use crate::error::Error;
use crate::output::{Assembler, Output, OutputLine, Stream, line_text};
use crate::proc::{self, Process, Readers};
use crate::shell::{self, ShellInfo, ShellOptions};
use crate::{DEFAULT_WAIT, JobId, MAX_CAPTURE_BYTES, MAX_LIVE_JOBS, MAX_WAIT};

const MAX_CAPTURE_LINES: usize = 65_536;

/// Session-wide settings. Extra environment entries are the "project-declared" set.
#[derive(Clone, Debug)]
pub struct Config {
    pub extra_env: Vec<(String, String)>,
    /// Use Git Bash (`bash.exe -c`) instead of PowerShell. Ignored off Windows.
    pub git_bash: bool,
    pub max_live_jobs: usize,
    /// Max captured stdout+stderr bytes per job; oldest lines are dropped when
    /// the cap is exceeded. Defaults to [`MAX_CAPTURE_BYTES`].
    pub max_capture_bytes: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            extra_env: Vec::new(),
            git_bash: false,
            max_live_jobs: MAX_LIVE_JOBS,
            max_capture_bytes: MAX_CAPTURE_BYTES,
        }
    }
}

/// A finished process, or one that is still running after the yield window.
#[derive(Clone, Debug)]
pub enum Outcome {
    Finished {
        exit_code: i32,
        duration: Duration,
        output: Output,
    },
    Running {
        job_id: JobId,
        output_so_far: Output,
    },
}

/// Background exit, or a line that matched the job's notify pattern.
#[derive(Clone, Debug)]
pub enum Event {
    Exited {
        job_id: JobId,
        exit_code: i32,
        duration: Duration,
        /// Output not yet returned by `start` / `continue`.
        tail: Output,
    },
    Notify {
        job_id: JobId,
        line: OutputLine,
    },
}

#[derive(Clone, Copy)]
struct ExitInfo {
    code: i32,
    duration: Duration,
}

struct Shared {
    lines: std::collections::VecDeque<OutputLine>,
    /// Index of the first line not yet returned to the caller.
    cursor: usize,
    /// Sum of `line.bytes.len()` over `lines`, so capping needs no rescan.
    captured_bytes: usize,
    exit: Option<ExitInfo>,
    /// Returned to the caller as [`Outcome::Running`] at least once.
    backgrounded: bool,
    waiters: u32,
    event_sent: bool,
}

struct Slot {
    tx: std::sync::mpsc::Sender<Msg>,
    shared: Arc<(Mutex<Shared>, Condvar)>,
}

enum Msg {
    Out(Stream, Vec<u8>),
    Eof,
    Write(Vec<u8>),
    Kill,
}

enum WaitMode {
    /// Return [`Outcome::Running`] when the yield window elapses.
    Yield,
    /// Used by kill: the process should already be dying.
    UntilExit,
}

/// A sandbox to start one command in, and what to tell the user if it reaches for an unlisted host.
pub struct SandboxLaunch<'a> {
    pub backend: &'a dyn mc_sandbox::SandboxBackend,
    pub context: mc_sandbox::LaunchContext,
}

/// One exec-session table. Dropping it kills every live job.
pub struct Session {
    shell: ShellInfo,
    config: Config,
    jobs: Mutex<HashMap<JobId, Slot>>,
    next_id: Mutex<u64>,
    events_tx: std::sync::mpsc::Sender<Event>,
    events_rx: Mutex<std::sync::mpsc::Receiver<Event>>,
}

impl Session {
    pub fn new() -> Result<Self, Error> {
        Self::with_config(Config::default())
    }

    pub fn with_config(config: Config) -> Result<Self, Error> {
        let shell = ShellInfo::resolve(ShellOptions {
            git_bash: config.git_bash,
        })?;
        let (events_tx, events_rx) = std::sync::mpsc::channel();
        Ok(Self {
            shell,
            config,
            jobs: Mutex::new(HashMap::new()),
            next_id: Mutex::new(1),
            events_tx,
            events_rx: Mutex::new(events_rx),
        })
    }

    /// Shell used for every command, for the one-line disclosure to the model.
    pub fn shell(&self) -> &ShellInfo {
        &self.shell
    }

    /// Shell used for sandboxed commands: `cmd.exe` on Windows (PowerShell and Git Bash cannot start inside an
    /// AppContainer), the same shell as [`shell`](Self::shell) elsewhere.
    pub fn sandbox_shell(&self) -> ShellInfo {
        shell::sandbox_shell(&self.shell)
    }

    /// Start `cmd` in `cwd`. `wait` is the yield window (`None` = 15s), capped at 240s.
    /// `notify_pattern` is a regex matched against each completed line.
    pub fn start(
        &self,
        cmd: &str,
        cwd: impl AsRef<Path>,
        tty: bool,
        wait: Option<Duration>,
        notify_pattern: Option<&str>,
    ) -> Result<Outcome, Error> {
        self.start_in(cmd, cwd, tty, wait, notify_pattern, None)
    }

    /// Like [`start`](Self::start), but the command runs inside `sandbox`: filesystem writes and the network are
    /// confined by the OS, not by this crate. Pipes only (`tty` is refused). A sandbox that cannot start the
    /// command is an error; nothing falls back to an unsandboxed run.
    pub fn start_sandboxed(
        &self,
        cmd: &str,
        cwd: impl AsRef<Path>,
        wait: Option<Duration>,
        notify_pattern: Option<&str>,
        sandbox: SandboxLaunch<'_>,
    ) -> Result<Outcome, Error> {
        self.start_in(cmd, cwd, false, wait, notify_pattern, Some(sandbox))
    }

    fn start_in(
        &self,
        cmd: &str,
        cwd: impl AsRef<Path>,
        tty: bool,
        wait: Option<Duration>,
        notify_pattern: Option<&str>,
        sandbox: Option<SandboxLaunch<'_>>,
    ) -> Result<Outcome, Error> {
        if cmd.is_empty() {
            return Err(Error::EmptyCommand);
        }
        let cwd = cwd.as_ref();
        if !cwd.is_dir() {
            return Err(Error::BadCwd(cwd.to_path_buf()));
        }
        let notify = match notify_pattern {
            Some(pattern) => Some(Regex::new(pattern).map_err(|err| Error::BadNotify {
                pattern: pattern.to_string(),
                message: err.to_string(),
            })?),
            None => None,
        };

        self.reap();
        let max = self.config.max_live_jobs;
        let live = self.live_count();
        if live >= max {
            return Err(Error::TooManyJobs { live, max });
        }

        let (process, readers) = match sandbox {
            None => {
                let (program, args) = shell::invocation(&self.shell, cmd);
                let env = child_env(std::env::vars_os(), &self.config.extra_env, tty);
                Process::spawn(proc::SpawnArgs {
                    program: &program,
                    args: &args,
                    cwd,
                    env: &env,
                    tty,
                })?
            }
            Some(sandbox) => {
                if tty {
                    return Err(Error::SandboxUnsupported("a terminal (tty)"));
                }
                let unique = self.alloc_id();
                let launch = shell::sandbox_invocation(&self.shell, cmd, sandbox.backend.scratch_dir(), unique)?;
                let mut env = child_env(std::env::vars_os(), &self.config.extra_env, false);
                env.extend(mc_sandbox::passthrough_env());
                proc::spawn_sandboxed(
                    sandbox.backend,
                    mc_sandbox::LaunchRequest {
                        program: &launch.program,
                        args: &launch.args,
                        cwd,
                        env: &env,
                        context: sandbox.context,
                    },
                    launch.script,
                )?
            }
        };

        let id = JobId(self.alloc_id());
        let shared = Arc::new((
            Mutex::new(Shared {
                lines: std::collections::VecDeque::new(),
                cursor: 0,
                captured_bytes: 0,
                exit: None,
                backgrounded: false,
                waiters: 0,
                event_sent: false,
            }),
            Condvar::new(),
        ));
        let (tx, rx) = std::sync::mpsc::channel();
        let started = Instant::now();
        spawn_supervisor(Supervisor {
            id,
            process,
            readers,
            tx: tx.clone(),
            rx,
            events: self.events_tx.clone(),
            shared: Arc::clone(&shared),
            notify,
            started,
            tty,
            max_capture_bytes: self.config.max_capture_bytes,
        })?;

        {
            let mut jobs = lock(&self.jobs);
            jobs.insert(
                id,
                Slot {
                    tx,
                    shared: Arc::clone(&shared),
                },
            );
        }
        self.park(id, clamp_wait(wait), WaitMode::Yield)
    }

    /// Write `stdin` to a running job and wait again.
    pub fn r#continue(&self, job_id: JobId, stdin: &[u8], wait: Option<Duration>) -> Result<Outcome, Error> {
        self.reap_except(job_id);
        // A supervisor that already exited drops its receiver. `park` still
        // reports the finished outcome when the slot is in the table.
        let _ = self.send(job_id, Msg::Write(stdin.to_vec()));
        self.park(job_id, clamp_wait(wait), WaitMode::Yield)
    }

    /// Wait for more output from a job without writing to its stdin.
    pub fn wait(&self, job_id: JobId, wait: Option<Duration>) -> Result<Outcome, Error> {
        self.reap_except(job_id);
        self.park(job_id, clamp_wait(wait), WaitMode::Yield)
    }

    /// Ctrl-C the job, then kill the process tree if it is still alive.
    pub fn kill(&self, job_id: JobId) -> Result<Outcome, Error> {
        self.send(job_id, Msg::Kill)?;
        match self.park(job_id, Duration::from_secs(5), WaitMode::UntilExit) {
            Ok(outcome) => Ok(outcome),
            Err(Error::UnknownJob(_)) => Err(Error::KillTimeout(job_id)),
            Err(err) => Err(err),
        }
    }

    pub fn try_event(&self) -> Option<Event> {
        self.events_rx.lock().ok().and_then(|rx| rx.try_recv().ok())
    }

    pub fn recv_event(&self, timeout: Duration) -> Option<Event> {
        let rx = lock(&self.events_rx);
        rx.recv_timeout(timeout).ok()
    }

    fn alloc_id(&self) -> u64 {
        let mut next = lock(&self.next_id);
        let id = *next;
        *next = next.saturating_add(1);
        id
    }

    fn send(&self, job_id: JobId, msg: Msg) -> Result<(), Error> {
        let jobs = lock(&self.jobs);
        let slot = jobs.get(&job_id).ok_or(Error::UnknownJob(job_id))?;
        slot.tx.send(msg).map_err(|_| Error::UnknownJob(job_id))
    }

    fn park(&self, job_id: JobId, wait: Duration, mode: WaitMode) -> Result<Outcome, Error> {
        let shared = {
            let jobs = lock(&self.jobs);
            let slot = jobs.get(&job_id).ok_or(Error::UnknownJob(job_id))?;
            Arc::clone(&slot.shared)
        };
        {
            let mut guard = lock(&shared.0);
            guard.waiters = guard.waiters.saturating_add(1);
        }
        let _waiter = Waiter {
            shared: Arc::clone(&shared),
            events: self.events_tx.clone(),
            id: job_id,
        };
        let deadline = Instant::now() + wait;
        loop {
            let mut guard = lock(&shared.0);
            if guard.exit.is_some() {
                // The caller receives Finished, so do not also emit Exited.
                guard.event_sent = true;
                let outcome = finish_from(&mut guard);
                drop(guard);
                lock(&self.jobs).remove(&job_id);
                return Ok(outcome);
            }
            let now = Instant::now();
            if now >= deadline {
                return match mode {
                    WaitMode::Yield => {
                        guard.backgrounded = true;
                        let output = take_unread(&mut guard);
                        Ok(Outcome::Running {
                            job_id,
                            output_so_far: output,
                        })
                    }
                    WaitMode::UntilExit => {
                        guard.event_sent = true;
                        drop(guard);
                        lock(&self.jobs).remove(&job_id);
                        Err(Error::KillTimeout(job_id))
                    }
                };
            }
            let remaining = deadline.saturating_duration_since(now);
            let (guard, _) = match shared.1.wait_timeout(guard, remaining) {
                Ok(pair) => pair,
                Err(poisoned) => poisoned.into_inner(),
            };
            drop(guard);
        }
    }

    fn live_count(&self) -> usize {
        lock(&self.jobs)
            .values()
            .filter(|slot| lock(&slot.shared.0).exit.is_none())
            .count()
    }

    fn reap(&self) {
        lock(&self.jobs).retain(|_, slot| lock(&slot.shared.0).exit.is_none());
    }

    /// Drop finished jobs other than `keep`, which the caller is about to use.
    fn reap_except(&self, keep: JobId) {
        lock(&self.jobs).retain(|id, slot| *id == keep || lock(&slot.shared.0).exit.is_none());
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let ids: Vec<JobId> = lock(&self.jobs)
            .iter()
            .filter(|(_, slot)| lock(&slot.shared.0).exit.is_none())
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            let _ = self.kill(id);
        }
    }
}

struct Waiter {
    shared: Arc<(Mutex<Shared>, Condvar)>,
    events: std::sync::mpsc::Sender<Event>,
    id: JobId,
}

impl Drop for Waiter {
    fn drop(&mut self) {
        // If the process exited in the gap after a yield returned Running and
        // before this waiter released the count, `finish` saw a waiter and
        // skipped Exited. Send it now. A caller that received Finished has
        // already set `event_sent`.
        let send = {
            let mut guard = lock(&self.shared.0);
            guard.waiters = guard.waiters.saturating_sub(1);
            if guard.waiters == 0 && guard.backgrounded && !guard.event_sent {
                guard.exit.map(|exit| {
                    guard.event_sent = true;
                    (exit, peek_unread(&guard))
                })
            } else {
                None
            }
        };
        if let Some((exit, tail)) = send {
            let _ = self.events.send(Event::Exited {
                job_id: self.id,
                exit_code: exit.code,
                duration: exit.duration,
                tail,
            });
        }
    }
}

fn finish_from(guard: &mut Shared) -> Outcome {
    let (code, duration) = match guard.exit.as_ref() {
        Some(exit) => (exit.code, exit.duration),
        None => (1, Duration::ZERO),
    };
    Outcome::Finished {
        exit_code: code,
        duration,
        output: take_unread(guard),
    }
}

fn take_unread(guard: &mut Shared) -> Output {
    let lines = guard.lines.range(guard.cursor..).cloned().collect();
    guard.cursor = guard.lines.len();
    Output { lines }
}

fn peek_unread(guard: &Shared) -> Output {
    Output {
        lines: guard.lines.range(guard.cursor..).cloned().collect(),
    }
}

/// Append lines to a job's capture and enforce the byte cap. Keeping the most
/// recent lines preserves the tail that callers and exit events show.
fn append_lines(guard: &mut Shared, lines: impl IntoIterator<Item = OutputLine>, cap: usize) {
    for line in lines {
        guard.captured_bytes = guard.captured_bytes.saturating_add(line.bytes.len());
        guard.lines.push_back(line);
    }
    trim_capture(guard, cap);
}

/// Drop the oldest lines until the capture fits `cap`.
///
/// `cursor` indexes the unread suffix, so it moves back by the number of lines
/// removed, saturating at zero when already-read lines are evicted too.
fn trim_capture(guard: &mut Shared, cap: usize) {
    while guard.captured_bytes > cap || guard.lines.len() > MAX_CAPTURE_LINES {
        let Some(line) = guard.lines.pop_front() else {
            break;
        };
        guard.captured_bytes -= line.bytes.len();
        guard.cursor = guard.cursor.saturating_sub(1);
    }
}

struct Supervisor {
    id: JobId,
    process: Process,
    readers: Readers,
    tx: std::sync::mpsc::Sender<Msg>,
    rx: std::sync::mpsc::Receiver<Msg>,
    events: std::sync::mpsc::Sender<Event>,
    shared: Arc<(Mutex<Shared>, Condvar)>,
    notify: Option<Regex>,
    started: Instant,
    /// Pipes do not speak terminal queries. A PTY does: Windows PowerShell
    /// asks for the cursor position (`ESC [ 6 n`) and waits until the host answers.
    tty: bool,
    max_capture_bytes: usize,
}

fn spawn_supervisor(supervisor: Supervisor) -> Result<(), Error> {
    thread::Builder::new()
        .name(format!("mc-exec-{}", supervisor.id))
        .spawn(move || supervisor.run())
        .map(|_| ())
        .map_err(Error::Io)
}

impl Supervisor {
    fn run(mut self) {
        let mut asm_out = Assembler::new(Stream::Stdout);
        let mut asm_err = Assembler::new(Stream::Stderr);
        let mut open = 0u8;
        let reader_tx = self.tx.clone();
        if let Some(stdout) = self.readers.stdout.take() {
            open += 1;
            spawn_reader(Stream::Stdout, stdout, reader_tx.clone());
        }
        if let Some(stderr) = self.readers.stderr.take() {
            open += 1;
            spawn_reader(Stream::Stderr, stderr, reader_tx);
        }
        // Drop the supervisor's sender. The session slot and the readers keep
        // the channel open; when they are gone, `recv` reports disconnected.
        let (orphan_tx, orphan_rx) = std::sync::mpsc::channel();
        drop(orphan_rx);
        drop(std::mem::replace(&mut self.tx, orphan_tx));

        let mut eofs = 0u8;
        let mut killed = false;
        let mut query_carry = Vec::new();
        loop {
            match self.rx.recv_timeout(Duration::from_millis(30)) {
                Ok(Msg::Out(stream, bytes)) => {
                    if self.tty && stream == Stream::Stdout {
                        reply_cursor_queries(&mut self.process, &mut query_carry, &bytes);
                    }
                    let elapsed = self.started.elapsed();
                    let lines = match stream {
                        Stream::Stdout => asm_out.push(&bytes, elapsed),
                        Stream::Stderr => asm_err.push(&bytes, elapsed),
                    };
                    self.publish(lines);
                }
                Ok(Msg::Eof) => {
                    eofs = eofs.saturating_add(1);
                }
                Ok(Msg::Write(bytes)) => {
                    let _ = self.process.write_stdin(&bytes);
                }
                Ok(Msg::Kill) => {
                    let _ = self.process.kill_tree();
                    killed = true;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = self.process.kill_tree();
                    killed = true;
                }
            }
            match self.process.try_exit() {
                Ok(Some(code)) => {
                    self.drain(&mut asm_out, &mut asm_err, &mut eofs, open);
                    self.finish(&mut asm_out, &mut asm_err, code);
                    break;
                }
                Ok(None) if killed => {
                    // Ctrl-C and the job kill did not reap a status. Unblock
                    // the caller; `Process`'s drop kills the tree again.
                    self.finish(&mut asm_out, &mut asm_err, 1);
                    break;
                }
                Ok(None) => {}
                Err(_) => {
                    let _ = self.process.kill_tree();
                    self.finish(&mut asm_out, &mut asm_err, 1);
                    break;
                }
            }
        }
    }

    fn publish(&self, lines: Vec<OutputLine>) {
        if lines.is_empty() {
            return;
        }
        let mut notify = Vec::new();
        {
            let mut guard = lock(&self.shared.0);
            if let Some(pattern) = &self.notify {
                for line in &lines {
                    if !line.partial && pattern.is_match(&line_text(&line.bytes)) {
                        notify.push(line.clone());
                    }
                }
            }
            append_lines(&mut guard, lines, self.max_capture_bytes);
        }
        for line in notify {
            let _ = self.events.send(Event::Notify { job_id: self.id, line });
        }
    }

    fn drain(&mut self, asm_out: &mut Assembler, asm_err: &mut Assembler, eofs: &mut u8, open: u8) {
        let deadline = Instant::now() + Duration::from_millis(200);
        while *eofs < open && Instant::now() < deadline {
            match self.rx.try_recv() {
                Ok(Msg::Out(stream, bytes)) => {
                    let elapsed = self.started.elapsed();
                    let lines = match stream {
                        Stream::Stdout => asm_out.push(&bytes, elapsed),
                        Stream::Stderr => asm_err.push(&bytes, elapsed),
                    };
                    self.publish(lines);
                }
                Ok(Msg::Eof) => *eofs = eofs.saturating_add(1),
                Ok(Msg::Write(bytes)) => {
                    let _ = self.process.write_stdin(&bytes);
                }
                Ok(Msg::Kill) => {
                    let _ = self.process.kill_tree();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => thread::sleep(Duration::from_millis(5)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
            }
        }
    }

    fn finish(&self, asm_out: &mut Assembler, asm_err: &mut Assembler, code: i32) {
        let elapsed = self.started.elapsed();
        let mut tail = Output::default();
        let mut send_exit = false;
        {
            let mut guard = lock(&self.shared.0);
            let mut partials = Vec::with_capacity(2);
            if let Some(line) = asm_out.flush_partial(elapsed) {
                partials.push(line);
            }
            if let Some(line) = asm_err.flush_partial(elapsed) {
                partials.push(line);
            }
            append_lines(&mut guard, partials, self.max_capture_bytes);
            guard.exit = Some(ExitInfo {
                code,
                duration: elapsed,
            });
            if guard.backgrounded && guard.waiters == 0 && !guard.event_sent {
                guard.event_sent = true;
                tail = peek_unread(&guard);
                send_exit = true;
            }
        }
        self.shared.1.notify_all();
        if send_exit {
            let _ = self.events.send(Event::Exited {
                job_id: self.id,
                exit_code: code,
                duration: elapsed,
                tail,
            });
        }
    }
}

/// Answer ConPTY cursor-position requests so the shell does not stall.
///
/// Windows PowerShell writes `ESC [ 6 n` and waits for `ESC [ row ; col R`
/// before it runs a command attached to a pseudoconsole.
fn reply_cursor_queries(process: &mut Process, carry: &mut Vec<u8>, chunk: &[u8]) {
    const ASK: &[u8] = b"\x1b[6n";
    carry.extend_from_slice(chunk);
    while let Some(pos) = carry.windows(ASK.len()).position(|window| window == ASK) {
        let _ = process.write_stdin(b"\x1b[1;1R");
        carry.drain(..=pos + ASK.len() - 1);
    }
    if carry.len() > 8 {
        let drop_n = carry.len() - 8;
        carry.drain(..drop_n);
    }
}

fn spawn_reader(stream: Stream, mut reader: Box<dyn Read + Send>, tx: std::sync::mpsc::Sender<Msg>) {
    let _ = thread::Builder::new().name("mc-exec-read".into()).spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if tx.send(Msg::Out(stream, buf[..n].to_vec())).is_err() {
                        break;
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let _ = tx.send(Msg::Eof);
    });
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

pub fn clamp_wait(wait: Option<Duration>) -> Duration {
    match wait {
        None => DEFAULT_WAIT,
        Some(wait) if wait > MAX_WAIT => MAX_WAIT,
        Some(wait) => wait,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_defaults_and_caps() {
        assert_eq!(clamp_wait(None), DEFAULT_WAIT);
        assert_eq!(clamp_wait(Some(Duration::from_secs(3))), Duration::from_secs(3));
        assert_eq!(clamp_wait(Some(Duration::from_secs(1_000))), MAX_WAIT);
        assert_eq!(Duration::from_secs(0), clamp_wait(Some(Duration::ZERO)));
    }

    fn shared_with(lines: &[&[u8]], cursor: usize) -> Shared {
        let lines: std::collections::VecDeque<OutputLine> = lines
            .iter()
            .map(|bytes| OutputLine {
                at_ms: 0,
                stream: Stream::Stdout,
                bytes: bytes.to_vec(),
                partial: false,
            })
            .collect();
        let captured_bytes = lines.iter().map(|line| line.bytes.len()).sum();
        Shared {
            lines,
            cursor,
            captured_bytes,
            exit: None,
            backgrounded: false,
            waiters: 0,
            event_sent: false,
        }
    }

    fn bytes_of(guard: &Shared) -> Vec<&[u8]> {
        guard.lines.iter().map(|line| line.bytes.as_slice()).collect()
    }

    #[test]
    fn capture_cap_keeps_the_tail() {
        let mut guard = shared_with(&[b"aaaa\n", b"bbbb\n", b"cccc\n"], 0);
        trim_capture(&mut guard, 10);
        assert_eq!(bytes_of(&guard), vec![b"bbbb\n".as_slice(), b"cccc\n".as_slice()]);
        assert_eq!(guard.captured_bytes, 10);
        assert_eq!(guard.cursor, 0);
    }

    #[test]
    fn capture_cap_at_or_below_leaves_capture_untouched() {
        let mut guard = shared_with(&[b"aaaa\n", b"bbbb\n"], 2);
        trim_capture(&mut guard, 10);
        assert_eq!(bytes_of(&guard), vec![b"aaaa\n".as_slice(), b"bbbb\n".as_slice()]);
        assert_eq!(guard.captured_bytes, 10);
        assert_eq!(guard.cursor, 2);
    }

    #[test]
    fn capture_cap_moves_the_unread_cursor_back() {
        let mut guard = shared_with(&[b"aaaa\n", b"bbbb\n", b"cccc\n", b"dddd\n"], 3);
        trim_capture(&mut guard, 10);
        assert_eq!(bytes_of(&guard), vec![b"cccc\n".as_slice(), b"dddd\n".as_slice()]);
        assert_eq!(guard.cursor, 1);
        assert_eq!(take_unread(&mut guard).text(), "dddd\n");
    }

    #[test]
    fn capture_cap_saturates_cursor_when_read_lines_are_evicted() {
        let mut guard = shared_with(&[b"aaaa\n", b"bbbb\n", b"cccc\n"], 1);
        trim_capture(&mut guard, 5);
        assert_eq!(bytes_of(&guard), vec![b"cccc\n".as_slice()]);
        assert_eq!(guard.captured_bytes, 5);
        assert_eq!(guard.cursor, 0);
        assert_eq!(take_unread(&mut guard).text(), "cccc\n");
    }

    #[test]
    fn append_lines_enforces_cap_on_new_output() {
        let mut guard = shared_with(&[], 0);
        append_lines(
            &mut guard,
            [b"1111\n", b"2222\n", b"3333\n"].map(|bytes| OutputLine {
                at_ms: 1,
                stream: Stream::Stderr,
                bytes: bytes.to_vec(),
                partial: false,
            }),
            5,
        );
        assert_eq!(bytes_of(&guard), vec![b"3333\n".as_slice()]);
        assert_eq!(guard.captured_bytes, 5);
        assert_eq!(guard.lines[0].stream, Stream::Stderr);
    }

    #[test]
    fn oversized_line_is_dropped_rather_than_exceeding_cap() {
        let mut guard = shared_with(&[], 0);
        append_lines(
            &mut guard,
            [OutputLine {
                at_ms: 0,
                stream: Stream::Stdout,
                bytes: vec![b'x'; 20],
                partial: true,
            }],
            8,
        );
        assert!(guard.lines.is_empty());
        assert_eq!(guard.captured_bytes, 0);
    }
}
