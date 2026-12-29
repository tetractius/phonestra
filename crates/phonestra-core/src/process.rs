//! Running child processes with a timeout and captured output (std only).

use std::io::{self, Read};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Result of [`run`].
pub(crate) struct Finished {
    /// `None` when the process was killed because it ran past the timeout.
    pub status: Option<ExitStatus>,
    pub stdout: String,
    pub stderr: String,
}

/// Spawn `cmd` with stdin closed and stdout/stderr piped, wait at most `timeout`, kill it after
/// that. Both pipes are drained on their own threads so a chatty child can't block on a full
/// pipe while we wait.
pub(crate) fn run(cmd: &mut Command, timeout: Duration) -> io::Result<Finished> {
    let mut child = crate::sys::no_console(cmd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let status = wait_timeout(&mut child, timeout)?;
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    // After the kill the pipes close (unless a grandchild holds them: give up after a moment).
    let stdout = join_reader(out);
    let stderr = join_reader(err);
    Ok(Finished { status, stdout, stderr })
}

/// Poll `try_wait` until the child exits or `timeout` passes. `Ok(None)` = still running.
pub(crate) fn wait_timeout(child: &mut Child, timeout: Duration) -> io::Result<Option<ExitStatus>> {
    let deadline = Instant::now() + timeout;
    let mut pause = Duration::from_millis(1);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(None);
        }
        thread::sleep(pause.min(deadline - now));
        pause = (pause * 2).min(Duration::from_millis(20));
    }
}

type Reader = Option<(thread::JoinHandle<Vec<u8>>, std::sync::mpsc::Receiver<()>)>;

fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> Reader {
    let mut pipe = pipe?;
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let handle = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = pipe.read_to_end(&mut buf);
        let _ = done_tx.send(());
        buf
    });
    Some((handle, done_rx))
}

fn join_reader(reader: Reader) -> String {
    let Some((handle, done)) = reader else { return String::new() };
    // A grandchild (e.g. a forked adb server) may inherit the pipe and keep it open forever.
    if done.recv_timeout(Duration::from_secs(2)).is_err() {
        return String::new();
    }
    handle.join().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn captures_output_and_status() {
        let r = run(Command::new("sh").args(["-c", "echo out; echo err >&2; exit 3"]), Duration::from_secs(5)).unwrap();
        assert_eq!(r.status.unwrap().code(), Some(3));
        assert_eq!(r.stdout, "out\n");
        assert_eq!(r.stderr, "err\n");
    }

    #[test]
    fn kills_after_timeout() {
        let start = Instant::now();
        let r = run(Command::new("sleep").arg("10"), Duration::from_millis(200)).unwrap();
        assert!(r.status.is_none());
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
