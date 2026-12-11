//! The `ProcessRunner` port: running an external program to completion (arguments, folder, environment and stdin
//! in; exit code, stdout and stderr out), reading its stdout as it comes, or starting it for a conversation over its
//! pipes. [`SystemRunner`] spawns it; [`FakeRunner`] answers from a script and records each command (tests).

use std::ffi::{OsStr, OsString};
use std::fmt::Debug;
use std::io::{self, BufRead, BufReader, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{mpsc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A program to run: its name or path, arguments, working folder, extra environment and stdin bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cmd {
    /// The program, found on the path when it is a bare name.
    pub program: OsString,
    /// Its arguments.
    pub args: Vec<OsString>,
    /// The folder it runs in; none is this process's.
    pub cwd: Option<PathBuf>,
    /// Variables added to the environment it inherits.
    pub env: Vec<(OsString, OsString)>,
    /// Starts it with an empty environment, before `env` is added.
    pub env_clear: bool,
    /// Bytes written to its stdin; `None` gives it an empty stdin.
    pub stdin: Option<Vec<u8>>,
}

impl Cmd {
    /// The program, with no arguments.
    #[must_use]
    pub fn new(program: impl AsRef<OsStr>) -> Self {
        Self { program: program.as_ref().to_os_string(), ..Self::default() }
    }

    /// One more argument.
    #[must_use]
    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().to_os_string());
        self
    }

    /// More arguments.
    #[must_use]
    pub fn args<I: IntoIterator<Item = S>, S: AsRef<OsStr>>(mut self, args: I) -> Self {
        self.args.extend(args.into_iter().map(|a| a.as_ref().to_os_string()));
        self
    }

    /// The folder it runs in.
    #[must_use]
    pub fn current_dir(mut self, dir: impl AsRef<Path>) -> Self {
        self.cwd = Some(dir.as_ref().to_path_buf());
        self
    }

    /// One more environment variable.
    #[must_use]
    pub fn env(mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.env.push((key.as_ref().to_os_string(), value.as_ref().to_os_string()));
        self
    }

    /// Starts it with an empty environment; only the variables of `env` are set.
    #[must_use]
    pub fn clear_env(mut self) -> Self {
        self.env_clear = true;
        self
    }

    /// The bytes written to its stdin.
    #[must_use]
    pub fn stdin(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.stdin = Some(bytes.into());
        self
    }

    /// The program's name as text (messages, fakes).
    #[must_use]
    pub fn program_name(&self) -> String {
        self.program.to_string_lossy().into_owned()
    }

    /// The program and its arguments as text.
    #[must_use]
    pub fn argv(&self) -> Vec<String> {
        std::iter::once(&self.program).chain(&self.args).map(|a| a.to_string_lossy().into_owned()).collect()
    }
}

/// What a finished program left: its exit code (`None` when a signal ended it), stdout and stderr.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    /// The exit code.
    pub code: Option<i32>,
    /// Everything it wrote to stdout.
    pub stdout: Vec<u8>,
    /// Everything it wrote to stderr.
    pub stderr: Vec<u8>,
}

impl Output {
    /// A program that exited 0 with this stdout.
    #[must_use]
    pub fn ok(stdout: impl Into<Vec<u8>>) -> Self {
        Self { code: Some(0), stdout: stdout.into(), stderr: Vec::new() }
    }

    /// A program that exited with `code` and this stderr.
    #[must_use]
    pub fn failed(code: i32, stderr: impl Into<Vec<u8>>) -> Self {
        Self { code: Some(code), stdout: Vec::new(), stderr: stderr.into() }
    }

    /// Whether it exited 0.
    #[must_use]
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// What a program whose stdout was read as it came left: its exit code and stderr.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Finished {
    /// The exit code (`None` when a signal ended it).
    pub code: Option<i32>,
    /// Everything it wrote to stderr.
    pub stderr: Vec<u8>,
}

/// What a program whose stdout lines were handed on as they came left: its exit code, its stderr, and whether it
/// was stopped at its timeout.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Streamed {
    /// The exit code (`None` when a signal ended it, the timeout included).
    pub code: Option<i32>,
    /// Everything it wrote to stderr.
    pub stderr: Vec<u8>,
    /// Stopped at its timeout.
    pub timed_out: bool,
}

/// A started program to talk to: the ends of its pipes and the process itself.
pub struct Spawned {
    /// Its stdin; dropping it closes the program's input.
    pub stdin: Box<dyn Write + Send>,
    /// Its stdout.
    pub stdout: Box<dyn Read + Send>,
    /// Its stderr.
    pub stderr: Box<dyn Read + Send>,
    /// The process, to stop and wait for.
    pub process: Box<dyn Process>,
}

/// A running program.
pub trait Process: Debug + Send {
    /// Stops it.
    fn kill(&mut self) -> io::Result<()>;
    /// Waits for it to end: its exit code (`None` when a signal ended it).
    fn wait(&mut self) -> io::Result<Option<i32>>;
}

impl Process for Child {
    fn kill(&mut self) -> io::Result<()> {
        Child::kill(self)
    }

    fn wait(&mut self) -> io::Result<Option<i32>> {
        Child::wait(self).map(|status| status.code())
    }
}

/// The reader of a streamed stdout.
pub type StdoutReader<'a> = dyn FnMut(&mut dyn BufRead) -> io::Result<()> + 'a;

/// Runs programs.
pub trait ProcessRunner: Debug + Send + Sync {
    /// Runs `cmd` and waits for it.
    ///
    /// # Errors
    /// The program could not be started (not found, not executable) or its pipes failed.
    fn output(&self, cmd: &Cmd) -> io::Result<Output>;

    /// Runs `cmd`, handing its stdout to `read` as it comes (what `read` leaves unread is drained); an error from
    /// `read` stops the program and is returned. The provided method runs [`ProcessRunner::output`] and replays its
    /// stdout.
    ///
    /// # Errors
    /// As [`ProcessRunner::output`], or the error `read` returned.
    fn read(&self, cmd: &Cmd, read: &mut StdoutReader<'_>) -> io::Result<Finished> {
        let out = self.output(cmd)?;
        read(&mut Cursor::new(&out.stdout))?;
        Ok(Finished { code: out.code, stderr: out.stderr })
    }

    /// Runs `cmd`, handing each stdout line to `on_line` as it comes, and stops it at `timeout`. The provided method
    /// runs [`ProcessRunner::output`] and replays its stdout lines (no timeout).
    ///
    /// # Errors
    /// As [`ProcessRunner::output`].
    fn stream_lines(
        &self,
        cmd: &Cmd,
        timeout: Option<Duration>,
        on_line: &mut dyn FnMut(&str),
    ) -> io::Result<Streamed> {
        let _ = timeout;
        let out = self.output(cmd)?;
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            on_line(line);
        }
        Ok(Streamed { code: out.code, stderr: out.stderr, timed_out: false })
    }

    /// Starts `cmd` with every pipe open for a conversation; `cmd.stdin`, when set, is written first. The provided
    /// method runs [`ProcessRunner::output`]: the program has already ended, its stdout and stderr are the output's,
    /// what is written to its stdin is dropped.
    ///
    /// # Errors
    /// The program could not be started.
    fn spawn(&self, cmd: &Cmd) -> io::Result<Spawned> {
        let out = self.output(cmd)?;
        Ok(Spawned {
            stdin: Box::new(io::sink()),
            stdout: Box::new(Cursor::new(out.stdout)),
            stderr: Box::new(Cursor::new(out.stderr)),
            process: Box::new(Ended(out.code)),
        })
    }
}

/// Spawns programs on this machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemRunner;

/// The thread that writes a program's stdin bytes.
type StdinWriter = JoinHandle<io::Result<()>>;

/// The command with its folder, environment and piped stdout and stderr; stdin piped when `stdin` says so.
fn command(cmd: &Cmd, stdin: bool) -> std::process::Command {
    let mut c = std::process::Command::new(&cmd.program);
    if cmd.env_clear {
        c.env_clear();
    }
    c.args(&cmd.args).envs(cmd.env.iter().map(|(k, v)| (k, v)));
    if let Some(dir) = &cmd.cwd {
        c.current_dir(dir);
    }
    c.stdin(if stdin { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    c
}

/// Spawns `cmd`; its stdin bytes are written from a thread (a program that fills its stdout before reading all of its
/// stdin would otherwise block).
fn start(cmd: &Cmd) -> io::Result<(Child, Option<StdinWriter>)> {
    let mut child = command(cmd, cmd.stdin.is_some()).spawn()?;
    let writer = match (cmd.stdin.clone(), child.stdin.take()) {
        (Some(bytes), Some(mut pipe)) => Some(std::thread::spawn(move || pipe.write_all(&bytes))),
        _ => None,
    };
    Ok((child, writer))
}

fn join_writer(writer: Option<StdinWriter>) {
    if let Some(writer) = writer {
        // A program may end without reading all of its stdin; that is its answer, not a pipe failure.
        let _ = writer.join();
    }
}

impl ProcessRunner for SystemRunner {
    fn output(&self, cmd: &Cmd) -> io::Result<Output> {
        let (child, writer) = start(cmd)?;
        let out = child.wait_with_output()?;
        join_writer(writer);
        Ok(Output { code: out.status.code(), stdout: out.stdout, stderr: out.stderr })
    }

    fn read(&self, cmd: &Cmd, read: &mut StdoutReader<'_>) -> io::Result<Finished> {
        let (mut child, writer) = start(cmd)?;
        let stdout = child.stdout.take().ok_or_else(|| io::Error::other("no stdout"))?;
        let mut stderr = child.stderr.take().ok_or_else(|| io::Error::other("no stderr"))?;
        let errors = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stderr.read_to_end(&mut bytes);
            bytes
        });
        let mut stdout = BufReader::new(stdout);
        let result = read(&mut stdout);
        if result.is_err() {
            let _ = child.kill();
        } else {
            io::copy(&mut stdout, &mut io::sink())?;
        }
        drop(stdout);
        let status = child.wait()?;
        join_writer(writer);
        let stderr = errors.join().unwrap_or_default();
        result?;
        Ok(Finished { code: status.code(), stderr })
    }

    fn stream_lines(
        &self,
        cmd: &Cmd,
        timeout: Option<Duration>,
        on_line: &mut dyn FnMut(&str),
    ) -> io::Result<Streamed> {
        let (mut child, writer) = start(cmd)?;
        let stdout = child.stdout.take().ok_or_else(|| io::Error::other("no stdout"))?;
        let mut stderr = child.stderr.take().ok_or_else(|| io::Error::other("no stderr"))?;
        let errors = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stderr.read_to_end(&mut bytes);
            bytes
        });
        // Lines come over a channel so the wait for the next one can end at the deadline.
        let (tx, rx) = mpsc::channel::<String>();
        let lines = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let deadline = timeout.map(|t| Instant::now() + t);
        let mut timed_out = false;
        loop {
            let wait = deadline.map_or(Duration::from_secs(3600), |d| d.saturating_duration_since(Instant::now()));
            match rx.recv_timeout(wait) {
                Ok(line) => on_line(&line),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if deadline.is_some_and(|d| Instant::now() >= d) {
                        let _ = child.kill();
                        timed_out = true;
                        break;
                    }
                }
            }
        }
        let status = child.wait()?;
        let _ = lines.join();
        join_writer(writer);
        let stderr = errors.join().unwrap_or_default();
        Ok(Streamed { code: if timed_out { None } else { status.code() }, stderr, timed_out })
    }

    fn spawn(&self, cmd: &Cmd) -> io::Result<Spawned> {
        let mut child = command(cmd, true).spawn()?;
        let mut stdin = child.stdin.take().ok_or_else(|| io::Error::other("no stdin"))?;
        if let Some(bytes) = &cmd.stdin {
            stdin.write_all(bytes)?;
        }
        let stdout = child.stdout.take().ok_or_else(|| io::Error::other("no stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| io::Error::other("no stderr"))?;
        Ok(Spawned {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            stderr: Box::new(stderr),
            process: Box::new(child),
        })
    }
}

/// The script of a fake runner.
type Script = dyn Fn(&Cmd) -> io::Result<Output> + Send + Sync;

/// Answers each command from a script and keeps every command it was given, in order. A spawned program's stdout and
/// stderr are the script's; what is written to its stdin is dropped.
pub struct FakeRunner {
    script: Box<Script>,
    calls: Mutex<Vec<Cmd>>,
}

impl FakeRunner {
    /// A runner that answers with `script`.
    pub fn new(script: impl Fn(&Cmd) -> io::Result<Output> + Send + Sync + 'static) -> Self {
        Self { script: Box::new(script), calls: Mutex::new(Vec::new()) }
    }

    /// The commands run so far.
    #[must_use]
    pub fn calls(&self) -> Vec<Cmd> {
        self.calls.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    fn answer(&self, cmd: &Cmd) -> io::Result<Output> {
        self.calls.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(cmd.clone());
        (self.script)(cmd)
    }
}

impl Debug for FakeRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeRunner").field("calls", &self.calls()).finish_non_exhaustive()
    }
}

/// A fake program that has already ended with its code.
#[derive(Debug)]
struct Ended(Option<i32>);

impl Process for Ended {
    fn kill(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn wait(&mut self) -> io::Result<Option<i32>> {
        Ok(self.0)
    }
}

impl ProcessRunner for FakeRunner {
    fn output(&self, cmd: &Cmd) -> io::Result<Output> {
        self.answer(cmd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The contract every runner keeps, run against `r` with an `sh` that behaves like the real one.
    fn contract(r: &dyn ProcessRunner) {
        let echo = r.output(&Cmd::new("sh").args(["-c", "printf %s \"$X\"; cat"]).env("X", "a").stdin("b")).unwrap();
        assert_eq!((echo.code, echo.stdout.as_slice()), (Some(0), b"ab".as_slice()));
        let fail = r.output(&Cmd::new("sh").args(["-c", "echo no >&2; exit 3"])).unwrap();
        assert!(!fail.success());
        assert_eq!((fail.code, fail.stderr.as_slice()), (Some(3), b"no\n".as_slice()));
        let dir = r.output(&Cmd::new("sh").args(["-c", "pwd"]).current_dir("/")).unwrap();
        assert_eq!(dir.stdout, b"/\n");
        assert!(r.output(&Cmd::new("/nonexistent/no-such-program")).is_err());
        let mut lines = Vec::new();
        let done = r
            .read(&Cmd::new("sh").args(["-c", "printf 'a\\nb\\n'; echo e >&2; exit 2"]), &mut |out| {
                for line in out.lines() {
                    lines.push(line?);
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(lines, ["a", "b"]);
        assert_eq!(done, Finished { code: Some(2), stderr: b"e\n".to_vec() });
    }

    /// The line contract: stdout lines in order, the exit code, stderr.
    fn stream_contract(r: &dyn ProcessRunner) {
        let mut lines = Vec::new();
        let script = "printf 'a\\n\\nb\\n'; echo e >&2; exit 2";
        let done =
            r.stream_lines(&Cmd::new("sh").args(["-c", script]), None, &mut |l| lines.push(l.to_owned())).unwrap();
        assert_eq!(lines, ["a", "", "b"]);
        assert_eq!(done, Streamed { code: Some(2), stderr: b"e\n".to_vec(), timed_out: false });
    }

    #[test]
    fn both_runners_stream_lines() {
        stream_contract(&SystemRunner);
        stream_contract(&FakeRunner::new(|_| {
            Ok(Output { code: Some(2), stdout: b"a\n\nb\n".to_vec(), stderr: b"e\n".to_vec() })
        }));
    }

    #[test]
    fn the_system_runner_stops_a_stream_at_its_timeout() {
        let mut lines = Vec::new();
        let slow = Cmd::new("sh").args(["-c", "echo first; exec sleep 5"]);
        let done =
            SystemRunner.stream_lines(&slow, Some(Duration::from_millis(300)), &mut |l| lines.push(l.to_owned()));
        let done = done.unwrap();
        assert_eq!((done.timed_out, done.code, lines), (true, None, vec!["first".to_owned()]));
    }

    /// A runner that only answers `output`, as a test double often does.
    #[derive(Debug)]
    struct OutputOnly;

    impl ProcessRunner for OutputOnly {
        fn output(&self, _cmd: &Cmd) -> io::Result<Output> {
            Ok(Output { code: Some(4), stdout: b"out".to_vec(), stderr: b"err".to_vec() })
        }
    }

    #[test]
    fn the_provided_spawn_replays_the_output() {
        let mut spawned = OutputOnly.spawn(&Cmd::new("any")).unwrap();
        let (mut out, mut err) = (String::new(), String::new());
        spawned.stdout.read_to_string(&mut out).unwrap();
        spawned.stderr.read_to_string(&mut err).unwrap();
        assert_eq!((out.as_str(), err.as_str(), spawned.process.wait().unwrap()), ("out", "err", Some(4)));
    }

    #[test]
    fn a_cleared_environment_keeps_only_the_given_variables() {
        let cmd = Cmd::new("sh").args(["-c", "printf %s \"${HOME:-gone}-$EXTRA\""]).clear_env().env("EXTRA", "kept");
        let out = SystemRunner.output(&cmd).unwrap();
        assert_eq!((out.code, String::from_utf8_lossy(&out.stdout).into_owned()), (Some(0), "gone-kept".to_owned()));
    }

    #[test]
    fn the_system_runner_keeps_the_contract() {
        contract(&SystemRunner);
    }

    #[test]
    fn a_failed_reader_stops_the_program() {
        let slow = Cmd::new("sh").args(["-c", "echo first; exec sleep 30"]);
        let started = Instant::now();
        let error = SystemRunner.read(&slow, &mut |_| Err(io::Error::other("enough"))).unwrap_err();
        assert_eq!(error.to_string(), "enough");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_spawned_program_talks_over_its_pipes() {
        let mut talk = SystemRunner.spawn(&Cmd::new("sh").args(["-c", "read line; echo \"got $line\""])).unwrap();
        talk.stdin.write_all(b"hello\n").unwrap();
        drop(talk.stdin);
        let mut reply = String::new();
        talk.stdout.read_to_string(&mut reply).unwrap();
        assert_eq!((reply.as_str(), talk.process.wait().unwrap()), ("got hello\n", Some(0)));
    }

    #[test]
    fn the_fake_runner_keeps_the_contract_and_records_calls() {
        let fake = FakeRunner::new(|cmd| {
            if cmd.program_name().starts_with("/nonexistent") {
                return Err(io::Error::from(io::ErrorKind::NotFound));
            }
            let script = cmd.args.get(1).map_or_else(String::new, |a| a.to_string_lossy().into_owned());
            Ok(match script.as_str() {
                "pwd" => Output::ok(format!("{}\n", cmd.cwd.as_deref().unwrap_or(Path::new(".")).display())),
                s if s.starts_with("echo no") => Output::failed(3, "no\n"),
                s if s.starts_with("printf 'a") => {
                    Output { code: Some(2), stdout: b"a\nb\n".to_vec(), stderr: b"e\n".to_vec() }
                }
                _ => {
                    let mut out = cmd
                        .env
                        .iter()
                        .find(|(k, _)| k == "X")
                        .map_or_else(Vec::new, |(_, v)| v.as_encoded_bytes().to_vec());
                    out.extend(cmd.stdin.clone().unwrap_or_default());
                    Output::ok(out)
                }
            })
        });
        contract(&fake);
        let calls = fake.calls();
        assert_eq!(calls.len(), 5);
        assert_eq!(calls[0].stdin.as_deref(), Some(b"b".as_slice()));
        let mut spawned = fake.spawn(&Cmd::new("sh").args(["-c", "pwd"]).current_dir("/")).unwrap();
        let mut out = String::new();
        spawned.stdout.read_to_string(&mut out).unwrap();
        assert_eq!((out.as_str(), spawned.process.wait().unwrap()), ("/\n", Some(0)));
    }
}
