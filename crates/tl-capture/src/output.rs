//! Where recordings go: configurable folder, per-game subfolders, file name
//! template, validation and a fallback folder so a recording is never lost.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Output settings. Changes apply to the next recording, never to one in progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputConfig {
    /// Root folder for recordings.
    pub dir: PathBuf,
    /// Put each game's recordings in its own subfolder (`ACR\`, `LMU\`, ...).
    pub per_game_subfolders: bool,
    /// File name without extension. Placeholders: `{date}`, `{time}`, `{game}`, `{car}`, `{track}`.
    pub file_name_template: String,
    /// Warn when less than this many bytes are free.
    pub min_free_bytes: u64,
    /// Used when `dir` is not writable (disconnected drive, no permission, ...).
    pub fallback_dir: PathBuf,
}

pub const DEFAULT_TEMPLATE: &str = "{date}_{time}_{game}_{car}_{track}";

impl Default for OutputConfig {
    fn default() -> Self {
        let docs = dirs::document_dir().unwrap_or_else(std::env::temp_dir);
        let local = dirs::data_local_dir().unwrap_or_else(std::env::temp_dir);
        Self {
            dir: docs.join("TelemetryLogger"),
            per_game_subfolders: true,
            file_name_template: DEFAULT_TEMPLATE.to_string(),
            min_free_bytes: 1 << 30,
            fallback_dir: local.join("telemetry_logger").join("fallback"),
        }
    }
}

/// Folder chosen for a new recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDir {
    pub dir: PathBuf,
    /// Why the configured folder could not be used, if the fallback was chosen.
    pub fallback_reason: Option<String>,
    /// Free bytes, if below [`OutputConfig::min_free_bytes`].
    pub low_space: Option<u64>,
}

/// Values for the file name template.
#[derive(Debug, Clone, Default)]
pub struct NameFields<'a> {
    pub date: &'a str,
    pub time: &'a str,
    pub game: &'a str,
    pub car: &'a str,
    pub track: &'a str,
}

/// Name of the subfolder the recordings of game `id` go to (`ACR`, `LMU`).
pub fn game_folder(id: &str) -> String {
    id.to_uppercase()
}

impl OutputConfig {
    fn game_dir(&self, base: &Path, game: &str) -> PathBuf {
        if self.per_game_subfolders {
            base.join(game_folder(game))
        } else {
            base.to_path_buf()
        }
    }

    /// Folder the recordings of `game` are written to (not checked; a
    /// recording may have gone to the fallback folder instead).
    pub fn recordings_dir(&self, game: &str) -> PathBuf {
        self.game_dir(&self.dir, game)
    }

    /// Pick and validate the folder for a new recording of `game`.
    pub fn resolve_dir(&self, game: &str) -> io::Result<ResolvedDir> {
        let primary = self.game_dir(&self.dir, game);
        let (dir, fallback_reason) = match check_writable(&primary) {
            Ok(()) => (primary, None),
            Err(e) => {
                let fallback = self.game_dir(&self.fallback_dir, game);
                check_writable(&fallback)?;
                (fallback, Some(format!("{}: {e}", primary.display())))
            }
        };
        let low_space = free_space(&dir).filter(|&free| free < self.min_free_bytes);
        Ok(ResolvedDir {
            dir,
            fallback_reason,
            low_space,
        })
    }
}

#[cfg(windows)]
fn free_space(dir: &Path) -> Option<u64> {
    tl_win::disk::free_space(dir).ok()
}

#[cfg(not(windows))]
fn free_space(_dir: &Path) -> Option<u64> {
    None
}

/// Create `dir` if needed and verify that files can be written there.
pub fn check_writable(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let probe = dir.join(".tl-write-test");
    fs::write(&probe, b"ok")?;
    fs::remove_file(&probe)
}

/// Render the file name template; unknown placeholders are kept literally.
pub fn render_name(template: &str, f: &NameFields<'_>) -> String {
    let name = template
        .replace("{date}", f.date)
        .replace("{time}", f.time)
        .replace("{game}", f.game)
        .replace("{car}", f.car)
        .replace("{track}", f.track);
    sanitize_file_name(&name)
}

/// Make `name` safe as a Windows file name: no reserved characters, no
/// spaces, no leading/trailing dots or separators, bounded length.
pub fn sanitize_file_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        let c = match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() || c.is_whitespace() => '_',
            c => c,
        };
        // Collapse runs of separators left by empty fields or replacements.
        if c == '_' && out.ends_with('_') {
            continue;
        }
        out.push(c);
    }
    let trimmed: String = out
        .trim_matches(|c| c == '_' || c == '.' || c == '-')
        .chars()
        .take(120)
        .collect();
    if trimmed.is_empty() {
        "recording".to_string()
    } else {
        trimmed
    }
}

/// `dir/name.ext`, or `dir/name_2.ext`, `_3`, ... if taken (also checks `.ext.part`).
pub fn unique_path(dir: &Path, name: &str, ext: &str) -> PathBuf {
    let taken = |p: &Path| p.exists() || p.with_extension(format!("{ext}.part")).exists();
    let first = dir.join(format!("{name}.{ext}"));
    if !taken(&first) {
        return first;
    }
    (2..)
        .map(|i| dir.join(format!("{name}_{i}.{ext}")))
        .find(|p| !taken(p))
        .expect("infinite iterator")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tl-capture-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn render_and_sanitize() {
        let f = NameFields {
            date: "2026-12-02",
            time: "201500",
            game: "acr",
            car: "Lancia Delta S4: Evo/2",
            track: "Monte Carlo",
        };
        assert_eq!(
            render_name(DEFAULT_TEMPLATE, &f),
            "2026-12-02_201500_acr_Lancia_Delta_S4_Evo_2_Monte_Carlo"
        );
        let empty = NameFields {
            date: "2026-12-02",
            time: "201500",
            game: "acr",
            ..Default::default()
        };
        assert_eq!(
            render_name(DEFAULT_TEMPLATE, &empty),
            "2026-12-02_201500_acr"
        );
        assert_eq!(sanitize_file_name("..."), "recording");
    }

    #[test]
    fn resolves_configured_dir_with_game_subfolder() {
        let root = temp_dir("primary");
        let cfg = OutputConfig {
            dir: root.clone(),
            fallback_dir: root.join("fallback"),
            min_free_bytes: 0,
            ..OutputConfig::default()
        };
        let r = cfg.resolve_dir("acr").unwrap();
        assert_eq!(r.dir, root.join("ACR"));
        assert!(r.fallback_reason.is_none());
        assert!(r.dir.is_dir());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn falls_back_when_dir_is_unusable() {
        let root = temp_dir("fallback");
        fs::create_dir_all(&root).unwrap();
        // A regular file where the folder should be: create_dir_all must fail.
        let blocker = root.join("not-a-dir");
        fs::write(&blocker, b"x").unwrap();
        let cfg = OutputConfig {
            dir: blocker,
            per_game_subfolders: false,
            fallback_dir: root.join("fb"),
            min_free_bytes: 0,
            ..OutputConfig::default()
        };
        let r = cfg.resolve_dir("acr").unwrap();
        assert_eq!(r.dir, root.join("fb"));
        assert!(r.fallback_reason.is_some());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn reports_low_space() {
        let root = temp_dir("space");
        let cfg = OutputConfig {
            dir: root.clone(),
            min_free_bytes: u64::MAX,
            ..OutputConfig::default()
        };
        assert!(cfg.resolve_dir("acr").unwrap().low_space.is_some());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unique_names() {
        let root = temp_dir("unique");
        fs::create_dir_all(&root).unwrap();
        assert_eq!(unique_path(&root, "a", "tlr"), root.join("a.tlr"));
        fs::write(root.join("a.tlr"), b"").unwrap();
        fs::write(root.join("a_2.tlr.part"), b"").unwrap();
        assert_eq!(unique_path(&root, "a", "tlr"), root.join("a_3.tlr"));
        let _ = fs::remove_dir_all(root);
    }
}
