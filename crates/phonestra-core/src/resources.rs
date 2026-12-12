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

// ---- Phase 3: the phone helper and the companion APK (D-021, PROTOCOL.md §8) ---------------------
// Built by android/build.sh; the values come from manifest.toml [phone_helper] (unit-tested).

/// The helper's version string: passed on its command line, it exits if it isn't its own.
pub const HELPER_VERSION: &str = "1";
/// SHA-256 of `android/out/phonestra-helper.jar` (`[phone_helper] helper_sha256`).
pub const HELPER_SHA256: &str = "8873cf3c032c79863cae35a066fc115b67941efb4a5fd84a03df95f4804ac706";
/// SHA-256 of `android/out/phonestra-clipboard.apk` (`[phone_helper] apk_sha256`).
pub const APK_SHA256: &str = "2463a540ccdb913bf1b11ea9019033535df126c125bbdf9d233dbfe408c1bdb3";
/// The companion APK's package and versionCode (`[phone_helper] apk_package`, `apk_version_code`).
pub const APK_PACKAGE: &str = "io.filtri.phonestra.clipboard";
pub const APK_VERSION_CODE: u64 = 1;
/// Where the helper runs from on the device (PROTOCOL.md §8). Unlike the server it does not delete
/// itself, but it is still refreshed from [`device_helper_cache_path`] before each start, like the
/// server: a copy left by another Phonestra version is then never used by mistake.
pub const DEVICE_HELPER_PATH: &str = "/data/local/tmp/phonestra/helper.jar";
/// File names in the app bundle (`<bundle_dir>/…`).
pub const HELPER_FILE_NAME: &str = "phonestra-helper.jar";
pub const APK_FILE_NAME: &str = "phonestra-clipboard.apk";

/// Device-side cached copy of the helper, named after its checksum (see [`device_server_cache_path`]).
pub fn device_helper_cache_path() -> String {
    format!("{DEVICE_DIR}/cache/phonestra-helper-{}.jar", &HELPER_SHA256[..16])
}

/// Files the core needs, resolved to absolute paths.
#[derive(Debug, Clone)]
pub struct Resources {
    pub adb: PathBuf,
    pub server: PathBuf,
    /// Phase 3 (D-021): the helper jar and the companion APK, located like the server
    /// (`$PHONESTRA_HELPER` / `$PHONESTRA_APK`, `<bundle_dir>/phonestra-helper.jar` /
    /// `<bundle_dir>/phonestra-clipboard.apk`, in development the committed copies under
    /// `android/`) and checked against manifest.toml's SHA-256s. `None` when absent.
    pub helper: Option<PathBuf>,
    pub apk: Option<PathBuf>,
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
    /// Also looks for the Phase 3 helper jar and APK ([`ResourceLocator::locate_helper`]); those
    /// are optional, so a missing or damaged one is a warning and `None`, not an error.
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
        let (helper, apk) = self.locate_helper();
        crate::debug!(
            "resources: adb={} server={} helper={} apk={}",
            adb.display(),
            server.display(),
            helper.as_deref().map_or("-".into(), |p| p.display().to_string()),
            apk.as_deref().map_or("-".into(), |p| p.display().to_string())
        );
        Ok(Resources { adb, server, helper, apk })
    }

    /// The helper jar and the companion APK (D-021), each checked against its SHA-256
    /// ([`HELPER_SHA256`], [`APK_SHA256`]). First match wins:
    /// 1. `$PHONESTRA_HELPER` / `$PHONESTRA_APK`
    /// 2. `<bundle_dir>/phonestra-helper.jar` / `<bundle_dir>/phonestra-clipboard.apk`
    /// 3. development only: `android/out/…` relative to this crate's source, if it exists
    ///
    /// `None` (with a warning) when a file is missing or its checksum differs: the session then
    /// runs without the image clipboard.
    pub fn locate_helper(&self) -> (Option<PathBuf>, Option<PathBuf>) {
        let find = |var: &str, name: &str, expected: &str| -> Option<PathBuf> {
            let mut candidates = Vec::new();
            if let Some(p) = env_path(var) {
                candidates.push(p);
            }
            if let Some(dir) = &self.bundle_dir {
                candidates.push(dir.join(name));
            }
            candidates.push(dev_android_path(name));
            let Some(found) = candidates.iter().find(|p| p.is_file()) else {
                crate::debug!("{name} not found (searched {candidates:?}); no image clipboard");
                return None;
            };
            let found = found.canonicalize().unwrap_or_else(|_| found.clone());
            match sha256_file(&found) {
                Ok(actual) if actual == expected => Some(found),
                Ok(actual) => {
                    crate::warn!("{} is not the build this core expects (SHA-256 {actual}, expected {expected}); no image clipboard", found.display());
                    None
                }
                Err(e) => {
                    crate::warn!("could not read {}: {e}; no image clipboard", found.display());
                    None
                }
            }
        };
        (find("PHONESTRA_HELPER", HELPER_FILE_NAME, HELPER_SHA256), find("PHONESTRA_APK", APK_FILE_NAME, APK_SHA256))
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

/// Development copies of the helper and the APK (D-021): `android/out/<name>`.
fn dev_android_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../android/out").join(name)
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
        assert_eq!(DEVICE_HELPER_PATH, format!("{DEVICE_DIR}/helper.jar"));
        assert_eq!(device_helper_cache_path(), format!("{DEVICE_DIR}/cache/phonestra-helper-{}.jar", &HELPER_SHA256[..16]));
    }

    #[test]
    fn phone_helper_constants_match_manifest() {
        assert_eq!(HELPER_VERSION, manifest_value("phone_helper", "helper_version"));
        assert_eq!(crate::helper::PROTOCOL_VERSION.to_string(), manifest_value("phone_helper", "protocol_version"));
        assert_eq!(HELPER_SHA256, manifest_value("phone_helper", "helper_sha256"));
        assert_eq!(APK_SHA256, manifest_value("phone_helper", "apk_sha256"));
        assert_eq!(APK_PACKAGE, manifest_value("phone_helper", "apk_package"));
        assert_eq!(APK_VERSION_CODE.to_string(), manifest_value("phone_helper", "apk_version_code"));
        assert_eq!(dev_android_path(HELPER_FILE_NAME), Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(manifest_value("phone_helper", "helper")));
        assert_eq!(dev_android_path(APK_FILE_NAME), Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(manifest_value("phone_helper", "apk")));
    }

    #[test]
    fn helper_constants_match_the_java_source() {
        let main = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../android/helper/src/io/filtri/phonestra/helper/Main.java")).unwrap();
        assert!(main.contains(&format!("String VERSION = \"{HELPER_VERSION}\";")));
        assert!(main.contains(&format!("int PROTOCOL_VERSION = {};", crate::helper::PROTOCOL_VERSION)));
    }

    #[test]
    fn dev_helper_and_apk_found_and_verified() {
        // Only the development copies (an env override would be checked against the same SHA-256s).
        let (helper, apk) = ResourceLocator::default().locate_helper();
        assert_eq!(sha256_file(&dev_android_path(HELPER_FILE_NAME)).unwrap(), HELPER_SHA256);
        assert_eq!(sha256_file(&dev_android_path(APK_FILE_NAME)).unwrap(), APK_SHA256);
        if std::env::var_os("PHONESTRA_HELPER").is_none() {
            assert!(helper.unwrap().ends_with("android/out/phonestra-helper.jar"));
        }
        if std::env::var_os("PHONESTRA_APK").is_none() {
            assert!(apk.unwrap().ends_with("android/out/phonestra-clipboard.apk"));
        }
    }

    #[test]
    fn server_found_in_development() {
        let p = ResourceLocator::default().locate_server().unwrap();
        assert!(p.ends_with("third_party/scrcpy/scrcpy-server-v5.0.1-pr7055"), "{}", p.display());
    }
}
