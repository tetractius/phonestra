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
pub const HELPER_VERSION: &str = "2";
/// SHA-256 of `android/out/phonestra-helper.jar` (`[phone_helper] helper_sha256`).
pub const HELPER_SHA256: &str = "08d465f3771d4edbcfb517b62da48fe86b2e294469b953f866730ea5aa6272cf";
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

// ---- D-024: adb downloaded from Google when none is installed ------------------------------------
// From manifest.toml [platform_tools] (unit-tested). Never redistributed: the app downloads the
// zip from Google (the person accepts Google's terms), the core checks it and keeps only adb.

/// One pinned Android SDK Platform-Tools download for this OS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformToolsOffer {
    pub version: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    /// SHA-256 of `platform-tools/adb` (`adb.exe`) inside it.
    pub adb_sha256: &'static str,
    /// Other files adb needs from the zip, with their SHA-256 (Windows: its two DLLs).
    pub libs: &'static [(&'static str, &'static str)],
    /// Google's Android SDK License Agreement, to link from the download button.
    pub terms_url: &'static str,
}

pub const PLATFORM_TOOLS_VERSION: &str = "37.0.3";
pub const PLATFORM_TOOLS_TERMS_URL: &str = "https://developer.android.com/studio/terms";
const PLATFORM_TOOLS_DARWIN: PlatformToolsOffer = PlatformToolsOffer {
    version: PLATFORM_TOOLS_VERSION,
    url: "https://dl.google.com/android/repository/platform-tools_r37.0.3-darwin.zip",
    size: 16_597_626,
    sha256: "df21339b9371fef9b19264404338dc686f59a88a1dce634b963da344909001d6",
    adb_sha256: "a1c4253c2f7336dd3e600689aef1c451ca0c74a614ea8495a79058fcd7299de3",
    libs: &[],
    terms_url: PLATFORM_TOOLS_TERMS_URL,
};
// D-028: pinned like the Mac's (SHA-1 and size checked against Google's repository2-3.xml).
const PLATFORM_TOOLS_WINDOWS: PlatformToolsOffer = PlatformToolsOffer {
    version: PLATFORM_TOOLS_VERSION,
    url: "https://dl.google.com/android/repository/platform-tools_r37.0.3-win.zip",
    size: 8_188_601,
    sha256: "89d108360a3bf2924d3bea837239edaccc22fd6ff5befd3787c4348a9fe4f09d",
    adb_sha256: "bae5ce98846b19caa74a34900850caa8b21d01976932b2ad83baeb5de5651aee",
    libs: &[
        ("AdbWinApi.dll", "ed20abfb8b423029a2278d3947c1a1235774afd1b0e0e08405591e6f1d237a49"),
        ("AdbWinUsbApi.dll", "ac658211ac7991ce581f4f2efff86358abdca8eb1bc0f38d7686cbf4215f7c1f"),
    ],
    terms_url: PLATFORM_TOOLS_TERMS_URL,
};
const PLATFORM_TOOLS_LINUX: PlatformToolsOffer = PlatformToolsOffer {
    version: PLATFORM_TOOLS_VERSION,
    url: "https://dl.google.com/android/repository/platform-tools_r37.0.3-linux.zip",
    size: 9_571_024,
    sha256: "214548146cadb2ca3508143d8a1d4be4c59de5bb837253e3ede89ed74cf450d1",
    adb_sha256: "7c8042370cb04ad0f6ead179174d8cc52f119ffbcafdefe6db9a4db49b731f95",
    libs: &[],
    terms_url: PLATFORM_TOOLS_TERMS_URL,
};

/// The download for this OS (macOS, Windows, Linux on x86-64: Google's builds); `None` elsewhere.
pub fn platform_tools_offer() -> Option<PlatformToolsOffer> {
    if cfg!(target_os = "macos") {
        Some(PLATFORM_TOOLS_DARWIN)
    } else if cfg!(windows) {
        Some(PLATFORM_TOOLS_WINDOWS)
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some(PLATFORM_TOOLS_LINUX)
    } else {
        None
    }
}

/// Phonestra's state folder on this computer (the settings journal, remembered Wi-Fi addresses,
/// a downloaded adb): `$PHONESTRA_STATE_DIR` if set; else `%LOCALAPPDATA%\Phonestra` on Windows
/// (per user, not roamed, D-028), `~/Library/Application Support/Phonestra` on macOS (the Mac
/// app's own), `$XDG_STATE_HOME/phonestra` or `~/.local/state/phonestra` elsewhere. `None` when
/// the variables it needs are missing.
pub fn default_state_dir() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = var("PHONESTRA_STATE_DIR") {
        return Some(dir);
    }
    if cfg!(windows) {
        return var("LOCALAPPDATA").map(|d| d.join("Phonestra"));
    }
    if cfg!(target_os = "macos") {
        return var("HOME").map(|h| h.join("Library/Application Support/Phonestra"));
    }
    var("XDG_STATE_HOME").map(|x| x.join("phonestra")).or_else(|| var("HOME").map(|h| h.join(".local/state/phonestra")))
}

/// Where [`install_platform_tools`] puts adb: `<state_dir>/platform-tools/adb`.
pub fn downloaded_adb_path(state_dir: &Path) -> PathBuf {
    state_dir.join("platform-tools").join(ADB_NAME)
}

/// Check a downloaded Platform-Tools zip against the pinned SHA-256s and install its adb (plus
/// the libraries it needs, `NOTICE.txt` and `source.properties`) as [`downloaded_adb_path`],
/// replacing an older copy. Unpacks with `unzip` (`/usr/bin/unzip` on macOS), or on Windows the
/// `tar.exe` that comes with Windows 10 and later (bsdtar, which reads zip files). Blocks for a
/// second or two.
pub fn install_platform_tools(zip: &Path, state_dir: &Path) -> Result<PathBuf> {
    let offer = platform_tools_offer().ok_or_else(|| Error::InvalidArgument("no adb download is pinned for this system".into()))?;
    let actual = sha256_file(zip)?;
    if actual != offer.sha256 {
        return Err(Error::InvalidArgument(format!(
            "the downloaded platform-tools zip is not the expected one (SHA-256 {actual}, expected {}); try again",
            offer.sha256
        )));
    }
    let final_dir = state_dir.join("platform-tools");
    let partial = state_dir.join("platform-tools.partial");
    let _ = std::fs::remove_dir_all(&partial);
    std::fs::create_dir_all(&partial)?;
    let mut files = vec![format!("platform-tools/{ADB_NAME}"), "platform-tools/NOTICE.txt".to_string(), "platform-tools/source.properties".to_string()];
    files.extend(offer.libs.iter().map(|(name, _)| format!("platform-tools/{name}")));
    let mut cmd = unzip_command(zip, &files, &partial);
    let out = crate::process::run(&mut cmd, Duration::from_secs(60))?;
    if !out.status.is_some_and(|s| s.success()) {
        let _ = std::fs::remove_dir_all(&partial);
        return Err(Error::InvalidArgument(format!("could not unpack the platform-tools zip: {}", out.stderr.trim())));
    }
    let adb = partial.join(ADB_NAME);
    let adb_sha = sha256_file(&adb)?;
    if adb_sha != offer.adb_sha256 {
        let _ = std::fs::remove_dir_all(&partial);
        return Err(Error::InvalidArgument(format!("adb inside the zip is not the expected one (SHA-256 {adb_sha})")));
    }
    for (name, expected) in offer.libs {
        let sha = sha256_file(&partial.join(name))?;
        if sha != *expected {
            let _ = std::fs::remove_dir_all(&partial);
            return Err(Error::InvalidArgument(format!("{name} inside the zip is not the expected one (SHA-256 {sha})")));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&adb, std::fs::Permissions::from_mode(0o755))?;
    }
    let _ = std::fs::remove_dir_all(&final_dir);
    std::fs::rename(&partial, &final_dir)?;
    let installed = downloaded_adb_path(state_dir);
    crate::info!("installed adb {} from Google's platform-tools at {}", offer.version, installed.display());
    Ok(installed)
}

/// The command that extracts `files` (paths inside the zip) from `zip` into `dest`, flat.
fn unzip_command(zip: &Path, files: &[String], dest: &Path) -> Command {
    if cfg!(windows) {
        // bsdtar: --strip-components 1 drops "platform-tools/", as unzip's -j does.
        let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let mut cmd = Command::new(system.join("System32").join("tar.exe"));
        cmd.arg("-x").arg("-f").arg(zip).arg("-C").arg(dest).args(["--strip-components", "1"]).args(files);
        cmd
    } else {
        let unzip = if Path::new("/usr/bin/unzip").exists() { PathBuf::from("/usr/bin/unzip") } else { PathBuf::from("unzip") };
        let mut cmd = Command::new(unzip);
        cmd.args(["-o", "-j", "-q"]).arg(zip).args(files).arg("-d").arg(dest);
        cmd
    }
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
    /// The app's state folder (`~/Library/Application Support/Phonestra`), where a downloaded adb
    /// lives ([`downloaded_adb_path`], D-024). `None`: not searched.
    pub state_dir: Option<PathBuf>,
}

impl ResourceLocator {
    pub fn new(bundle_dir: Option<PathBuf>) -> Self {
        Self { bundle_dir, state_dir: None }
    }

    /// Also look for an adb the app downloaded into `state_dir` (D-024).
    pub fn with_state_dir(mut self, state_dir: Option<PathBuf>) -> Self {
        self.state_dir = state_dir;
        self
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
    /// 7. the adb the app downloaded from Google: `<state_dir>/platform-tools/adb` (D-024)
    ///
    /// `PHONESTRA_IGNORE_INSTALLED_ADB=1` (testing the download) skips 2–6.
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
        if std::env::var_os("PHONESTRA_IGNORE_INSTALLED_ADB").is_some_and(|v| v == "1") {
            crate::warn!("PHONESTRA_IGNORE_INSTALLED_ADB=1: only a downloaded adb is used");
            return self.downloaded_adb(&mut searched).ok_or(Error::AdbNotFound { searched });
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
        // 6. the SDK's default location (Android Studio's: %LOCALAPPDATA%\Android\Sdk on Windows)
        let sdk = if cfg!(windows) {
            env_path("LOCALAPPDATA").map(|d| d.join("Android").join("Sdk"))
        } else if cfg!(target_os = "macos") {
            env_path("HOME").map(|h| h.join("Library/Android/sdk"))
        } else {
            env_path("HOME").map(|h| h.join("Android/Sdk"))
        };
        if let Some(p) = sdk.and_then(|sdk| try_path(sdk.join("platform-tools").join(ADB_NAME), &mut searched)) {
            return Ok(p);
        }
        // 7. downloaded by the app
        if let Some(p) = self.downloaded_adb(&mut searched) {
            return Ok(p);
        }
        Err(Error::AdbNotFound { searched })
    }

    fn downloaded_adb(&self, searched: &mut Vec<PathBuf>) -> Option<PathBuf> {
        let p = downloaded_adb_path(self.state_dir.as_ref()?);
        searched.push(p.clone());
        is_executable(&p).then_some(p)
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
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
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
    fn platform_tools_constants_match_manifest() {
        for (o, os) in [(PLATFORM_TOOLS_DARWIN, "darwin"), (PLATFORM_TOOLS_WINDOWS, "win"), (PLATFORM_TOOLS_LINUX, "linux")] {
            assert_eq!(o.version, manifest_value("platform_tools", "version"));
            assert_eq!(o.terms_url, manifest_value("platform_tools", "terms_url"));
            assert_eq!(o.url, manifest_value("platform_tools", &format!("{os}_url")));
            assert_eq!(o.size.to_string(), manifest_value("platform_tools", &format!("{os}_size")));
            assert_eq!(o.sha256, manifest_value("platform_tools", &format!("{os}_sha256")));
            assert_eq!(o.adb_sha256, manifest_value("platform_tools", &format!("{os}_adb_sha256")));
            assert!(o.url.starts_with("https://dl.google.com/") && o.url.contains(o.version) && o.url.ends_with(&format!("-{os}.zip")));
        }
        let libs: Vec<(String, String)> = PLATFORM_TOOLS_WINDOWS.libs.iter().map(|(n, h)| (n.to_string(), h.to_string())).collect();
        assert_eq!(libs, [
            ("AdbWinApi.dll".to_string(), manifest_value("platform_tools", "win_adbwinapi_sha256")),
            ("AdbWinUsbApi.dll".to_string(), manifest_value("platform_tools", "win_adbwinusbapi_sha256")),
        ]);
    }

    #[test]
    fn unzip_command_extracts_flat() {
        let files = vec!["platform-tools/adb".to_string()];
        let cmd = unzip_command(Path::new("pt.zip"), &files, Path::new("out"));
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        if cfg!(windows) {
            assert!(cmd.get_program().to_string_lossy().ends_with("tar.exe"));
            assert_eq!(args, ["-x", "-f", "pt.zip", "-C", "out", "--strip-components", "1", "platform-tools/adb"]);
        } else {
            assert_eq!(args, ["-o", "-j", "-q", "pt.zip", "platform-tools/adb", "-d", "out"]);
        }
    }

    #[test]
    fn downloaded_adb_is_the_last_place_searched() {
        let dir = std::env::temp_dir().join(format!("phonestra-adb-test-{}", std::process::id()));
        let locator = ResourceLocator::new(None).with_state_dir(Some(dir.clone()));
        let mut searched = Vec::new();
        assert_eq!(locator.downloaded_adb(&mut searched), None, "nothing downloaded yet");
        assert_eq!(searched, vec![dir.join("platform-tools").join(ADB_NAME)]);
        std::fs::create_dir_all(dir.join("platform-tools")).unwrap();
        std::fs::write(downloaded_adb_path(&dir), b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(downloaded_adb_path(&dir), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(locator.downloaded_adb(&mut Vec::new()), Some(downloaded_adb_path(&dir)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_rejects_a_zip_with_the_wrong_checksum() {
        let dir = std::env::temp_dir().join(format!("phonestra-pt-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip = dir.join("not-platform-tools.zip");
        std::fs::write(&zip, b"PK not really").unwrap();
        if platform_tools_offer().is_some() {
            let e = install_platform_tools(&zip, &dir).unwrap_err().to_string();
            assert!(e.contains("not the expected one"), "{e}");
            assert!(!downloaded_adb_path(&dir).exists());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "needs PHONESTRA_TEST_PLATFORM_TOOLS_ZIP: the real platform-tools download"]
    fn installs_the_real_platform_tools_zip() {
        let Some(zip) = env_path("PHONESTRA_TEST_PLATFORM_TOOLS_ZIP") else { return };
        let dir = std::env::temp_dir().join(format!("phonestra-pt-real-{}", std::process::id()));
        let adb = install_platform_tools(&zip, &dir).unwrap();
        assert_eq!(adb, downloaded_adb_path(&dir));
        assert!(is_executable(&adb));
        assert!(dir.join("platform-tools/NOTICE.txt").is_file() && dir.join("platform-tools/source.properties").is_file());
        // `adb version` doesn't start or touch the adb server.
        let out = Command::new(&adb).arg("version").output().unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains(PLATFORM_TOOLS_VERSION));
        assert_eq!(ResourceLocator::new(None).with_state_dir(Some(dir.clone())).downloaded_adb(&mut Vec::new()), Some(adb.clone()));
        // Installing again replaces it cleanly.
        assert_eq!(install_platform_tools(&zip, &dir).unwrap(), adb);
        assert!(!dir.join("platform-tools.partial").exists());
        let _ = std::fs::remove_dir_all(&dir);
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
