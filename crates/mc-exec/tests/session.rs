//! Exec-session behaviour that has to run a real shell.
//!
//! Commands are PowerShell on Windows and `sh` elsewhere. Each test uses its
//! own temp directory and its own [`Session`], so the suite can run in parallel.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mc_exec::{Config, Event, JobId, MAX_LIVE_JOBS, Outcome, Session, Stream};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("mc-exec-{}-{}-{n}", std::process::id(), nanos));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sh(windows: &str, unix: &str) -> String {
    if cfg!(windows) {
        windows.to_string()
    } else {
        unix.to_string()
    }
}

fn finished(outcome: Outcome) -> (i32, String, String) {
    match outcome {
        Outcome::Finished { exit_code, output, .. } => (
            exit_code,
            String::from_utf8_lossy(&output.stdout_bytes()).into_owned(),
            String::from_utf8_lossy(&output.stderr_bytes()).into_owned(),
        ),
        Outcome::Running { job_id, output_so_far } => panic!("still running as {job_id}: {}", output_so_far.text()),
    }
}

fn expect_running(outcome: Outcome) -> JobId {
    match outcome {
        Outcome::Running { job_id, .. } => job_id,
        Outcome::Finished { exit_code, output, .. } => panic!("finished early ({exit_code}): {}", output.text()),
    }
}

#[test]
fn echo_and_exit_zero() {
    let dir = TempDir::new();
    let session = Session::new().expect("shell");
    let outcome = session
        .start(
            &sh("Write-Output 'hello-mc-exec'", "echo hello-mc-exec"),
            dir.path(),
            false,
            Some(Duration::from_secs(30)),
            None,
        )
        .expect("start");
    let (code, stdout, stderr) = finished(outcome);
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(stdout.contains("hello-mc-exec"), "{stdout}");
    assert!(
        !stderr.contains("CLIXML") && !stderr.contains("Preparing modules"),
        "stderr leaked progress noise: {stderr}"
    );
}

#[test]
fn exit_codes_propagate() {
    let dir = TempDir::new();
    let session = Session::new().expect("shell");
    let (code, _, stderr) = finished(
        session
            .start(
                &sh("exit 7", "exit 7"),
                dir.path(),
                false,
                Some(Duration::from_secs(30)),
                None,
            )
            .expect("start"),
    );
    assert_eq!(code, 7, "{stderr}");

    if cfg!(windows) {
        let (code, stdout, stderr) = finished(
            session
                .start("cmd /c exit 4", dir.path(), false, Some(Duration::from_secs(30)), None)
                .expect("cmd"),
        );
        assert_eq!(code, 4, "stdout={stdout} stderr={stderr}");
    }
}

#[test]
fn yield_then_finish_after_the_window() {
    let dir = TempDir::new();
    let session = Session::new().expect("shell");
    let outcome = session
        .start(
            &sh(
                "Write-Output 'before-sleep'; Start-Sleep -Seconds 2; Write-Output 'after-sleep'",
                "echo before-sleep; sleep 2; echo after-sleep",
            ),
            dir.path(),
            false,
            Some(Duration::from_millis(400)),
            None,
        )
        .expect("start");
    let job_id = expect_running(outcome);
    let (code, stdout, stderr) = finished(
        session
            .r#continue(job_id, b"", Some(Duration::from_secs(30)))
            .expect("continue"),
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("after-sleep"), "{stdout}");
}

#[test]
fn kill_reaps_a_child_tree() {
    let dir = TempDir::new();
    let session = Session::new().expect("shell");
    let pid_path = dir.path().join("grandchild.pid");
    let script = if cfg!(windows) {
        let shell = session.shell().path.display().to_string().replace('\'', "''");
        let pid_file = pid_path.display().to_string().replace('\'', "''");
        format!(
            "$p = New-Object System.Diagnostics.ProcessStartInfo\n\
             $p.FileName = '{shell}'\n\
             $p.Arguments = '-NoProfile -NonInteractive -Command \"Start-Sleep -Seconds 180\"'\n\
             $p.UseShellExecute = $false\n\
             $child = [System.Diagnostics.Process]::Start($p)\n\
             Set-Content -LiteralPath '{pid_file}' -Value $child.Id\n\
             Start-Sleep -Seconds 180\n"
        )
    } else {
        let pid_file = pid_path.display().to_string().replace('\'', "'\\''");
        format!("sleep 180 & echo $! > '{pid_file}'; wait")
    };

    let job_id = expect_running(
        session
            .start(&script, dir.path(), false, Some(Duration::ZERO), None)
            .expect("start"),
    );

    let pid = wait_for_pid(&pid_path, &session);
    let outcome = session.kill(job_id).expect("kill");
    let _ = finished(outcome);

    let shell = session.shell().path.clone();
    let deadline = Instant::now() + Duration::from_secs(8);
    while pid_alive(&shell, pid) {
        if Instant::now() > deadline {
            panic!("grandchild {pid} still alive after kill");
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn wait_for_pid(path: &Path, session: &Session) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && let Ok(pid) = text.trim().parse::<u32>()
            && pid > 0
        {
            return pid;
        }
        if Instant::now() > deadline {
            let mut extra = String::new();
            while let Some(event) = session.try_event() {
                extra.push_str(&format!("{event:?}\n"));
            }
            panic!("pid file not written at {}: {extra}", path.display());
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn pid_alive(shell: &Path, pid: u32) -> bool {
    if cfg!(windows) {
        let script = format!("if (Get-Process -Id {pid} -ErrorAction SilentlyContinue) {{ exit 0 }} else {{ exit 1 }}");
        Command::new(shell)
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    } else {
        let _ = shell;
        // `kill -0` also succeeds for zombies; a reaped or zombie process counts as dead.
        let out = Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output();
        match out {
            Ok(out) => {
                let stat = String::from_utf8_lossy(&out.stdout);
                let stat = stat.trim();
                !stat.is_empty() && !stat.starts_with('Z')
            }
            Err(_) => false,
        }
    }
}

#[test]
fn environment_is_scrubbed() {
    let dir = TempDir::new();
    let session = Session::with_config(Config {
        extra_env: vec![("MC_EXEC_EXTRA".into(), "from-caller".into())],
        ..Config::default()
    })
    .expect("shell");
    let script = sh(
        "Write-Output \"NO_COLOR=$env:NO_COLOR\"\n\
         Write-Output \"CI=$env:CI\"\n\
         Write-Output \"TERM=$env:TERM\"\n\
         Write-Output \"GIT_PAGER=$env:GIT_PAGER\"\n\
         Write-Output \"PAGER=$env:PAGER\"\n\
         Write-Output \"GIT_EDITOR=$env:GIT_EDITOR\"\n\
         Write-Output \"GIT_TERMINAL_PROMPT=$env:GIT_TERMINAL_PROMPT\"\n\
         Write-Output \"PYTHONUNBUFFERED=$env:PYTHONUNBUFFERED\"\n\
         Write-Output \"CARGO_TERM_COLOR=$env:CARGO_TERM_COLOR\"\n\
         Write-Output \"MC_EXEC_EXTRA=$env:MC_EXEC_EXTRA\"\n\
         Write-Output \"HAS_PATH=$([bool]$env:PATH)\"\n\
         Write-Output \"HAS_USERNAME=$([bool]$env:USERNAME)\"\n\
         Write-Output \"HAS_APPDATA=$([bool]$env:APPDATA)\"",
        "echo NO_COLOR=$NO_COLOR; echo CI=$CI; echo TERM=$TERM; \
         echo GIT_PAGER=$GIT_PAGER; echo PAGER=$PAGER; echo GIT_EDITOR=$GIT_EDITOR; \
         echo GIT_TERMINAL_PROMPT=$GIT_TERMINAL_PROMPT; \
         echo PYTHONUNBUFFERED=$PYTHONUNBUFFERED; echo CARGO_TERM_COLOR=$CARGO_TERM_COLOR; \
         echo MC_EXEC_EXTRA=$MC_EXEC_EXTRA; \
         if [ -n \"$PATH\" ]; then echo HAS_PATH=True; else echo HAS_PATH=False; fi; \
         if [ -n \"$USER\" ]; then echo HAS_USER=True; else echo HAS_USER=False; fi",
    );
    let (code, stdout, stderr) = finished(
        session
            .start(&script, dir.path(), false, Some(Duration::from_secs(30)), None)
            .expect("start"),
    );
    assert_eq!(code, 0, "stdout={stdout} stderr={stderr}");
    for (key, value) in [
        ("NO_COLOR", "1"),
        ("CI", "1"),
        ("TERM", "dumb"),
        ("GIT_PAGER", "cat"),
        ("PAGER", "cat"),
        ("GIT_EDITOR", "true"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("PYTHONUNBUFFERED", "1"),
        ("CARGO_TERM_COLOR", "never"),
        ("MC_EXEC_EXTRA", "from-caller"),
        ("HAS_PATH", "True"),
    ] {
        assert!(
            stdout.lines().any(|line| line.trim() == format!("{key}={value}")),
            "missing {key}={value} in:\n{stdout}"
        );
    }
    if cfg!(windows) {
        assert!(
            stdout.lines().any(|line| line.trim() == "HAS_USERNAME=False"),
            "{stdout}"
        );
        assert!(
            stdout.lines().any(|line| line.trim() == "HAS_APPDATA=False"),
            "{stdout}"
        );
    } else {
        assert!(stdout.lines().any(|line| line.trim() == "HAS_USER=False"), "{stdout}");
    }
}

#[test]
fn stdin_continuation() {
    let dir = TempDir::new();
    let session = Session::new().expect("shell");
    let job_id = expect_running(
        session
            .start(
                &sh(
                    "$line = [Console]::In.ReadLine(); Write-Output \"got:$line\"",
                    "read line; echo \"got:$line\"",
                ),
                dir.path(),
                false,
                Some(Duration::from_millis(500)),
                None,
            )
            .expect("start"),
    );
    let (code, stdout, stderr) = finished(
        session
            .r#continue(job_id, b"hello\n", Some(Duration::from_secs(30)))
            .expect("continue"),
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("got:hello"), "{stdout}");
}

#[test]
fn notify_and_background_exit() {
    let dir = TempDir::new();
    let session = Session::new().expect("shell");
    let job_id = expect_running(
        session
            .start(
                &sh(
                    "Write-Output 'ready'; Start-Sleep -Seconds 1; exit 3",
                    "echo ready; sleep 1; exit 3",
                ),
                dir.path(),
                false,
                Some(Duration::ZERO),
                Some("ready"),
            )
            .expect("start"),
    );

    let mut saw_notify = false;
    let mut exit_code = None;
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && (!saw_notify || exit_code.is_none()) {
        match session.recv_event(Duration::from_secs(2)) {
            Some(Event::Notify { job_id: id, line }) => {
                assert_eq!(id, job_id);
                let text = String::from_utf8_lossy(&line.bytes);
                if text.contains("ready") {
                    saw_notify = true;
                }
            }
            Some(Event::Exited {
                job_id: id,
                exit_code: code,
                ..
            }) => {
                assert_eq!(id, job_id);
                exit_code = Some(code);
            }
            None => {}
        }
    }
    assert!(saw_notify, "notify pattern did not fire");
    assert_eq!(exit_code, Some(3));
}

#[test]
fn too_many_jobs_and_unknown_job() {
    assert_eq!(Config::default().max_live_jobs, MAX_LIVE_JOBS);
    let dir = TempDir::new();
    let session = Session::with_config(Config {
        max_live_jobs: 2,
        ..Config::default()
    })
    .expect("shell");
    let sleep = sh("Start-Sleep -Seconds 60", "sleep 60");
    let first = expect_running(
        session
            .start(&sleep, dir.path(), false, Some(Duration::ZERO), None)
            .expect("first"),
    );
    let _second = expect_running(
        session
            .start(&sleep, dir.path(), false, Some(Duration::ZERO), None)
            .expect("second"),
    );
    let err = session
        .start(&sleep, dir.path(), false, Some(Duration::ZERO), None)
        .expect_err("cap");
    assert!(matches!(err, mc_exec::Error::TooManyJobs { live: 2, max: 2 }));

    let err = session
        .r#continue(JobId(999), b"", Some(Duration::ZERO))
        .expect_err("unknown");
    assert!(matches!(err, mc_exec::Error::UnknownJob(JobId(999))));

    session.kill(first).expect("kill first");
}

#[test]
fn rejects_empty_command_bad_cwd_and_bad_notify() {
    let dir = TempDir::new();
    let session = Session::new().expect("shell");
    assert!(matches!(
        session.start("", dir.path(), false, Some(Duration::ZERO), None),
        Err(mc_exec::Error::EmptyCommand)
    ));
    assert!(matches!(
        session.start("echo hi", dir.path().join("missing"), false, None, None),
        Err(mc_exec::Error::BadCwd(_))
    ));
    assert!(matches!(
        session.start("echo hi", dir.path(), false, None, Some("(")),
        Err(mc_exec::Error::BadNotify { .. })
    ));
}

#[test]
fn command_runs_in_the_given_cwd() {
    let dir = TempDir::new();
    fs::write(dir.path().join("marker.txt"), b"marker-mc-exec").unwrap();
    let session = Session::new().expect("shell");
    let (code, stdout, stderr) = finished(
        session
            .start(
                &sh("Get-Content -LiteralPath 'marker.txt'", "cat marker.txt"),
                dir.path(),
                false,
                Some(Duration::from_secs(30)),
                None,
            )
            .expect("start"),
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("marker-mc-exec"), "{stdout}");
}

#[test]
fn pty_echo_contains_the_line() {
    let dir = TempDir::new();
    let session = Session::new().expect("shell");
    let (code, stdout, stderr) = finished(
        session
            .start(
                &sh("Write-Output 'pty-hello'", "echo pty-hello"),
                dir.path(),
                true,
                Some(Duration::from_secs(30)),
                None,
            )
            .expect("pty"),
    );
    assert_eq!(code, 0, "stdout={stdout} stderr={stderr}");
    assert!(stdout.contains("pty-hello"), "{stdout}");
}

#[test]
fn stdout_and_stderr_stay_separate() {
    let dir = TempDir::new();
    let session = Session::new().expect("shell");
    let outcome = session
        .start(
            &sh(
                "Write-Output 'out-line'; [Console]::Error.WriteLine('err-line')",
                "echo out-line; echo err-line >&2",
            ),
            dir.path(),
            false,
            Some(Duration::from_secs(30)),
            None,
        )
        .expect("start");
    let Outcome::Finished { output, exit_code, .. } = outcome else {
        panic!("expected finished");
    };
    assert_eq!(exit_code, 0);
    let stdout = String::from_utf8_lossy(&output.stdout_bytes()).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr_bytes()).into_owned();
    assert!(stdout.contains("out-line"), "{stdout}");
    assert!(stderr.contains("err-line"), "{stderr}");
    assert!(output.lines.iter().any(|line| line.stream == Stream::Stderr));
}

#[test]
fn captured_output_is_capped_and_keeps_the_tail() {
    let dir = TempDir::new();
    let cap = 512;
    let session = Session::with_config(Config {
        max_capture_bytes: cap,
        ..Config::default()
    })
    .expect("shell");
    let script = sh(
        "1..400 | ForEach-Object { Write-Output \"line-$_\" }",
        "for i in $(seq 1 400); do echo line-$i; done",
    );
    let (code, stdout, stderr) = finished(
        session
            .start(&script, dir.path(), false, Some(Duration::from_secs(30)), None)
            .expect("start"),
    );
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(
        stdout.len() <= cap,
        "captured {} bytes, cap {cap}: {stdout}",
        stdout.len()
    );
    assert!(stdout.contains("line-400"), "tail lost: {stdout}");
    assert!(!stdout.contains("line-1\n"), "head should be evicted: {stdout}");
}

#[test]
fn dropping_the_session_kills_a_sleeper() {
    let dir = TempDir::new();
    let started = Instant::now();
    {
        let session = Session::new().expect("shell");
        let _job = expect_running(
            session
                .start(
                    &sh("Start-Sleep -Seconds 180", "sleep 180"),
                    dir.path(),
                    false,
                    Some(Duration::ZERO),
                    None,
                )
                .expect("start"),
        );
    }
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "drop took {:?}",
        started.elapsed()
    );
}
