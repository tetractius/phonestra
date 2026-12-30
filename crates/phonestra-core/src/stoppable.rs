//! A socket reader that a session can always stop (D-028, FINDINGS §20).
//!
//! A session ends its reader threads by setting a flag and shutting the sockets down, then joins
//! them. On macOS and Linux the shutdown wakes a thread blocked in `read`. On Windows it doesn't
//! (measured: the read waited for the 120 s FIN_WAIT_2 timeout), so after a silent drop (Wi-Fi
//! gone, the adb tunnel still open) a stop could hang for two minutes, and the liveness check,
//! which ends a lost session the same way, never would. So on Windows a [`StoppableReader`] first
//! waits for data with `WSAPoll`, [`POLL`] at a time, and checks its stop flag between waits; it
//! reads only once data is there. (Not a socket read timeout: after a timed-out receive Microsoft
//! calls a TCP socket's state "indeterminate", with "a potential for data loss".)
//!
//! It also takes an optional deadline, for the session start's codec id: a peer silent until
//! then is a [`std::io::ErrorKind::TimedOut`] error. On macOS and Linux that is the socket's own
//! read timeout, set on this very descriptor (a `try_clone`d one keeps its own on Windows).

use std::cell::Cell;
use std::io::{self, Read};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// How long a Windows reader waits for data before it looks at its stop flag again.
pub(crate) const POLL: Duration = Duration::from_millis(250);

pub(crate) struct StoppableReader {
    socket: TcpStream,
    stopped: Box<dyn Fn() -> bool + Send>,
    deadline: Cell<Option<Instant>>,
}

impl StoppableReader {
    /// `socket`: this reader's own descriptor (a `try_clone`), blocking. `stopped`: true once
    /// the owner wants the reader to give up.
    pub(crate) fn new(socket: TcpStream, stopped: impl Fn() -> bool + Send + 'static) -> StoppableReader {
        StoppableReader { socket, stopped: Box::new(stopped), deadline: Cell::new(None) }
    }

    /// Until `deadline`, waiting is allowed; after it a quiet socket is an error. `None`: wait as
    /// long as it takes.
    pub(crate) fn set_deadline(&self, deadline: Option<Instant>) -> io::Result<()> {
        if cfg!(not(windows)) {
            self.socket.set_read_timeout(deadline.map(|_| POLL))?;
        }
        self.deadline.set(deadline);
        Ok(())
    }

    /// After a wait that saw no data: give up if stopped or past the deadline.
    fn check(&self) -> io::Result<()> {
        if (self.stopped)() {
            return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "the reader was stopped"));
        }
        if self.deadline.get().is_some_and(|d| Instant::now() >= d) {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        Ok(())
    }
}

impl Read for StoppableReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if cfg!(windows) && !crate::sys::wait_readable(&self.socket, POLL)? {
                self.check()?;
                continue;
            }
            match self.socket.read(buf) {
                // macOS and Linux, with a deadline: the socket's read timeout.
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => self.check()?,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                other => return other,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::{Shutdown, TcpListener};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;

    fn pair(script: impl FnOnce(TcpStream) + Send + 'static) -> (TcpStream, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let peer = thread::spawn(move || script(listener.accept().expect("accept").0));
        (TcpStream::connect(addr).expect("connect"), peer)
    }

    /// What a session's stop does (flag, then shutdown) ends a read on a silent but open
    /// connection quickly, on every OS. Before, Windows waited for FIN_WAIT_2 (120 s).
    #[test]
    fn a_stop_ends_a_read_on_a_silent_connection() {
        let (socket, peer) = pair(|s| {
            thread::sleep(Duration::from_secs(3)); // silent, and open, for longer than allowed
            drop(s);
        });
        let stop = Arc::new(AtomicBool::new(false));
        let mut reader = StoppableReader::new(socket.try_clone().expect("clone"), {
            let stop = stop.clone();
            move || stop.load(Ordering::SeqCst)
        });
        let t = Instant::now();
        let read = thread::spawn(move || reader.read(&mut [0u8; 16]));
        thread::sleep(Duration::from_millis(200));
        stop.store(true, Ordering::SeqCst);
        let _ = socket.shutdown(Shutdown::Both);
        let result = read.join().expect("reader");
        assert!(t.elapsed() < Duration::from_millis(1500), "the read took {:?}: {result:?}", t.elapsed());
        assert!(!matches!(result, Ok(n) if n > 0), "{result:?}");
        peer.join().expect("peer");
    }

    #[test]
    fn data_after_quiet_spells_arrives_whole() {
        let (socket, peer) = pair(|mut s| {
            for chunk in [&b"abc"[..], b"defg"] {
                thread::sleep(POLL * 2); // quieter than one wait
                s.write_all(chunk).expect("write");
            }
        });
        let mut reader = StoppableReader::new(socket, || false);
        let mut got = Vec::new();
        reader.read_to_end(&mut got).expect("read");
        assert_eq!(got, b"abcdefg");
        peer.join().expect("peer");
    }

    #[test]
    fn a_deadline_ends_the_wait_and_can_be_lifted() {
        let (socket, peer) = pair(|mut s| {
            thread::sleep(Duration::from_millis(900));
            s.write_all(b"x").expect("write");
        });
        let mut reader = StoppableReader::new(socket, || false);
        reader.set_deadline(Some(Instant::now() + Duration::from_millis(300))).expect("deadline");
        let t = Instant::now();
        let err = reader.read(&mut [0u8; 1]).expect_err("past the deadline");
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(t.elapsed() < Duration::from_millis(800), "{:?}", t.elapsed());
        reader.set_deadline(None).expect("lift");
        let mut byte = [0u8; 1];
        assert_eq!(reader.read(&mut byte).expect("the byte"), 1);
        assert_eq!(&byte, b"x");
        peer.join().expect("peer");
    }
}
