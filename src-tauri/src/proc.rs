//! Helpers for running other programs without flashing a console window.

use std::ffi::OsStr;
use std::future::Future;
use std::process::Stdio;
use std::task::Poll;
use std::time::Duration;
use tokio::process::{Child, Command};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// How long a program that has just been stopped gets to go away.
const STOP_GRACE: Duration = Duration::from_secs(5);

/// How often, and after what pause, a program that would not start is tried again.
const START_RETRIES: u32 = 3;
const START_PAUSE: Duration = Duration::from_millis(400);

/// A command that runs hidden and never waits for keyboard input.
pub fn hidden(program: impl AsRef<OsStr>) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.stdin(Stdio::null());
    cmd
}

/// Stop a process and everything it started (yt-dlp starts ffmpeg and deno).
pub async fn kill_tree(pid: u32) {
    let _ = hidden("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
}

/// Why [`output_until`] has no output to give.
#[derive(Debug)]
pub enum RunError {
    /// The program could not be started, or its output could not be read.
    Start(std::io::Error),
    /// It was still running when the time was up, and has been stopped.
    TimedOut,
    /// Its answer was no longer wanted, and it has been stopped.
    Stopped,
}

/// `work`'s result, or `None` when `stop` comes first.
pub async fn unless_stopped<T>(work: impl Future<Output = T>, stop: impl Future) -> Option<T> {
    let mut work = std::pin::pin!(work);
    let mut stop = std::pin::pin!(stop);
    std::future::poll_fn(|cx| {
        if let Poll::Ready(result) = work.as_mut().poll(cx) {
            return Poll::Ready(Some(result));
        }
        stop.as_mut().poll(cx).map(|_| None)
    })
    .await
}

/// Start a program, trying again for a moment if that fails. While yt-dlp
/// replaces itself with a new version its file is briefly not there, and a
/// virus scanner may hold a new file for a second.
pub async fn spawn(cmd: &mut Command) -> std::io::Result<Child> {
    for _ in 0..START_RETRIES {
        if let Ok(child) = cmd.spawn() {
            return Ok(child);
        }
        tokio::time::sleep(START_PAUSE).await;
    }
    cmd.spawn()
}

/// Run a command to the end and collect its output, giving up after `limit`.
pub async fn output_with_timeout(cmd: Command, limit: Duration) -> Result<std::process::Output, RunError> {
    output_until(cmd, limit, std::future::pending::<()>(), |_| {}).await
}

/// Like [`output_with_timeout`], but also gives up as soon as `stop` is
/// done. `started` is told the program's process id.
pub async fn output_until(
    mut cmd: Command,
    limit: Duration,
    stop: impl Future,
    started: impl FnOnce(u32),
) -> Result<std::process::Output, RunError> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    // A backstop only: this stops the program started here, not the ones
    // that program started in turn.
    cmd.kill_on_drop(true);
    let child = spawn(&mut cmd).await.map_err(RunError::Start)?;
    let pid = child.id();
    if let Some(pid) = pid {
        started(pid);
    }
    // Reads both pipes while it waits, so a program with a lot to say is
    // never left stuck on a full pipe.
    let mut finished = std::pin::pin!(child.wait_with_output());
    let reason = match unless_stopped(tokio::time::timeout(limit, &mut finished), stop).await {
        Some(Ok(result)) => return result.map_err(RunError::Start),
        Some(Err(_)) => RunError::TimedOut,
        None => RunError::Stopped,
    };
    // yt-dlp.exe is a launcher that runs the real yt-dlp as a second
    // program. taskkill finds that one through the launcher, so the whole
    // tree is stopped first, while the launcher is still there to be found.
    if let Some(pid) = pid {
        kill_tree(pid).await;
    }
    let _ = tokio::time::timeout(STOP_GRACE, &mut finished).await;
    Err(reason)
}

/// Like [`hidden`], but for short commands run without async.
pub fn hidden_blocking(program: impl AsRef<OsStr>) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    cmd
}

/// Same as [`kill_tree`], for use while the app is shutting down.
pub fn kill_tree_blocking(pid: u32) {
    let _ = hidden_blocking("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn run(cmd: Command, limit: Duration) -> Result<std::process::Output, RunError> {
        tauri::async_runtime::block_on(output_with_timeout(cmd, limit))
    }

    #[test]
    fn output_is_collected_when_the_program_finishes_in_time() {
        let mut cmd = hidden("cmd");
        cmd.args(["/C", "echo hello"]);
        let out = run(cmd, Duration::from_secs(30)).expect("cmd should run");
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hello");
    }

    /// One page of a channel is more text than a pipe holds, so a program
    /// must be listened to while it runs. Here it fills its error output
    /// first: reading one output to the end before the other, or reading
    /// only once the program has ended, would wait for ever.
    #[test]
    fn a_program_with_a_lot_to_say_is_heard_out() {
        let line = "0123456789012345678901234567890123456789012345678901234567890123";
        let mut cmd = hidden("cmd");
        cmd.args([
            "/C",
            &format!("(for /L %i in (1,1,3000) do @echo {line} 1>&2) & for /L %i in (1,1,3000) do @echo {line}"),
        ]);
        let out = run(cmd, Duration::from_secs(60)).expect("cmd should run");
        assert!(out.status.success());
        for (name, output) in [("the output", &out.stdout), ("the error output", &out.stderr)] {
            let lines = String::from_utf8_lossy(output).lines().filter(|l| l.trim() == line).count();
            assert_eq!(lines, 3000, "{name} came back incomplete");
        }
    }

    #[test]
    fn a_program_that_cannot_be_started_is_reported() {
        let cmd = hidden("siphon-no-such-program.exe");
        assert!(matches!(run(cmd, Duration::from_secs(30)), Err(RunError::Start(_))));
    }

    /// cmd stands in for yt-dlp's launcher and waitfor for the program
    /// behind it, which keeps the output pipes open. Had only the launcher
    /// been stopped, the call would sit out the whole grace period.
    #[test]
    fn a_slow_program_is_stopped_together_with_what_it_started() {
        let mut cmd = hidden("cmd");
        cmd.args(["/C", "waitfor /t 60 SiphonTestSignalNeverSent"]);
        let limit = Duration::from_secs(1);
        let started = Instant::now();
        let result = run(cmd, limit);
        let took = started.elapsed();
        assert!(matches!(result, Err(RunError::TimedOut)), "got {result:?}");
        assert!(took >= limit, "gave up early, after {took:?}");
        assert!(took < limit + STOP_GRACE, "the program was not stopped; took {took:?}");
    }
}
