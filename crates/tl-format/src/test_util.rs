//! Fixtures for tests in this crate and its dependants (feature `test-util`).

use std::fs;
use std::path::PathBuf;

use crate::{Header, PageInfo};

impl Header {
    /// A header for tests: 10 MHz clock, start at zero, the given pages as
    /// `(id, name, size)` and metadata as `(key, value)`.
    /// Override single fields with `Header { start_qpc: 5, ..Header::test(..) }`.
    pub fn test(pages: &[(u16, &str, u32)], meta: &[(&str, &str)]) -> Header {
        Header {
            qpc_frequency: 10_000_000,
            start_qpc: 0,
            start_unix_ms: 0,
            pages: pages
                .iter()
                .map(|&(id, name, size)| PageInfo {
                    id,
                    name: name.into(),
                    size,
                })
                .collect(),
            meta: meta
                .iter()
                .map(|&(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }
}

/// An empty folder in the system temp dir, unique per `name` and process.
/// A folder left by an earlier run is removed first.
pub fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tl-test-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create the test folder");
    dir
}
