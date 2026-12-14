//! One error type for the whole core. Every variant's `Display` text is meant to be shown to a
//! person: say what went wrong and, where we know it, what to do about it.

use std::fmt;
use std::io;
use std::path::PathBuf;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug)]
pub enum Error {
    /// No adb executable was found. `searched` lists every place that was tried, in order.
    AdbNotFound { searched: Vec<PathBuf> },
    /// The scrcpy-server file was not found where the resource locator looked.
    ServerNotFound { searched: Vec<PathBuf> },
    /// The server file exists, but its SHA-256 is not the one this build expects (manifest.toml).
    ServerChecksum { path: PathBuf, expected: String, actual: String },
    /// An adb command exited unsuccessfully.
    AdbCommand { args: Vec<String>, status: Option<i32>, stderr: String },
    /// No device with that serial / id is attached and ready.
    DeviceNotFound { wanted: String },
    /// The phone is attached but has not authorised this computer ("Allow USB debugging?").
    DeviceUnauthorized { serial: String },
    /// The server process ended before or during the session. `log_tail` is its last output.
    ServerExited { log_tail: String },
    /// The server reported a configuration error (codec id 1, PROTOCOL.md §5.1).
    ServerConfiguration { log_tail: String },
    /// The bytes on a socket did not follow PROTOCOL.md.
    Protocol(String),
    /// Something took longer than allowed. The string names the step ("server connection", …).
    Timeout(&'static str),
    /// Invalid input from the caller, e.g. a preset string that does not parse.
    InvalidArgument(String),
    /// The phone helper or the companion APK (image clipboard, D-021) failed or isn't running.
    Helper(String),
    /// The phone is known but has no ready endpoint on the transport asked for (Phase 4b).
    TransportUnavailable { device: String, transport: crate::device::Transport },
    /// Wireless debugging pairing failed (Phase 4b); the text is adb's, for the UI.
    Pairing(String),
    /// A phone address that doesn't lead to the phone over Wireless debugging (D-026): nothing
    /// answers, it isn't Wireless debugging, it is another phone. The text says which, for the UI.
    Unreachable(String),
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::AdbNotFound { searched } => {
                write!(
                    f,
                    "adb (Android platform-tools) was not found. The Phonestra app can download it \
                     from Google; or install it with `brew install --cask android-platform-tools` \
                     on macOS, or your distribution's `adb` package on Linux, or set PHONESTRA_ADB \
                     to the adb executable."
                )?;
                write_searched(f, searched)
            }
            Error::ServerNotFound { searched } => {
                write!(
                    f,
                    "The scrcpy-server file was not found. Reinstall Phonestra, or set \
                     PHONESTRA_SERVER to the server file."
                )?;
                write_searched(f, searched)
            }
            Error::ServerChecksum { path, expected, actual } => write!(
                f,
                "The scrcpy-server file {} is damaged or not the version this build expects \
                 (SHA-256 {actual}, expected {expected}). Reinstall Phonestra.",
                path.display()
            ),
            Error::AdbCommand { args, status, stderr } => {
                write!(f, "`adb {}` failed", args.join(" "))?;
                match status {
                    Some(code) => write!(f, " (exit status {code})")?,
                    None => write!(f, " (killed by a signal)")?,
                }
                let stderr = stderr.trim();
                if !stderr.is_empty() {
                    write!(f, ": {stderr}")?;
                }
                Ok(())
            }
            Error::DeviceNotFound { wanted } => {
                if wanted.is_empty() {
                    write!(f, "No phone is connected.")?;
                } else {
                    write!(f, "The phone \"{wanted}\" is not connected or not ready.")?;
                }
                write!(
                    f,
                    " Connect it with a USB cable, unlock it, and check that USB debugging is on \
                     (Settings > Developer options)."
                )
            }
            Error::DeviceUnauthorized { serial } => write!(
                f,
                "The phone ({serial}) has not allowed this computer yet. Unlock the phone and tap \
                 \"Allow\" on the \"Allow USB debugging?\" prompt (tick \"Always allow from this \
                 computer\"). If no prompt shows, unplug and replug the cable."
            ),
            Error::ServerExited { log_tail } => {
                write!(f, "The Phonestra server on the phone stopped unexpectedly.")?;
                write_tail(f, log_tail)
            }
            Error::ServerConfiguration { log_tail } => {
                write!(
                    f,
                    "The phone could not set up the video stream (server configuration error). \
                     Try another codec or a smaller preset."
                )?;
                write_tail(f, log_tail)
            }
            Error::Protocol(what) => {
                write!(f, "Unexpected data from the phone (protocol error): {what}")
            }
            Error::Timeout(step) => write!(
                f,
                "Timed out waiting for {step}. Check that the phone is unlocked and still connected."
            ),
            Error::InvalidArgument(what) => write!(f, "Invalid argument: {what}"),
            Error::Helper(what) => write!(f, "Image clipboard: {what}"),
            Error::TransportUnavailable { device, transport: crate::device::Transport::Wifi } => write!(
                f,
                "The phone \"{device}\" is not reachable over Wi-Fi. On the phone: Settings > \
                 Developer options > Wireless debugging: On, on the same Wi-Fi as this computer \
                 (pair it first if this computer never was)."
            ),
            Error::TransportUnavailable { device, transport: crate::device::Transport::Usb } => write!(
                f,
                "The phone \"{device}\" is not connected by USB. Connect it with a USB cable and \
                 unlock it."
            ),
            Error::Pairing(what) => write!(f, "Pairing with the phone failed: {what}"),
            Error::Unreachable(what) => f.write_str(what),
            Error::Io(e) => write!(f, "I/O error: {e}"),
        }
    }
}

fn write_searched(f: &mut fmt::Formatter<'_>, searched: &[PathBuf]) -> fmt::Result {
    if searched.is_empty() {
        return Ok(());
    }
    write!(f, " Searched:")?;
    for p in searched {
        write!(f, "\n  - {}", p.display())?;
    }
    Ok(())
}

fn write_tail(f: &mut fmt::Formatter<'_>, tail: &str) -> fmt::Result {
    let tail = tail.trim();
    if tail.is_empty() {
        Ok(())
    } else {
        write!(f, "\nLast server output:\n{tail}")
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adb_not_found_mentions_brew_and_searched_paths() {
        let e = Error::AdbNotFound { searched: vec![PathBuf::from("/a/adb"), PathBuf::from("/b/adb")] };
        let text = e.to_string();
        assert!(text.contains("brew install --cask android-platform-tools"), "{text}");
        assert!(text.contains("/a/adb") && text.contains("/b/adb"), "{text}");
    }

    #[test]
    fn unauthorized_says_tap_allow() {
        let text = Error::DeviceUnauthorized { serial: "R5CX".into() }.to_string();
        assert!(text.contains("tap \"Allow\""), "{text}");
        assert!(text.contains("R5CX"), "{text}");
    }

    #[test]
    fn adb_command_shows_args_status_and_stderr() {
        let e = Error::AdbCommand { args: vec!["-s".into(), "X".into(), "reverse".into()], status: Some(1), stderr: "error: closed\n".into() };
        assert_eq!(e.to_string(), "`adb -s X reverse` failed (exit status 1): error: closed");
    }

    #[test]
    fn server_exited_includes_tail() {
        let text = Error::ServerExited { log_tail: "[server] ERROR: boom\n".into() }.to_string();
        assert!(text.ends_with("[server] ERROR: boom"), "{text}");
    }
}
