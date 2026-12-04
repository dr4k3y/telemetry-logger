//! Update check: on start the viewer asks GitHub for the latest release; a
//! newer one can be downloaded and installed with one click. The installer
//! runs silently with the previous installation's folder, mode (user or all
//! users) and tasks; settings in %APPDATA% are not touched by it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui;
use serde::Deserialize;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const LATEST_URL: &str = "https://api.github.com/repos/dr4k3y/telemetry-logger/releases/latest";
const USER_AGENT: &str = concat!("telemetry-logger-viewer/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub asset: String,
    pub asset_url: String,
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

    pub fn state(&self) -> State {
        self.state.lock().expect("update state").clone()
    }

    fn set(&self, ctx: &egui::Context, s: State) {
        *self.state.lock().expect("update state") = s;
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
}

/// The latest published release with an installer, if any.
fn latest() -> anyhow::Result<Option<Release>> {
    let body = agent()
        .get(LATEST_URL)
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
    Ok(r.assets
        .into_iter()
        .find(|a| a.name.starts_with("TelemetryLogger-") && a.name.ends_with("-setup.exe"))
        .map(|a| Release {
            version,
            url: r.html_url,
            asset: a.name,
            asset_url: a.browser_download_url,
        }))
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

fn download(r: &Release) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(
        !r.asset.contains(['/', '\\']),
        "unexpected installer name {}",
        r.asset
    );
    let dir = std::env::temp_dir().join("telemetry_logger_update");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(&r.asset);
    let part = path.with_extension("part");
    let mut resp = agent().get(&r.asset_url).call()?;
    let mut file = std::fs::File::create(&part)?;
    std::io::copy(&mut resp.body_mut().as_reader(), &mut file)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&part, &path)?;
    Ok(path)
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

    #[test]
    fn parses_release() {
        let json = r#"{"tag_name":"v0.3.0","html_url":"https://example/r","draft":false,
            "prerelease":false,"assets":[{"name":"notes.txt","browser_download_url":"x"},
            {"name":"TelemetryLogger-0.3.0-setup.exe","browser_download_url":"https://example/s.exe"}]}"#;
        let r = parse_release(json).unwrap().unwrap();
        assert_eq!(r.version, "0.3.0");
        assert_eq!(r.asset, "TelemetryLogger-0.3.0-setup.exe");
        assert_eq!(r.asset_url, "https://example/s.exe");
        let pre = json.replace(r#""prerelease":false"#, r#""prerelease":true"#);
        assert_eq!(parse_release(&pre).unwrap(), None);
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
