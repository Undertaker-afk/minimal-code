//! Spawn one fresh process with a scrubbed environment and a private stdin.
//!
//! Pipe mode never inherits the parent's stdin (PLAN §18.2). The write end stays
//! open so [`crate::Session::r#continue`] can feed it, and is closed when the
//! job ends. A PTY is optional (`tty`): ConPTY on Windows, a POSIX pty elsewhere.
//!
//! The process tree is killed on drop. Windows assigns the process to a job
//! object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` before it runs. Unix puts
//! it in its own process group (`process-wrap`) and signals the group.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};

#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;

const CTRL_C_GRACE: Duration = Duration::from_millis(300);

pub struct Readers {
    pub stdout: Option<Box<dyn Read + Send>>,
    pub stderr: Option<Box<dyn Read + Send>>,
}

enum Stdin {
    Pipe(std::process::ChildStdin),
    Pty(Box<dyn Write + Send>),
    Sandbox(Box<dyn Write + Send>),
}

enum Kind {
    #[cfg(unix)]
    Pipe(Box<dyn process_wrap::std::ChildWrapper>),
    #[cfg(windows)]
    Pipe(std::process::Child),
    Pty(Box<dyn portable_pty::Child + Send + Sync>),
    /// A command inside the OS sandbox. The sandbox owns its process tree and kills it on `kill`.
    Sandbox(Box<dyn mc_sandbox::SandboxChild>),
}

pub struct Process {
    pid: u32,
    kind: Kind,
    stdin: Option<Stdin>,
    /// Kept alive so the PTY master is not closed while the child runs.
    _master: Option<Box<dyn MasterPty + Send>>,
    #[cfg(windows)]
    job: Option<win32job::Job>,
    exited: Option<i32>,
    /// Helper script of a sandboxed command, deleted when the process is dropped.
    script: Option<PathBuf>,
}

pub struct SpawnArgs<'a> {
    pub program: &'a Path,
    pub args: &'a [OsString],
    pub cwd: &'a Path,
    pub env: &'a [(OsString, OsString)],
    pub tty: bool,
}

impl Process {
    pub fn spawn(args: SpawnArgs<'_>) -> io::Result<(Self, Readers)> {
        if args.tty { spawn_pty(args) } else { spawn_pipe(args) }
    }

    pub fn write_stdin(&mut self, bytes: &[u8]) -> io::Result<()> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Ok(());
        };
        let result = match stdin {
            Stdin::Pipe(pipe) => pipe.write_all(bytes).and_then(|()| pipe.flush()),
            Stdin::Pty(pipe) | Stdin::Sandbox(pipe) => pipe.write_all(bytes).and_then(|()| pipe.flush()),
        };
        match result {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::BrokenPipe => Ok(()),
            Err(err) => Err(err),
        }
    }

    /// Ctrl-C (console break / SIGINT / `0x03`), then kill the tree if it is still alive.
    ///
    /// A `try_wait` error is treated as "still running" so a status glitch cannot
    /// skip the kill.
    pub fn kill_tree(&mut self) -> io::Result<()> {
        let result = self.kill_tree_inner();
        // The leader can exit on Ctrl-C while background members of its process
        // group (which ignore SIGINT in non-interactive shells) keep running:
        // always finish the whole group on Unix. ESRCH on an empty group is harmless.
        #[cfg(unix)]
        interrupt_group(self.pid, libc::SIGKILL);
        result
    }

    fn kill_tree_inner(&mut self) -> io::Result<()> {
        if self.exited_now() {
            return Ok(());
        }
        if matches!(self.kind, Kind::Sandbox(_)) {
            // The sandbox has no console to send Ctrl-C to; it kills the whole tree.
            self.hard_kill();
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                if self.exited_now() {
                    return Ok(());
                }
                thread::sleep(Duration::from_millis(20));
            }
            return Ok(());
        }
        self.interrupt();
        let grace = Instant::now() + CTRL_C_GRACE;
        while Instant::now() < grace {
            if self.exited_now() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(20));
        }
        self.hard_kill();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if self.exited_now() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    fn exited_now(&mut self) -> bool {
        self.try_exit().ok().flatten().is_some()
    }

    pub fn try_exit(&mut self) -> io::Result<Option<i32>> {
        if let Some(code) = self.exited {
            return Ok(Some(code));
        }
        let code = match &mut self.kind {
            #[cfg(unix)]
            Kind::Pipe(child) => child.try_wait()?.map(exit_code),
            #[cfg(windows)]
            Kind::Pipe(child) => child.try_wait()?.map(exit_code),
            Kind::Pty(child) => child.try_wait()?.map(|status| status.exit_code() as i32),
            Kind::Sandbox(child) => child.try_wait()?,
        };
        if code.is_some() {
            self.exited = code;
            self.stdin.take();
        }
        Ok(code)
    }

    fn interrupt(&mut self) {
        match &mut self.kind {
            #[cfg(unix)]
            Kind::Pipe(child) => {
                let _ = child.signal(libc::SIGINT);
            }
            #[cfg(windows)]
            Kind::Pipe(_) => {
                interrupt_console(self.pid);
            }
            Kind::Sandbox(_) => {}
            Kind::Pty(_) => {
                if let Some(Stdin::Pty(writer)) = self.stdin.as_mut() {
                    let _ = writer.write_all(&[0x03]);
                    let _ = writer.flush();
                }
                #[cfg(unix)]
                interrupt_group(self.pid, libc::SIGINT);
            }
        }
    }

    fn hard_kill(&mut self) {
        #[cfg(windows)]
        if let Some(job) = &self.job {
            terminate_job(job);
        }
        match &mut self.kind {
            #[cfg(unix)]
            Kind::Pipe(child) => {
                // The child leads its own process group: kill the whole group so
                // backgrounded grandchildren (`cmd &`) die with it.
                interrupt_group(self.pid, libc::SIGKILL);
                let _ = child.start_kill();
            }
            #[cfg(windows)]
            Kind::Pipe(child) => {
                let _ = child.kill();
            }
            Kind::Pty(child) => {
                #[cfg(unix)]
                interrupt_group(self.pid, libc::SIGKILL);
                let _ = child.kill();
            }
            Kind::Sandbox(child) => {
                let _ = child.kill();
            }
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.kill_tree();
        if let Some(script) = self.script.take() {
            let _ = std::fs::remove_file(script);
        }
    }
}

/// Start `program` inside the OS sandbox. Pipes only: the sandbox has no portable PTY.
pub fn spawn_sandboxed(
    backend: &dyn mc_sandbox::SandboxBackend,
    request: mc_sandbox::LaunchRequest<'_>,
    script: Option<PathBuf>,
) -> Result<(Process, Readers), crate::Error> {
    let mut child = match backend.spawn(request) {
        Ok(child) => child,
        Err(err) => {
            if let Some(script) = script {
                let _ = std::fs::remove_file(script);
            }
            return Err(err.into());
        }
    };
    let readers = Readers {
        stdout: child.take_stdout(),
        stderr: child.take_stderr(),
    };
    let stdin = child.take_stdin().map(Stdin::Sandbox);
    let pid = child.id();
    Ok((
        Process {
            pid,
            kind: Kind::Sandbox(child),
            stdin,
            _master: None,
            #[cfg(windows)]
            job: None,
            exited: None,
            script,
        },
        readers,
    ))
}

fn spawn_pipe(args: SpawnArgs<'_>) -> io::Result<(Process, Readers)> {
    let mut command = Command::new(args.program);
    command
        .args(args.args)
        .current_dir(args.cwd)
        .env_clear()
        .envs(args.env.iter().map(|(k, v)| (k.as_os_str(), v.as_os_str())))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        spawn_pipe_windows(command)
    }
    #[cfg(unix)]
    {
        spawn_pipe_unix(command)
    }
}

#[cfg(windows)]
fn spawn_pipe_windows(mut command: Command) -> io::Result<(Process, Readers)> {
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_SUSPENDED};

    // Suspended so the job owns the process before it can create children.
    // CREATE_NEW_PROCESS_GROUP lets a later Ctrl+Break target this tree.
    // No CREATE_NO_WINDOW: that detaches the console, and Ctrl+Break cannot land.
    command.creation_flags((CREATE_SUSPENDED | CREATE_NEW_PROCESS_GROUP).0);
    let mut child = command.spawn()?;
    let pid = child.id();
    let job = match assign_kill_on_close(child.as_raw_handle() as isize) {
        Ok(job) => job,
        Err(err) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err);
        }
    };
    if let Err(err) = resume_process(pid) {
        terminate_job(&job);
        let _ = child.kill();
        let _ = child.wait();
        return Err(err);
    }
    let readers = Readers {
        stdout: child.stdout.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
        stderr: child.stderr.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
    };
    let stdin = child.stdin.take().map(Stdin::Pipe);
    Ok((
        Process {
            pid,
            kind: Kind::Pipe(child),
            stdin,
            _master: None,
            job: Some(job),
            exited: None,
            script: None,
        },
        readers,
    ))
}

#[cfg(unix)]
fn spawn_pipe_unix(command: Command) -> io::Result<(Process, Readers)> {
    use process_wrap::std::{CommandWrap, ProcessGroup};

    let mut wrap = CommandWrap::from(command);
    wrap.wrap(ProcessGroup::leader());
    let mut child = wrap.spawn()?;
    let pid = child.id();
    let readers = Readers {
        stdout: child.stdout().take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
        stderr: child.stderr().take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
    };
    let stdin = child.stdin().take().map(Stdin::Pipe);
    Ok((
        Process {
            pid,
            kind: Kind::Pipe(child),
            stdin,
            _master: None,
            exited: None,
            script: None,
        },
        readers,
    ))
}

fn spawn_pty(args: SpawnArgs<'_>) -> io::Result<(Process, Readers)> {
    let system = native_pty_system();
    let pair = system
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|err| io::Error::other(err.to_string()))?;

    let mut cmd = CommandBuilder::new(OsStr::new(args.program));
    for arg in args.args {
        cmd.arg(arg);
    }
    cmd.env_clear();
    for pair in args.env {
        cmd.env(&pair.0, &pair.1);
    }
    cmd.cwd(args.cwd);

    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|err| io::Error::other(err.to_string()))?;
    drop(pair.slave);

    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|err| io::Error::other(err.to_string()))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|err| io::Error::other(err.to_string()))?;

    let pid = child.process_id().unwrap_or(0);
    #[cfg(windows)]
    let job = assign_pty_job(&mut child)?;

    let readers = Readers {
        stdout: Some(reader),
        stderr: None,
    };
    Ok((
        Process {
            pid,
            kind: Kind::Pty(child),
            stdin: Some(Stdin::Pty(writer)),
            _master: Some(pair.master),
            #[cfg(windows)]
            job,
            exited: None,
            script: None,
        },
        readers,
    ))
}

fn exit_code(status: std::process::ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    #[cfg(unix)]
    if let Some(signal) = status.signal() {
        return 128 + signal;
    }
    1
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn interrupt_group(pid: u32, signal: i32) {
    if pid == 0 {
        return;
    }
    unsafe {
        libc::killpg(pid as i32, signal);
    }
}

#[cfg(windows)]
fn assign_pty_job(child: &mut Box<dyn portable_pty::Child + Send + Sync>) -> io::Result<Option<win32job::Job>> {
    let Some(handle) = child.as_raw_handle() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(io::Error::other("pty child has no process handle"));
    };
    match assign_kill_on_close(handle as isize) {
        Ok(job) => Ok(Some(job)),
        Err(err) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(err)
        }
    }
}

#[cfg(windows)]
fn assign_kill_on_close(process: isize) -> io::Result<win32job::Job> {
    let job = win32job::Job::create()?;
    let mut info = win32job::ExtendedLimitInfo::new();
    info.limit_kill_on_job_close();
    job.set_extended_limit_info(&info)?;
    job.assign_process(process)?;
    Ok(job)
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn terminate_job(job: &win32job::Job) {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::JobObjects::TerminateJobObject;
    unsafe {
        let _ = TerminateJobObject(HANDLE(job.handle() as *mut _), 1);
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn interrupt_console(pid: u32) {
    if pid == 0 {
        return;
    }
    use windows::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, GenerateConsoleCtrlEvent};
    unsafe {
        // Ctrl+C is only delivered to the caller's process group. Ctrl+Break
        // reaches the group created with CREATE_NEW_PROCESS_GROUP.
        let _ = GenerateConsoleCtrlEvent(CTRL_C_EVENT, pid);
        let _ = GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid);
    }
}

/// Resume the primary thread of a process created with `CREATE_SUSPENDED`.
#[cfg(windows)]
#[allow(unsafe_code)]
fn resume_process(pid: u32) -> io::Result<()> {
    use windows::Win32::Foundation::ERROR_NO_MORE_FILES;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};
    use windows::core::HRESULT;

    let snapshot = CloseOnDrop(
        unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }.map_err(|err| io::Error::other(err.to_string()))?,
    );
    let mut entry = THREADENTRY32 {
        dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
        ..THREADENTRY32::default()
    };
    unsafe { Thread32First(snapshot.0, &mut entry) }.map_err(|err| io::Error::other(err.to_string()))?;

    let mut resumed = false;
    loop {
        if entry.th32OwnerProcessID == pid {
            let thread = CloseOnDrop(
                unsafe { OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID) }
                    .map_err(|err| io::Error::other(err.to_string()))?,
            );
            let previous = unsafe { ResumeThread(thread.0) };
            if previous == u32::MAX {
                return Err(io::Error::last_os_error());
            }
            // A count of one means this undid the last suspension and the thread now runs.
            if previous == 1 {
                resumed = true;
            }
        }
        match unsafe { Thread32Next(snapshot.0, &mut entry) } {
            Ok(()) => {}
            Err(err) if err.code() == HRESULT::from_win32(ERROR_NO_MORE_FILES.0) => break,
            Err(err) => return Err(io::Error::other(err.to_string())),
        }
    }
    if resumed {
        Ok(())
    } else {
        Err(io::Error::other(
            "no suspended thread belonging to the child was resumed",
        ))
    }
}

#[cfg(windows)]
struct CloseOnDrop(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
#[allow(unsafe_code)]
impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
