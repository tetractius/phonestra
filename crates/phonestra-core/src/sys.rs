//! The few things std doesn't offer on every OS Phonestra runs on (D-028). Unix needs nothing
//! beyond std; Windows uses Microsoft's official bindings (`windows-sys`), only here.

use std::io;
use std::process::Command;

/// Fill `buf` from the OS's secure random generator: `/dev/urandom` on Unix, `BCryptGenRandom`
/// with the system-preferred RNG on Windows. For secrets (the QR pairing password).
pub(crate) fn fill_random(buf: &mut [u8]) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Read;
        std::fs::File::open("/dev/urandom")?.read_exact(buf)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
        for chunk in buf.chunks_mut(u32::MAX as usize) {
            // SAFETY: the pointer and length describe `chunk`, which stays borrowed for the call;
            // with BCRYPT_USE_SYSTEM_PREFERRED_RNG the algorithm handle must be null.
            let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), chunk.as_mut_ptr(), chunk.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
            if status != 0 {
                return Err(io::Error::other(format!("BCryptGenRandom failed (NTSTATUS {status:#x})")));
            }
        }
        Ok(())
    }
}

/// On Windows, start console programs (adb.exe) without opening a console window: a GUI app
/// would otherwise flash one for every adb command (`CREATE_NO_WINDOW`, 0x08000000, Microsoft's
/// "Process Creation Flags"). Nothing elsewhere.
pub(crate) fn no_console(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Windows: a job object whose processes are killed when its last handle closes, which happens
/// when it is dropped, and when Phonestra exits or crashes (the kernel closes the handle). Its
/// processes may start children outside the job (`SILENT_BREAKAWAY_OK`): the adb **server** that
/// `adb track-devices` may launch must outlive Phonestra, as on the Mac (D-028).
#[cfg(windows)]
pub(crate) struct KillOnCloseJob(windows_sys::Win32::Foundation::HANDLE);

// SAFETY: a job handle may be used and closed from any thread.
#[cfg(windows)]
unsafe impl Send for KillOnCloseJob {}

#[cfg(windows)]
impl KillOnCloseJob {
    pub(crate) fn new() -> io::Result<KillOnCloseJob> {
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
        };
        // SAFETY: no security attributes, no name: an anonymous job owned by this process.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = KillOnCloseJob(handle);
        // SAFETY: an all-zero JOBOBJECT_EXTENDED_LIMIT_INFORMATION is valid ("no limits").
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
        // SAFETY: `info` is the structure the class names, with its exact size.
        let ok = unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    /// Put `child` in the job (it may already have exited: an error then).
    pub(crate) fn assign(&self, child: &std::process::Child) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: both handles are valid for the call: the job is ours, `child` is borrowed.
        let ok = unsafe { windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(self.0, child.as_raw_handle()) };
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }
}

#[cfg(windows)]
impl Drop for KillOnCloseJob {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and closed once.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// Windows: the scan code of the key giving virtual-key code `vk` in the active keyboard layout,
/// extended keys as `0xE0xx` (`MapVirtualKeyW` with `MAPVK_VK_TO_VSC_EX`). `None` when there is
/// none, and on every other OS.
pub(crate) fn scan_code_from_vk(vk: u32) -> Option<u16> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_VSC_EX, MapVirtualKeyW};
        // SAFETY: a pure lookup in the thread's keyboard layout.
        let code = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX) };
        u16::try_from(code).ok().filter(|&c| c != 0)
    }
    #[cfg(not(windows))]
    {
        let _ = vk;
        None
    }
}

/// Windows: wait up to `timeout` for `socket` to have data (or an error, or the peer's close) to
/// read, with `WSAPoll`. True when a read won't block ([`crate::stoppable`]).
#[cfg(windows)]
pub(crate) fn wait_readable(socket: &std::net::TcpStream, timeout: std::time::Duration) -> io::Result<bool> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{POLLRDNORM, SOCKET_ERROR, WSAGetLastError, WSAPOLLFD, WSAPoll};
    let mut fd = WSAPOLLFD { fd: socket.as_raw_socket() as usize, events: POLLRDNORM, revents: 0 };
    let ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
    // SAFETY: one valid WSAPOLLFD for a socket this process owns.
    let n = unsafe { WSAPoll(&mut fd, 1, ms) };
    if n == SOCKET_ERROR {
        // SAFETY: no arguments; reads this thread's last Winsock error.
        return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
    }
    Ok(n > 0)
}

/// Off Windows a blocking read is woken by a shutdown: no waiting needed.
#[cfg(not(windows))]
pub(crate) fn wait_readable(_socket: &std::net::TcpStream, _timeout: std::time::Duration) -> io::Result<bool> {
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On GitHub's Windows machine (US layout): letters and the left Shift through the layout.
    /// (`MapVirtualKeyW` gives `VK_LEFT` the keypad's 0x4B, not 0xE04B: the extended keys use
    /// `input::windows_fixed_scan_code` instead.)
    #[cfg(windows)]
    #[test]
    fn scan_codes_from_virtual_keys_on_windows() {
        assert_eq!(scan_code_from_vk(0x41), Some(0x1E), "VK_A");
        assert_eq!(scan_code_from_vk(0x5A), Some(0x2C), "VK_Z");
        assert_eq!(scan_code_from_vk(0x10), Some(0x2A), "VK_SHIFT: the left one");
        assert_eq!(scan_code_from_vk(0x0D), Some(0x1C), "VK_RETURN");
        assert_eq!(scan_code_from_vk(0x25), Some(0x4B), "VK_LEFT, as measured: the keypad's code");
    }

    #[cfg(not(windows))]
    #[test]
    fn no_scan_codes_elsewhere() {
        assert_eq!(scan_code_from_vk(0x41), None);
    }

    #[test]
    fn random_bytes_are_random() {
        let (mut a, mut b) = ([0u8; 32], [0u8; 32]);
        fill_random(&mut a).unwrap();
        fill_random(&mut b).unwrap();
        assert_ne!(a, b);
        assert_ne!(a, [0u8; 32]);
    }

    #[test]
    fn no_console_keeps_the_command() {
        let mut cmd = Command::new("adb");
        cmd.arg("version");
        no_console(&mut cmd);
        assert_eq!(cmd.get_program(), "adb");
        assert_eq!(cmd.get_args().count(), 1);
    }
}
