//! Update check: on start the viewer asks GitHub for the latest release; a
//! newer one can be downloaded and installed with one click. The installer
//! runs silently with the previous installation's folder, mode (user or all
//! users) and tasks; settings in %APPDATA% are not touched by it.
//!
//! The installer is only downloaded from this repository's releases and only
//! run if its SHA-256 matches the digest GitHub publishes for the asset.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use eframe::egui;
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// The project's repository on GitHub (`owner/name`).
const REPO: &str = "dr4k3y/telemetry-logger";
const USER_AGENT: &str = concat!("telemetry-logger-viewer/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub asset: String,
    pub asset_url: String,
    /// SHA-256 of the installer, published by GitHub with the release.
    pub sha256: [u8; 32],
}

#[derive(Debug, Clone)]
pub enum State {
    Checking,
    UpToDate,
    Available(Release),
    Downloading(Release),
    /// The installer was started; the viewer closes.
    Installing,
    Failed(String),
}

#[derive(Clone)]
pub struct Updater {
    state: Arc<Mutex<State>>,
}

impl Updater {
    /// Start checking for a newer release in the background.
    pub fn start(ctx: &egui::Context) -> Self {
        let u = Self {
            state: Arc::new(Mutex::new(State::Checking)),
        };
        u.check(ctx);
        u
    }

    /// An updater that does nothing: state `UpToDate`, no thread and no
    /// network call. For tests.
    #[cfg(test)]
    pub fn idle() -> Self {
        Self {
            state: Arc::new(Mutex::new(State::UpToDate)),
        }
    }

    pub fn state(&self) -> State {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, ctx: &egui::Context, s: State) {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner) = s;
        ctx.request_repaint();
    }

    pub fn check(&self, ctx: &egui::Context) {
        self.set(ctx, State::Checking);
        let (u, ctx) = (self.clone(), ctx.clone());
        std::thread::spawn(move || {
            let s = match latest() {
                Ok(Some(r)) if newer(&r.version, CURRENT) => State::Available(r),
                Ok(_) => State::UpToDate,
                Err(e) => State::Failed(format!("{e:#}")),
            };
            u.set(&ctx, s);
        });
    }

    /// Download the installer of `r`, start it and close the viewer.
    pub fn install(&self, ctx: &egui::Context, r: Release) {
        self.set(ctx, State::Downloading(r.clone()));
        let (u, ctx) = (self.clone(), ctx.clone());
        std::thread::spawn(move || {
            let s = match download(&r).and_then(|p| run_installer(&p)) {
                Ok(()) => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    State::Installing
                }
                Err(e) => State::Failed(format!("update to {} failed: {e:#}", r.version)),
            };
            u.set(&ctx, s);
        });
    }
}

fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(300)))
        .user_agent(USER_AGENT)
        .build()
        .into()
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    /// `sha256:<hex>`, computed by GitHub when the asset was uploaded.
    #[serde(default)]
    digest: Option<String>,
}

/// Installers are only ever downloaded from this repository's releases.
fn download_prefix() -> String {
    format!("https://github.com/{REPO}/releases/download/")
}
/// Upper bound for the installer download (the real one is a few MB).
const MAX_DOWNLOAD: u64 = 256 << 20;

/// The latest published release with an installer, if any.
fn latest() -> anyhow::Result<Option<Release>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let body = agent()
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .call()?
        .body_mut()
        .read_to_string()?;
    parse_release(&body)
}

fn parse_release(json: &str) -> anyhow::Result<Option<Release>> {
    let r: GhRelease = serde_json::from_str(json)?;
    if r.draft || r.prerelease {
        return Ok(None);
    }
    let version = r.tag_name.trim_start_matches('v').to_owned();
    let Some(a) = r
        .assets
        .into_iter()
        .find(|a| a.name.starts_with("TelemetryLogger-") && a.name.ends_with("-setup.exe"))
    else {
        return Ok(None);
    };
    anyhow::ensure!(
        valid_asset_name(&a.name),
        "unexpected installer name {:?}",
        a.name
    );
    anyhow::ensure!(
        a.browser_download_url.starts_with(&download_prefix()),
        "installer is not hosted in the project's releases: {}",
        a.browser_download_url
    );
    let sha256 =
        a.digest.as_deref().and_then(parse_sha256).ok_or_else(|| {
            anyhow::anyhow!("release {version} has no SHA-256 digest for {}", a.name)
        })?;
    Ok(Some(Release {
        version,
        url: r.html_url,
        asset: a.name,
        asset_url: a.browser_download_url,
        sha256,
    }))
}

/// `TelemetryLogger-<version>-setup.exe` with a plain file name only (no
/// path separators, drive or stream colons, spaces, ...).
fn valid_asset_name(name: &str) -> bool {
    name.len() <= 100
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        && !name.contains("..")
}

/// `sha256:<64 hex digits>` to bytes.
fn parse_sha256(digest: &str) -> Option<[u8; 32]> {
    let hex = digest.strip_prefix("sha256:")?;
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (o, pair) in out.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
        *o = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// Numeric parts of a version ("0.10.2" → [0, 10, 2]); None if not numeric.
fn parts(v: &str) -> Option<Vec<u64>> {
    v.trim_start_matches('v')
        .split('.')
        .map(|p| p.parse().ok())
        .collect()
}

/// `candidate` is a higher version than `current`.
pub fn newer(candidate: &str, current: &str) -> bool {
    match (parts(candidate), parts(current)) {
        (Some(mut a), Some(mut b)) => {
            let n = a.len().max(b.len());
            a.resize(n, 0);
            b.resize(n, 0);
            a > b
        }
        _ => false,
    }
}

/// Folder for downloaded installers (per user).
fn update_dir() -> PathBuf {
    std::env::temp_dir().join("telemetry_logger_update")
}

/// Download the installer of `r` and verify its SHA-256 digest. Installers
/// from earlier updates are removed first.
fn download(r: &Release) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(
        valid_asset_name(&r.asset),
        "unexpected installer name {}",
        r.asset
    );
    let dir = update_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(&r.asset);
    let part = path.with_extension("part");
    let mut resp = agent().get(&r.asset_url).call()?;
    let mut file = std::fs::File::create(&part)?;
    let copied = copy_verified(
        &mut resp.body_mut().as_reader(),
        &mut file,
        &r.sha256,
        MAX_DOWNLOAD,
    );
    drop(file);
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, &path)?;
    Ok(path)
}

/// Copy at most `limit` bytes from `src` to `dst` (synced), failing if there
/// is more or if the SHA-256 of the data is not `expected`.
fn copy_verified(
    src: &mut impl Read,
    dst: &mut std::fs::File,
    expected: &[u8; 32],
    limit: u64,
) -> anyhow::Result<()> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        anyhow::ensure!(total <= limit, "installer larger than {} MB", limit >> 20);
        hasher.update(&buf[..n]);
        dst.write_all(&buf[..n])?;
    }
    anyhow::ensure!(
        hasher.finalize().as_slice() == expected,
        "installer checksum does not match the release (corrupted or tampered download)"
    );
    dst.sync_all()?;
    Ok(())
}

/// Start the installer silently (progress window only). It keeps the
/// previous folder, install mode and tasks, closes the logger and this
/// viewer, and starts both again when done.
fn run_installer(path: &Path) -> anyhow::Result<()> {
    std::process::Command::new(path)
        .args(["/SILENT", "/SP-", "/SUPPRESSMSGBOXES", "/NORESTART"])
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(newer("0.3.0", "0.2.0"));
        assert!(newer("v0.10.0", "0.9.9"));
        assert!(newer("1.0", "0.9.9"));
        assert!(newer("0.2.1", "0.2"));
        assert!(!newer("0.2.0", "0.2.0"));
        assert!(!newer("0.2", "0.2.0"));
        assert!(!newer("0.1.9", "0.2.0"));
        assert!(!newer("0.3.0-beta", "0.2.0"));
    }

    const DIGEST: &str = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn release_json(name: &str, url: &str, digest: Option<&str>) -> String {
        let digest = digest.map_or(String::new(), |d| format!(r#","digest":"{d}""#));
        format!(
            r#"{{"tag_name":"v0.3.0","html_url":"https://example/r","draft":false,
            "prerelease":false,"assets":[{{"name":"notes.txt","browser_download_url":"x"}},
            {{"name":"{name}","browser_download_url":"{url}"{digest}}}]}}"#
        )
    }

    const NAME: &str = "TelemetryLogger-0.3.0-setup.exe";

    #[test]
    fn parses_release() {
        let url = format!("{}v0.3.0/{NAME}", download_prefix());
        let json = release_json(NAME, &url, Some(DIGEST));
        let r = parse_release(&json).unwrap().unwrap();
        assert_eq!(r.version, "0.3.0");
        assert_eq!(r.asset, NAME);
        assert_eq!(r.asset_url, url);
        assert_eq!(r.sha256[..4], [0x01, 0x23, 0x45, 0x67]);
        let pre = json.replace(r#""prerelease":false"#, r#""prerelease":true"#);
        assert_eq!(parse_release(&pre).unwrap(), None);
    }

    #[test]
    fn rejects_unverifiable_or_foreign_installers() {
        // No digest: cannot be verified.
        let url = format!("{}v0.3.0/{NAME}", download_prefix());
        assert!(parse_release(&release_json(NAME, &url, None)).is_err());
        assert!(parse_release(&release_json(NAME, &url, Some("sha256:abc"))).is_err());
        assert!(parse_release(&release_json(NAME, &url, Some("md5:0123"))).is_err());
        // Hosted anywhere but this repository's releases.
        let http = format!("http://github.com/{REPO}/releases/download/v0.3.0/x.exe");
        for url in [
            "https://example.com/TelemetryLogger-0.3.0-setup.exe".to_owned(),
            http,
            "https://github.com/someone/else/releases/download/v0.3.0/x.exe".to_owned(),
        ] {
            assert!(
                parse_release(&release_json(NAME, &url, Some(DIGEST))).is_err(),
                "{url}"
            );
        }
        // Names that are not a plain file name.
        for name in [
            "TelemetryLogger-a:b-setup.exe",
            "TelemetryLogger-..-setup.exe",
            "TelemetryLogger-0 3-setup.exe",
        ] {
            assert!(
                parse_release(&release_json(name, &url, Some(DIGEST))).is_err(),
                "{name}"
            );
        }
    }

    #[test]
    fn download_is_verified_and_bounded() {
        let data = b"installer bytes".to_vec();
        let good: [u8; 32] = Sha256::digest(&data).into();
        let path = std::env::temp_dir().join(format!("tl-viewer-verify-{}", std::process::id()));
        let mut f = std::fs::File::create(&path).unwrap();
        assert!(copy_verified(&mut &data[..], &mut f, &good, 1 << 20).is_ok());
        assert!(copy_verified(&mut &data[..], &mut f, &[0; 32], 1 << 20).is_err());
        assert!(copy_verified(&mut &data[..], &mut f, &good, 4).is_err());
        drop(f);
        std::fs::remove_file(path).unwrap();
    }

    /// Asks GitHub: `cargo test -p tl-viewer -- --ignored`.
    #[test]
    #[ignore = "network"]
    fn latest_release_from_github() {
        let r = latest().unwrap().expect("a release with an installer");
        println!("{r:?}");
        let path = download(&r).unwrap();
        let len = std::fs::metadata(&path).unwrap().len();
        println!("{} {len} B", path.display());
        assert!(len > 1_000_000);
        std::fs::remove_file(path).unwrap();
    }
}
