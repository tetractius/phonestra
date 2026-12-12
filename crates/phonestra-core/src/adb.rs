//! Thin wrapper around the adb executable. We never reimplement adb (plan, Architecture 2); we run
//! it as a child process. `ADB_SERVER_SOCKET` and similar variables pass through untouched, which
//! is how the Linux container talks to the Mac's adb server (D-014).

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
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
        crate::debug!("adb {}", args.join(" "));
        let finished = crate::process::run(Command::new(&self.path).args(args), timeout)?;
        let Some(status) = finished.status else {
            crate::warn!("adb {} timed out after {} s; killed", args.join(" "), timeout.as_secs_f32());
            return Err(Error::Timeout("an adb command"));
        };
        let output = Output { status: status.code(), stdout: finished.stdout, stderr: finished.stderr };
        if !status.success() {
            // adb sometimes reports errors on stdout ("error: …"), so fall back to it.
            let stderr = if output.stderr.trim().is_empty() { output.stdout.clone() } else { output.stderr.clone() };
            return Err(Error::AdbCommand { args: args.iter().map(|a| a.to_string()).collect(), status: output.status, stderr });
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
        let child = Command::new(&self.path)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        Ok(child)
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
