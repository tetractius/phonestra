//! The single resource locator (plan, ground rules). Every external file Phonestra needs is found
//! here, the same way in development, inside `Phonestra.app` and inside the AppImage.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::{Error, Result};

/// scrcpy-server version string the core speaks (PROTOCOL.md §2.2; must equal the server's own).
pub const SERVER_VERSION: &str = "5.0.1";
/// SHA-256 of the bundled server: `[scrcpy_server_patched] built_sha256` in manifest.toml.
/// A unit test checks the two agree.
pub const SERVER_SHA256: &str = "45bf908efd05d08a23a3f9529af317763fe6d901271dde772c11f640273c1936";
/// Device-side folder for everything Phonestra pushes (plan, "Name and identifiers").
pub const DEVICE_DIR: &str = "/data/local/tmp/phonestra";
/// Where the server jar goes on the device (PROTOCOL.md §2.1). The server's CleanUp deletes this
/// file right after it starts (`S/CleanUp.java:175-181`, `:195`; path = first CLASSPATH entry,
/// `S/Server.java:40-45`), so it is re-created from [`device_server_cache_path`] for every session.
pub const DEVICE_SERVER_PATH: &str = "/data/local/tmp/phonestra/scrcpy-server.jar";

/// Device-side cached copy of the server, named after its checksum so a new build never reuses an
/// old copy. Pushed only when missing; copied to [`DEVICE_SERVER_PATH`] before each start.
pub fn device_server_cache_path() -> String {
    format!("{DEVICE_DIR}/cache/scrcpy-server-{}.jar", &SERVER_SHA256[..16])
}

/// Files the core needs, resolved to absolute paths.
#[derive(Debug, Clone)]
pub struct Resources {
    pub adb: PathBuf,
    pub server: PathBuf,
}

/// How to find [`Resources`].
#[derive(Debug, Clone, Default)]
pub struct ResourceLocator {
    /// The host's resource folder, if it has one:
    /// `Phonestra.app/Contents/Resources` on macOS, `$APPDIR/usr/share/phonestra` in the AppImage.
    /// `None` in development (cargo run / tests).
    pub bundle_dir: Option<PathBuf>,
}

impl ResourceLocator {
    pub fn new(bundle_dir: Option<PathBuf>) -> Self {
        Self { bundle_dir }
    }

    /// Find adb and the server, then verify the server's SHA-256 against [`SERVER_SHA256`].
    ///
    /// adb, first match wins:
    /// 1. `$PHONESTRA_ADB`
    /// 2. `<bundle_dir>/adb` (release packages, Phase 6)
    /// 3. `adb` on `$PATH`
    /// 4. `adb` on the PATH of the user's login shell (`$SHELL -lc 'command -v adb'`): an app
    ///    started from Finder/Dock gets launchd's minimal PATH, not the shell's (Homebrew)
    /// 5. `$ANDROID_HOME/platform-tools/adb`, `$ANDROID_SDK_ROOT/platform-tools/adb`
    /// 6. the SDK's default location: `~/Library/Android/sdk/platform-tools/adb` (macOS),
    ///    `~/Android/Sdk/platform-tools/adb` (Linux)
    ///
    /// Server, first match wins:
    /// 1. `$PHONESTRA_SERVER`
    /// 2. `<bundle_dir>/scrcpy-server`
    /// 3. development only: `third_party/scrcpy/scrcpy-server-v5.0.1-pr7055` relative to this
    ///    crate's source (`env!("CARGO_MANIFEST_DIR")/../../`), if it exists
    ///
    /// Errors list everything that was searched, so the message can tell the person what to do
    /// (e.g. `brew install --cask android-platform-tools`, D-016).
    pub fn locate(&self) -> Result<Resources> {
        let adb = self.locate_adb()?;
        let server = self.locate_server()?;
        let actual = sha256_file(&server)?;
        if actual != SERVER_SHA256 {
            return Err(Error::ServerChecksum { path: server, expected: SERVER_SHA256.to_string(), actual });
        }
        crate::debug!("resources: adb={} server={}", adb.display(), server.display());
        Ok(Resources { adb, server })
    }

    /// The adb half of [`ResourceLocator::locate`] (same search order).
    pub fn locate_adb(&self) -> Result<PathBuf> {
        let mut searched = Vec::new();
        let try_path = |p: PathBuf, searched: &mut Vec<PathBuf>| -> Option<PathBuf> {
            let found = is_executable(&p);
            searched.push(p.clone());
            found.then_some(p)
        };

        // 1. $PHONESTRA_ADB
        if let Some(p) = env_path("PHONESTRA_ADB") {
            if let Some(p) = try_path(p.clone(), &mut searched) {
                return Ok(p);
            }
            crate::warn!("PHONESTRA_ADB={} is not an executable file; searching elsewhere", p.display());
        }
        // 2. <bundle_dir>/adb
        if let Some(p) = self.bundle_dir.as_ref().and_then(|dir| try_path(dir.join(ADB_NAME), &mut searched)) {
            return Ok(p);
        }
        // 3. adb on $PATH
        if let Some(path) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path) {
                if dir.as_os_str().is_empty() {
                    continue;
                }
                if let Some(p) = try_path(dir.join(ADB_NAME), &mut searched) {
                    return Ok(p);
                }
            }
        }
        // 4. the login shell's PATH (Finder/Dock apps get launchd's minimal PATH)
        if let Some(shell) = env_path("SHELL") {
            searched.push(PathBuf::from(format!("{} -lc 'command -v adb'", shell.display())));
            if let Some(p) = login_shell_adb(&shell).filter(|p| is_executable(p)) {
                return Ok(p);
            }
        }
        // 5. $ANDROID_HOME, $ANDROID_SDK_ROOT
        for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
            if let Some(p) = env_path(var).and_then(|sdk| try_path(sdk.join("platform-tools").join(ADB_NAME), &mut searched)) {
                return Ok(p);
            }
        }
        // 6. the SDK's default location
        if let Some(home) = env_path("HOME") {
            let sdk = if cfg!(target_os = "macos") {
                home.join("Library/Android/sdk")
            } else {
                home.join("Android/Sdk")
            };
            if let Some(p) = try_path(sdk.join("platform-tools").join(ADB_NAME), &mut searched) {
                return Ok(p);
            }
        }
        Err(Error::AdbNotFound { searched })
    }

    /// The server half of [`ResourceLocator::locate`] (no checksum check).
    pub fn locate_server(&self) -> Result<PathBuf> {
        let mut searched = Vec::new();
        let mut candidates = Vec::new();
        if let Some(p) = env_path("PHONESTRA_SERVER") {
            candidates.push(p);
        }
        if let Some(dir) = &self.bundle_dir {
            candidates.push(dir.join("scrcpy-server"));
        }
        candidates.push(dev_server_path());
        for p in candidates {
            if p.is_file() {
                return Ok(p.canonicalize().unwrap_or(p));
            }
            searched.push(p);
        }
        Err(Error::ServerNotFound { searched })
    }
}

const ADB_NAME: &str = if cfg!(windows) { "adb.exe" } else { "adb" };

/// Development copy of the patched server, relative to this crate's source (D-013, D-018).
fn dev_server_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/scrcpy/scrcpy-server-v5.0.1-pr7055")
}

/// SHA-256 of a file, lower-case hex (computed in-crate).
pub fn sha256_file(path: &Path) -> Result<String> {
    Ok(crate::sha256::file_hex_digest(path)?)
}

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn is_executable(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else { return false };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// `$SHELL -lc 'command -v adb'`, 3 s at most. Profile scripts may print banners, so the last
/// line that is an absolute path wins.
fn login_shell_adb(shell: &Path) -> Option<PathBuf> {
    let result = crate::process::run(Command::new(shell).args(["-lc", "command -v adb"]), Duration::from_secs(3));
    let out = match result {
        Ok(out) => out,
        Err(e) => {
            crate::debug!("login shell {}: {e}", shell.display());
            return None;
        }
    };
    if out.status.is_none() {
        crate::warn!("login shell {} took more than 3 s; skipped for the adb lookup", shell.display());
        return None;
    }
    out.stdout.lines().rev().map(str::trim).find(|l| l.starts_with('/')).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest_value(section: &str, key: &str) -> String {
        let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../manifest.toml")).unwrap();
        let mut in_section = false;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_section = line == format!("[{section}]");
                continue;
            }
            match line.split_once('=') {
                Some((k, v)) if in_section && k.trim() == key => return v.trim().trim_matches('"').to_string(),
                _ => {}
            }
        }
        panic!("{section}.{key} not in manifest.toml");
    }

    #[test]
    fn server_sha256_matches_manifest() {
        assert_eq!(SERVER_SHA256, manifest_value("scrcpy_server_patched", "built_sha256"));
        assert_eq!(SERVER_VERSION, manifest_value("scrcpy", "version"));
    }

    #[test]
    fn dev_server_file_has_expected_sha256() {
        let p = dev_server_path();
        assert!(p.is_file(), "{}", p.display());
        assert_eq!(sha256_file(&p).unwrap(), SERVER_SHA256);
    }

    #[test]
    fn device_paths_agree() {
        assert_eq!(DEVICE_SERVER_PATH, format!("{DEVICE_DIR}/scrcpy-server.jar"));
    }

    #[test]
    fn server_found_in_development() {
        let p = ResourceLocator::default().locate_server().unwrap();
        assert!(p.ends_with("third_party/scrcpy/scrcpy-server-v5.0.1-pr7055"), "{}", p.display());
    }
}
