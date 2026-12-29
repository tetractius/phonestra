//! Thin wrapper around the adb executable. We never reimplement adb (plan, Architecture 2); we run
//! it as a child process. `ADB_SERVER_SOCKET` and similar variables pass through untouched, which
//! is how the Linux container talks to the Mac's adb server (D-014).

use std::path::PathBuf;
#[cfg(not(windows))]
use std::process::ChildStdin;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

use crate::{Error, Result};

/// Timeout for `adb push` of the server (~100 kB; generous for Wi-Fi).
const PUSH_TIMEOUT: Duration = Duration::from_secs(60);

/// Default timeout for short adb commands (getprop, settings, wm, push of a small file).
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone)]
pub struct Adb {
    pub path: PathBuf,
}

/// Output of a finished command.
#[derive(Debug, Clone)]
pub struct Output {
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Adb {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// Run `adb <args>` and wait (killing it after `timeout`). Non-zero exit is an
    /// [`crate::Error::AdbCommand`] carrying stderr.
    pub fn run(&self, args: &[&str], timeout: Duration) -> Result<Output> {
        let shown = redacted(args);
        crate::debug!("adb {}", shown.join(" "));
        let finished = crate::process::run(Command::new(&self.path).args(args), timeout)?;
        let Some(status) = finished.status else {
            crate::warn!("adb {} timed out after {} s; killed", shown.join(" "), timeout.as_secs_f32());
            return Err(Error::Timeout("an adb command"));
        };
        let output = Output { status: status.code(), stdout: finished.stdout, stderr: finished.stderr };
        if !status.success() {
            // adb sometimes reports errors on stdout ("error: …"), so fall back to it.
            let stderr = if output.stderr.trim().is_empty() { output.stdout.clone() } else { output.stderr.clone() };
            return Err(Error::AdbCommand { args: shown, status: output.status, stderr });
        }
        Ok(output)
    }

    /// `adb -s <serial> shell <command>` (one string, interpreted by the device's sh).
    pub fn shell(&self, serial: &str, command: &str) -> Result<Output> {
        self.shell_timeout(serial, command, DEFAULT_TIMEOUT)
    }

    /// [`Adb::shell`] with its own time limit (liveness probes, cleanup after a lost connection).
    pub fn shell_timeout(&self, serial: &str, command: &str, timeout: Duration) -> Result<Output> {
        self.run(&["-s", serial, "shell", command], timeout)
    }

    /// Start a long-running `adb <args>` with piped stdout/stderr (the server, PROTOCOL.md §2.2).
    pub fn spawn(&self, args: &[&str]) -> Result<Child> {
        crate::debug!("adb {} (background)", args.join(" "));
        let child = crate::sys::no_console(&mut Command::new(&self.path))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        Ok(child)
    }

    /// A long-running `adb <args>` that ends when this process does, even if it crashes or is
    /// force-quit. 0.7.0 spawned `adb track-devices` directly and every quit left one running
    /// (FINDINGS §18). End it with [`TiedChild::end`]. stdout and stderr are adb's own, piped.
    /// - Unix: adb runs under a small `sh` holding a pipe from us on its stdin, which kills adb
    ///   when that pipe closes (std has no "kill my child when I die" on macOS).
    /// - Windows: adb runs in a job object that kills it when the job's handle closes (D-028).
    pub fn spawn_tied(&self, args: &[&str]) -> Result<TiedChild> {
        crate::debug!("adb {} (background, tied)", redacted(args).join(" "));
        #[cfg(windows)]
        {
            let job = crate::sys::KillOnCloseJob::new()?;
            let child = crate::sys::no_console(&mut Command::new(&self.path))
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            // Right after the spawn: adb may already have started the adb server, which is fine
            // (the server must outlive us); only a client that exited at once can't be added.
            if let Err(e) = job.assign(&child) {
                crate::debug!("adb {}: not tied to Phonestra ({e})", redacted(args).join(" "));
            }
            Ok(TiedChild { child, job: Some(job) })
        }
        #[cfg(not(windows))]
        {
            self.spawn_tied_sh(args)
        }
    }

    #[cfg(not(windows))]
    fn spawn_tied_sh(&self, args: &[&str]) -> Result<TiedChild> {
        // `&` in a non-interactive sh gives adb /dev/null as stdin (POSIX "Asynchronous Lists"),
        // so only sh reads our pipe. sh drops its copies of stdout/stderr, so adb's exit is
        // seen as end of output. KILL, not TERM: the Mac app runs with TERM ignored, children
        // inherit that, and a non-interactive shell can't undo it (measured, FINDINGS §18);
        // `adb track-devices` has nothing to save.
        const TIE: &str = r#""$0" "$@" & child=$!; exec >/dev/null 2>&1; read -r _; kill -9 "$child" 2>/dev/null; wait "$child""#;
        let mut child = Command::new("/bin/sh")
            .arg("-c")
            .arg(TIE)
            .arg(&self.path)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdin = child.stdin.take();
        Ok(TiedChild { child, stdin })
    }

    /// `adb -s <serial> push <local> <remote>`, skipped when the device copy's `sha256sum`
    /// already equals `local_sha256` (PROTOCOL.md §2.1). Creates the remote folder if needed.
    pub fn push_if_changed(&self, serial: &str, local: &std::path::Path, local_sha256: &str, remote: &str) -> Result<bool> {
        // A missing file makes sha256sum fail: that just means "push".
        let remote_sha = self
            .shell(serial, &format!("sha256sum {} 2>/dev/null", shell_quote(remote)))
            .ok()
            .and_then(|o| o.stdout.split_whitespace().next().map(str::to_ascii_lowercase));
        if remote_sha.as_deref() == Some(&local_sha256.to_ascii_lowercase()) {
            crate::debug!("{remote} on {serial} is up to date");
            return Ok(false);
        }
        if let Some((dir, _)) = remote.rsplit_once('/').filter(|(dir, _)| !dir.is_empty()) {
            self.shell(serial, &format!("mkdir -p {}", shell_quote(dir)))?;
        }
        let local_str = local.to_string_lossy();
        self.run(&["-s", serial, "push", &local_str, remote], PUSH_TIMEOUT)?;
        crate::info!("pushed {} to {serial}:{remote}", local.display());
        Ok(true)
    }

    /// `adb -s <serial> shell getprop <name>`, trimmed.
    pub fn getprop(&self, serial: &str, name: &str) -> Result<String> {
        Ok(self.shell(serial, &format!("getprop {}", shell_quote(name)))?.stdout.trim().to_string())
    }

    /// `adb -s <serial> shell settings get <namespace> <key>`; `None` when Android prints "null".
    pub fn settings_get(&self, serial: &str, namespace: &str, key: &str) -> Result<Option<String>> {
        let out = self.shell(serial, &format!("settings get {} {}", shell_quote(namespace), shell_quote(key)))?;
        let value = out.stdout.trim();
        Ok(if value == "null" { None } else { Some(value.to_string()) })
    }

    /// `settings put` (value `Some`) or `settings delete` (value `None`).
    pub fn settings_put(&self, serial: &str, namespace: &str, key: &str, value: Option<&str>) -> Result<()> {
        self.settings_put_timeout(serial, namespace, key, value, DEFAULT_TIMEOUT)
    }

    /// [`Adb::settings_put`] with its own time limit.
    pub fn settings_put_timeout(&self, serial: &str, namespace: &str, key: &str, value: Option<&str>, timeout: Duration) -> Result<()> {
        let command = match value {
            Some(v) => format!("settings put {} {} {}", shell_quote(namespace), shell_quote(key), shell_quote(v)),
            None => format!("settings delete {} {}", shell_quote(namespace), shell_quote(key)),
        };
        self.shell_timeout(serial, &command, timeout)?;
        Ok(())
    }

    /// `adb -s <serial> reverse localabstract:<socket> tcp:<port>` (PROTOCOL.md §3.2).
    pub fn reverse(&self, serial: &str, socket_name: &str, port: u16) -> Result<()> {
        // C/adb/adb.c:289-310: reverse localabstract:NAME tcp:PORT
        let remote = format!("localabstract:{socket_name}");
        let local = format!("tcp:{port}");
        self.run(&["-s", serial, "reverse", &remote, &local], DEFAULT_TIMEOUT)?;
        Ok(())
    }

    pub fn reverse_remove(&self, serial: &str, socket_name: &str) -> Result<()> {
        // C/adb/adb.c:313-329: reverse --remove localabstract:NAME
        let remote = format!("localabstract:{socket_name}");
        self.run(&["-s", serial, "reverse", "--remove", &remote], DEFAULT_TIMEOUT)?;
        Ok(())
    }

    /// `adb -s <serial> forward tcp:<port> localabstract:<socket>` (PROTOCOL.md §3.3).
    pub fn forward(&self, serial: &str, port: u16, socket_name: &str) -> Result<()> {
        // C/adb/adb.c:249-270: forward tcp:PORT localabstract:NAME
        let local = format!("tcp:{port}");
        let remote = format!("localabstract:{socket_name}");
        self.run(&["-s", serial, "forward", &local, &remote], DEFAULT_TIMEOUT)?;
        Ok(())
    }

    /// `adb -s <serial> forward tcp:0 localabstract:<socket>`: adb picks a free local port and
    /// prints it (the phone helper's tunnel, PROTOCOL.md §8).
    pub fn forward_any_port(&self, serial: &str, socket_name: &str) -> Result<u16> {
        let remote = format!("localabstract:{socket_name}");
        let out = self.run(&["-s", serial, "forward", "tcp:0", &remote], DEFAULT_TIMEOUT)?;
        out.stdout
            .split_whitespace()
            .last()
            .and_then(|p| p.parse().ok())
            .ok_or_else(|| Error::AdbCommand { args: vec!["forward".into(), "tcp:0".into(), remote], status: out.status, stderr: format!("no port in {:?}", out.stdout) })
    }

    pub fn forward_remove(&self, serial: &str, port: u16) -> Result<()> {
        // C/adb/adb.c:273-286: forward --remove tcp:PORT
        let local = format!("tcp:{port}");
        self.run(&["-s", serial, "forward", "--remove", &local], DEFAULT_TIMEOUT)?;
        Ok(())
    }
}

/// [`Adb::spawn_tied`]'s process: `child` is the `sh` on Unix, adb itself on Windows (take its
/// stdout/stderr, which are adb's either way).
pub struct TiedChild {
    pub child: Child,
    #[cfg(not(windows))]
    stdin: Option<ChildStdin>,
    #[cfg(windows)]
    job: Option<crate::sys::KillOnCloseJob>,
}

impl TiedChild {
    /// Ask adb to end without waiting: closes the pipe (sh then kills adb) or the job (Windows
    /// kills adb). Idempotent.
    pub fn release(&mut self) {
        #[cfg(not(windows))]
        {
            self.stdin = None;
        }
        #[cfg(windows)]
        {
            self.job = None;
        }
    }

    /// [`TiedChild::release`], then wait up to 2 s for adb (and sh) to exit; kill after that.
    pub fn end(&mut self) -> Option<ExitStatus> {
        self.release();
        match crate::process::wait_timeout(&mut self.child, Duration::from_secs(2)) {
            Ok(Some(status)) => Some(status),
            _ => {
                let _ = self.child.kill();
                self.child.wait().ok()
            }
        }
    }
}

impl Drop for TiedChild {
    fn drop(&mut self) {
        self.release();
    }
}

/// `args` as they may appear in logs and error messages: the pairing code or QR password of
/// `adb pair <host:port> <secret>` replaced by `******` (single-use, but still a secret; 0.7.0
/// logged it when pairing failed).
pub(crate) fn redacted(args: &[&str]) -> Vec<String> {
    args.iter()
        .enumerate()
        .map(|(i, a)| if i == 2 && args.first() == Some(&"pair") { "******".to_string() } else { a.to_string() })
        .collect()
}

/// Quote one word for the device's `sh` (single quotes; plain words are left as they are).
pub fn shell_quote(word: &str) -> String {
    let plain = !word.is_empty()
        && word.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./:=,+@%".contains(&b));
    if plain { word.to_string() } else { format!("'{}'", word.replace('\'', r"'\''")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("/data/local/tmp/phonestra/scrcpy-server.jar"), "/data/local/tmp/phonestra/scrcpy-server.jar");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn pairing_secrets_are_redacted() {
        assert_eq!(redacted(&["pair", "192.168.1.50:41234", "123456"]), ["pair", "192.168.1.50:41234", "******"]);
        assert_eq!(redacted(&["-s", "R5CX00TEST01", "shell", "id"]), ["-s", "R5CX00TEST01", "shell", "id"]);
        assert_eq!(redacted(&["connect", "192.168.1.50:41234"]), ["connect", "192.168.1.50:41234"]);
    }

    #[cfg(unix)]
    #[test]
    fn pair_failure_message_hides_the_code() {
        // `sh -c <script> <$0> <$1>`: "pair" as the script would be odd; use a fake adb that fails.
        let dir = std::env::temp_dir().join(format!("phonestra-redact-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("adb");
        std::fs::write(&fake, "#!/bin/sh\necho \"error: protocol fault\" >&2\nexit 1\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let err = Adb::new(fake).run(&["pair", "192.168.1.50:41234", "123456"], DEFAULT_TIMEOUT).unwrap_err().to_string();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(err.contains("adb pair 192.168.1.50:41234 ******") && !err.contains("123456"), "{err}");
    }

    /// A fake adb that writes its pid, then runs until killed. It ignores TERM, as adb does when
    /// started from the Mac app (which runs with TERM ignored).
    #[cfg(unix)]
    fn pid_writing_fake(dir: &std::path::Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir).unwrap();
        let fake = dir.join("adb");
        std::fs::write(&fake, "#!/bin/sh\ntrap '' TERM\necho $$ > \"$(dirname \"$0\")/pid\"\necho ready\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        fake
    }

    #[cfg(unix)]
    fn alive(pid: &str) -> bool {
        std::process::Command::new("kill").args(["-0", pid]).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
    }

    #[cfg(unix)]
    fn wait_for_pid(dir: &std::path::Path) -> String {
        for _ in 0..200 {
            if let Ok(p) = std::fs::read_to_string(dir.join("pid"))
                && !p.trim().is_empty()
            {
                return p.trim().to_string();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the fake adb never started");
    }

    #[cfg(unix)]
    #[test]
    fn tied_child_passes_output_and_ends_adb() {
        use std::io::BufRead;
        let dir = std::env::temp_dir().join(format!("phonestra-tied-end-{}", std::process::id()));
        let mut tied = Adb::new(pid_writing_fake(&dir)).spawn_tied(&["track-devices", "-l"]).unwrap();
        let mut line = String::new();
        std::io::BufReader::new(tied.child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        assert_eq!(line, "ready\n", "adb's stdout comes through");
        let pid = wait_for_pid(&dir);
        assert!(alive(&pid));
        assert!(tied.end().is_some());
        assert!(!alive(&pid), "adb ends with end()");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What happens when Phonestra dies: the pipe closes (here: the TiedChild is dropped without
    /// end(); the kernel does the same for a crashed process) and adb goes with it.
    #[cfg(unix)]
    #[test]
    fn tied_child_ends_adb_when_the_pipe_closes() {
        let dir = std::env::temp_dir().join(format!("phonestra-tied-drop-{}", std::process::id()));
        let mut tied = Adb::new(pid_writing_fake(&dir)).spawn_tied(&["track-devices"]).unwrap();
        let pid = wait_for_pid(&dir);
        tied.release(); // the pipe closes, nothing waits or kills
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while alive(&pid) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive(&pid), "adb outlived the pipe");
        let _ = tied.child.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Windows: the job ends adb when released (here PING.EXE stands in for adb: it runs ~60 s).
    #[cfg(windows)]
    #[test]
    fn tied_child_ends_adb_when_released_on_windows() {
        let ping = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32").join("PING.EXE");
        let mut tied = Adb::new(ping).spawn_tied(&["-n", "60", "127.0.0.1"]).unwrap();
        let pid = tied.child.id();
        std::thread::sleep(Duration::from_millis(300));
        assert!(tied.child.try_wait().unwrap().is_none(), "running");
        tied.release(); // the job closes; Windows ends PING (no wait, no kill from us)
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while tied.child.try_wait().unwrap().is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(tied.child.try_wait().unwrap().is_some(), "process {pid} outlived its job");
    }

    #[cfg(unix)]
    #[test]
    fn run_reports_failure_with_stderr() {
        // `sh` stands in for adb: the wrapper only cares about exit status and output.
        let fake = Adb::new(PathBuf::from("/bin/sh"));
        let ok = fake.run(&["-c", "echo hi"], DEFAULT_TIMEOUT).unwrap();
        assert_eq!(ok.stdout, "hi\n");
        assert_eq!(ok.status, Some(0));
        match fake.run(&["-c", "echo nope >&2; exit 2"], DEFAULT_TIMEOUT) {
            Err(Error::AdbCommand { status: Some(2), stderr, .. }) => assert_eq!(stderr, "nope\n"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(fake.run(&["-c", "sleep 5"], Duration::from_millis(100)), Err(Error::Timeout(_))));
    }
}
