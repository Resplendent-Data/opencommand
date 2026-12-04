//! Zero-dependency automatic updater for OpenCommand via GitHub Releases.
//!
//! Periodically checks `https://api.github.com/repos/Resplendent-Data/opencommand/releases/latest`
//! off the UI thread. When running from a writable `.app` bundle (such as `/Applications/OpenCommand.app`),
//! it downloads the matching architecture `.zip` archive, verifies its SHA-256 digest against
//! `SHA256SUMS.txt`, extracts via macOS `ditto`, and stages it for instant one-click restart & swap.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::Deserialize;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_API_URL: &str =
    "https://api.github.com/repos/Resplendent-Data/opencommand/releases/latest";
pub const RELEASES_PAGE_URL: &str =
    "https://github.com/Resplendent-Data/opencommand/releases/latest";

const INITIAL_CHECK_DELAY: Duration = Duration::from_secs(12);
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 3600);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Downloading { version: String },
    Ready { version: String, staged_app: PathBuf, release_url: String },
    Available { version: String, release_url: String },
    Error(String),
}

impl UpdateState {
    pub fn menu_label(&self) -> String {
        match self {
            Self::Idle | Self::Error(_) => "Check for Updates…".to_owned(),
            Self::Checking => "Checking for Updates…".to_owned(),
            Self::UpToDate => format!("Up to Date (v{CURRENT_VERSION})"),
            Self::Downloading { version } => format!("Downloading v{version}…"),
            Self::Ready { version, .. } => format!("Restart to Update (v{version})"),
            Self::Available { version, .. } => format!("Download Update (v{version})…"),
        }
    }

    pub fn menu_enabled(&self) -> bool {
        !matches!(self, Self::Checking | Self::Downloading { .. })
    }
}

/// Manages periodic off-thread update checks and clean shutdown.
pub struct BackgroundUpdater {
    stop: Arc<(Mutex<bool>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl BackgroundUpdater {
    pub fn start(on_state: impl Fn(UpdateState) + Send + Sync + 'static) -> Option<Self> {
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let thread_stop = stop.clone();
        let cb = Arc::new(on_state);

        let thread = std::thread::Builder::new()
            .name("opencommand-updater".to_owned())
            .spawn(move || {
                if wait_or_stop(&thread_stop, INITIAL_CHECK_DELAY) {
                    return;
                }
                loop {
                    let progress_cb = cb.clone();
                    let final_state = check_and_stage_update(move |st| progress_cb(st));
                    // Avoid spamming transient network errors during silent background polls.
                    if !matches!(final_state, UpdateState::Error(_)) {
                        cb(final_state);
                    }
                    if wait_or_stop(&thread_stop, CHECK_INTERVAL) {
                        return;
                    }
                }
            })
            .ok()?;

        Some(Self { stop, thread: Some(thread) })
    }
}

impl Drop for BackgroundUpdater {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.stop;
        if let Ok(mut stopped) = lock.lock() {
            *stopped = true;
            cvar.notify_one();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

/// Triggers an immediate one-shot update check & background download.
pub fn spawn_manual_check(on_state: impl Fn(UpdateState) + Send + Sync + 'static) {
    let cb = Arc::new(on_state);
    std::thread::spawn(move || {
        cb(UpdateState::Checking);
        let progress_cb = cb.clone();
        let final_state = check_and_stage_update(move |st| progress_cb(st));
        cb(final_state);
    });
}

fn wait_or_stop(stop: &Arc<(Mutex<bool>, Condvar)>, duration: Duration) -> bool {
    let (lock, cvar) = &**stop;
    let Ok(guard) = lock.lock() else {
        return true;
    };
    if *guard {
        return true;
    }
    let (guard, _) = cvar
        .wait_timeout(guard, duration)
        .unwrap_or_else(|e| e.into_inner());
    *guard
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

/// Checks GitHub Releases for a newer version and stages the `.app` update when running bundled.
pub fn check_and_stage_update(on_progress: impl Fn(UpdateState)) -> UpdateState {
    let release = match fetch_latest_release() {
        Ok(r) => r,
        Err(e) => return UpdateState::Error(e),
    };

    let latest_version = release.tag_name.trim().trim_start_matches('v').to_owned();
    let release_url = if release.html_url.is_empty() {
        RELEASES_PAGE_URL.to_owned()
    } else {
        release.html_url.clone()
    };

    if !is_newer_version(&latest_version, CURRENT_VERSION) {
        return UpdateState::UpToDate;
    }

    let Some(zip_asset) = select_arch_zip_asset(&release.assets, std::env::consts::ARCH) else {
        return UpdateState::Available { version: latest_version, release_url };
    };

    // Only auto-stage an in-place replacement when actually running inside a writable `.app` bundle.
    if current_writable_app_bundle().is_none() {
        return UpdateState::Available { version: latest_version, release_url };
    }

    on_progress(UpdateState::Downloading { version: latest_version.clone() });

    let checksum_asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"));

    match download_and_stage(&latest_version, zip_asset, checksum_asset) {
        Ok(staged_app) => UpdateState::Ready {
            version: latest_version,
            staged_app,
            release_url,
        },
        Err(_) => UpdateState::Available { version: latest_version, release_url },
    }
}

fn fetch_latest_release() -> Result<GhRelease, String> {
    let ua = format!("OpenCommand/{CURRENT_VERSION}");
    let output = Command::new("/usr/bin/curl")
        .args([
            "-fsSL",
            "--connect-timeout",
            "8",
            "--max-time",
            "20",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            &format!("User-Agent: {ua}"),
            RELEASES_API_URL,
        ])
        .output()
        .map_err(|e| format!("curl failed: {e}"))?;

    if !output.status.success() {
        return Err(format!("release lookup returned {}", output.status));
    }

    serde_json::from_slice(&output.stdout).map_err(|e| format!("invalid release json: {e}"))
}

fn download_and_stage(
    version: &str,
    zip_asset: &GhAsset,
    checksum_asset: Option<&GhAsset>,
) -> Result<PathBuf, String> {
    let stage_root = updates_cache_dir()
        .ok_or_else(|| "unable to locate caches directory".to_owned())?
        .join(version);
    let _ = fs::remove_dir_all(&stage_root);
    fs::create_dir_all(&stage_root).map_err(|e| format!("mkdir failed: {e}"))?;

    let zip_path = stage_root.join(&zip_asset.name);
    download_file(&zip_asset.browser_download_url, &zip_path)?;

    if let Some(sums) = checksum_asset {
        let sums_path = stage_root.join("SHA256SUMS.txt");
        download_file(&sums.browser_download_url, &sums_path)?;
        let sums_text = fs::read_to_string(&sums_path).map_err(|e| format!("read sums: {e}"))?;
        if let Some(expected) = parse_sha256_for_file(&sums_text, &zip_asset.name) {
            let actual = sha256_file(&zip_path)?;
            if !actual.eq_ignore_ascii_case(&expected) {
                let _ = fs::remove_dir_all(&stage_root);
                return Err("checksum mismatch for downloaded update".to_owned());
            }
        }
    }

    let extract_dir = stage_root.join("extracted");
    fs::create_dir_all(&extract_dir).map_err(|e| format!("mkdir extract failed: {e}"))?;

    let status = Command::new("/usr/bin/ditto")
        .arg("-xk")
        .arg(&zip_path)
        .arg(&extract_dir)
        .status()
        .map_err(|e| format!("ditto failed: {e}"))?;
    if !status.success() {
        let _ = fs::remove_dir_all(&stage_root);
        return Err("failed to extract update archive".to_owned());
    }

    let staged_app = extract_dir.join("OpenCommand.app");
    let staged_bin = staged_app.join("Contents").join("MacOS").join("opencommand");
    if !staged_bin.is_file() {
        let _ = fs::remove_dir_all(&stage_root);
        return Err("update archive missing OpenCommand.app binary".to_owned());
    }

    let _ = fs::remove_file(&zip_path);
    Ok(staged_app)
}

fn download_file(url: &str, dest: &Path) -> Result<(), String> {
    let ua = format!("OpenCommand/{CURRENT_VERSION}");
    let status = Command::new("/usr/bin/curl")
        .args([
            "-fsSL",
            "--connect-timeout",
            "10",
            "--max-time",
            "180",
            "-H",
            &format!("User-Agent: {ua}"),
            "-o",
        ])
        .arg(dest)
        .arg(url)
        .status()
        .map_err(|e| format!("download failed: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("download exited with {status}"))
    }
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let output = Command::new("/usr/bin/shasum")
        .args(["-a", "256"])
        .arg(path)
        .output()
        .map_err(|e| format!("shasum failed: {e}"))?;
    if !output.status.success() {
        return Err("shasum returned non-zero status".to_owned());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .split_whitespace()
        .next()
        .map(str::to_owned)
        .ok_or_else(|| "empty shasum output".to_owned())
}

/// Spawns a detached helper process that waits for OpenCommand to exit, atomically swaps the
/// staged `.app` bundle into place, and relaunches the updated app.
pub fn apply_staged_update(staged_app: &Path) -> Result<(), String> {
    let target_app = current_writable_app_bundle()
        .ok_or_else(|| "not running from a writable .app bundle".to_owned())?;
    if !staged_app.join("Contents").join("MacOS").join("opencommand").is_file() {
        return Err("staged update bundle is missing".to_owned());
    }

    let pid = std::process::id().to_string();
    let script = r#"
PID="$1"
SRC="$2"
DST="$3"
BAK="${DST}.bak"
i=0
while [ "$i" -lt 100 ]; do
  kill -0 "$PID" 2>/dev/null || break
  sleep 0.1
  i=$((i + 1))
done
rm -rf "$BAK"
if [ -d "$DST" ]; then
  mv "$DST" "$BAK" || exit 1
fi
if mv "$SRC" "$DST"; then
  rm -rf "$BAK"
  xattr -dr com.apple.quarantine "$DST" 2>/dev/null || true
  open "$DST"
else
  if [ -d "$BAK" ]; then
    mv "$BAK" "$DST" || true
  fi
  exit 1
fi
"#;

    Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .arg("_")
        .arg(pid)
        .arg(staged_app)
        .arg(target_app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to launch updater helper: {e}"))?;
    Ok(())
}

/// Returns the `.app` bundle path enclosing the current executable if its parent directory is writable.
pub fn current_writable_app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let bundle = app_bundle_for_exe(&exe)?;
    let parent = bundle.parent()?;
    let probe = parent.join(format!(".opencommand-update-probe-{}", std::process::id()));
    if fs::write(&probe, b"").is_ok() {
        let _ = fs::remove_file(&probe);
        Some(bundle)
    } else {
        None
    }
}

fn app_bundle_for_exe(exe: &Path) -> Option<PathBuf> {
    let macos_dir = exe.parent()?;
    if macos_dir.file_name()?.to_str()? != "MacOS" {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name()?.to_str()? != "Contents" {
        return None;
    }
    let bundle = contents_dir.parent()?;
    let ext = bundle.extension()?.to_str()?;
    if ext.eq_ignore_ascii_case("app") { Some(bundle.to_path_buf()) } else { None }
}

fn select_arch_zip_asset<'a>(assets: &'a [GhAsset], arch: &str) -> Option<&'a GhAsset> {
    let arch_suffix = match arch {
        "aarch64" => "macos-arm64.zip",
        "x86_64" => "macos-x86_64.zip",
        _ => return None,
    };
    assets
        .iter()
        .find(|a| a.name.ends_with(arch_suffix))
        .or_else(|| assets.iter().find(|a| a.name.ends_with("macos-universal.zip")))
}

/// Parses `<sha256>  <filename>` lines from a `SHA256SUMS.txt` manifest.
fn parse_sha256_for_file(manifest: &str, filename: &str) -> Option<String> {
    for line in manifest.lines() {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        let base = Path::new(name).file_name().and_then(|n| n.to_str()).unwrap_or(name);
        if base == filename && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash.to_owned());
        }
    }
    None
}

/// Compares semantic versions (`"v0.2.0"` vs `"0.1.0"`).
pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    match (parse_semver(candidate), parse_semver(current)) {
        (Some(c), Some(cur)) => c > cur,
        _ => false,
    }
}

fn parse_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let clean = raw.trim().trim_start_matches('v');
    let core = clean.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

fn updates_cache_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Caches")
            .join("OpenCommand")
            .join("updates"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_v_prefix_and_prereleases() {
        assert!(is_newer_version("v0.2.0", "0.1.0"));
        assert!(is_newer_version("1.0.0", "0.9.9"));
        assert!(is_newer_version("0.1.1", "0.1.0"));
        assert!(!is_newer_version("0.1.0", "0.1.0"));
        assert!(!is_newer_version("v0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.0.9", "0.1.0"));
    }

    #[test]
    fn parses_sha256_manifest_lines() {
        let sum = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let manifest = format!(
            "{sum}  OpenCommand-v0.2.0-macos-arm64.zip\n\
             aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  dist/OpenCommand-v0.2.0-macos-x86_64.zip\n"
        );
        assert_eq!(
            parse_sha256_for_file(&manifest, "OpenCommand-v0.2.0-macos-arm64.zip").as_deref(),
            Some(sum)
        );
        assert_eq!(
            parse_sha256_for_file(&manifest, "OpenCommand-v0.2.0-macos-x86_64.zip").as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert!(parse_sha256_for_file(&manifest, "other.zip").is_none());
    }

    #[test]
    fn detects_app_bundle_from_executable_path() {
        let exe = Path::new("/Applications/OpenCommand.app/Contents/MacOS/opencommand");
        assert_eq!(
            app_bundle_for_exe(exe).as_deref(),
            Some(Path::new("/Applications/OpenCommand.app"))
        );
        let dev = Path::new("/Users/dev/opencommand/target/release/opencommand");
        assert!(app_bundle_for_exe(dev).is_none());
    }
}
